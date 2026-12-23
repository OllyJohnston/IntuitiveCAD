//! Connects the winit event loop to the viewport renderer and the egui overlay.

use std::borrow::Cow;
use std::mem;
use std::slice;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::{DVec2, DVec3};
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::bodies::Bodies;
use crate::frame_stats::FrameStats;
use crate::gpu::{self, Acquired, Gpu, InitError, WindowSurface};
use crate::kernel::protocol::{Answer, BodyId, KernelCommand, Past};
use crate::kernel::worker::Kernel;
use crate::mover::{Carried, Grip, Mover};
use crate::opening_scene;
use crate::redraw::{NextRedraw, event_needs_redraw};
use crate::selection::{Edit, Selected, Selection};
use crate::shape_maker::{Outcome, Placed, ShapeMaker};
use crate::ui;
use crate::ui::body_menu::{BodyMenu, Choice};
use crate::ui::compass::{self, ViewStatus};
use crate::ui::floor_tags::Space;
use crate::ui::marker::Marker;
use crate::ui::move_strip::Place;
use crate::ui::painter::EguiPainter;
use crate::ui::size_labels::SizeLabels;
use crate::ui::toolbar::Tools;
use crate::ui::workspace_panel::WorkspacePanel;
use crate::ui::{
    edge_numbers, floor_tags, history_list, move_arrows, move_strip, shape_strip, size_handles,
    stats_readout, toolbar,
};
use crate::units::LengthUnit;
use crate::viewport::axes::WorkPlane;
use crate::viewport::camera::Camera;
use crate::viewport::changes::Change;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::focus::body_in_focus;
use crate::viewport::guides::{Guides, visible_plane, visible_squares};
use crate::viewport::handles::{self, SizeHandle, handle_under, size_handle_under};
use crate::viewport::mesh::Mesh;
use crate::viewport::navigation::{Click, Navigator, Over};
use crate::viewport::picking::{Aim, Part, Ray, body_under, edge_near, part_under, surface_under};
use crate::viewport::renderer::{GpuMesh, Scene, SceneRenderer, View};
use crate::viewport::sheet::{Pointing, Sheet};
use crate::viewport::sizes::Sizes;
use crate::viewport::targets::{RenderTargets, TargetSize};
use crate::workspace::Workspace;

const INITIAL_SIZE: LogicalSize<u32> = LogicalSize::new(1280, 800);
const MINIMUM_SIZE: LogicalSize<u32> = LogicalSize::new(640, 400);
const STATS_WINDOW_FRAMES: usize = 240;
const STATS_LOG_INTERVAL: Duration = Duration::from_secs(1);
/// How often to check whether a hidden window has become visible again.
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// How near an edge, in points, the pointer must be to be on it.
const EDGE_REACH: f64 = 6.0;

/// Wakes the app to take in what the kernel has finished.
#[derive(Debug)]
pub struct KernelReady;

/// The application before and after its window exists.
pub struct App {
    started: Instant,
    show_stats: bool,
    /// Handed over to the session once there is one.
    kernel: Option<Kernel>,
    session: Option<Session>,
    failure: Option<InitError>,
}

impl App {
    pub fn new(started: Instant, show_stats: bool, kernel: Kernel) -> Self {
        Self {
            started,
            show_stats,
            kernel: Some(kernel),
            session: None,
            failure: None,
        }
    }

    /// The error that closed the application, if it did not close normally.
    pub fn into_failure(self) -> Option<InitError> {
        self.failure
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) {
        let Some(session) = &mut self.session else {
            return;
        };
        match session.redraw(event_loop) {
            Ok(NextRedraw::Immediately) => session.window.request_redraw(),
            Ok(NextRedraw::After(delay)) => {
                event_loop.set_control_flow(ControlFlow::WaitUntil(Instant::now() + delay));
            }
            Ok(NextRedraw::OnInput) => event_loop.set_control_flow(ControlFlow::Wait),
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn fail(&mut self, event_loop: &ActiveEventLoop, error: InitError) {
        self.failure = Some(error);
        event_loop.exit();
    }
}

impl ApplicationHandler<KernelReady> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(kernel) = self.kernel.take() else {
            return;
        };
        match Session::start(event_loop, self.started, self.show_stats, kernel) {
            Ok(session) => {
                session.window.request_redraw();
                self.session = Some(session);
            }
            Err(error) => self.fail(event_loop, error),
        }
    }

    fn new_events(&mut self, event_loop: &ActiveEventLoop, cause: StartCause) {
        if let (StartCause::ResumeTimeReached { .. }, Some(session)) = (cause, &self.session) {
            // The deadline has passed; left in place it would keep waking the loop.
            event_loop.set_control_flow(ControlFlow::Wait);
            session.window.request_redraw();
        }
    }

