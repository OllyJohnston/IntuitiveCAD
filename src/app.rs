//! Connects the winit event loop to the viewport renderer and the egui overlay.

use std::borrow::Cow;
use std::slice;
use std::sync::Arc;
use std::time::{Duration, Instant};

use glam::DVec2;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::bodies::Bodies;
use crate::frame_stats::FrameStats;
use crate::gpu::{self, Acquired, Gpu, InitError, WindowSurface};
use crate::kernel::protocol::{BodyId, KernelCommand};
use crate::kernel::worker::Kernel;
use crate::opening_scene;
use crate::redraw::{NextRedraw, event_needs_redraw};
use crate::selection::{Selected, Selection};
use crate::shape_maker::{Outcome, Placed, ShapeMaker};
use crate::ui;
use crate::ui::compass::{self, ViewStatus};
use crate::ui::floor_tags::Space;
use crate::ui::marker::Marker;
use crate::ui::painter::EguiPainter;
use crate::ui::size_labels::SizeLabels;
use crate::ui::toolbar::Tools;
use crate::ui::workspace_panel::WorkspacePanel;
use crate::ui::{edge_numbers, floor_tags, shape_strip, stats_readout, toolbar};
use crate::viewport::axes::WorkPlane;
use crate::viewport::camera::Camera;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::focus::body_in_focus;
use crate::viewport::guides::{Guides, visible_plane, visible_squares};
use crate::viewport::mesh::Mesh;
use crate::viewport::navigation::{Click, Navigator};
use crate::viewport::picking::{Aim, Part, edge_near, part_under};
use crate::viewport::renderer::{GpuMesh, Scene, SceneRenderer, View};
use crate::viewport::sheet::{Pointing, Sheet};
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
            && session.navigator.mouse_motion(DVec2::from(delta))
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
        for result in self.kernel.results() {
            match self.shapes.hear(&result) {
                Some(Outcome::Made(body)) => {
                    self.selection.select_body(body);
                    self.focus = Some(body);
                }
                // The tool comes back, with the reason, so that it can be put right.
                Some(Outcome::Failed(kind)) => self.tools.shape = Some(kind),
                None => {}
            }
            let device = &self.gpu.device;
            self.bodies
                .apply(result, |mesh| GpuMesh::upload(device, mesh));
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
        let view_changed = self
            .navigator
            .window_event(event, ui_has_it, self.bodies.meshes());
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
        let mut output = ctx.run_pass(input, |ctx| {
            // Each press of Escape does the first of these that it can: ends typing, closes a list,
            // puts a tool away, closes the panel, and lets go of what is selected.
            let escape_is_free = !self.was_typing && !egui::Popup::is_any_open(ctx);
            if escape_is_free && self.tools.shape.is_some() && ui::take_escape(ctx) {
                self.tools.shape = None;
            }
            // First, so that everything else shows the unit and size just chosen.
            self.panel
                .show(ctx, &mut self.workspace, self.bodies.contacts());
            let bar = toolbar::show(ctx, &mut self.tools, followed, self.workspace.unit);
            if self.panel.show_stats {
                stats_readout::show(ctx, summary);
            }
            let unit = self.workspace.unit;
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
            if escape_is_free && ui::take_escape(ctx) {
                self.selection.clear();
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
            let focus = self.focus.and_then(|body| self.bodies.index_of(body));
            let sized = focus.filter(|_| self.tools.show_sizes);
            let sizes = sized.map_or_else(SizeLabels::default, |body| {
                SizeLabels::place(
                    ctx,
                    camera,
                    viewport,
                    self.bodies.meshes(),
                    body,
                    unit,
                    room,
                )
            });
            edge_numbers::show(
                ctx,
                camera,
                viewport,
                sheet,
                &with_preview(self.bodies.contacts(), self.preview.as_ref()),
                screen,
                &sizes.taken,
            );
            let mut taken = sizes.taken.clone();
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
            sizes.draw(ctx);
            if let Some((cursor, point)) = cursor.zip(pointing.point()) {
                self.marker.show(ctx, camera, viewport, cursor, point);
            }
        });
        self.was_typing = ui::owns_keyboard(&ctx);
        let clicks = self.navigator.take_clicks();
        if !self.press_closed_list {
            for click in clicks {
                self.click(click, sheet, size.as_dvec2());
            }
        }
        if delete && let Some(body) = self.selection.body() {
            self.kernel.send(KernelCommand::DeleteBody { body });
            self.selection.clear();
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
            std::mem::take(&mut output.platform_output),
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
        self.light_edges(&mut guides, cursor, size.as_dvec2());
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
            self.panel.show_stats || self.navigator.is_moving(),
            ui_delay,
        ))
    }

    /// Puts the shape being added in place, or selects whatever is there.
    fn click(&mut self, click: Click, sheet: Sheet, viewport: DVec2) {
        let camera = self.navigator.camera();
        let Some(kind) = self.tools.shape else {
            let bodies = self.bodies.meshes();
            let part = part_under(camera, self.aim(click.cursor, viewport), bodies);
            let on = part.and_then(|(index, part)| {
                let body = self.bodies.id(index)?;
                Some(Selected { body, part })
            });
            self.selection.click(click, on);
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

    /// Lights up the edges that are selected, about to be, or of a shape not yet in place.
    fn light_edges(&self, guides: &mut Guides, cursor: Option<DVec2>, viewport: DVec2) {
        let camera = self.navigator.camera();
        let meshes = self.bodies.meshes();
        let pointed_at = cursor
            .filter(|_| self.tools.shape.is_none())
            .and_then(|cursor| edge_near(camera, self.aim(cursor, viewport), meshes))
            .map(|(body, edge)| (body, Part::Edge(edge)));
        let lit = [pointed_at, self.selected_part()].into_iter().flatten();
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
