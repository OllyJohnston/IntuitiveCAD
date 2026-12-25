//! Connects the winit event loop to the viewport renderer and the egui overlay.

use std::borrow::Cow;
use std::mem;
use std::path::{Path, PathBuf};
use std::slice;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use glam::{DVec2, DVec3};
use rfd::FileDialog;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::bodies::Bodies;
use crate::copying;
use crate::frame_stats::FrameStats;
use crate::gpu::{self, Acquired, Gpu, InitError, WindowSurface};
use crate::kernel::protocol::{Answer, BodyId, KernelCommand, KernelResult, Past, SpareCommand};
use crate::kernel::worker::Kernel;
use crate::merger::Merger;
use crate::mitring::Mitring;
use crate::mover::{Aids, Anchor, Carried, Goal, Grip, Hinge, Mover};
use crate::pivot::Pivot;
use crate::project::{Errand, Now, Project, Reply, Wish};
use crate::recent::Recent;
use crate::redraw::{NextRedraw, event_needs_redraw};
use crate::selection::{Edit, Selected, Selection};
use crate::shape_maker::{Outcome, Placed, ShapeMaker};
use crate::snap::Snap;
use crate::ui;
use crate::ui::angle_marks::{corners_shown, light_corner};
use crate::ui::body_menu::{BodyMenu, Choice, Spot, Target};
use crate::ui::compass::{self, ViewStatus};
use crate::ui::drag_label::DragLabel;
use crate::ui::floor_tags::Space;
use crate::ui::join_marks::JoinMarks;
use crate::ui::marker::Marker;
use crate::ui::material_panel::{self, MaterialPanel, Subject};
use crate::ui::met;
use crate::ui::move_strip::{Entry, Place, Turning};
use crate::ui::painter::EguiPainter;
use crate::ui::point_dots;
use crate::ui::size_labels::SizeLabels;
use crate::ui::swatches::Swatches;
use crate::ui::toolbar::Tools;
use crate::ui::workspace_panel::WorkspacePanel;
use crate::ui::{
    edge_numbers, floor_tags, history_list, merge_strip, mitre_marks, move_arrows, move_strip,
    notices, shape_strip, size_handles, stats_readout, toolbar,
    turn_rings::{self, Seen},
};
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, WorkPlane};
use crate::viewport::camera::Camera;
use crate::viewport::changes::Change;
use crate::viewport::finish::{Coat, Material};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::focus::body_in_focus;
use crate::viewport::guides::{Guides, visible_plane, visible_squares};
use crate::viewport::handles::{
    self, EndHandle, Handle, SizeHandle, end_handle_under, handle_under, size_handle_under,
};
use crate::viewport::joins::{self, Join};
use crate::viewport::landing::points_near;
use crate::viewport::landmarks::{self, Kind, Landmark};
use crate::viewport::mesh::Mesh;
use crate::viewport::navigation::{Click, Navigator, Over};
use crate::viewport::picking::{Aim, Part, Ray, body_under, edge_near, part_under, surface_under};
use crate::viewport::renderer::{GpuMesh, Scene, SceneRenderer, View};
use crate::viewport::rings::{self, Rings, reach_of};
use crate::viewport::rotation::Rotation;
use crate::viewport::sheet::{Pointing, Sheet};
use crate::viewport::sizes::{Sizes, position_of};
use crate::viewport::surroundings::{Share, Surroundings, share_on_screen};
use crate::viewport::targets::{RenderTargets, TargetSize};
use crate::viewport::timber::{Facing, Timber};
use crate::workspace::Workspace;

const INITIAL_SIZE: LogicalSize<u32> = LogicalSize::new(1280, 800);
const MINIMUM_SIZE: LogicalSize<f32> =
    LogicalSize::new(ui::SMALLEST_WINDOW.x, ui::SMALLEST_WINDOW.y);
const STATS_WINDOW_FRAMES: usize = 240;
const STATS_LOG_INTERVAL: Duration = Duration::from_secs(1);
/// How often to check whether a hidden window has become visible again.
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// How near an edge, in points, the pointer must be to be on it.
const EDGE_REACH: f64 = 6.0;
/// How close to a corner, in points, counts as being on it.
const CORNER_REACH: f64 = 9.0;
/// How near a corner, or the like, brings a pivot being dragged onto it.
const LANDMARK_REACH: f64 = 12.0;
/// How near to touching another body, or to being in line with it, one being moved goes there of its
/// own accord.
const PULL_REACH: f64 = 10.0;

/// What the files of projects are called in the windows for choosing one, and their names end with.
const PROJECT_FILES: (&str, &[&str]) = ("IntuitiveCAD project", &["icad"]);

/// Wakes the app to go on with what was being done elsewhere.
#[derive(Debug)]
pub enum AppEvent {
    /// The kernel has finished something.
    KernelReady,
    /// The window for choosing a file is closed again.
    FileChosen(Option<PathBuf>),
}

/// The application before and after its window exists.
pub struct App {
    started: Instant,
    show_stats: bool,
    /// Handed over to the session once there is one.
    kernel: Option<Kernel>,
    recent: Recent,
    waker: EventLoopProxy<AppEvent>,
    session: Option<Session>,
    failure: Option<InitError>,
}