    fn user_event(&mut self, _: &ActiveEventLoop, KernelReady: KernelReady) {
        if let Some(session) = &mut self.session
            && session.take_kernel_results()
        {
            session.window.request_redraw();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.handle_input(&event);
        match event {
            WindowEvent::CloseRequested => event_loop.exit(),
            WindowEvent::Resized(_) => session.window.request_redraw(),
            WindowEvent::RedrawRequested => self.redraw(event_loop),
            _ => {}
        }
    }

    fn device_event(&mut self, _: &ActiveEventLoop, _: DeviceId, event: DeviceEvent) {
        if let (DeviceEvent::MouseMotion { delta }, Some(session)) = (event, &mut self.session)
            && session.mouse_motion(DVec2::from(delta))
        {
            session.window.request_redraw();
        }
    }
}

/// A shape shown where it would go, before there is a real one.
struct Preview {
    placed: Placed,
    mesh: Mesh,
    contact: FloorContact,
    upload: GpuMesh,
}

impl Preview {
    fn new(device: &wgpu::Device, placed: Placed) -> Option<Self> {
        let mesh = placed.preview();
        Some(Self {
            placed,
            contact: FloorContact::of(&mesh)?,
            upload: GpuMesh::upload(device, &mesh),
            mesh,
        })
    }
}

/// Something under the pointer to move the selected body by.
struct Hold {
    body: BodyId,
    grip: Grip,
    /// A point on it, or on the arrow.
    near: DVec3,
    ray: Ray,
}

/// Everything that lives exactly as long as the window.
struct Session {
    window: Arc<Window>,
    gpu: Gpu,
    surface: WindowSurface,
    targets: RenderTargets,
    scene: SceneRenderer,
    kernel: Kernel,
    bodies: Bodies<GpuMesh>,
    tools: Tools,
    shapes: ShapeMaker,
    preview: Option<Preview>,
    selection: Selection,
    mover: Mover,
    /// What the kernel last said of the history.
    past: Past,
    menu: BodyMenu,
    /// Whether to start typing a new size as soon as the strip is there.
    enter_sizes: bool,
    marker: Marker,
    /// The body being looked at close up, whose sizes are shown.
    focus: Option<BodyId>,
    workspace: Workspace,
    navigator: Navigator,
    pointer_locked: bool,
    /// Whether something was being typed on the last frame. Escape ends that before this one.
    was_typing: bool,
    /// Whether a list was open when the mouse button last went down, which only closes it.
    press_closed_list: bool,
    egui: egui_winit::State,
    painter: EguiPainter,
    panel: WorkspacePanel,
    stats: FrameStats,
    /// When the process started, until the first frame has been presented.
    awaiting_first_frame: Option<Instant>,
    last_frame: Option<Instant>,
    last_stats_log: Instant,
}

impl Session {
    /// Opens the window with its first frame already drawn, avoiding a blank flash.
    fn start(
        event_loop: &ActiveEventLoop,
        started: Instant,
        show_stats: bool,
        kernel: Kernel,
    ) -> Result<Self, InitError> {
        let window = Arc::new(
            event_loop.create_window(
                Window::default_attributes()
                    .with_title("IntuitiveCAD")
                    .with_inner_size(INITIAL_SIZE)
                    .with_min_inner_size(MINIMUM_SIZE)
                    .with_visible(false),
            )?,
        );
        let inner = window.inner_size();
        let size = TargetSize::new(inner.width, inner.height, u32::MAX)
            .ok_or("the window opened with no drawable area")?;
        let (gpu, surface) = gpu::attach(window.clone(), size)?;

        let egui = egui_winit::State::new(
            egui::Context::default(),
            egui::ViewportId::ROOT,
            &window,
            Some(window.scale_factor() as f32),
            window.theme(),
            Some(gpu.max_texture_dimension() as usize),
        );
        let workspace = Workspace::default();
        let [min, max] = workspace.sheet(WorkPlane::XY);
        let mut session = Self {
            targets: RenderTargets::new(&gpu.device, size, surface.scene_format()),
            scene: SceneRenderer::new(&gpu.device, surface.scene_format()),
            kernel,
            bodies: Bodies::default(),
            tools: Tools::default(),
            shapes: ShapeMaker::new(opening_scene::NEXT_BODY),
            preview: None,
            selection: Selection::default(),
            mover: Mover::default(),
            past: Past::default(),
            menu: BodyMenu::default(),
            enter_sizes: false,
            marker: Marker::default(),
            focus: None,
            workspace,
            navigator: Navigator::new(Camera::framing(min, max), size.as_dvec2()),
            pointer_locked: false,
            was_typing: false,
            press_closed_list: false,
            painter: EguiPainter::new(&gpu.device, surface.overlay_format()),
            panel: WorkspacePanel::new(show_stats),
            stats: FrameStats::new(STATS_WINDOW_FRAMES),
            awaiting_first_frame: Some(started),
            last_frame: None,
            last_stats_log: Instant::now(),
            egui,
            surface,
            gpu,
            window,
        };
        // Asked for before the window was, so they are most likely ready by now.
        session.take_kernel_results();
        session.redraw(event_loop)?;
        session.window.set_visible(true);
        Ok(session)
    }

    /// Takes in whatever the kernel has finished, and reports whether there was anything.
    fn take_kernel_results(&mut self) -> bool {
        let mut any = false;
        for Answer { result, past } in self.kernel.results() {
            if let Some(past) = past {
                self.past = past;
            }
            match self.shapes.hear(&result) {
                Some(Outcome::Made(body)) => {
                    self.selection.select_body(body);
                    self.focus = Some(body);
                }
                // The tool comes back, with the reason, so that it can be put right.
                Some(Outcome::Failed(kind)) => self.tools.shape = Some(kind),
                None => {}
            }
            self.mover.hear(&result);
            let bodies = result.bodies();
            let device = &self.gpu.device;
            self.bodies
                .apply(result, |mesh| GpuMesh::upload(device, mesh));
            for body in bodies {
                show_as_it_will_be(&mut self.bodies, &self.mover, device, body);
            }
            any = true;
        }
        let bodies = &self.bodies;
        self.selection.keep_if(|selected| {
            let mesh = bodies
                .index_of(selected.body)
                .map(|at| &bodies.meshes()[at]);
            mesh.is_some_and(|mesh| mesh.has(selected.part))
        });
        any
    }

    /// Offers an event to the panels first, then to the camera.
    fn handle_input(&mut self, event: &WindowEvent) {
        let response = self.egui.on_window_event(&self.window, event);
        let ctx = self.egui.egui_ctx();
        let ui_has_it = match event {
            WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } => {
                ui::owns_cursor(ctx, self.navigator.cursor())
            }
            WindowEvent::KeyboardInput { .. } => ui::owns_keyboard(ctx),
            _ => response.consumed,
        };
        if let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            ..
        } = event
        {
            self.press_closed_list = egui::Popup::is_any_open(ctx);
        }
        let was_held = self.navigator.is_button_held();
        let (was_gripping, was_carrying) =
            (self.navigator.is_gripping(), self.navigator.is_carrying());
        let hold = self.hold_for(event).filter(|_| !ui_has_it && !was_held);
        let over = match hold {
            _ if ui_has_it => Over::Panel,
            Some(_) => Over::Grip,
            None => Over::View,
        };
        let view_changed = self
            .navigator
            .window_event(event, over, self.bodies.meshes());
        if let Some(Hold {
            body,
            grip,
            near,
            ray,
        }) = hold
            && let Some(sizes) = self.sizes(body)
        {
            self.mover.grab(body, grip, &sizes, near, ray);
        }
        if was_gripping && !self.navigator.is_gripping() {
            self.let_go(!was_carrying || matches!(event, WindowEvent::Focused(false)));
        }
        if self.navigator.is_button_held() && !was_held {
            // Movement keys must not type into a text field that was being edited.
            self.egui
                .egui_ctx()
                .memory_mut(|memory| memory.stop_text_input());
        }
        self.lock_pointer(self.navigator.is_looking());
        if view_changed || event_needs_redraw(event, response.repaint) {
            self.window.request_redraw();
        }
    }

    /// Follows the mouse itself, returning whether the view needs redrawing.
    fn mouse_motion(&mut self, delta: DVec2) -> bool {
        let is_looking = self.navigator.mouse_motion(delta);
        self.lock_pointer(is_looking);
        is_looking
    }

    /// What a press of the left button would take hold of, if anything.
    fn hold_for(&self, event: &WindowEvent) -> Option<Hold> {
        let WindowEvent::MouseInput {
            state: ElementState::Pressed,
            button: MouseButton::Left,
            ..
        } = event
        else {
            return None;
        };
        // With Shift, the left button pans.
        if self.navigator.modifiers().shift_key() {
            return None;
        }
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let cursor = self.navigator.cursor();
        let (body, index) = self.movable()?;
        let ray = camera.ray(cursor, viewport);
        let (near, grip) = match self.handle_at(cursor) {
            Some((grip, near)) => (near, grip),
            None if self.is_on_movable(cursor) => {
                let near = surface_under(ray, slice::from_ref(&self.bodies.meshes()[index]))?;
                let plane = self.tools.locked_plane;
                (near, Grip::Body(plane.unwrap_or(visible_plane(camera))))
            }
            None => return None,
        };
        Some(Hold {
            body,
            grip,
            near,
            ray,
        })
    }

    /// The body that is selected as a whole, and its place among the others.
    fn movable(&self) -> Option<(BodyId, usize)> {
        let body = self
            .selection
            .body()
            .filter(|_| self.tools.shape.is_none())?;
        Some((body, self.bodies.index_of(body)?))
    }

    /// Whether the pointer is on the body to be moved, and dragging would move it.
    fn is_on_movable(&self, cursor: DVec2) -> bool {
        let under = || {
            let ray = self.navigator.camera().ray(cursor, self.viewport());
            body_under(ray, self.bodies.meshes())
        };
        // Beside a square, it would be too easy to move the body by mistake.
        self.tools.is_selecting()
            && self.selection.edit() != Some(Edit::Size)
            && self
                .movable()
                .is_some_and(|(_, index)| under() == Some(index))
    }

    /// The arrow, square or ring there to drag the selected body by, and where that is on it.
    fn handle_at(&self, cursor: DVec2) -> Option<(Grip, DVec3)> {
        let (_, index) = self.movable()?;
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let scale = self.window.scale_factor();
        let sizes = sizes_of(&self.bodies, index);
        match self.selection.edit()? {
            Edit::Move => {
                let arrows = handles::handles(camera, viewport, sizes.bounds, scale);
                let arrow = handle_under(&arrows, cursor, scale)?;
                Some((Grip::Arrow(arrow.axis), arrow.base))
            }
            Edit::Size => {
                let pulls = handles::size_handles(camera, viewport, &sizes, scale);
                let handle = size_handle_under(&pulls, cursor, scale)?;
                Some((Grip::Size(handle.pull), handle.place))
            }
        }
    }

    /// Where a body is and how big, as shown.
    fn sizes(&self, body: BodyId) -> Option<Sizes> {
        let index = self.bodies.index_of(body)?;
        Some(sizes_of(&self.bodies, index))
    }

    /// In pixels.
    fn viewport(&self) -> DVec2 {
        self.targets.size.as_dvec2()
    }

    /// Brings the body in hand to where the pointer is.
    fn carry(&mut self) {
        let Some(&Carried { body, .. }) = self.mover.carried() else {
            return;
        };
        let camera = self.navigator.camera();
        let ray = camera.ray(self.navigator.cursor(), self.viewport());
        let mut snap = self.tools.snap;
        snap.is_on &= !self.navigator.modifiers().alt_key();
        self.mover.carry(ray, snap, self.workspace.unit);
        show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
    }

    /// Leaves the body in hand where it is, or puts it back.
    fn let_go(&mut self, put_back: bool) {
        self.carry();
        let Some(&Carried { body, .. }) = self.mover.carried() else {
            return;
        };
        if put_back {
            self.mover.cancel();
        } else if let Some(command) = self.mover.release() {
            self.kernel.send(command);
        }
        show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
    }

    /// Holds the pointer still while looking around, so it cannot run out of screen.
    fn lock_pointer(&mut self, locked: bool) {
        if self.pointer_locked == locked {
            return;
        }
        self.pointer_locked = locked;
        let mode = if locked {
            CursorGrabMode::Locked
        } else {
            CursorGrabMode::None
        };
        if let Err(error) = self.window.set_cursor_grab(mode) {
            log::warn!(error:%; "Pointer lock failed");
        }
    }

    fn redraw(&mut self, event_loop: &ActiveEventLoop) -> Result<NextRedraw, InitError> {
        let inner = self.window.inner_size();
        let max_dimension = self.gpu.max_texture_dimension();
        let Some(size) = TargetSize::new(inner.width, inner.height, max_dimension) else {
            self.last_frame = None;
            return Ok(NextRedraw::OnInput);
        };
        self.fit_to(size);

        // Acquire before running egui: its texture updates must not be lost on a skipped frame.
        let frame = match self.surface.acquire(&self.gpu)? {
            Acquired::Frame(frame) => frame,
            Acquired::Retry => return Ok(NextRedraw::Immediately),
            Acquired::Hidden => {
                self.last_frame = None;
                return Ok(NextRedraw::After(HIDDEN_POLL_INTERVAL));
            }
        };
        self.record_frame_time();
        self.navigator.set_viewport(size.as_dvec2());
        self.navigator.advance(Instant::now());
        if self.navigator.is_carrying() {
            self.carry();
        }
        let ctx = self.egui.egui_ctx().clone();
        self.update_focus(&ctx, size.as_dvec2());

        let input = self.egui.take_egui_input(&self.window);
        let summary = self.stats.summary();
        let camera = self.navigator.camera();
        let followed = visible_plane(camera);
        let workspace_before = self.workspace;
        let mid_edit = self.panel.is_editing();
        let was_locked = camera.is_floor_locked();
        self.tools.stay_above_floor = was_locked;
        let cursor = (!self.navigator.is_dragging()).then(|| self.navigator.cursor());
        let mut sheet = Sheet {
            workspace: self.workspace,
            plane: followed,
        };
        let mut pointing = Pointing::Elsewhere;
        let mut chosen_view = None;
        let mut covered = 0.0;
        let mut delete = false;
        let mut asked = Vec::new();
        let mut listed = None;
        let mut chosen = None;
        let is_carrying = self.navigator.is_carrying();
        let hovered = cursor
            .filter(|&cursor| ui::is_over_viewport(&ctx, cursor))
            .and_then(|cursor| self.handle_at(cursor))
            .map(|(grip, _)| grip);
        let is_on_movable = cursor.is_some_and(|cursor| self.is_on_movable(cursor));
        // Whatever a body is dragged by is in front of what is behind it.
        let cursor = cursor.filter(|_| hovered.is_none());
        let mut output = ctx.run_pass(input, |ctx| {
            if self.navigator.is_dragging() {
                self.menu.close(ctx);
            }
            // Each press of Escape does the first of these that it can: puts back what is being
            // dragged, ends typing, closes a list, puts a tool away, closes the panel, closes the
            // history, ends moving or resizing, lets go of what is selected, and stops selecting.
            if let Some(&Carried { body, .. }) = self.mover.carried().filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                self.mover.cancel();
                show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
            }
            let escape_is_free = !self.was_typing && !egui::Popup::is_any_open(ctx);
            if escape_is_free && self.tools.shape.is_some() && ui::take_escape(ctx) {
                self.tools.shape = None;
            }
            // First, so that everything else shows the unit and size just chosen.
            self.panel
                .show(ctx, &mut self.workspace, self.bodies.contacts());
            let unit = self.workspace.unit;
            let bar = toolbar::show(ctx, &mut self.tools, &self.past, followed, unit);
            asked = bar.asked;
            let bar = bar.rect;
            let is_measuring = self.panel.show_stats;
            let stats = is_measuring.then(|| stats_readout::show(ctx, summary));
            let viewport = size.as_dvec2();
            sheet = Sheet {
                workspace: self.workspace,
                plane: self.tools.locked_plane.unwrap_or(followed),
            };
            let mut strip = bar;
            if let Some(kind) = self.tools.shape {
                let before = self.shapes.sizes(&self.workspace);
                let mut sizes = before;
                let failure = self.shapes.failure();
                strip = shape_strip::show(ctx, bar, kind, &mut sizes, sheet.plane, unit, failure);
                if sizes != before {
                    self.shapes.resize(sizes);
                }
            } else {
                self.shapes.forget_failure();
            }
            if escape_is_free && self.tools.show_history && ui::take_escape(ctx) {
                self.tools.show_history = false;
            }
            if escape_is_free && ui::take_escape(ctx) {
                if self.selection.get().is_none() {
                    self.tools.select = false;
                } else if !self.selection.end_edit() {
                    self.selection.clear();
                }
            }
            let selected = self.selection.body().filter(|_| self.tools.shape.is_none());
            let moving = selected.and_then(|body| Some((body, self.bodies.index_of(body)?)));
            if let Some((body, index)) = moving {
                let sizes = sizes_of(&self.bodies, index);
                let change = self.mover.carried().and_then(|carried| carried.change);
                let place = Place {
                    position: sizes.position,
                    by: match change {
                        Some(Change::Move(by)) => by,
                        _ => DVec3::ZERO,
                    },
                    sizes: sizes.listed(),
                    scale: match change {
                        Some(Change::Scale(factor)) => factor,
                        _ => 1.0,
                    },
                };
                let failure = self.mover.failure(body);
                let enter = &mut self.enter_sizes;
                let (space, change) = move_strip::show(ctx, bar, place, unit, failure, enter);
                strip = space;
                let command = change.and_then(|change| self.mover.ask(body, change, &sizes, unit));
                if let Some(command) = command {
                    self.kernel.send(command);
                    show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
                }
            } else {
                self.mover.forget_failure();
                self.enter_sizes = false;
            }
            if self.selection.get().is_some() {
                let whole = self.selection.body();
                let whole = whole.and_then(|body| self.bodies.index_of(body));
                let standing = whole.map(|index| self.bodies.contacts()[index].standing);
                chosen = self.menu.show(ctx, standing);
            }
            delete = ui::is_pressed(ctx, egui::Key::Delete);

            let cursor = cursor.filter(|&cursor| ui::is_over_viewport(ctx, cursor));
            pointing = sheet.pointed_at(
                camera,
                viewport,
                cursor,
                // A shape goes on the sheet, whatever is in front of it.
                if self.tools.shape.is_some() {
                    &[]
                } else {
                    self.bodies.meshes()
                },
                self.tools.snap,
            );
            let placed = self.tools.shape.zip(pointing.point()).map(|(kind, point)| {
                let sizes = self.shapes.sizes(&self.workspace);
                Placed::new(kind, sizes, sheet.plane, point, camera.eye())
            });
            let placed = placed.or(self.shapes.awaited());
            if self.preview.as_ref().map(|preview| preview.placed) != placed {
                self.preview = placed.and_then(|placed| Preview::new(&self.gpu.device, placed));
            }
            let status = ViewStatus {
                orientation: camera.orientation(),
                plane: sheet.plane,
                is_locked: self.tools.locked_plane.is_some(),
                view: camera.standard_view(),
                projection: camera.projection(),
                beneath_floor: camera.is_beneath_floor(),
                squares: visible_squares(camera, viewport, sheet),
                pointing,
                unit,
            };
            chosen_view = compass::show(ctx, status, &mut self.workspace.grid);
            sheet.workspace = self.workspace;
            let screen = ctx.content_rect();
            covered = f64::from((screen.bottom() - bar.top()) * ctx.pixels_per_point());
            let room = screen.with_max_y(strip.top());
            let list = self.tools.show_history.then(|| {
                let room = history_list::room(screen, stats, [bar, strip]);
                history_list::show(ctx, &self.past, unit, room)
            });
            if let Some(list) = &list {
                listed = list.pointed_at;
                asked.extend(list.asked.clone());
            }
            let focus = self.focus.and_then(|body| self.bodies.index_of(body));
            let sized = focus.filter(|_| self.tools.show_sizes);
            let seen = Seen { camera, viewport };
            let carried = self.mover.carried().filter(|_| is_carrying);
            let pulls = moving.map_or_else(Vec::new, |(_, index)| {
                let sizes = sizes_of(&self.bodies, index);
                pulls_shown(seen, &sizes, self.selection.edit(), carried, ctx)
            });
            let space = Space {
                room,
                taken: size_handles::spaces(&pulls, ctx.pixels_per_point()),
            };
            let mut sizes = sized.map_or_else(SizeLabels::default, |body| {
                SizeLabels::place(
                    ctx,
                    camera,
                    viewport,
                    self.bodies.meshes(),
                    body,
                    unit,
                    &space,
                )
            });
            sizes.draw_lines(ctx);
            sizes.taken.extend(list.map(|list| list.area));
            edge_numbers::show(
                ctx,
                camera,
                viewport,
                sheet,
                &with_preview(self.bodies.contacts(), self.preview.as_ref()),
                screen,
                &sizes.taken,
            );
            let mut taken = [sizes.taken.as_slice(), &space.taken].concat();
            if let Some((_, index)) = moving {
                let shown = Handles {
                    edit: self.selection.edit(),
                    pulls: &pulls,
                    carried,
                    hovered,
                };
                let bodies = &self.bodies;
                taken.extend(show_handles(ctx, seen, bodies, index, shown, unit, room));
                if carried.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() || is_on_movable {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            }
            if let Some(preview) = &self.preview {
                taken = floor_tags::show(
                    ctx,
                    camera,
                    viewport,
                    slice::from_ref(&preview.mesh),
                    slice::from_ref(&preview.contact),
                    &self.workspace,
                    Space { room, taken },
                );
            }
            floor_tags::show(
                ctx,
                camera,
                viewport,
                self.bodies.meshes(),
                self.bodies.contacts(),
                &self.workspace,
                Space { room, taken },
            );
            sizes.draw_labels(ctx);
            if let Some((cursor, point)) = cursor.zip(pointing.point()) {
                self.marker.show(ctx, camera, viewport, cursor, point);
            }
        });
        self.was_typing = ui::owns_keyboard(&ctx);
        let clicks = self.navigator.take_clicks();
        let has_new_clicks = !clicks.is_empty();
        for click in clicks {
            match click.button {
                MouseButton::Right => self.open_menu(&ctx, click),
                _ if self.press_closed_list => {}
                _ => self.click(click, sheet, size.as_dvec2()),
            }
        }
        // Whatever is being dragged has to come to rest before anything else about it changes.
        if !self.navigator.is_gripping() {
            asked.into_iter().for_each(|asked| self.kernel.send(asked));
        }
        let deleted = self.selection.body();
        let deleted = deleted.filter(|_| delete && !self.navigator.is_gripping());
        if let Some(body) = deleted {
            self.delete(body);
        }
        if let Some((choice, selected)) = chosen.zip(self.selection.get()) {
            self.choose(choice, selected.body);
        }
        // Judged on the plane in use now, as choosing another must not move the view.
        self.navigator.follow_workspace(
            workspace_before.sheet(sheet.plane),
            sheet.corners(),
            covered,
            mid_edit,
        );
        let locked_sheet = self.tools.locked_plane.map(|_| sheet);
        self.navigator.set_locked_sheet(locked_sheet);
        if let Some(view) = chosen_view {
            self.navigator.show(view, self.bodies.meshes());
        }
        if self.tools.stay_above_floor != was_locked {
            self.navigator
                .lock_floor(self.tools.stay_above_floor, self.bodies.meshes());
        }
        if self.navigator.is_looking() {
            output.platform_output.cursor_icon = egui::CursorIcon::None;
        }
        self.egui.handle_platform_output_with_event_loop(
            &self.window,
            event_loop,
            mem::take(&mut output.platform_output),
        );
        let ui_delay = output
            .viewport_output
            .get(&egui::ViewportId::ROOT)
            .map_or(Duration::MAX, |viewport| viewport.repaint_delay);

        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let scene_view = frame.texture.create_view(&wgpu::TextureViewDescriptor {
            format: Some(self.surface.scene_format()),
            ..Default::default()
        });
        let camera = self.navigator.camera();
        self.scene
            .set_view(&self.gpu.queue, View::new(camera, size.as_dvec2()));
        let mut guides = Guides::new(
            camera,
            size.as_dvec2(),
            self.workspace,
            self.tools.locked_plane,
            &with_preview(self.bodies.contacts(), self.preview.as_ref()),
        );
        let cursor = cursor.filter(|&cursor| ui::is_over_viewport(&ctx, cursor));
        self.light_edges(&mut guides, cursor, listed, size.as_dvec2());
        self.scene.draw(
            &self.gpu.queue,
            &mut encoder,
            &self.targets,
            &scene_view,
            &Scene {
                bodies: self.bodies.uploads(),
                selected: self.selected_part(),
                preview: self.preview.as_ref().map(|preview| &preview.upload),
                guides: &guides,
            },
        );
        let overlay_view = frame.texture.create_view(&Default::default());
        self.painter
            .paint(&self.gpu, &mut encoder, &overlay_view, size, &ctx, output);
        self.gpu.queue.submit([encoder.finish()]);
        self.window.pre_present_notify();
        self.gpu.queue.present(frame);
        if let Some(started) = self.awaiting_first_frame.take() {
            let startup_ms = started.elapsed().as_millis() as u64;
            log::info!(startup_ms; "First frame presented");
        }

        Ok(NextRedraw::plan(
            // What was clicked may bring up something else to draw.
            self.panel.show_stats || self.navigator.is_moving() || has_new_clicks,
            ui_delay,
        ))
    }

    /// Puts the shape being added in place, or selects whatever is there.
    fn click(&mut self, click: Click, sheet: Sheet, viewport: DVec2) {
        let camera = self.navigator.camera();
        let Some(kind) = self.tools.shape else {
            self.selection
                .click(click, self.selectable_at(click.cursor));
            return;
        };
        let cursor = Some(click.cursor);
        let pointing = sheet.pointed_at(camera, viewport, cursor, &[], self.tools.snap);
        // Off the sheet there is nowhere to put it.
        if let Some(point) = pointing.point() {
            let sizes = self.shapes.sizes(&self.workspace);
            let placed = Placed::new(kind, sizes, sheet.plane, point, camera.eye());
            self.kernel.send(self.shapes.make(kind, sizes, placed));
            self.tools.shape = None;
            self.selection.note_placing(click);
        }
    }

    /// Selects what was right-clicked and says what can be done with it. There is nothing to do with
    /// empty space, and a shape being added comes first.
    fn open_menu(&mut self, ctx: &egui::Context, click: Click) {
        let on = self.selectable_at(click.cursor);
        let Some(on) = on.filter(|_| self.tools.shape.is_none()) else {
            return;
        };
        if self.selection.body() != Some(on.body) {
            self.selection.select(on);
        }
        let [x, y] = click.cursor.as_vec2().to_array();
        let at = egui::pos2(x, y) / ctx.pixels_per_point();
        let ray = self.navigator.camera().ray(click.cursor, self.viewport());
        let index = self.bodies.index_of(on.body);
        let face = index.and_then(|index| self.bodies.meshes()[index].face_under(ray));
        self.menu.open(ctx, at, face.map(|(_, face)| face));
    }

    fn choose(&mut self, choice: Choice, body: BodyId) {
        match choice {
            Choice::SelectWhole => self.selection.select_body(body),
            Choice::SelectFace(face) => {
                let part = Part::Face(face);
                self.selection.select(Selected { body, part });
                // It would only pick the whole object again.
                self.tools.select = false;
            }
            Choice::SnapToFloor => self.snap_to_floor(body),
            Choice::ChangeSize => {
                self.selection.start_edit(body, Edit::Size);
                self.enter_sizes = true;
            }
            Choice::Move => {
                self.selection.start_edit(body, Edit::Move);
                self.tools.select = true;
            }
            Choice::Delete => self.delete(body),
        }
        self.window.request_redraw();
    }

    fn snap_to_floor(&mut self, body: BodyId) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let to_floor = self.bodies.contacts()[index].to_floor();
        self.kernel.send(self.mover.snap_to_floor(body, to_floor));
        show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
    }

    fn delete(&mut self, body: BodyId) {
        self.kernel.send(KernelCommand::DeleteBody { body });
        self.selection.clear();
    }

    /// What clicking there would select: an edge or a face, or the whole body in Select mode.
    fn selectable_at(&self, cursor: DVec2) -> Option<Selected> {
        let aim = self.aim(cursor, self.viewport());
        let (index, part) = part_under(self.navigator.camera(), aim, self.bodies.meshes())?;
        let part = if self.tools.is_selecting() {
            Part::Whole
        } else {
            part
        };
        let body = self.bodies.id(index)?;
        Some(Selected { body, part })
    }

    fn aim(&self, cursor: DVec2, viewport: DVec2) -> Aim {
        Aim {
            viewport,
            cursor,
            reach: EDGE_REACH * self.window.scale_factor(),
        }
    }

    /// The place of the body selected among all the others, and which part of it.
    fn selected_part(&self) -> Option<(usize, Part)> {
        let Selected { body, part } = self.selection.get()?;
        Some((self.bodies.index_of(body)?, part))
    }

    /// Lights up the edges that are selected, about to be, or of a shape not yet in place, and those
    /// of a body pointed at in the history.
    fn light_edges(
        &self,
        guides: &mut Guides,
        cursor: Option<DVec2>,
        listed: Option<BodyId>,
        viewport: DVec2,
    ) {
        let camera = self.navigator.camera();
        let meshes = self.bodies.meshes();
        let cursor = cursor.filter(|_| self.tools.shape.is_none());
        let pointed_at = cursor.map(|cursor| self.aim(cursor, viewport));
        let pointed_at = pointed_at.and_then(|aim| {
            if self.tools.is_selecting() {
                part_under(camera, aim, meshes).map(|(body, _)| (body, Part::Whole))
            } else {
                edge_near(camera, aim, meshes).map(|(body, edge)| (body, Part::Edge(edge)))
            }
        });
        let listed = listed.and_then(|body| self.bodies.index_of(body));
        let listed = listed.map(|body| (body, Part::Whole));
        let lit = [pointed_at, listed, self.selected_part()];
        let lit = lit.into_iter().flatten();
        let lit = lit.flat_map(|(body, part)| meshes[body].pieces_of(part));
        let preview = self.preview.iter();
        let preview = preview.flat_map(|preview| preview.mesh.pieces_of(Part::Whole));
        guides.light(camera, viewport, lit.chain(preview));
    }

    /// Works out which body, if any, is being looked at close up.
    fn update_focus(&mut self, ctx: &egui::Context, viewport: DVec2) {
        let pointed_at = if ui::owns_cursor(ctx, self.navigator.cursor()) {
            None
        } else {
            self.navigator.pointed_at(self.bodies.meshes())
        };
        let bounds: Vec<_> = self
            .bodies
            .contacts()
            .iter()
            .map(|contact| contact.bounds)
            .collect();
        let camera = self.navigator.camera();
        let ahead = self.navigator.straight_ahead(self.bodies.meshes());
        let current = self.focus.and_then(|body| self.bodies.index_of(body));
        let focus = body_in_focus(camera, viewport, &bounds, pointed_at, current, ahead);
        self.focus = focus.and_then(|index| self.bodies.id(index));
    }

    fn fit_to(&mut self, size: TargetSize) {
        if self.targets.size != size {
            self.surface.resize(&self.gpu, size);
            self.targets = RenderTargets::new(&self.gpu.device, size, self.surface.scene_format());
        }
    }

    /// Intervals are only meaningful while frames are drawn back to back.
    fn record_frame_time(&mut self) {
        if !self.panel.show_stats {
            self.stats.clear();
            self.last_frame = None;
            return;
        }
        let now = Instant::now();
        if let Some(last) = self.last_frame.replace(now) {
            self.stats.record(now - last);
        }
        if now - self.last_stats_log >= STATS_LOG_INTERVAL
            && let Some(summary) = self.stats.summary()
        {
            self.last_stats_log = now;
            let (fps, worst) = (summary.fps, summary.worst);
            log::info!(fps, worst:?; "Frame stats");
        }
    }
}