impl App {
    pub fn new(
        started: Instant,
        show_stats: bool,
        kernel: Kernel,
        recent: Recent,
        waker: EventLoopProxy<AppEvent>,
    ) -> Self {
        Self {
            started,
            show_stats,
            kernel: Some(kernel),
            recent,
            waker,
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

impl ApplicationHandler<AppEvent> for App {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        let Some(kernel) = self.kernel.take() else {
            return;
        };
        let waker = self.waker.clone();
        let recent = mem::take(&mut self.recent);
        match Session::start(
            event_loop,
            self.started,
            self.show_stats,
            kernel,
            recent,
            waker,
        ) {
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

    fn user_event(&mut self, _: &ActiveEventLoop, event: AppEvent) {
        let Some(session) = &mut self.session else {
            return;
        };
        let needs_redraw = match event {
            AppEvent::KernelReady => session.take_kernel_results(),
            AppEvent::FileChosen(path) => {
                session.file_chosen(path);
                true
            }
        };
        if needs_redraw {
            session.window.request_redraw();
        }
    }

    fn about_to_wait(&mut self, event_loop: &ActiveEventLoop) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.see_to_spare();
        if session.is_over {
            event_loop.exit();
        }
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _: WindowId, event: WindowEvent) {
        let Some(session) = &mut self.session else {
            return;
        };
        session.handle_input(&event);
        if event == WindowEvent::Focused(true) {
            // Another window may have opened or saved something meanwhile.
            session.recent.refresh();
        }
        match event {
            WindowEvent::CloseRequested => session.close(),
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

/// Something under the pointer to change the selected body by.
struct Hold {
    body: BodyId,
    held: Held,
    ray: Ray,
}

#[derive(Clone, Copy, Debug)]
enum Held {
    /// The body, or something to change it by, near a point on that.
    Body(Grip, DVec3),
    /// The point that it is turned about.
    Pivot,
    /// The edge between the end being mitred and a side, near a point on it.
    EndEdge(Facing, DVec3),
}

impl Held {
    fn grip(self) -> Option<Grip> {
        match self {
            Self::Body(grip, _) => Some(grip),
            Self::Pivot | Self::EndEdge(..) => None,
        }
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
    waker: EventLoopProxy<AppEvent>,
    project: Project,
    recent: Recent,
    /// What the window is called.
    title: String,
    /// Something for the whole project that waits until nothing is being typed or dragged.
    wish: Option<Wish>,
    /// Whether the app is to close.
    is_over: bool,
    bodies: Bodies<GpuMesh>,
    tools: Tools,
    shapes: ShapeMaker,
    preview: Option<Preview>,
    selection: Selection,
    mover: Mover,
    /// The point that a body is moved by, wherever it is taken hold of, if one was chosen.
    anchor: Option<(BodyId, Anchor)>,
    /// The points on other bodies that the one held by a point can go to.
    goals: Vec<Goal>,
    pivot: Pivot,
    /// The end of a body being mitred.
    mitring: Option<Mitring>,
    merger: Merger,
    /// What the kernel last said of the history.
    past: Past,
    menu: BodyMenu,
    materials: MaterialPanel,
    swatches: Swatches,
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
        recent: Recent,
        waker: EventLoopProxy<AppEvent>,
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
        let mut scene = SceneRenderer::new(&gpu.device, surface.scene_format());
        let mut painter = EguiPainter::new(&gpu.device, surface.overlay_format());
        let swatches = Swatches::new(&gpu, &mut scene, &mut painter, surface.overlay_format());
        let workspace = Workspace::default();
        let [min, max] = workspace.sheet(WorkPlane::XY);
        let mut session = Self {
            targets: RenderTargets::new(&gpu.device, size, surface.scene_format()),
            scene,
            kernel,
            waker,
            project: Project::default(),
            recent,
            title: String::new(),
            wish: None,
            is_over: false,
            bodies: Bodies::default(),
            tools: Tools::default(),
            shapes: ShapeMaker::new(BodyId(0)),
            preview: None,
            selection: Selection::default(),
            mover: Mover::default(),
            anchor: None,
            goals: Vec::new(),
            pivot: Pivot::default(),
            mitring: None,
            merger: Merger::default(),
            past: Past::default(),
            menu: BodyMenu::default(),
            materials: MaterialPanel::default(),
            swatches,
            enter_sizes: false,
            marker: Marker::default(),
            focus: None,
            workspace,
            navigator: Navigator::new(Camera::framing(min, max), size.as_dvec2()),
            pointer_locked: false,
            was_typing: false,
            press_closed_list: false,
            painter,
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
        session.redraw(event_loop)?;
        session.window.set_visible(true);
        let find = SpareCommand::Find;
        session.kernel.send(KernelCommand::Spare(find));
        Ok(session)
    }

    /// Takes in whatever the kernel has finished, and reports whether there was anything.
    fn take_kernel_results(&mut self) -> bool {
        let answers: Vec<_> = self.kernel.results().collect();
        let any = !answers.is_empty();
        for Answer { result, past } in answers {
            if let Some(past) = past {
                self.past = past;
            }
            let opened = match &result {
                KernelResult::ProjectOpened { sheet, next, .. } => Some((*sheet, *next)),
                _ => None,
            };
            match &result {
                KernelResult::ProjectSaved { path, .. }
                | KernelResult::ProjectOpened {
                    path: Some(path),
                    is_saved: true,
                    ..
                } => self.recent.add(path),
                KernelResult::ProjectGone { path } => self.recent.forget(path),
                _ => {}
            }
            if let Some((sheet, next)) = opened {
                self.start_over(sheet, next);
            }
            let errand = self
                .project
                .hear(&result, now(&self.past, self.workspace, &self.kernel));
            if let Some(errand) = errand {
                self.run_errand(errand);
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
            self.merger.hear(&result);
            let bodies = result.bodies();
            let is_rebuilt = matches!(result, KernelResult::Rebuilt { .. });
            let device = &self.gpu.device;
            self.bodies
                .apply(result, |mesh| GpuMesh::upload(device, mesh));
            for body in bodies {
                if is_rebuilt && self.mitring.is_some_and(|mitring| mitring.body == body) {
                    // The end may not even be there any more.
                    self.selection.end_edit();
                    self.mitring = None;
                    self.mover.try_out(None);
                }
                let device = &self.gpu.device;
                show_as_it_will_be(&mut self.bodies, &self.mover, device, body);
                if is_rebuilt
                    && self.pivot.is_on(body)
                    && let Some(index) = self.bodies.index_of(body)
                {
                    let middle = middle_of(&self.bodies, index);
                    let mesh = &self.bodies.meshes()[index];
                    self.pivot.check(&landmarks::landmarks(mesh, middle));
                }
                if is_rebuilt
                    && let Some((_, anchor)) = self.anchor.filter(|(own, _)| *own == body)
                    && let Some(index) = self.bodies.index_of(body)
                {
                    // It may have another shape now, without that point.
                    let mesh = &self.bodies.meshes()[index];
                    let marks = landmarks::landmarks(mesh, middle_of(&self.bodies, index));
                    let at = anchor.at(sizes_of(&self.bodies, index).position);
                    if !landmarks::is_among(&marks, anchor.kind, at) {
                        self.anchor = None;
                    }
                }
            }
            if opened.is_some() {
                self.show_everything();
            }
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

    /// Lets go of all that there was to do with the project before.
    fn start_over(&mut self, sheet: Workspace, next: BodyId) {
        self.workspace = sheet;
        self.shapes = ShapeMaker::new(next);
        self.tools.shape = None;
        self.preview = None;
        self.selection.clear();
        self.mover = Mover::default();
        self.anchor = None;
        self.goals.clear();
        self.pivot = Pivot::default();
        self.mitring = None;
        self.merger = Merger::default();
        self.menu.close(self.egui.egui_ctx());
        MaterialPanel::close(self.egui.egui_ctx());
        self.enter_sizes = false;
        self.focus = None;
    }

    /// Turns to the whole sheet, and whatever hangs over it.
    fn show_everything(&mut self) {
        let bodies = self.bodies.contacts().iter().map(|contact| contact.bounds);
        let [min, max] = bodies.fold(self.workspace.sheet(WorkPlane::XY), |all, body| {
            [all[0].min(body[0]), all[1].max(body[1])]
        });
        self.navigator.frame(min, max);
    }

    /// Does something for the whole project, once nothing is being typed or dragged any more.
    fn grant(&mut self, wish: Wish) {
        self.window.request_redraw();
        if self.navigator.is_gripping() || ui::finish_typing(self.egui.egui_ctx()) {
            self.wish = Some(wish);
            return;
        }
        self.wish = None;
        self.keep_mitre();
        egui::Popup::close_all(self.egui.egui_ctx());
        let now = now(&self.past, self.workspace, &self.kernel);
        if let Some(errand) = self.project.wish(wish, now) {
            self.run_errand(errand);
        }
    }

    /// Closes the app, unless there is something to ask first.
    fn close(&mut self) {
        self.grant(Wish::Close);
        if !self.is_over {
            // The question would not be seen.
            self.window.set_minimized(false);
        }
    }

    /// Has whatever there is to lose copied, unless the app is closing with that settled.
    fn see_to_spare(&mut self) {
        if self.is_over {
            return;
        }
        let now = now(&self.past, self.workspace, &self.kernel);
        if let Some(errand) = self.project.see_to_spare(now) {
            self.run_errand(errand);
        }
    }

    fn update_title(&mut self) {
        let now = now(&self.past, self.workspace, &self.kernel);
        let title = self.project.title(now);
        if title != self.title {
            self.window.set_title(&title);
            self.title = title;
        }
    }

    /// Goes on from whatever the user had to be told or asked.
    fn reply(&mut self, reply: Reply) {
        self.project.dismiss();
        let now = now(&self.past, self.workspace, &self.kernel);
        if let Some(errand) = self.project.reply(reply, now) {
            self.run_errand(errand);
        }
        self.window.request_redraw();
    }

    fn file_chosen(&mut self, path: Option<PathBuf>) {
        let now = now(&self.past, self.workspace, &self.kernel);
        if let Some(errand) = self.project.chosen(path, now) {
            self.run_errand(errand);
        }
    }

    fn run_errand(&mut self, errand: Errand) {
        match errand {
            Errand::Send(command) => self.kernel.send(command),
            Errand::CloseApp => {
                let discard = SpareCommand::Discard;
                self.kernel.send(KernelCommand::Spare(discard));
                self.is_over = true;
            }
            Errand::LeaveApp => self.is_over = true,
            Errand::AskWhereToSave => {
                let name = self.project.name();
                self.ask_for_file(|dialog| dialog.set_file_name(name).save_file());
            }
            Errand::AskWhatToOpen => self.ask_for_file(FileDialog::pick_file),
        }
    }

    /// Shows the usual window for choosing a file. It has a thread of its own, as it only returns
    /// once it is closed.
    fn ask_for_file(&mut self, ask: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static) {
        let (kind, endings) = PROJECT_FILES;
        let mut dialog = FileDialog::new()
            .add_filter(kind, endings)
            .set_parent(&*self.window);
        if let Some(folder) = self.project.path().and_then(Path::parent) {
            dialog = dialog.set_directory(folder);
        }
        let waker = self.waker.clone();
        let work = move || {
            // This only fails once the app has closed.
            let _ = waker.send_event(AppEvent::FileChosen(ask(dialog)));
        };
        let thread = thread::Builder::new().name("file dialog".into());
        if let Err(error) = thread.spawn(work) {
            log::error!(error:%; "File dialog could not be opened");
            self.file_chosen(None);
        }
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
        if let Some(Hold { body, held, ray }) = hold {
            match (held, self.sizes(body)) {
                (Held::Body(grip, near), Some(sizes)) => {
                    self.mover.grab(body, grip, &sizes, near, ray);
                    self.mover.hold_by(self.anchor.map(|(_, anchor)| anchor));
                }
                (Held::Body(..), None) => {}
                (Held::Pivot, _) => self.pivot.grab(),
                (Held::EndEdge(side, near), sizes) => {
                    if let Some((mitring, sizes)) = self.mitring.as_mut().zip(sizes) {
                        mitring.grab(side, &sizes.own, near, ray);
                    }
                }
            }
        }
        if was_gripping && !self.navigator.is_gripping() {
            if let Some(mitring) = self.mitring.as_mut().filter(|_| !was_carrying) {
                mitring.choose_held();
            }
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
        // With Shift, the left button pans. With Ctrl, it adds to what is selected.
        let modifiers = self.navigator.modifiers();
        if modifiers.shift_key() || modifiers.control_key() {
            return None;
        }
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let cursor = self.navigator.cursor();
        let Edited { body, index, .. } = self.edited()?;
        let ray = camera.ray(cursor, viewport);
        let held = match self.handle_at(cursor) {
            Some(held) => held,
            None if self.is_on_sliding(cursor) => {
                let near = surface_under(ray, slice::from_ref(&self.bodies.meshes()[index]))?;
                let plane = self.tools.locked_plane;
                let plane = plane.unwrap_or(visible_plane(camera));
                Held::Body(Grip::Body(plane), near)
            }
            None => return None,
        };
        Some(Hold { body, held, ray })
    }

    fn edited(&self) -> Option<Edited> {
        Edited::find(&self.selection, &self.tools, &self.bodies)
    }

    /// Whether the pointer is on the body being moved, so that dragging there moves it.
    fn is_on_sliding(&self, cursor: DVec2) -> bool {
        let under = || {
            let ray = self.navigator.camera().ray(cursor, self.viewport());
            body_under(ray, self.bodies.meshes())
        };
        self.selection.slides().is_some()
            && self
                .edited()
                .is_some_and(|edited| under() == Some(edited.index))
    }

    /// Whatever is there to drag the selected body or its pivot by.
    fn handle_at(&self, cursor: DVec2) -> Option<Held> {
        let Edited { index, edit, .. } = self.edited()?;
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let scale = self.window.scale_factor();
        let sizes = sizes_of(&self.bodies, index);
        match edit {
            Edit::Move => {
                let arrows = handles::handles(camera, viewport, sizes.bounds, scale);
                let arrow = handle_under(&arrows, cursor, scale)?;
                Some(Held::Body(Grip::Arrow(arrow.axis), arrow.base))
            }
            Edit::Size => {
                let pulls = handles::size_handles(camera, viewport, &sizes, scale);
                let handle = size_handle_under(&pulls, cursor, scale)?;
                Some(Held::Body(Grip::Size(handle.pull), handle.place))
            }
            Edit::Rotate => {
                let seen = Seen { camera, viewport };
                let rings = rings_shown(seen, &self.bodies, index, &self.pivot, None, scale)?;
                Some(match rings.under(cursor, scale)? {
                    rings::Hold::Pivot => Held::Pivot,
                    rings::Hold::Ring(axis, near) => {
                        let hinge = hinge(&self.pivot, axis, middle_of(&self.bodies, index));
                        Held::Body(Grip::Ring(hinge), near)
                    }
                })
            }
            Edit::Mitre => {
                let mitre = self.mitring?.mitre();
                let squares = handles::end_handles(camera, viewport, &sizes.own, mitre);
                let square = end_handle_under(&squares, cursor, scale)?;
                Some(Held::EndEdge(square.side, square.place))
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

    /// How dragging snaps, which holding Alt puts off.
    fn snap(&self) -> Snap {
        let mut snap = self.tools.snap;
        snap.is_on &= !self.navigator.modifiers().alt_key();
        snap
    }

    /// Brings the pivot in hand to where the pointer is on the body.
    fn drag_pivot(&mut self) {
        let Some(Edited { index, .. }) = self.edited() else {
            return;
        };
        let snap = self.snap();
        let camera = self.navigator.camera();
        let viewport = self.viewport();
        let marks = landmarks_shown(Seen { camera, viewport }, &self.bodies, index);
        let aim = Aim {
            reach: LANDMARK_REACH * self.window.scale_factor(),
            ..self.aim(self.navigator.cursor(), self.viewport())
        };
        let mesh = &self.bodies.meshes()[index];
        let unit = self.workspace.unit;
        let place = landmarks::place_under(camera, aim, mesh, &marks, snap, unit);
        if let Some(place) = place {
            self.pivot.drag(place, middle_of(&self.bodies, index));
        }
    }

    /// Slopes the end in hand towards where the pointer is.
    fn drag_mitre(&mut self) {
        let ray = self.navigator.camera();
        let ray = ray.ray(self.navigator.cursor(), self.viewport());
        let snap = self.snap();
        let sizes = self.mitring.and_then(|mitring| self.sizes(mitring.body));
        if let Some((mitring, sizes)) = self.mitring.as_mut().zip(sizes) {
            mitring.drag(ray, &sizes.own, snap);
        }
        self.follow_mitre();
    }

    /// Shows the end being mitred as it is to be, or puts it back once nothing is being mitred.
    fn follow_mitre(&mut self) {
        let edited = self.edited().filter(|edited| edited.edit == Edit::Mitre);
        let body = edited.map(|edited| edited.body);
        self.mitring = self.mitring.filter(|mitring| Some(mitring.body) == body);
        let device = &self.gpu.device;
        show_mitre(
            &mut self.bodies,
            &mut self.mover,
            device,
            self.mitring.as_ref(),
        );
    }

    /// Keeps the mitre that is shown, if there is one that is possible, and is done with it.
    fn keep_mitre(&mut self) {
        self.follow_mitre();
        if let Some(command) = self.mover.keep_tried() {
            self.kernel.send(command);
        }
        if self.mitring.take().is_some() {
            self.selection.end_edit();
        }
    }

    /// Brings whatever is in hand to where the pointer is.
    fn carry(&mut self) {
        if self.mitring.is_some_and(|mitring| mitring.is_held()) {
            self.drag_mitre();
        }
        if self.pivot.is_held() {
            self.drag_pivot();
        }
        let Some(&carried) = self.mover.carried() else {
            return;
        };
        let body = carried.body;
        let camera = self.navigator.camera();
        let viewport = self.viewport();
        let ray = camera.ray(self.navigator.cursor(), viewport);
        let snap = self.snap();
        let index = self.bodies.index_of(body);
        let index = index.filter(|_| snap.is_on && !carried.grip.ways().is_empty());
        let seen = Seen { camera, viewport };
        let around = index.map(|index| surroundings_of(&self.bodies, index, seen));
        let scale = self.window.scale_factor();
        let held_at = self.mover.anchor_under(ray);
        let held_at = held_at.and_then(|at| camera.pixel_of(at, viewport));
        let held_at = held_at.zip(index);
        self.goals = held_at.map_or_else(Vec::new, |(pixel, index)| {
            goals_near(&self.bodies, index, seen, pixel, scale)
        });
        let onto = held_at.and_then(|(cursor, _)| {
            let aim = Aim {
                viewport,
                cursor,
                reach: PULL_REACH * scale,
            };
            let marks: Vec<_> = self.goals.iter().map(|goal| goal.mark).collect();
            let mark = landmarks::nearest(camera, aim, &marks)?;
            self.goals.iter().copied().find(|goal| goal.mark == mark)
        });
        let reach = PULL_REACH * scale;
        let share = share_on_screen(camera, viewport, carried.held_point(), reach);
        let aids = Aids {
            around: around
                .as_ref()
                .zip(share.as_ref().map(|share| share as Share<'_>)),
            onto,
            ..Aids::steps(snap, self.workspace.unit)
        };
        self.mover.carry(ray, aids);
        show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
    }

    /// Leaves the body or the pivot in hand where it is, or puts it back.
    fn let_go(&mut self, put_back: bool) {
        self.carry();
        self.pivot.let_go(put_back);
        if let Some(mitring) = &mut self.mitring {
            mitring.let_go(put_back);
            self.follow_mitre();
        }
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
        let turned = self.edited().filter(|edited| edited.edit == Edit::Rotate);
        self.pivot.follow(turned.map(|edited| edited.body));
        let moved = self.edited().filter(|edited| edited.edit == Edit::Move);
        let moved = moved.map(|edited| edited.body);
        self.anchor.take_if(|(body, _)| Some(*body) != moved);
        if self.navigator.is_carrying() {
            self.carry();
        }
        self.follow_mitre();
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
        let mut is_mitre_done = false;
        let (mut wish, mut reply) = (None, None);
        let mut clears_recent = false;
        let mut on_materials = material_panel::Shown::default();
        let material_subject = MaterialPanel::is_open(&ctx).then(|| self.material_subject());
        let material_subject = material_subject.flatten();
        let notice = self.project.notice();
        let recent = self.recent.others(self.project.path());
        let is_carrying = self.navigator.is_carrying();
        let hovered = cursor
            .filter(|&cursor| ui::is_over_viewport(&ctx, cursor))
            .and_then(|cursor| self.handle_at(cursor));
        let is_stepping = self.snap().is_on;
        let is_on_sliding = cursor.is_some_and(|cursor| self.is_on_sliding(cursor));
        // Whatever a body is dragged by is in front of what is behind it.
        let cursor = cursor.filter(|_| hovered.is_none());
        let mut output = ctx.run_pass(input, |ctx| {
            if self.navigator.is_dragging() {
                self.menu.close(ctx);
            }
            // Each press of Escape does the first of these that it can: puts back what is being
            // dragged, ends typing, closes a list, puts a tool away, closes the panel, closes the
            // history, ends moving, resizing or turning, lets go of what is selected, and stops selecting.
            if let Some(&Carried { body, .. }) = self.mover.carried().filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                self.mover.cancel();
                show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
            }
            if is_carrying && self.pivot.is_held() && ui::take_escape(ctx) {
                self.pivot.let_go(true);
            }
            let held = self.mitring.as_mut().filter(|mitring| mitring.is_held());
            if let Some(mitring) = held.filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                mitring.let_go(true);
                let device = &self.gpu.device;
                show_mitre(&mut self.bodies, &mut self.mover, device, Some(mitring));
            }
            let escape_is_free = !self.was_typing && !egui::Popup::is_any_open(ctx);
            if escape_is_free && self.tools.shape.is_some() && ui::take_escape(ctx) {
                self.tools.shape = None;
            }
            // First, so that everything else shows the unit and size just chosen.
            self.panel
                .show(ctx, &mut self.workspace, self.bodies.contacts());
            let unit = self.workspace.unit;
            let bar = toolbar::show(ctx, &mut self.tools, &self.past, &recent, followed, unit);
            asked = bar.asked;
            wish = bar.wish;
            clears_recent = bar.clears_recent;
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
                if self.selection.all().is_empty() {
                    self.tools.select = false;
                } else if !self.selection.end_edit() {
                    self.selection.clear();
                }
                self.mitring = None;
                let device = &self.gpu.device;
                show_mitre(&mut self.bodies, &mut self.mover, device, None);
            }
            let edited = Edited::find(&self.selection, &self.tools, &self.bodies);
            if let Some(Edited { body, index, edit }) = edited {
                let sizes = sizes_of(&self.bodies, index);
                let carried = self.mover.carried();
                let change = carried.and_then(|carried| carried.change);
                let middle = middle_of(&self.bodies, index);
                let anchor = self.anchor.map(|(_, anchor)| anchor);
                let place = Place {
                    position: anchor.map_or(sizes.position, |anchor| anchor.at(sizes.position)),
                    point: anchor.map(|anchor| anchor.kind),
                    by: match change {
                        Some(Change::Move(by)) => by,
                        _ => DVec3::ZERO,
                    },
                    sizes: sizes.listed(),
                    wedge: sizes.wedge,
                    scale: match change {
                        Some(Change::Scale(factor)) => factor,
                        _ => 1.0,
                    },
                    turning: turning_of(&self.pivot, middle, carried),
                    cut: self.mitring.map_or(0.0, |mitring| mitring.mitre().degrees),
                };
                let objection = self.mitring.and_then(|it| it.objection(&sizes.own));
                let failure = objection.as_deref().or(self.mover.failure(body));
                let enter = &mut self.enter_sizes;
                let (space, entry) = move_strip::show(ctx, bar, edit, place, unit, failure, enter);
                strip = space;
                let offset = self.pivot.offset(middle);
                let change = match entry {
                    Some(Entry::Change(change)) => Some(change),
                    Some(Entry::Slope(to)) => match sizes.sloped(to) {
                        Ok(change) => Some(change),
                        Err(reason) => {
                            self.mover.refuse(body, reason);
                            None
                        }
                    },
                    Some(Entry::Turn(axis, degrees)) => {
                        Rotation::new(axis, degrees, offset).map(Change::Rotate)
                    }
                    Some(Entry::Pivot(Some(at))) => {
                        self.pivot.put(at, middle);
                        None
                    }
                    Some(Entry::Pivot(None)) => {
                        self.pivot.reset();
                        None
                    }
                    Some(Entry::Mitre(entered)) => {
                        if let Some((mitring, cut)) = self.mitring.as_mut().zip(entered.cut) {
                            mitring.set_cut(cut);
                            let device = &self.gpu.device;
                            show_mitre(&mut self.bodies, &mut self.mover, device, Some(mitring));
                        }
                        // One that is not possible stays, with the reason, to be put right.
                        let objection = self.mitring.and_then(|it| it.objection(&sizes.own));
                        is_mitre_done = entered.is_done && objection.is_none();
                        None
                    }
                    None => None,
                };
                let command = change.and_then(|change| self.mover.ask(body, change, &sizes, unit));
                if let Some(command) = command {
                    self.kernel.send(command);
                    show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
                }
                if entry.is_some() {
                    // Taking hold of a ring can be what ended the typing.
                    let middle = middle_of(&self.bodies, index);
                    let pivot = self.pivot.offset(middle);
                    self.mover.move_hinge(self.pivot.at(middle), pivot);
                }
            } else {
                self.enter_sizes = false;
                // Such as of putting it on the floor, for which there is nothing to type.
                let body = self.selection.body().filter(|_| self.tools.shape.is_none());
                if let Some(reason) = body.and_then(|body| self.mover.failure(body)) {
                    strip = move_strip::show_failure(ctx, bar, reason);
                } else {
                    self.mover.forget_failure();
                }
            }
            let several = self.selection.several();
            if let Some(check) = self.merger.follow(several.as_deref()) {
                self.kernel.send(check);
            }
            let verdict = self.merger.verdict();
            // What there is to say of where the body in hand has come to, and lines to go with that.
            let (mut notes, mut in_line_with) = (Vec::new(), Vec::new());
            let mut joins = joins_among(&self.bodies, several.as_deref().unwrap_or_default());
            if let Some(several) = several.as_ref().filter(|_| self.tools.shape.is_none()) {
                let (space, merge) =
                    merge_strip::show(ctx, bar, several.len(), verdict, &joins, unit);
                strip = space;
                chosen = merge.then_some(Choice::Merge);
            }
            let whole = self.selection.body();
            let whole = whole.and_then(|body| self.bodies.index_of(body));
            let target = match (several, whole) {
                (Some(several), _) => Some(Target::Several(several.len(), verdict)),
                (None, Some(index)) => Some(Target::Whole(self.bodies.contacts()[index].standing)),
                (None, None) => self.selection.get().map(|_| Target::Part),
            };
            if let Some(target) = target {
                chosen = chosen.or(self.menu.show(ctx, target, unit));
            }
            match &material_subject {
                Some(subject) => {
                    on_materials = self.materials.show(ctx, subject, &self.swatches);
                }
                None => MaterialPanel::close(ctx),
            }
            delete = ui::is_pressed(ctx, egui::Key::Delete);
            // Whatever is being dragged has to come to rest first.
            let can_copy = self.selection.body().is_some() && !self.navigator.is_gripping();
            if can_copy && ui::is_pressed_with_ctrl(ctx, egui::Key::D) {
                chosen = Some(Choice::Duplicate);
            }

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
            if let Some(preview) = &self.preview {
                let found = joins_of((&preview.mesh, &preview.contact), None, &self.bodies);
                joins = found.flat_map(|(_, joins)| joins).collect();
            } else if let Some(Edited { index, .. }) = edited {
                let found = joins_of(self.bodies.shown(index), Some(index), &self.bodies);
                let found: Vec<_> = found.collect();
                let moving = self.mover.carried().filter(|_| is_carrying);
                let ways = moving.map_or_else(Vec::new, Carried::ways);
                if !ways.is_empty() {
                    let seen = Seen { camera, viewport };
                    let in_line = surroundings_of(&self.bodies, index, seen).in_line(&ways);
                    let name = |body: Option<BodyId>| {
                        let name = body.and_then(|body| self.past.names.get(&body));
                        name.map_or("another object", String::as_str).to_owned()
                    };
                    let met;
                    (met, in_line_with) =
                        met::gather(&found, in_line, |other| name(self.bodies.id(other)));
                    let landed = moving.and_then(|moving| moving.anchor.zip(moving.landed));
                    notes.extend(landed.map(|(anchor, Goal { body, mark })| {
                        met::landing(anchor.kind, mark.kind, &name(Some(body)))
                    }));
                    notes.extend(met::describe(&met));
                }
                joins = found.into_iter().flat_map(|(_, joins)| joins).collect();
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
            // They would be in the way of the rings, and turning changes none of them.
            let is_turning = edited.is_some_and(|edited| edited.edit == Edit::Rotate);
            let sized = focus.filter(|_| self.tools.show_sizes && !is_turning);
            let seen = Seen { camera, viewport };
            let carried = self.mover.carried().filter(|_| is_carrying);
            let pulls = edited.map_or_else(Vec::new, |Edited { index, edit, .. }| {
                let sizes = sizes_of(&self.bodies, index);
                pulls_shown(seen, &sizes, edit, carried, ctx)
            });
            let squares = squares_shown(seen, &self.bodies, self.mitring.as_ref());
            let mut space = Space {
                room,
                taken: size_handles::spaces(&pulls, ctx.pixels_per_point()),
            };
            space
                .taken
                .extend(mitre_marks::spaces(&squares, ctx.pixels_per_point()));
            let label = edited.zip(carried).and_then(|(edited, carried)| {
                // Without the sizes there are no angles to keep clear of.
                let corners = sized.filter(|body| *body == edited.index).map(|body| {
                    let body = &self.bodies.meshes()[body];
                    corners_shown(camera, viewport, body, ctx.pixels_per_point())
                });
                drag_label_of(
                    ctx,
                    seen,
                    &self.bodies,
                    (&pulls, &corners.unwrap_or_default()),
                    (edited, carried, &notes),
                    unit,
                    room,
                )
            });
            let held = self
                .mitring
                .filter(|mitring| is_carrying && mitring.is_held());
            let label = label.or(held.and_then(|mitring| {
                let held = squares.iter().find(|square| square.side == mitring.lit())?;
                Some(mitre_marks::label(ctx, held, mitring.mitre().degrees, room))
            }));
            space.taken.extend(label.as_ref().map(|label| label.space));
            let mut marks = {
                let arrows = edited.map_or_else(Vec::new, |Edited { index, edit, .. }| {
                    arrows_shown(seen, &sizes_of(&self.bodies, index), edit, ctx)
                });
                let arrows = move_arrows::spaces(&arrows, ctx.pixels_per_point());
                let taken = [space.taken.as_slice(), &arrows].concat();
                let space = Space { room, taken };
                JoinMarks::place(ctx, camera, viewport, &joins, unit, &space)
            };
            marks.show_in_line(ctx, camera, viewport, &in_line_with);
            space.taken.extend(marks.taken());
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
            if let Some(Edited { index, .. }) = edited.filter(|edited| edited.edit == Edit::Size)
                && let Some(wedge) = sizes_of(&self.bodies, index).wedge
            {
                let bodies = self.bodies.meshes();
                light_corner(ctx, seen, bodies, index, wedge.foot(), sizes.arcs());
            }
            marks.draw(ctx);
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
            if let Some(Edited { index, edit, .. }) = edited {
                let is_dragging_pivot = is_carrying && self.pivot.is_held();
                let bodies = &self.bodies;
                if edit == Edit::Rotate {
                    let shown = Turned {
                        pivot: &self.pivot,
                        carried,
                        hovered,
                        is_stepping,
                    };
                    taken.extend(show_rings(ctx, seen, bodies, index, shown, room));
                    if is_dragging_pivot {
                        let marks = if is_stepping {
                            landmarks_shown(seen, bodies, index)
                        } else {
                            Vec::new()
                        };
                        let at = self.pivot.at(middle_of(bodies, index));
                        taken.extend(turn_rings::show_landmarks(ctx, seen, &marks, at, room));
                    }
                } else if let Some(mitring) = &self.mitring {
                    let mitre = mitring.mitre();
                    let own = sizes_of(bodies, index).own;
                    let timber = Timber::new(&own, mitre.along);
                    mitre_marks::show_taken_off(ctx, camera, viewport, &timber, mitre.end);
                    let hovered = match hovered {
                        _ if held.is_some() => Some(mitring.lit()),
                        Some(Held::EndEdge(side, _)) => Some(side),
                        _ => None,
                    };
                    mitre_marks::show(ctx, &squares, mitring.lit(), hovered);
                } else {
                    let shown = Handles {
                        edit,
                        is_anchored: self.anchor.is_some(),
                        pulls: &pulls,
                        carried,
                        hovered: hovered.and_then(Held::grip),
                    };
                    taken.extend(show_handles(ctx, seen, bodies, index, shown));
                    let goals = carried.map_or(&[][..], |_| &self.goals);
                    let goals = goals.iter().map(|goal| goal.mark);
                    point_dots::show(ctx, seen, goals);
                    let position = sizes_of(bodies, index).position;
                    let anchor =
                        carried.map_or(self.anchor.map(|(_, anchor)| anchor), |it| it.anchor);
                    if let Some(anchor) = anchor {
                        point_dots::show_lit(ctx, seen, anchor.at(position));
                    }
                }
                if carried.is_some() || is_dragging_pivot || held.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() || is_on_sliding {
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
            // Last, as the lines to the tags on the floor can cross it.
            if let Some(label) = label {
                label.show(ctx);
            }
            sizes.draw_labels(ctx);
            if let Some((cursor, point)) = cursor.zip(pointing.point()) {
                self.marker.show(ctx, camera, viewport, cursor, point);
            }
            reply = notice
                .as_ref()
                .and_then(|notice| notices::show(ctx, notice));
        });
        self.was_typing = ui::owns_keyboard(&ctx);
        let clicks = self.navigator.take_clicks();
        let has_new_clicks = !clicks.is_empty();
        for click in clicks {
            match click.button {
                MouseButton::Right if notice.is_none() => self.open_menu(&ctx, click),
                // It was meant for the project that is about to go.
                _ if self.press_closed_list || notice.is_some() => {}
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
        if is_mitre_done && !self.navigator.is_gripping() {
            self.keep_mitre();
            self.window.request_redraw();
        }
        self.see_to_materials(on_materials);
        if let Some(choice) = chosen {
            self.choose(choice);
        }
        if let Some(reply) = reply {
            self.reply(reply);
        }
        if clears_recent {
            self.recent.clear();
        }
        if let Some(wish) = wish.or(self.wish.take()) {
            self.grant(wish);
        }
        self.update_title();
        // Judged on the plane in use now, as choosing another must not move the view.
        self.navigator.follow_workspace(
            workspace_before.sheet(sheet.plane),
            sheet.corners(),
            covered,
            mid_edit,
        );
        let locked_sheet = self.tools.locked_plane.map(|_| sheet);
        self.navigator.set_locked_sheet(locked_sheet);
        self.navigator.set_workspace(self.workspace);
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
        // The colour of what is selected would hide what it is made of. Its edges still stand out.
        let is_tinted = !MaterialPanel::is_open(&ctx);
        let selected = if is_tinted {
            self.selected_parts()
        } else {
            Vec::new()
        };
        let cursor = cursor.filter(|&cursor| ui::is_over_viewport(&ctx, cursor));
        self.light_edges(&mut guides, cursor, listed, size.as_dvec2());
        self.scene.draw(
            &self.gpu.queue,
            &mut encoder,
            &self.targets,
            &scene_view,
            &Scene {
                bodies: self.bodies.uploads(),
                selected: &selected,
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
        // Half of the space around a corner is beside the body, or in front of another one.
        let selected = self.selection.body();
        let corner = selected.and_then(|body| self.corner_at(click.cursor, body));
        let cornered = selected.filter(|_| corner.is_some()).map(|body| {
            let part = Part::Whole;
            Selected { body, part }
        });
        let on = cornered.or_else(|| self.selectable_at(click.cursor));
        let Some(on) = on.filter(|_| self.tools.shape.is_none()) else {
            return;
        };
        let selected = self.selection.all();
        let is_selected =
            |selected: &Selected| selected.part == Part::Whole && selected.body == on.body;
        if !selected.iter().any(is_selected) {
            self.selection.select(on);
        }
        let [x, y] = click.cursor.as_vec2().to_array();
        let at = egui::pos2(x, y) / ctx.pixels_per_point();
        let ray = self.navigator.camera().ray(click.cursor, self.viewport());
        let shown = self.bodies.index_of(on.body);
        let shown = shown.map(|index| (self.bodies.shown(index), sizes_of(&self.bodies, index)));
        let face = shown
            .as_ref()
            .and_then(|((mesh, _), _)| mesh.face_under(ray));
        let face = face.map(|(_, face)| face);
        let is_end = shown.zip(face).is_some_and(|(((mesh, _), sizes), face)| {
            Timber::end_of(mesh, &sizes.own, face).is_some()
        });
        let corner = corner.or_else(|| self.corner_at(click.cursor, on.body));
        let material = self.material_subject().and_then(|subject| subject.material);
        let spot = Spot {
            face,
            is_end,
            corner,
            material: material.map_or("Mixed", Material::name),
        };
        self.menu.open(ctx, at, spot);
    }

    /// The corner of a body that the pointer is on.
    fn corner_at(&self, cursor: DVec2, body: BodyId) -> Option<Landmark> {
        let index = self.bodies.index_of(body)?;
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let scale = self.window.scale_factor();
        let mut corners = landmarks_shown(Seen { camera, viewport }, &self.bodies, index);
        corners.retain(|mark| mark.kind == Kind::Corner);
        let corners = landmarks::spread(camera, viewport, corners, scale);
        let aim = Aim {
            viewport,
            cursor,
            reach: CORNER_REACH * scale,
        };
        landmarks::nearest(camera, aim, &corners)
    }

    /// Starts moving a body, by one `corner` of it if there is any.
    fn start_move(&mut self, body: BodyId, corner: Option<Landmark>) {
        let position = self.sizes(body).map(|sizes| sizes.position);
        let anchor = corner.zip(position);
        self.anchor = anchor.map(|(corner, position)| (body, Anchor::new(corner, position)));
        self.selection.start_edit(body, Edit::Move);
        self.tools.select = true;
    }

    /// Starts turning a body, about one `corner` of it if there is any.
    fn start_rotate(&mut self, body: BodyId, corner: Option<Landmark>) {
        self.selection.start_edit(body, Edit::Rotate);
        self.tools.select = true;
        if let Some((corner, index)) = corner.zip(self.bodies.index_of(body)) {
            self.pivot.follow(Some(body));
            self.pivot.put(corner.at, middle_of(&self.bodies, index));
        }
    }

    fn choose(&mut self, choice: Choice) {
        let only = self.selection.get().map(|selected| selected.body);
        // Going on to something else with the same body is no reason to lose it.
        if choice != Choice::Delete {
            self.keep_mitre();
        }
        match (choice, only) {
            (Choice::Merge, _) => {
                if let Some(merge) = self.merger.merge() {
                    self.kernel.send(merge);
                }
            }
            (Choice::ClearSelection, _) => self.selection.clear(),
            (Choice::Material, only) => {
                // It is about all of a body, even if just one face of that was selected.
                if let Some(body) = only {
                    self.selection.select_body(body);
                }
                let ctx = self.egui.egui_ctx();
                let space = self.space_of_selected(ctx.pixels_per_point());
                self.materials.open(ctx, self.menu.place(), space);
            }
            // The rest is for one body alone.
            (_, None) => {}
            (Choice::SelectWhole, Some(body)) => self.selection.select_body(body),
            (Choice::SelectFace(face), Some(body)) => {
                let part = Part::Face(face);
                self.selection.select(Selected { body, part });
                // It would only pick the whole object again.
                self.tools.select = false;
            }
            (Choice::SnapToFloor, Some(body)) => self.snap_to_floor(body),
            (Choice::ChangeSize, Some(body)) => {
                self.selection.start_edit(body, Edit::Size);
                self.enter_sizes = true;
            }
            (Choice::Move, Some(body)) => self.start_move(body, None),
            (Choice::MoveBy(corner), Some(body)) => self.start_move(body, Some(corner)),
            (Choice::Rotate, Some(body)) => self.start_rotate(body, None),
            (Choice::RotateAbout(corner), Some(body)) => self.start_rotate(body, Some(corner)),
            (Choice::Mitre(face), Some(body)) => self.start_mitre(body, face),
            (Choice::Duplicate, Some(body)) => self.duplicate(body),
            (Choice::Delete, Some(body)) => self.delete(body),
        }
        self.window.request_redraw();
    }

    /// The bodies selected, each with its index.
    fn selected_bodies(&self) -> Vec<(BodyId, usize)> {
        let bodies = self.selection.all().iter().map(|selected| selected.body);
        let bodies = bodies.filter_map(|body| Some((body, self.bodies.index_of(body)?)));
        bodies.collect()
    }

    /// The space on the screen that the bodies selected take up, in points, unless some of it is
    /// behind the camera.
    fn space_of_selected(&self, scale: f32) -> Option<egui::Rect> {
        let camera = self.navigator.camera();
        let viewport = self.viewport();
        let mut space = egui::Rect::NOTHING;
        for (_, index) in self.selected_bodies() {
            for vertex in &self.bodies.as_made(index).vertices {
                let at = camera
                    .pixel_of(vertex.position.as_dvec3(), viewport)?
                    .as_vec2()
                    / scale;
                space.extend_with(egui::pos2(at.x, at.y));
            }
        }
        space.is_positive().then_some(space)
    }

    /// What there is to say of what the bodies selected are made of, if there are any.
    fn material_subject(&self) -> Option<Subject> {
        let selected = self.selected_bodies();
        let mut materials = selected.iter().map(|&(_, index)| {
            let own = sizes_of(&self.bodies, index).own;
            Some(Coat::on(self.bodies.as_made(index), &own)?.material)
        });
        let first = materials.next()?;
        let name = match selected.as_slice() {
            [(body, _)] => self.past.names.get(body).cloned(),
            several => Some(format!("{} objects", several.len())),
        };
        Some(Subject {
            name: name.unwrap_or_else(|| "this object".into()),
            material: first.filter(|_| materials.all(|material| material == first)),
        })
    }

    /// Shows the bodies selected as whatever is pointed at on the panel, and makes them of what was
    /// chosen there.
    fn see_to_materials(&mut self, shown: material_panel::Shown) {
        let coats = |choice: material_panel::Choice| -> Vec<(BodyId, Coat)> {
            let selected = self.selected_bodies().into_iter();
            let coats = selected.filter_map(|(body, index)| {
                let own = sizes_of(&self.bodies, index).own;
                let mesh = self.bodies.as_made(index);
                let coat = match choice {
                    material_panel::Choice::Material(to) => Coat::over(mesh, &own, to),
                    material_panel::Choice::TurnGrain => Coat::turned(mesh, &own),
                };
                Some((body, coat?))
            });
            coats.collect()
        };
        let chosen = shown.chosen.map(&coats).unwrap_or_default();
        let tried = shown.pointed_at.filter(|_| shown.chosen.is_none());
        let tried = tried.map(|to| coats(material_panel::Choice::Material(to)));
        let mut changed = self.mover.try_on(tried.unwrap_or_default());
        for (body, coat) in chosen {
            self.kernel.send(self.mover.coat(body, coat));
            changed.push(body);
        }
        if !changed.is_empty() {
            self.window.request_redraw();
        }
        for body in changed {
            show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
        }
    }

    fn start_mitre(&mut self, body: BodyId, face: u32) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let (own, mesh) = (
            sizes_of(&self.bodies, index).own,
            &self.bodies.meshes()[index],
        );
        let eye = self.navigator.camera().eye();
        self.mitring = Mitring::start(body, mesh, &own, face, eye);
        if self.mitring.is_some() {
            self.selection.start_edit(body, Edit::Mitre);
            self.enter_sizes = true;
        }
    }

    fn snap_to_floor(&mut self, body: BodyId) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let to_floor = self.bodies.contacts()[index].to_floor();
        self.kernel.send(self.mover.snap_to_floor(body, to_floor));
        self.pivot.shift(body, to_floor);
        show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
    }

    /// Makes another body like this one beside it, which is selected once it is there.
    fn duplicate(&mut self, body: BodyId) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let contacts = self.bodies.contacts();
        let all: Vec<_> = contacts.iter().map(|contact| contact.bounds).collect();
        let sheet = self.workspace.sheet(WorkPlane::XY);
        let by = copying::beside(all[index], &all, sheet);
        if let Some(copy) = self.shapes.copy(body, by) {
            self.kernel.send(copy);
        }
        // The keys work while it is open, and it would go on to be about the copy.
        self.menu.close(self.egui.egui_ctx());
        MaterialPanel::close(self.egui.egui_ctx());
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

    /// The place of each body selected among all the others, and which part of it.
    fn selected_parts(&self) -> Vec<(usize, Part)> {
        let selected = self.selection.all().iter();
        let place = |on: &Selected| Some((self.bodies.index_of(on.body)?, on.part));
        selected.filter_map(place).collect()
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
        let lit = [pointed_at, listed].into_iter().flatten();
        let lit = lit.chain(self.selected_parts());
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

/// Shows the end of a body as it is about to be mitred, and any other the way it is.
fn show_mitre(
    bodies: &mut Bodies<GpuMesh>,
    mover: &mut Mover,
    device: &wgpu::Device,
    mitring: Option<&Mitring>,
) {
    let tried = mitring.and_then(|mitring| {
        let own = sizes_of(bodies, bodies.index_of(mitring.body)?).own;
        Some((mitring.body, mitring.change(&own)?))
    });
    for body in mover.try_out(tried) {
        show_as_it_will_be(bodies, mover, device, body);
    }
}

/// The squares to slope the end of a body by while it is being mitred.
fn squares_shown(
    Seen { camera, viewport }: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    mitring: Option<&Mitring>,
) -> Vec<EndHandle> {
    let shown = mitring.and_then(|mitring| {
        let own = sizes_of(bodies, bodies.index_of(mitring.body)?).own;
        Some(handles::end_handles(
            camera,
            viewport,
            &own,
            mitring.mitre(),
        ))
    });
    shown.unwrap_or_default()
}

fn sizes_of(bodies: &Bodies<GpuMesh>, index: usize) -> Sizes {
    Sizes::of(&bodies.meshes()[index], &bodies.contacts()[index])
}

/// Where any of these bodies meet each other.
fn joins_among(bodies: &Bodies<GpuMesh>, among: &[BodyId]) -> Vec<Join> {
    let places = among.iter().filter_map(|&body| bodies.index_of(body));
    let shown: Vec<_> = places.map(|index| bodies.shown(index)).collect();
    let pairs = shown.iter().enumerate().flat_map(|(index, &one)| {
        let others = shown[index + 1..].iter();
        others.map(move |&other| (one, other))
    });
    pairs
        .flat_map(|(one, other)| joins::between(one, other))
        .collect()
}

/// Where a body meets each of the others, by their index. It is the one at index `own`, unless it is
/// new.
fn joins_of(
    body: (&Mesh, &FloorContact),
    own: Option<usize>,
    bodies: &Bodies<GpuMesh>,
) -> impl Iterator<Item = (usize, Vec<Join>)> {
    let others = (0..bodies.meshes().len()).filter(move |&index| Some(index) != own);
    others.map(move |index| (index, joins::between(body, bodies.shown(index))))
}

/// All that the body at `index` can be pulled to by the others in view.
fn surroundings_of<'a>(
    bodies: &'a Bodies<GpuMesh>,
    index: usize,
    Seen { camera, viewport }: Seen<'_>,
) -> Surroundings<'a> {
    let others = (0..bodies.meshes().len()).filter(|&other| other != index);
    let others = others.map(|other| (other, bodies.shown(other)));
    let others = others.filter(|(_, (_, contact))| camera.has_in_view(contact.bounds, viewport));
    let (mesh, contact) = bodies.shown(index);
    Surroundings::new((mesh, contact), position_of(mesh, contact), others)
}

/// The points on other bodies close to a pixel, for the one at `index` to be put on.
fn goals_near(
    bodies: &Bodies<GpuMesh>,
    index: usize,
    Seen { camera, viewport }: Seen<'_>,
    pixel: DVec2,
    scale: f64,
) -> Vec<Goal> {
    let shown = (bodies.meshes(), bodies.contacts());
    let points = points_near(camera, viewport, pixel, shown, index, scale);
    let goals = points.into_iter().filter_map(|(other, mark)| {
        let body = bodies.id(other)?;
        Some(Goal { body, mark })
    });
    goals.collect()
}

/// The body being moved, resized or turned, and its place among the others.
#[derive(Clone, Copy)]
struct Edited {
    body: BodyId,
    index: usize,
    edit: Edit,
}

impl Edited {
    /// None while a shape is being added, which comes first.
    fn find(selection: &Selection, tools: &Tools, bodies: &Bodies<GpuMesh>) -> Option<Self> {
        let (body, edit) = selection.edited().filter(|_| tools.shape.is_none())?;
        let index = bodies.index_of(body)?;
        Some(Self { body, index, edit })
    }
}

/// What a selected body can be dragged by, which depends on what is being done to it.
struct Handles<'a> {
    edit: Edit,
    /// Whether it is moved by a point that was chosen.
    is_anchored: bool,
    pulls: &'a [SizeHandle],
    carried: Option<&'a Carried>,
    hovered: Option<Grip>,
}

/// The arrows to show on a body with these sizes while it is being moved.
fn arrows_shown(
    Seen { camera, viewport }: Seen<'_>,
    sizes: &Sizes,
    edit: Edit,
    ctx: &egui::Context,
) -> Vec<Handle> {
    match edit {
        Edit::Move => handles::handles(
            camera,
            viewport,
            sizes.bounds,
            ctx.pixels_per_point().into(),
        ),
        Edit::Size | Edit::Rotate | Edit::Mitre => Vec::new(),
    }
}

/// The squares and the ring to show on a body with these sizes while it is being resized, which
/// while it is `carried` is only the one in use.
fn pulls_shown(
    Seen { camera, viewport }: Seen<'_>,
    sizes: &Sizes,
    edit: Edit,
    carried: Option<&Carried>,
    ctx: &egui::Context,
) -> Vec<SizeHandle> {
    match carried.map(|carried| carried.grip) {
        None if edit == Edit::Size => {
            handles::size_handles(camera, viewport, sizes, ctx.pixels_per_point().into())
        }
        Some(Grip::Size(pull)) => {
            let held = SizeHandle::new(camera, viewport, sizes, pull);
            held.into_iter().collect()
        }
        Some(Grip::Arrow(_) | Grip::Body(_) | Grip::Ring(_)) | None => Vec::new(),
    }
}

/// Says beside whatever a body is `carried` by what has come of that so far, clear of any corners
/// that have an angle.
fn drag_label_of(
    ctx: &egui::Context,
    seen: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    (pulls, corners): (&[SizeHandle], &[egui::Pos2]),
    (edited, carried, notes): (Edited, &Carried, &[String]),
    unit: LengthUnit,
    room: egui::Rect,
) -> Option<DragLabel> {
    if let Some(held) = pulls.first() {
        return size_handles::change_label(ctx, held, carried, corners, unit, room);
    }
    let sizes = sizes_of(bodies, edited.index);
    let arrows = arrows_shown(seen, &sizes, edited.edit, ctx);
    let position = sizes.position;
    let dot = carried
        .anchor
        .map_or(position, |anchor| anchor.at(position));
    let origin = seen.camera.pixel_of(dot, seen.viewport);
    let moved = (carried.grip, carried.change);
    move_arrows::distance_label(ctx, &arrows, origin, moved, notes, unit, room)
}

/// Draws whatever the body at `index` can be dragged by, along with what has come of that so far.
/// Returns the space besides the squares and the ring that labels must keep clear of.
fn show_handles(
    ctx: &egui::Context,
    seen: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    index: usize,
    shown: Handles<'_>,
) -> Vec<egui::Rect> {
    let Handles {
        edit,
        is_anchored,
        pulls,
        carried,
        hovered,
    } = shown;
    let Seen { camera, viewport } = seen;
    let sizes = sizes_of(bodies, index);
    // Where its position is measured from, unless that is a point that was chosen.
    let position = (!is_anchored).then_some(sizes.position);
    let origin = position.and_then(|position| camera.pixel_of(position, viewport));
    let (lit_arrow, lit_pull) = match carried.map(|carried| carried.grip).or(hovered) {
        Some(Grip::Arrow(axis)) => (Some(axis), None),
        Some(Grip::Size(pull)) => (None, Some(pull)),
        Some(Grip::Body(_) | Grip::Ring(_)) | None => (None, None),
    };
    let resized = carried.filter(|_| lit_pull.is_some());
    let arrows = arrows_shown(seen, &sizes, edit, ctx);
    let taken = move_arrows::show(ctx, &arrows, lit_arrow, origin);
    if let Some((resized, before)) = resized.zip(bodies.settled(index)) {
        size_handles::show_before(ctx, camera, viewport, before, resized);
    }
    size_handles::show(ctx, pulls, lit_pull);
    taken
}

/// The point that a body turns about unless its pivot is moved.
fn middle_of(bodies: &Bodies<GpuMesh>, index: usize) -> DVec3 {
    bodies.meshes()[index].balance_point(bodies.contacts()[index].bounds)
}

/// Everywhere on the body at `index` that its pivot goes to of its own accord while being dragged.
fn landmarks_shown(
    Seen { camera, viewport }: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    index: usize,
) -> Vec<Landmark> {
    let all = landmarks::landmarks(&bodies.meshes()[index], middle_of(bodies, index));
    landmarks::in_sight(camera, viewport, all, &[bodies.meshes()])
}

/// The line along an axis to turn a body with this middle about.
fn hinge(pivot: &Pivot, axis: Axis, middle: DVec3) -> Hinge {
    Hinge {
        axis,
        at: pivot.at(middle),
        pivot: pivot.offset(middle),
    }
}

/// What the ring in hand turns its body about.
fn held_hinge(carried: Option<&Carried>) -> Option<Hinge> {
    match carried?.grip {
        Grip::Ring(hinge) => Some(hinge),
        _ => None,
    }
}

/// What the strip says of a body with this middle while it is being turned.
fn turning_of(pivot: &Pivot, middle: DVec3, carried: Option<&Carried>) -> Turning {
    let held = held_hinge(carried).zip(carried);
    Turning {
        pivot: held.map_or(pivot.at(middle), |(hinge, _)| hinge.at),
        is_middle: pivot.offset(middle).is_none(),
        axis: held.map_or(Axis::X, |(hinge, _)| hinge.axis),
        degrees: held.map_or(0.0, |(_, carried)| turn_rings::degrees_of(carried)),
    }
}

/// The rings to show around the body at `index`. While it is `carried` by one, they stay where they
/// were when it was taken hold of.
fn rings_shown(
    Seen { camera, viewport }: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    index: usize,
    pivot: &Pivot,
    carried: Option<&Carried>,
    scale: f64,
) -> Option<Rings> {
    let middle = middle_of(bodies, index);
    let at = held_hinge(carried).map_or(pivot.at(middle), |hinge| hinge.at);
    let reach = reach_of(&bodies.meshes()[index], middle);
    Rings::new(camera, viewport, at, reach, bodies.meshes(), scale)
}

/// What a selected body is being turned by.
#[derive(Clone, Copy)]
struct Turned<'a> {
    pivot: &'a Pivot,
    carried: Option<&'a Carried>,
    hovered: Option<Held>,
    is_stepping: bool,
}

/// Draws the rings and the pivot of the body at `index`, along with what has come of turning it so
/// far. Returns the space that labels must keep clear of.
fn show_rings(
    ctx: &egui::Context,
    seen: Seen<'_>,
    bodies: &Bodies<GpuMesh>,
    index: usize,
    shown: Turned<'_>,
    room: egui::Rect,
) -> Vec<egui::Rect> {
    let Turned {
        pivot,
        carried,
        hovered,
        is_stepping,
    } = shown;
    let scale = ctx.pixels_per_point().into();
    let Some(rings) = rings_shown(seen, bodies, index, pivot, carried, scale) else {
        return Vec::new();
    };
    if let Some((carried, before)) = carried.zip(bodies.settled(index)) {
        size_handles::show_before(ctx, seen.camera, seen.viewport, before, carried);
    }
    let lit = hovered.and_then(|held| match held {
        Held::Pivot => Some(rings::Hold::Pivot),
        Held::Body(Grip::Ring(hinge), near) => Some(rings::Hold::Ring(hinge.axis, near)),
        Held::Body(..) | Held::EndEdge(..) => None,
    });
    turn_rings::show(ctx, seen, &rings, lit, carried, is_stepping, room)
}

/// How the project stands at the moment.
fn now<'a>(past: &'a Past, sheet: Workspace, kernel: &Kernel) -> Now<'a> {
    let is_busy = kernel.is_busy();
    Now {
        past,
        sheet,
        is_busy,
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