/// Shows a body as it is about to be, before the kernel has caught up.
fn show_as_it_will_be(
    bodies: &mut Bodies<GpuMesh>,
    mover: &Mover,
    device: &wgpu::Device,
    body: BodyId,
) {
    let upload = |mesh: &Mesh| GpuMesh::upload(device, mesh);
    bodies.show_changed(body, mover.pending(body), upload);
}

fn sizes_of(bodies: &Bodies<GpuMesh>, index: usize) -> Sizes {
    Sizes::of(&bodies.meshes()[index], &bodies.contacts()[index])
}

/// How the scene is looked at, with the size of the window in pixels.
#[derive(Clone, Copy)]
struct Seen<'a> {
    camera: &'a Camera,
    viewport: DVec2,
}

/// What a selected body can be dragged by, which depends on what is being done to it.
#[derive(Clone, Copy)]
struct Handles<'a> {
    edit: Option<Edit>,
    pulls: &'a [SizeHandle],
    carried: Option<&'a Carried>,
    hovered: Option<Grip>,
}

/// The squares and the ring to show on a body with these sizes while it is being resized, which
/// while it is `carried` is only the one in use.
fn pulls_shown(
    Seen { camera, viewport }: Seen<'_>,
    sizes: &Sizes,
    edit: Option<Edit>,
    carried: Option<&Carried>,
    ctx: &egui::Context,
) -> Vec<SizeHandle> {
    match carried.map(|carried| carried.grip) {
        None if edit == Some(Edit::Size) => {
            handles::size_handles(camera, viewport, sizes, ctx.pixels_per_point().into())
        }
        Some(Grip::Size(pull)) => {
            let held = SizeHandle::new(camera, viewport, sizes, pull);
            held.into_iter().collect()
        }
        Some(Grip::Arrow(_) | Grip::Body(_)) | None => Vec::new(),
    }
}

/// Draws whatever the body at `index` can be dragged by, along with what has come of that so far.
/// Returns the space besides the squares and the ring that labels must keep clear of.
fn show_handles(
    ctx: &egui::Context,
    Seen { camera, viewport }: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    index: usize,
    shown: Handles<'_>,
    unit: LengthUnit,
    room: egui::Rect,
) -> Vec<egui::Rect> {
    let Handles {
        edit,
        pulls,
        carried,
        hovered,
    } = shown;
    let sizes = sizes_of(bodies, index);
    let scale = f64::from(ctx.pixels_per_point());
    // Where its position is measured from.
    let origin = camera
        .pixel_of(sizes.position, viewport)
        .filter(|_| edit.is_some() || carried.is_some());
    let (lit_arrow, lit_pull) = match carried.map(|carried| carried.grip).or(hovered) {
        Some(Grip::Arrow(axis)) => (Some(axis), None),
        Some(Grip::Size(pull)) => (None, Some(pull)),
        Some(Grip::Body(_)) | None => (None, None),
    };
    let resized = carried.filter(|_| lit_pull.is_some());
    let arrows = match edit {
        Some(Edit::Move) => handles::handles(camera, viewport, sizes.bounds, scale),
        Some(Edit::Size) | None => Vec::new(),
    };
    let mut taken = move_arrows::show(ctx, &arrows, lit_arrow, origin);
    if let Some((resized, before)) = resized.zip(bodies.settled(index)) {
        size_handles::show_before(ctx, camera, viewport, before, resized);
    }
    size_handles::show(ctx, pulls, lit_pull);
    let label = carried.and_then(|carried| {
        if let Some(held) = pulls.first() {
            return size_handles::show_change(ctx, held, carried, unit, room);
        }
        let moved = (carried.grip, carried.change);
        move_arrows::show_distance(ctx, &arrows, origin, moved, unit, room)
    });
    taken.extend(label);
    taken
}

/// How every body stands on the floor, and the shape not yet in place as well.
fn with_preview<'a>(
    contacts: &'a [FloorContact],
    preview: Option<&Preview>,
) -> Cow<'a, [FloorContact]> {
    let Some(preview) = preview else {
        return Cow::Borrowed(contacts);
    };
    let mut all = contacts.to_vec();
    all.push(preview.contact.clone());
    Cow::Owned(all)
}
