//! Connects the winit event loop to the viewport renderer and the egui overlay.

use std::borrow::Cow;
use std::mem;
use std::ops::Range;
use std::path::PathBuf;
use std::slice;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use chrono::Local;
use glam::{DVec2, DVec3};
use rfd::FileDialog;
use winit::application::ApplicationHandler;
use winit::dpi::LogicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, StartCause, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoopProxy};
use winit::window::{CursorGrabMode, Window, WindowId};

use crate::bodies::Bodies;
use crate::carver::{self, Carver};
use crate::copying;
use crate::cut_list::pages::Handout;
use crate::cut_list::parts::{Part as CutPart, Whereabouts};
use crate::cut_list::planner::{CutList, Scope};
use crate::cut_list::stock::Cuts;
use crate::digging::row::Drilling;
use crate::digging::{self, Digging, Finder, Grasp, HoleWork};
use crate::edging::Edging;
use crate::export::{self, Export, Format};
use crate::files;
use crate::frame_stats::FrameStats;
use crate::gpu::{self, Acquired, Gpu, InitError, WindowSurface};
use crate::hollowing::{Arrow, Hollower, Thickness};
use crate::kernel::protocol::{
    Answer, Bite, BodyId, Clash, Feature, Hole, HoleEdit, HoleSpot, KernelCommand, KernelResult,
    Names, PartId, Past, SpareCommand, Tried, Updated,
};
use crate::kernel::worker::Kernel;
use crate::merger::Merger;
use crate::mirror_image::MirrorImage;
use crate::mitring::Mitring;
use crate::mover::{Aids, Anchor, Carried, Goal, Grip, Hinge, Mover, length_objection};
use crate::paper;
use crate::pivot::Pivot;
use crate::preferences::{Preferences, Purpose, Remark};
use crate::project::{self, Errand, Now, Project, Reply, Wish};
use crate::recent::Recent;
use crate::redraw::{NextRedraw, event_needs_redraw};
use crate::repeating::{self, Repeating};
use crate::selection::{Edit, Selected, Selection};
use crate::setup::Setup;
use crate::shape_maker::{Outcome, Placed, ShapeMaker};
use crate::sketching::changing::Changing;
use crate::sketching::{Manner, Sketching, Touch};
use crate::snap::Snap;
use crate::support::{Support, without_marks};
use crate::trials::{Trial, Trials};
use crate::ui;
use crate::ui::angle_marks::{corners_shown, light_corner};
use crate::ui::body_menu::{BodyMenu, Choice, Hollow, Overlap, Side, Spot, Target};
use crate::ui::clash_marks;
use crate::ui::compass::{self, ViewStatus};
use crate::ui::cut_strip::{Cut, Cutting};
use crate::ui::drag_label::DragLabel;
use crate::ui::edge_strip::Blends;
use crate::ui::floor_tags::Space;
use crate::ui::join_marks::JoinMarks;
use crate::ui::marker::Marker;
use crate::ui::material_panel::{self, MaterialPanel, Subject};
use crate::ui::met;
use crate::ui::move_strip::{Entry, Place, Turning};
use crate::ui::object_list::{self, Ask, Details, Objects};
use crate::ui::painter::EguiPainter;
use crate::ui::point_dots;
use crate::ui::size_labels::{Measured, SizeLabels};
use crate::ui::swatches::Swatches;
use crate::ui::toolbar::Tools;
use crate::ui::workspace_panel::WorkspacePanel;
use crate::ui::{
    cut_list, cut_outline, cut_strip, draw_strip, edge_marks, edge_numbers, floor_tags,
    history_list, hole_strip, hollow_marks, hollow_strip, measure_lines, merge_strip, mirror_strip,
    mitre_marks, move_arrows, move_strip, notices, preferences_page, project_menu, repeat_strip,
    shape_strip, shortcuts, size_handles, stats_readout, toolbar, trace_marks,
    turn_rings::{self, Seen},
};
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, WorkPlane};
use crate::viewport::blends::{self, Blend, BlendRef, Border, EdgeRef, SharpEdge};
use crate::viewport::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use crate::viewport::changes::{Change, End, Kept, Size};
use crate::viewport::finish::{Coat, Material};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::focus::body_in_focus;
use crate::viewport::frame::OwnBox;
use crate::viewport::guides::{Guides, easy_square, visible_plane, visible_squares};
use crate::viewport::handles::{
    self, EndHandle, Handle, SizeHandle, end_handle_under, handle_under, size_handle_under,
};
use crate::viewport::hollowing::{Hollowable, Inside};
use crate::viewport::joins::{self, Join};
use crate::viewport::landing::points_near;
use crate::viewport::landmarks::{self, Kind, Landmark};
use crate::viewport::mesh::Mesh;
use crate::viewport::mirror;
use crate::viewport::navigation::{Click, Navigator, Over};
use crate::viewport::picking::{Aim, Part, Ray, body_under, edge_near, part_under, surface_under};
use crate::viewport::renderer::{Ghost, GhostKind, GpuMesh, Scene, SceneRenderer, View};
use crate::viewport::rings::{self, Rings, reach_of};
use crate::viewport::rotation::Rotation;
use crate::viewport::sheet::{Pointing, Sheet};
use crate::viewport::side;
use crate::viewport::sizes::{Listed, Sizes, position_of, round_about};
use crate::viewport::surroundings::{Share, Surroundings, share_on_screen};
use crate::viewport::targets::{RenderTargets, TargetSize};
use crate::viewport::timber::{Facing, Timber};

const INITIAL_SIZE: LogicalSize<u32> = LogicalSize::new(1280, 800);
const MINIMUM_SIZE: LogicalSize<f32> =
    LogicalSize::new(ui::SMALLEST_WINDOW.x, ui::SMALLEST_WINDOW.y);
/// How far beside a row the line is that shows its overall size, in points.
const ROW_LINE_GAP: f64 = 26.0;
const STATS_WINDOW_FRAMES: usize = 240;
const STATS_LOG_INTERVAL: Duration = Duration::from_secs(1);
/// How often to check whether a hidden window has become visible again.
const HIDDEN_POLL_INTERVAL: Duration = Duration::from_millis(100);
/// How near an edge, in points, the pointer must be to be on it.
const EDGE_REACH: f64 = 6.0;
/// The same for an edge to round or bevel, which there is nothing else to be mistaken for.
const BLEND_REACH: f64 = 10.0;
/// How close to a corner, in points, counts as being on it.
const CORNER_REACH: f64 = 9.0;
/// How far in front of something else a hole may seem to be, in millimetres, as meshes are in single
/// precision.
const IN_FRONT: f64 = 0.01;
/// How near a corner, or the like, brings a pivot being dragged onto it.
const LANDMARK_REACH: f64 = 12.0;
/// How near to touching another body, or to being in line with it, one being moved goes there of its
/// own accord.
const PULL_REACH: f64 = 10.0;
/// How much larger the squares on a side that is drawn on look than those of the floor, so as not to
/// hide what it is made of.
const PAPER_SQUARES: f64 = 2.0;

/// What the files of projects are called in the windows for choosing one, and their names end with.
const PROJECT_FILES: (&str, &[&str]) = ("IntuitiveCAD project", &[project::ENDING]);

/// Wakes the app to go on with what was being done elsewhere.
#[derive(Debug)]
pub enum AppEvent {
    /// The kernel has finished something.
    KernelReady,
    /// A new cut list is worked out.
    CutListReady,
    /// The window for choosing a file is closed again.
    FileChosen(Option<PathBuf>),
    /// These are to go in the file chosen for them, if any was.
    ToExport(Format, Vec<BodyId>, Option<PathBuf>),
    Exported(export::Outcome),
    /// The window for choosing the folder for projects is closed again.
    FolderChosen(Option<PathBuf>),
    /// Whether a folder is there is known now.
    FolderLookedFor(PathBuf, bool),
}

/// The application before and after its window exists.
pub struct App {
    started: Instant,
    show_stats: bool,
    /// Handed over to the session once there is one.
    kernel: Option<Kernel>,
    recent: Recent,
    preferences: Preferences,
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
        preferences: Preferences,
        waker: EventLoopProxy<AppEvent>,
    ) -> Self {
        Self {
            started,
            show_stats,
            kernel: Some(kernel),
            recent,
            preferences,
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
        let preferences = mem::take(&mut self.preferences);
        match Session::start(
            event_loop,
            self.started,
            self.show_stats,
            kernel,
            recent,
            preferences,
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
            AppEvent::CutListReady => session.cut_list.take(),
            AppEvent::FileChosen(path) => {
                session.file_chosen(path);
                true
            }
            AppEvent::ToExport(format, bodies, chosen) => {
                session.export_to(format, bodies, chosen);
                true
            }
            AppEvent::Exported(outcome) => {
                session.export.hear(outcome, Instant::now());
                true
            }
            AppEvent::FolderChosen(folder) => {
                session.preferences.chosen(folder);
                true
            }
            AppEvent::FolderLookedFor(folder, is_there) => {
                session.folder_looked_for(folder, is_there);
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
            session.preferences.refresh();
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
    /// The dot to round or bevel edges by.
    BlendDot,
    /// The arrow for how thick a wall of something being hollowed out is.
    Wall(Arrow),
    /// The hole being changed, anywhere in it.
    Hole,
    /// The last one of the row being made, or its arrow, or else the mirror, near a point on it.
    Row(repeating::Hold, DVec3),
}

impl Held {
    fn grip(self) -> Option<Grip> {
        match self {
            Self::Body(grip, _) => Some(grip),
            Self::Pivot
            | Self::EndEdge(..)
            | Self::BlendDot
            | Self::Wall(_)
            | Self::Hole
            | Self::Row(..) => None,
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
    preferences: Preferences,
    /// What the window is called.
    title: String,
    /// Something for the whole project that waits until nothing is being typed or dragged.
    put_off: Option<project_menu::Ask>,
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
    /// The edges of a body being rounded or bevelled.
    edging: Option<Edging>,
    /// The body being hollowed out.
    hollower: Option<Hollower>,
    /// Which hole the menu was opened on, and one being changed.
    finder: Finder,
    digging: Option<HoleWork>,
    /// How to draw the next shape, which is how the last one was drawn.
    manner: Manner,
    /// The row being made of a body, or its mirror image, if there is one.
    repeating: Option<Repeating>,
    /// The one that the kernel was asked for, until it is there.
    repeated: Option<Repeating>,
    /// What the latest of those shows, if that was a mirror image.
    image: Option<MirrorImage>,
    /// The bodies shown as that would leave them.
    dug: Vec<BodyId>,
    /// What that would run into.
    clashes: Vec<Clash>,
    /// The body that is about to be made of what was drawn, to select once it is there.
    drawn_out: Option<BodyId>,
    trials: Trials,
    support: Support,
    merger: Merger,
    carver: Carver,
    /// What the kernel last said of the history.
    past: Past,
    menu: BodyMenu,
    materials: MaterialPanel,
    swatches: Swatches,
    cut_list: CutList,
    export: Export,
    /// What the cut list was for, before it was asked for to be exported.
    scope_before: Option<Scope>,
    /// Whether to start typing a new size as soon as the strip is there.
    enter_sizes: bool,
    marker: Marker,
    /// The body being looked at close up, whose sizes are shown.
    focus: Option<BodyId>,
    setup: Setup,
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
        preferences: Preferences,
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
        let list_waker = waker.clone();
        let cut_list = CutList::new(move || {
            // This only fails once the app has closed, when there is nothing left to show.
            let _ = list_waker.send_event(AppEvent::CutListReady);
        });
        let setup = Setup::default();
        let [min, max] = setup.sheet.sheet(WorkPlane::XY);
        let mut session = Self {
            targets: RenderTargets::new(&gpu.device, size, surface.scene_format()),
            scene,
            kernel,
            waker,
            project: Project::default(),
            recent,
            preferences,
            title: String::new(),
            put_off: None,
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
            edging: None,
            hollower: None,
            finder: Finder::default(),
            digging: None,
            manner: Manner::default(),
            repeating: None,
            repeated: None,
            image: None,
            dug: Vec::new(),
            clashes: Vec::new(),
            drawn_out: None,
            trials: Trials::default(),
            support: Support::default(),
            merger: Merger::default(),
            carver: Carver::default(),
            past: Past::default(),
            menu: BodyMenu::default(),
            materials: MaterialPanel::default(),
            swatches,
            cut_list,
            export: Export::default(),
            scope_before: None,
            enter_sizes: false,
            marker: Marker::default(),
            focus: None,
            setup,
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
        if any {
            self.cut_list.outdate();
        }
        for Answer { result, past } in answers {
            if let Some(past) = past {
                self.past = past;
            }
            let result = match result {
                KernelResult::Tried(made) => {
                    self.show_tried(made);
                    continue;
                }
                result => result,
            };
            let opened = match &result {
                KernelResult::ProjectOpened { setup, next, .. } => Some((setup.clone(), *next)),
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
            if let Some((setup, next)) = &opened {
                self.start_over(setup.clone(), *next);
            }
            let errand = self
                .project
                .hear(&result, now(&self.past, &self.setup, &self.kernel));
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
            self.export.hear_kernel(&result, Instant::now());
            self.mover.hear(&result);
            self.merger.hear(&result);
            self.finder.hear(&result);
            if let Some(hollower) = &mut self.hollower {
                hollower.hear(&result);
            }
            if let KernelResult::BoardsFound(body, boards) = &result
                && let Some(drawn) = drawn_on(&mut self.digging).filter(|on| on.body() == *body)
            {
                drawn.hear(boards.clone());
            }
            match self.carver.hear(&result) {
                Some(carver::Outcome::Cut(body)) => self.selection.select_body(body),
                Some(carver::Outcome::Refused(body, reason)) => self.mover.refuse(body, &reason),
                None => {}
            }
            let bodies = result.bodies();
            let is_rebuilt = matches!(result, KernelResult::Rebuilt { .. });
            let refused = match &result {
                KernelResult::KernelError { body, .. } => *body,
                _ => None,
            };
            if let KernelResult::KernelError { body, message, .. } = &result {
                let row = self.repeated.take_if(|row| Some(row.body()) == *body);
                if let Some(row) = row {
                    self.mover.refuse(row.body(), message);
                }
            }
            if !is_rebuilt {
                // One that was flipped over is there by itself.
                self.repeated
                    .take_if(|row| !row.makes_more() && bodies.contains(&row.body()));
            } else {
                self.repeated = None;
                // The body may be somewhere else now, or gone.
                if self.repeating.take().is_some() {
                    self.selection.end_edit();
                }
            }
            if is_rebuilt || matches!(result, KernelResult::PartRefused { .. }) {
                // The hole may not even be there any more.
                if self.digging.take().is_some() {
                    self.selection.end_edit();
                }
                self.trials.forget();
                fill_in(
                    &mut self.bodies,
                    &self.mover,
                    &self.gpu.device,
                    &mut self.dug,
                );
            }
            if let Some(body) = self.drawn_out.take_if(|_| is_rebuilt || refused.is_some())
                && bodies.contains(&body)
            {
                self.selection.select_body(body);
            }
            let device = &self.gpu.device;
            self.bodies
                .apply(result, |mesh| GpuMesh::upload(device, mesh));
            if let Some(body) = refused {
                // It may be shown as it was tried.
                self.trials.forget();
                restore(&mut self.bodies, &self.mover, device, body);
            }
            for body in bodies {
                self.trials.forget();
                if is_rebuilt && self.edging.take_if(|it| it.body == body).is_some() {
                    self.selection.end_edit();
                }
                if is_rebuilt && self.hollower.take_if(|it| it.body == body).is_some() {
                    self.selection.end_edit();
                }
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
    fn start_over(&mut self, setup: Setup, next: BodyId) {
        self.setup = setup;
        self.shapes = ShapeMaker::new(next);
        self.tools.shape = None;
        self.preview = None;
        self.selection.clear();
        self.export.never_mind();
        self.cut_list.scope = self.scope_before.take().unwrap_or(self.cut_list.scope);
        self.mover = Mover::default();
        self.anchor = None;
        self.goals.clear();
        self.pivot = Pivot::default();
        self.mitring = None;
        self.edging = None;
        self.hollower = None;
        self.finder = Finder::default();
        self.digging = None;
        self.dug.clear();
        self.drawn_out = None;
        self.repeating = None;
        self.repeated = None;
        self.trials = Trials::default();
        self.merger = Merger::default();
        self.carver = Carver::default();
        self.menu.close(self.egui.egui_ctx());
        MaterialPanel::close(self.egui.egui_ctx());
        self.enter_sizes = false;
        self.focus = None;
    }

    /// Turns to the whole sheet, and whatever hangs over it.
    fn show_everything(&mut self) {
        let bodies = self.bodies.contacts().iter().map(|contact| contact.bounds);
        let [min, max] = bodies.fold(self.setup.sheet.sheet(WorkPlane::XY), |all, body| {
            [all[0].min(body[0]), all[1].max(body[1])]
        });
        self.navigator.frame(min, max);
    }

    /// Does something for the whole project, once nothing is being typed or dragged any more.
    fn grant(&mut self, ask: project_menu::Ask) {
        use project_menu::Ask;
        self.window.request_redraw();
        if self.navigator.is_gripping() || ui::finish_typing(self.egui.egui_ctx()) {
            self.put_off = Some(ask);
            return;
        }
        // Those have nothing to do with what is being made.
        let is_aside = matches!(ask, Ask::ClearRecent | Ask::Wish(Wish::Rename(_)));
        if !is_aside {
            self.keep_edit();
            egui::Popup::close_all(self.egui.egui_ctx());
        }
        match ask {
            Ask::Wish(wish) => {
                let now = now(&self.past, &self.setup, &self.kernel);
                if let Some(errand) = self.project.wish(wish, now) {
                    self.run_errand(errand);
                }
            }
            Ask::Export(format) => self.start_export(format),
            Ask::ClearRecent => self.recent.clear(),
        }
    }

    /// Exports whatever is selected, or else everything.
    fn start_export(&mut self, format: Format) {
        if self.export.is_busy() {
            return;
        }
        if self.export.ask(format) {
            let bodies = exported(&self.bodies, &self.selection);
            let name = self.file_name_for(format);
            let is_asked = self.ask_for_file(format.files(), Purpose::Save, move |dialog| {
                let chosen = dialog.set_file_name(name).save_file();
                AppEvent::ToExport(format, bodies, chosen)
            });
            if !is_asked {
                self.export_to(format, Vec::new(), None);
            }
        } else {
            let scope = if self.selection.all().is_empty() {
                Scope::All
            } else {
                Scope::Selected
            };
            self.scope_before = Some(mem::replace(&mut self.cut_list.scope, scope));
        }
    }

    /// Has the kernel save those in the file that was chosen, if any was.
    fn export_to(&mut self, format: Format, bodies: Vec<BodyId>, chosen: Option<PathBuf>) {
        let path = chosen.map(|path| format.with_ending(path));
        let command = path.and_then(|path| {
            self.export.write(&path);
            format.command(bodies, path)
        });
        match command {
            Some(command) => self.kernel.send(command),
            None => {
                let outcome = export::Outcome::NotChosen;
                self.export.hear(outcome, Instant::now());
            }
        }
    }

    /// What to call a file unless the user would rather call it something else.
    fn file_name_for(&self, format: Format) -> String {
        let (_, endings) = format.files();
        format!("{}.{}", self.project.name(), endings[0])
    }

    /// Closes the app, unless there is something to ask first.
    fn close(&mut self) {
        self.grant(project_menu::Ask::Wish(Wish::Close));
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
        let now = now(&self.past, &self.setup, &self.kernel);
        if let Some(errand) = self.project.see_to_spare(now) {
            self.run_errand(errand);
        }
    }

    fn update_title(&mut self) {
        let now = now(&self.past, &self.setup, &self.kernel);
        let title = self.project.title(now);
        if title != self.title {
            self.window.set_title(&title);
            self.title = title;
            // The button says the same.
            self.window.request_redraw();
        }
    }

    /// Goes on from whatever the user had to be told or asked.
    fn reply(&mut self, reply: Reply) {
        self.project.dismiss();
        self.export.dismiss();
        let now = now(&self.past, &self.setup, &self.kernel);
        if let Some(errand) = self.project.reply(reply, now) {
            self.run_errand(errand);
        }
        self.window.request_redraw();
    }

    fn file_chosen(&mut self, path: Option<PathBuf>) {
        let now = now(&self.past, &self.setup, &self.kernel);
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
            Errand::Rename { from, to } => {
                let renamed = files::rename(&from, &to).map(|()| {
                    self.recent.forget(&from);
                    self.recent.add(&to);
                    to
                });
                self.project.renamed(renamed);
            }
            Errand::AskWhereToSave => {
                let name = format!("{}.{}", self.project.name(), project::ENDING);
                self.ask_for_project(Purpose::Save, |dialog| {
                    dialog.set_file_name(name).save_file()
                });
            }
            Errand::AskWhatToOpen => self.ask_for_project(Purpose::Open, FileDialog::pick_file),
        }
    }

    fn ask_for_project(
        &mut self,
        purpose: Purpose,
        ask: impl FnOnce(FileDialog) -> Option<PathBuf> + Send + 'static,
    ) {
        let ask = |dialog| AppEvent::FileChosen(ask(dialog));
        if !self.ask_for_file(PROJECT_FILES, purpose, ask) {
            self.file_chosen(None);
        }
    }

    /// Asks where to save the cut list as it is now, and does so.
    fn save_cut_list(&mut self) {
        if self.cut_list.is_empty() {
            let outcome = export::Outcome::Failed {
                what: "There is no cut list to save".into(),
                why: "None of the objects has to be cut from anything.".into(),
            };
            self.export.hear(outcome, Instant::now());
            return;
        }
        let handout = Handout {
            name: self.project.name(),
            date: Local::now().format("%-d %B %Y").to_string(),
            unit: self.setup.sheet.unit,
            plans: self.cut_list.plans().to_vec(),
            cuts: self.setup.cuts.clone(),
            scope: self.cut_list.scope,
        };
        let name = self.file_name_for(Format::CutList);
        let files = Format::CutList.files();
        let is_asked = self.ask_for_file(files, Purpose::Save, move |dialog| {
            let chosen = dialog.set_file_name(name).save_file();
            AppEvent::Exported(paper::save(&handout, chosen, paper::open))
        });
        if !is_asked {
            let outcome = export::Outcome::NotChosen;
            self.export.hear(outcome, Instant::now());
        }
    }

    /// Shows the usual window for choosing a file, and goes on with what `ask` does about it. Returns
    /// whether it could.
    fn ask_for_file(
        &self,
        (kind, endings): (&str, &[&str]),
        purpose: Purpose,
        ask: impl FnOnce(FileDialog) -> AppEvent + Send + 'static,
    ) -> bool {
        let dialog = FileDialog::new()
            .add_filter(kind, endings)
            .set_parent(&*self.window);
        let places = self.preferences.places(self.project.path(), purpose);
        self.do_aside("file dialog", move || ask(starting_in(dialog, places)))
    }

    /// Does something that can take a while on a thread of its own, such as showing one of the windows
    /// that only return once they are closed. Returns whether it could.
    fn do_aside(&self, name: &str, work: impl FnOnce() -> AppEvent + Send + 'static) -> bool {
        let waker = self.waker.clone();
        let work = move || {
            // This only fails once the app has closed.
            let _ = waker.send_event(work());
        };
        let thread = thread::Builder::new().name(name.into()).spawn(work);
        if let Err(error) = &thread {
            log::error!(name, error:%; "Thread could not be started");
        }
        thread.is_ok()
    }

    /// Does what was asked for on the page with the preferences.
    fn prefer(&mut self, asked: preferences_page::Ask) {
        use preferences_page::Ask;
        let sought = match asked {
            Ask::Look => self.preferences.look_again(),
            Ask::Typed(typed) => self.preferences.typed(&typed),
            Ask::Clear => {
                self.preferences.set_projects_folder(None);
                None
            }
            Ask::Choose => {
                if !self.preferences.start_choosing() {
                    return;
                }
                let dialog = FileDialog::new()
                    .set_title("Choose the folder for your projects")
                    .set_parent(&*self.window);
                let places = self.preferences.places(self.project.path(), Purpose::Open);
                let is_asked = self.do_aside("folder dialog", move || {
                    AppEvent::FolderChosen(starting_in(dialog, places).pick_folder())
                });
                if !is_asked {
                    self.preferences.chosen(None);
                }
                None
            }
        };
        if let Some(folder) = sought {
            self.do_aside("folder search", move || {
                let is_there = folder.is_dir();
                AppEvent::FolderLookedFor(folder, is_there)
            });
        }
        self.show_objection();
        self.window.request_redraw();
    }

    fn folder_looked_for(&mut self, folder: PathBuf, is_there: bool) {
        self.preferences.looked(folder, is_there);
        self.show_objection();
    }

    /// Brings the page back if it was closed right after typing a folder that there is none of, as
    /// nobody would see that otherwise.
    fn show_objection(&self) {
        if let Some(Remark::NoFolder(_)) = self.preferences.remark() {
            preferences_page::reopen(self.egui.egui_ctx());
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
        self.look_at_drawing();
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
                (Held::BlendDot, _) => {
                    if let Some((edging, borders)) = edging_on(&mut self.edging, &self.bodies) {
                        edging.grab(borders, ray);
                    }
                }
                (Held::Wall(arrow), _) => {
                    if let Some(hollower) = &mut self.hollower {
                        hollower.grab(arrow, ray);
                    }
                }
                (Held::Hole, _) => {
                    let grasp = Grasp {
                        on: surface_under(ray, self.bodies.meshes()),
                        is_on_arrow: self.is_on_hole_arrow(self.navigator.cursor()),
                    };
                    let (snap, unit) = (self.snap(), self.setup.sheet.unit);
                    if let Some(digging) = &mut self.digging {
                        digging.grab(ray, grasp, snap, unit);
                    }
                }
                (Held::Row(by, near), _) => {
                    if let Some(row) = &mut self.repeating {
                        row.grab(by, near, ray);
                    }
                }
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
            let is_lost = matches!(event, WindowEvent::Focused(false));
            if let Some(drawn) = drawn_on(&mut self.digging) {
                if !was_carrying && !is_lost {
                    self.enter_sizes |= drawn.click();
                } else if drawn.is_starting() && !is_lost {
                    // How deep is what comes next.
                    self.enter_sizes = true;
                }
            }
            self.let_go(!was_carrying || is_lost);
        }
        let is_let_go = was_held && !self.navigator.is_button_held();
        if is_let_go && drawn_on(&mut self.digging).is_some_and(|drawn| drawn.has_next_side()) {
            // Turning the view has ended the typing, which goes on from there.
            self.enter_sizes = true;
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
        // With Shift, the left button pans. With Ctrl, it adds to what is selected, or draws the other way.
        let modifiers = self.navigator.modifiers();
        let is_drawing = matches!(self.digging, Some(HoleWork::Drawing(_)));
        if modifiers.shift_key() || (modifiers.control_key() && !is_drawing) {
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
            Edit::Cut => None,
            Edit::Hole => self.is_on_hole(cursor).then_some(Held::Hole),
            Edit::Repeat | Edit::Mirror => self.row_under(cursor, index),
            Edit::Blend => {
                let dot = dot_of(self.edging.as_ref()?, &self.bodies)?;
                let at = camera.pixel_of(dot, viewport)?;
                handles::is_on_dot(at, cursor, scale).then_some(Held::BlendDot)
            }
            Edit::Hollow => {
                let seen = Seen { camera, viewport };
                let arrows = wall_arrows(self.hollower.as_ref()?, &self.bodies, seen, scale);
                let handles: Vec<_> = arrows.iter().filter_map(|(_, handle)| *handle).collect();
                let under = handle_under(&handles, cursor, scale)?;
                let (arrow, _) = arrows.iter().find(|(_, handle)| *handle == Some(under))?;
                Some(Held::Wall(*arrow))
            }
        }
    }

    /// Whether the pointer is in the hole being changed, or on whatever stayed in that.
    fn is_on_hole(&self, cursor: DVec2) -> bool {
        let Some(digging) = &self.digging else {
            return false;
        };
        let ray = self.navigator.camera().ray(cursor, self.viewport());
        let meshes = self.bodies.meshes();
        let under = body_under(ray, meshes);
        if digging.is_filled_by(under.and_then(|index| self.bodies.id(index))) {
            return true;
        }
        if self.is_on_hole_arrow(cursor) {
            return true;
        }
        let nearest = under.and_then(|index| meshes[index].nearest_to(ray));
        let grip = digging.grip_under(ray);
        grip.is_some_and(|grip| nearest.is_none_or(|nearest| grip <= nearest + IN_FRONT))
    }

    fn is_on_hole_arrow(&self, cursor: DVec2) -> bool {
        let arrow = self.digging.as_ref().and_then(|work| self.hole_arrow(work));
        handle_under(arrow.as_slice(), cursor, self.window.scale_factor()).is_some()
    }

    /// Lets what is being drawn know how large things on that side look, and whether Ctrl is down.
    fn look_at_drawing(&mut self) {
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let reach = PULL_REACH * self.window.scale_factor();
        let is_swapped = self.navigator.modifiers().control_key();
        let ray = camera.ray(self.navigator.cursor(), viewport);
        if let Some(drawn) = drawn_on(&mut self.digging) {
            let side = drawn.side();
            let at = side.met(ray).map_or_else(|| side.middle(), |(at, _)| at);
            let depth = camera.sight_to(side.place(at, 0.0)).length();
            let pixel = depth * millimetres_per_pixel_at_unit_depth(viewport);
            drawn.look(reach * pixel, is_swapped);
        }
    }

    /// Has the next side of an outline follow the pointer, unless that is on a panel or turns the view.
    fn aim_drawing(&mut self) {
        let cursor = self.navigator.cursor();
        let is_elsewhere = ui::owns_cursor(self.egui.egui_ctx(), cursor);
        if is_elsewhere || self.navigator.is_dragging() {
            return;
        }
        let ray = self.navigator.camera().ray(cursor, self.viewport());
        let (snap, unit) = (self.snap(), self.setup.sheet.unit);
        if let Some(drawn) = drawn_on(&mut self.digging) {
            drawn.aim(ray, snap, unit);
        }
    }

    /// The arrow to drag the last hole of a row by, or a shape into the side that it is on.
    fn hole_arrow(&self, work: &HoleWork) -> Option<Handle> {
        let camera = self.navigator.camera();
        let scale = self.window.scale_factor();
        handles::arrow_from(camera, self.viewport(), work.tip(camera.eye())?, scale)
    }

    /// What the pointer could take the row of the body at `index` by: the last one, the arrow beside that,
    /// or the mirror.
    fn row_under(&self, cursor: DVec2, index: usize) -> Option<Held> {
        use repeating::Hold::{Last, Mirror};
        let row = self.repeating.as_ref().filter(|row| row.makes_more())?;
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let scale = self.window.scale_factor();
        let arrow = row_arrow(row, Seen { camera, viewport }, scale);
        if let Some(arrow) = handle_under(arrow.as_slice(), cursor, scale) {
            return Some(Held::Row(Last, arrow.base));
        }
        let ray = camera.ray(cursor, viewport);
        let shown = row_shown(row, self.image.as_ref(), &self.bodies, index);
        let moved = Ray {
            origin: ray.origin - row.last(),
            ..ray
        };
        let last = shown.mesh.nearest_to(moved);
        let glass = shown.glass;
        let glass = glass.and_then(|(image, away)| image.glass.nearest_to(ray, away));
        let holds = [(Last, last), (Mirror, glass)].into_iter();
        let holds = holds.filter_map(|(hold, distance)| Some((hold, distance?)));
        let (hold, distance) = holds.min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        let meshes = self.bodies.meshes();
        let in_front = body_under(ray, meshes).and_then(|body| meshes[body].nearest_to(ray));
        let is_clear = in_front.is_none_or(|front| distance <= front + IN_FRONT);
        is_clear.then(|| Held::Row(hold, ray.at(distance)))
    }

    /// A drilled hole that the pointer is in, though nothing of the body may be under it there, and
    /// where on its side to look for that.
    fn bore_under(&self, cursor: DVec2) -> Option<HoleSpot> {
        let ray = self.navigator.camera().ray(cursor, self.viewport());
        let meshes = self.bodies.meshes();
        let covered = body_under(ray, meshes).and_then(|index| meshes[index].nearest_to(ray));
        let bores = meshes.iter().enumerate().flat_map(|(index, mesh)| {
            let bores = mesh
                .rounds
                .iter()
                .filter_map(move |round| round.entered_by(ray));
            bores.map(move |entered| (index, entered))
        });
        let (index, entered) = bores.min_by(|(_, a), (_, b)| a.distance.total_cmp(&b.distance))?;
        let is_clear = covered.is_none_or(|covered| entered.distance <= covered + IN_FRONT);
        let body = self.bodies.id(index).filter(|_| is_clear)?;
        Some(HoleSpot {
            body,
            at: entered.side,
            look: entered.look,
        })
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
        let unit = self.setup.sheet.unit;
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

    /// Rounds or bevels edges as far as to where the pointer is.
    fn drag_blend(&mut self) {
        let camera = self.navigator.camera();
        let ray = camera.ray(self.navigator.cursor(), self.viewport());
        let (snap, unit) = (self.snap(), self.setup.sheet.unit);
        if let Some((edging, borders)) = edging_on(&mut self.edging, &self.bodies) {
            edging.drag(borders, ray, snap, unit);
        }
    }

    /// Puts the edges back once they are not being rounded or bevelled any more.
    fn follow_edging(&mut self) {
        let edited = self.edited().filter(|edited| edited.edit == Edit::Blend);
        let body = edited.map(|edited| edited.body);
        let dropped = self.edging.take_if(|edging| Some(edging.body) != body);
        if let Some(edging) = dropped {
            restore(&mut self.bodies, &self.mover, &self.gpu.device, edging.body);
        }
    }

    /// The body being hollowed out, as it was with sharp edges.
    fn solid_mesh(&self) -> Option<&Mesh> {
        let index = self.bodies.index_of(self.hollower.as_ref()?.body)?;
        Some(self.bodies.as_made(index).before_blends())
    }

    /// The side of the body being hollowed out that the pointer is on, if nothing is in front of that.
    fn side_under(&self, cursor: DVec2) -> Option<u32> {
        let hollower = self.hollower.as_ref()?;
        let own = self.bodies.index_of(hollower.body)?;
        let meshes = self.bodies.meshes();
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let ray = camera.ray(cursor, viewport);
        let aim = self.aim(cursor, viewport);
        let solid = self.solid_mesh()?;
        let is_by_edge = |face| {
            let borders = solid.borders.iter().filter(|border| border.face == face);
            let mut pieces = borders.flat_map(Border::pieces);
            pieces.any(|ends| aim.is_by(camera, ends))
        };
        let (distance, face) = hollower.side_under(solid, &meshes[own], ray, is_by_edge)?;
        let others = meshes.iter().enumerate();
        let mut others = others.filter(|(index, _)| *index != own);
        let is_hidden = others.any(|(_, other)| {
            let other = other.nearest_to(ray);
            other.is_some_and(|other| other < distance)
        });
        (!is_hidden).then_some(face)
    }

    /// Makes a wall as thick as to where the pointer is.
    fn drag_wall(&mut self) {
        let camera = self.navigator.camera();
        let ray = camera.ray(self.navigator.cursor(), self.viewport());
        let (snap, unit) = (self.snap(), self.setup.sheet.unit);
        if let Some(hollower) = &mut self.hollower {
            hollower.drag(ray, snap, unit);
        }
    }

    /// Puts the body back once it is not being hollowed out any more, and finds out how far it can be
    /// whenever other sides are open.
    fn follow_hollowing(&mut self) {
        let edited = self.edited().filter(|edited| edited.edit == Edit::Hollow);
        let body = edited.map(|edited| edited.body);
        let dropped = self
            .hollower
            .take_if(|hollower| Some(hollower.body) != body);
        if let Some(hollower) = dropped {
            let device = &self.gpu.device;
            restore(&mut self.bodies, &self.mover, device, hollower.body);
        }
        if let Some(check) = self.hollower.as_mut().and_then(Hollower::follow) {
            self.kernel.send(check);
        }
    }

    /// Takes the hole in hand to where the pointer is.
    fn drag_hole(&mut self) {
        self.look_at_drawing();
        let camera = self.navigator.camera();
        let ray = camera.ray(self.navigator.cursor(), self.viewport());
        let (snap, unit) = (self.snap(), self.setup.sheet.unit);
        if let Some(digging) = &mut self.digging {
            digging.drag(ray, snap, unit);
        }
    }

    /// Takes the last copy to where the pointer takes the row, up against the one before it or as far
    /// as some other body if that is near.
    fn drag_row(&mut self) {
        let index = self.edited().map(|edited| edited.index);
        let (snap, unit) = (self.snap(), self.setup.sheet.unit);
        let (camera, viewport) = (self.navigator.camera(), self.viewport());
        let ray = camera.ray(self.navigator.cursor(), viewport);
        let Some((row, index)) = self.repeating.as_mut().zip(index) else {
            return;
        };
        let Some((last, at)) = row.aimed_at(ray) else {
            return;
        };
        let along = row.along().direction();
        let reach = PULL_REACH * self.window.scale_factor();
        let share = share_on_screen(camera, viewport, at, reach).filter(|_| snap.is_on);
        let pulled = share.and_then(|share| {
            let seen = Seen { camera, viewport };
            let shown = row_shown(row, self.image.as_ref(), &self.bodies, index);
            let shown = (shown.mesh, shown.contact);
            let around = surroundings_of(&self.bodies, index, shown, seen);
            let position = position_of(shown.0, shown.1);
            let wanted = position + along * last;
            let other = around.pull(wanted, &[along], &share);
            let other = other.map(|pulled| (pulled.to - position).dot(along));
            let places = [Some(row.closed(last)), other].into_iter().flatten();
            let places = places.map(|place| (share(along * (place - last)), place));
            let near = places.filter(|(share, _)| *share <= 1.0);
            near.min_by(|(a, _), (b, _)| a.total_cmp(b))
        });
        let last = pulled.map_or_else(|| row.in_steps(last, snap, unit), |(_, place)| place);
        row.put_last(last);
    }

    /// Gives up on a row once something else is being done.
    fn follow_repeating(&mut self) {
        let is_row = |edited: &Edited| matches!(edited.edit, Edit::Repeat | Edit::Mirror);
        let edited = self.edited().filter(is_row);
        let body = edited.map(|edited| edited.body);
        self.repeating.take_if(|row| Some(row.body()) != body);
    }

    /// Makes the row the way it is shown, and is done with it.
    fn keep_row(&mut self) {
        self.follow_repeating();
        let Some(row) = self.repeating.take() else {
            return;
        };
        self.selection.end_edit();
        if row.objection().is_none() {
            let copies = self.shapes.number(row.new_bodies());
            self.mover.forget_failure();
            self.kernel.send(row.command(copies));
            self.repeated = Some(row);
        }
    }

    /// Puts everything back once a hole is not being changed any more.
    fn follow_digging(&mut self) {
        let edited = self.edited().filter(|edited| edited.edit == Edit::Hole);
        let body = edited.map(|edited| edited.body);
        let dropped = self.digging.take_if(|digging| Some(digging.body()) != body);
        if dropped.is_some() {
            fill_in(
                &mut self.bodies,
                &self.mover,
                &self.gpu.device,
                &mut self.dug,
            );
        }
    }

    /// Has the kernel find out what the body selected would cut, while that may be of interest, and
    /// make the cut that was asked for once that is known to be possible.
    fn follow_cut(&mut self) {
        let is_wanted = self.is_cutting() || self.menu.is_open(self.egui.egui_ctx());
        let cutter = self.selection.get().filter(|_| is_wanted);
        if let Some(check) = self.carver.follow(cutter.map(|cutter| cutter.body)) {
            self.kernel.send(check);
        }
        if let Some(cut) = self.carver.cut() {
            self.selection.end_edit();
            self.kernel.send(cut);
            self.window.request_redraw();
        }
    }

    fn is_cutting(&self) -> bool {
        self.edited().is_some_and(|edited| edited.edit == Edit::Cut)
    }

    /// What there is to cut under the pointer, whether it is left out or not. The body that does the
    /// cutting is never in the way.
    fn bite_under(&self, cursor: DVec2) -> Option<&Bite> {
        let cutter = self.edited()?.index;
        let ray = self.navigator.camera().ray(cursor, self.viewport());
        let others = self.bodies.meshes().iter().enumerate();
        let others = others.filter(|(index, _)| *index != cutter);
        let hits = others.filter_map(|(index, mesh)| Some((index, mesh.nearest_to(ray)?)));
        let (index, distance) = hits.min_by(|(_, a), (_, b)| a.total_cmp(b))?;
        self.carver.under(self.bodies.id(index)?, ray, distance)
    }

    /// Has the kernel work out what is to be shown now, if only that can.
    fn follow_trials(&mut self) {
        let wanted = self.wanted_trial();
        if wanted.is_none() {
            self.clashes.clear();
        }
        if wanted.is_none() && self.digging.is_some() && !self.dug.is_empty() {
            // It is back to how it was.
            fill_in(
                &mut self.bodies,
                &self.mover,
                &self.gpu.device,
                &mut self.dug,
            );
            self.window.request_redraw();
        }
        if wanted.is_none() && self.trials.is_refused() {
            // The reason went with what was given up.
            self.mover.forget_failure();
            self.window.request_redraw();
        }
        if let Some(command) = self.trials.follow(wanted) {
            self.kernel.send(command);
        }
    }

    fn wanted_trial(&self) -> Option<Trial> {
        if let Some(edging) = &self.edging {
            let index = self.bodies.index_of(edging.body)?;
            let blending = edging.blending(edging.borders(self.bodies.as_made(index)))?;
            let which = edging.changes().cloned();
            return Some(Trial::Blend(edging.body, which, blending));
        }
        if let Some(hollower) = &self.hollower {
            return hollow_trial(hollower);
        }
        if let Some(work) = &self.digging {
            return hole_trial(work);
        }
        let (body, change) = self.mover.unsettled()?;
        let mesh = self.bodies.as_made(self.bodies.index_of(body)?);
        change
            .takes_kernel(mesh)
            .then_some(Trial::Change(body, change))
    }

    /// Shows what the kernel has worked out that an edit would come to, or says why it is not possible.
    fn show_tried(&mut self, made: Result<Box<Tried>, String>) {
        let Some(trial) = self.trials.hear(made.is_ok()) else {
            return;
        };
        let body = trial.body();
        match made {
            Ok(mut tried) => {
                self.mover.forget_failure();
                self.clashes = mem::take(&mut tried.clashes);
                let device = &self.gpu.device;
                let upload = |mesh: &Mesh| GpuMesh::upload(device, mesh);
                if matches!(trial, Trial::Hole(..)) {
                    let others = mem::take(&mut tried.others);
                    let mut left = mem::take(&mut self.dug);
                    self.dug = others.iter().map(|other| other.body).collect();
                    self.dug.push(body);
                    left.retain(|body| !self.dug.contains(body));
                    fill_in(&mut self.bodies, &self.mover, device, &mut left);
                    for Updated {
                        body,
                        mesh,
                        contact,
                    } in others
                    {
                        let tried = Tried {
                            mesh,
                            contact,
                            others: Vec::new(),
                            clashes: Vec::new(),
                        };
                        self.bodies.show_tried(body, Vec::new(), tried, upload);
                    }
                }
                self.bodies
                    .show_tried(body, trial.changes(), *tried, upload);
            }
            Err(reason) => {
                self.mover.refuse(body, &reason);
                self.clashes.clear();
                if drawn_on(&mut self.digging).is_some() {
                    // What was possible last is somewhere else.
                    fill_in(
                        &mut self.bodies,
                        &self.mover,
                        &self.gpu.device,
                        &mut self.dug,
                    );
                }
            }
        }
    }

    /// Keeps the edges as they are being rounded or bevelled, if that is possible, and is done with
    /// them.
    fn keep_blend(&mut self) {
        self.follow_edging();
        let trial = self.wanted_trial();
        let Some(edging) = self.edging.take() else {
            return;
        };
        self.selection.end_edit();
        let Some(trial) = trial.filter(|_| !edging.is_as_it_was()) else {
            restore(&mut self.bodies, &self.mover, &self.gpu.device, edging.body);
            return;
        };
        self.mover.expect_other(edging.body);
        if self.trials.is_shown(&trial) {
            self.bodies.accept(edging.body);
        }
        self.kernel.send(trial.command());
    }

    /// Keeps the body hollow as it is shown, if that is possible, and is done with it.
    fn keep_hollow(&mut self) {
        self.follow_hollowing();
        let trial = self.wanted_trial();
        let Some(hollower) = self.hollower.take() else {
            return;
        };
        self.selection.end_edit();
        let trial = trial.filter(|trial| !self.trials.has_refused(trial));
        let Some(trial) = trial else {
            let device = &self.gpu.device;
            restore(&mut self.bodies, &self.mover, device, hollower.body);
            return;
        };
        self.mover.expect_other(hollower.body);
        if self.trials.is_shown(&trial) {
            self.bodies.accept(hollower.body);
        }
        self.kernel.send(trial.command());
    }

    /// Keeps the hole the way it is being changed, if that is possible, and is done with it.
    fn keep_hole(&mut self) {
        self.follow_digging();
        let trial = self.wanted_trial();
        if self.digging.take().is_none() {
            return;
        }
        self.selection.end_edit();
        let trial = trial.filter(|trial| !self.trials.has_refused(trial));
        if let Some(Trial::Hole(_, command)) = &trial
            && let KernelCommand::CutWith(cut) = &**command
            && cut.adds_body()
        {
            // The body that it is on is put back as soon as there is another of what was drawn.
            self.drawn_out = Some(cut.cutter);
        } else if let Some(trial) = &trial
            && self.trials.is_shown(trial)
        {
            self.dug.drain(..).for_each(|body| self.bodies.accept(body));
        }
        match trial {
            Some(trial) => self.kernel.send(trial.command()),
            None => fill_in(
                &mut self.bodies,
                &self.mover,
                &self.gpu.device,
                &mut self.dug,
            ),
        }
    }

    /// Keeps whatever is being tried out on a body, and is done with it. A cut or a row is only made when
    /// that is asked for.
    fn keep_edit(&mut self) {
        self.keep_mitre();
        self.keep_blend();
        self.keep_hollow();
        self.keep_hole();
        if self.is_cutting() || self.repeating.take().is_some() {
            self.selection.end_edit();
        }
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
        if self.edging.as_ref().is_some_and(Edging::is_held) {
            self.drag_blend();
        }
        if self.hollower.as_ref().is_some_and(|it| it.held().is_some()) {
            self.drag_wall();
        }
        if self.digging.as_ref().is_some_and(HoleWork::is_held) {
            self.drag_hole();
        }
        if self.repeating.as_ref().is_some_and(Repeating::is_held) {
            self.drag_row();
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
        let around = index.map(|index| {
            let shown = self.bodies.shown(index);
            surroundings_of(&self.bodies, index, shown, seen)
        });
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
            ..Aids::steps(snap, self.setup.sheet.unit)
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
        if let Some(edging) = &mut self.edging {
            edging.let_go(put_back);
        }
        if let Some(hollower) = &mut self.hollower {
            hollower.let_go(put_back);
        }
        if let Some(digging) = &mut self.digging {
            digging.let_go(put_back);
        }
        if let Some(row) = &mut self.repeating {
            row.let_go(put_back);
        }
        let Some(&Carried { body, .. }) = self.mover.carried() else {
            return;
        };
        if !put_back && let Some(change) = self.trials.fallback(body) {
            // The pointer went on to where there was no room any more.
            self.mover.settle_for(change);
        }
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
        self.follow_edging();
        self.follow_hollowing();
        self.follow_digging();
        self.follow_repeating();
        self.look_at_drawing();
        self.aim_drawing();
        let ctx = self.egui.egui_ctx().clone();
        self.update_focus(&ctx, size.as_dvec2());

        let input = self.egui.take_egui_input(&self.window);
        let summary = self.stats.summary();
        let camera = self.navigator.camera();
        let followed = visible_plane(camera);
        let workspace_before = self.setup.sheet;
        let mid_edit = self.panel.is_editing();
        let was_locked = camera.is_floor_locked();
        self.tools.stay_above_floor = was_locked;
        self.tools.show_heights = self.setup.show_heights;
        let cursor = (!self.navigator.is_dragging()).then(|| self.navigator.cursor());
        let mut sheet = Sheet {
            workspace: self.setup.sheet,
            plane: followed,
        };
        let mut pointing = Pointing::Elsewhere;
        let mut chosen_view = None;
        let mut faced = None;
        let mut covered = 0.0;
        let mut delete = false;
        let mut asked = Vec::new();
        let (mut listed, mut part, mut on_object) = (None, None, None);
        let mut chosen = None;
        let (mut is_edit_done, mut is_row_done) = (false, false);
        let (mut on_project, mut preferred, mut reply) = (None, None, None);
        let mut on_materials = material_panel::Shown::default();
        let material_subject = MaterialPanel::is_open(&ctx).then(|| self.material_subject());
        let material_subject = material_subject.flatten();
        let notice = self.project.notice().or_else(|| self.export.notice());
        let message = self.export.message(Instant::now());
        let exports = project_menu::Exports {
            selected: self.selection.all().len(),
            all: self.bodies.meshes().len(),
            is_busy: self.export.is_busy(),
        };
        let mut is_to_save = false;
        let recent = self.recent.others(self.project.path());
        let is_unsaved = self
            .project
            .is_unsaved(now(&self.past, &self.setup, &self.kernel));
        let is_carrying = self.navigator.is_carrying();
        let mut cut_from = Vec::new();
        self.support.follow(&self.bodies);
        let pointed_out = cursor.and_then(|cursor| self.body_pointed_at(&ctx, cursor));
        // Of what has its sizes shown, or else of something too small for those from here.
        let near = self.focus.or(pointed_out);
        let told = self
            .selection
            .told(near.filter(|_| self.setup.show_heights));
        let quiet = self.support.quiet(&self.bodies, &self.setup.sheet, told);
        let hovered = cursor
            .filter(|&cursor| ui::is_over_viewport(&ctx, cursor))
            .and_then(|cursor| self.handle_at(cursor));
        let is_on_arrow = hovered.is_some() && self.is_on_hole_arrow(self.navigator.cursor());
        let is_stepping = self.snap().is_on;
        let is_on_sliding = cursor.is_some_and(|cursor| self.is_on_sliding(cursor));
        // Whatever a body is dragged by is in front of what is behind it.
        let cursor = cursor.filter(|_| hovered.is_none());
        let mut output = ctx.run_pass(input, |ctx| {
            if self.navigator.is_dragging() {
                self.menu.close(ctx);
            }
            shortcuts::show(ctx);
            let shown = preferences_page::Shown {
                projects_folder: self.preferences.projects_folder(),
                remark: self.preferences.remark(),
            };
            preferred = preferences_page::show(ctx, shown);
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
            let held = self.edging.as_mut().filter(|edging| edging.is_held());
            if let Some(edging) = held.filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                edging.let_go(true);
            }
            let held = self.hollower.as_mut().filter(|it| it.held().is_some());
            if let Some(hollower) = held.filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                hollower.let_go(true);
            }
            let held = self.digging.as_mut().filter(|digging| digging.is_held());
            if let Some(digging) = held.filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                digging.let_go(true);
            }
            let held = self.repeating.as_mut().filter(|row| row.is_held());
            if let Some(row) = held.filter(|_| is_carrying)
                && ui::take_escape(ctx)
            {
                row.let_go(true);
            }
            let escape_is_free = !self.was_typing && !egui::Popup::is_any_open(ctx);
            if escape_is_free && self.tools.shape.is_some() && ui::take_escape(ctx) {
                self.tools.shape = None;
            }
            // First, so that everything else shows the unit and size just chosen.
            self.panel
                .show(ctx, &mut self.setup.sheet, self.bodies.contacts());
            let unit = self.setup.sheet.unit;
            let project = project_menu::Shown {
                name: &self.project.name(),
                path: self.project.path(),
                is_unsaved,
                recent: &recent,
                exports,
            };
            let menu;
            (menu, on_project) = project_menu::show(ctx, project);
            let is_told_in_list =
                self.tools.show_cut_list && self.export.format() == Format::CutList;
            if let Some((words, left)) = &message {
                if let Some(left) = left {
                    ctx.request_repaint_after(*left);
                }
                if !is_told_in_list {
                    project_menu::tell(ctx, menu, words);
                }
            }
            let bar = toolbar::show(ctx, &mut self.tools, &self.past, followed, unit);
            self.setup.show_heights = self.tools.show_heights;
            asked = bar.asked;
            let bar = bar.rect;
            let is_measuring = self.panel.show_stats;
            let corner = if is_measuring {
                stats_readout::show(ctx, summary, menu)
            } else {
                menu
            };
            let viewport = size.as_dvec2();
            sheet = Sheet {
                workspace: self.setup.sheet,
                plane: self.tools.locked_plane.unwrap_or(followed),
            };
            let mut strip = bar;
            if let Some(kind) = self.tools.shape {
                let before = self.shapes.sizes(&self.setup.sheet);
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
                if let Some(edging) = self.edging.take() {
                    restore(&mut self.bodies, &self.mover, device, edging.body);
                }
                if let Some(hollower) = self.hollower.take() {
                    restore(&mut self.bodies, &self.mover, device, hollower.body);
                }
                self.repeating = None;
                self.digging = None;
                fill_in(&mut self.bodies, &self.mover, device, &mut self.dug);
            }
            let edited = Edited::find(&self.selection, &self.tools, &self.bodies);
            let is_cutting = edited.is_some_and(|edited| edited.edit == Edit::Cut);
            let is_digging = edited.is_some_and(|edited| edited.edit == Edit::Hole);
            // What is done to the object as a whole, with handles and where it touches others.
            let is_repeating =
                edited.is_some_and(|edited| matches!(edited.edit, Edit::Repeat | Edit::Mirror));
            let is_hollowing = edited.is_some_and(|edited| edited.edit == Edit::Hollow);
            let handled =
                edited.filter(|_| !is_cutting && !is_digging && !is_repeating && !is_hollowing);
            if let Some(Edited { body, .. }) = edited.filter(|_| is_cutting) {
                let shown = cutting_with(&self.carver, body, &self.past.names);
                let (space, entered) = cut_strip::show(ctx, bar, &shown, unit);
                strip = space;
                if let Some(keeps) = entered.keeps {
                    self.carver.set_keeps(keeps);
                }
                if let Some(clearance) = entered.clearance {
                    self.carver.set_clearance(clearance);
                }
                if entered.is_done {
                    self.carver.ask();
                }
                if entered.is_cancelled {
                    self.selection.end_edit();
                }
            } else if let Some((Edited { body, index, .. }, hollower)) =
                edited.filter(|_| is_hollowing).zip(self.hollower.as_mut())
            {
                let mesh = self.bodies.as_made(index).before_blends();
                let trial = hollow_trial(hollower);
                let is_refused = trial.is_some_and(|trial| self.trials.has_refused(&trial));
                let refused = self.mover.failure(body).filter(|_| is_refused);
                let inside = self.bodies.meshes()[index].inside;
                let shown = hollowed_out(hollower, mesh, inside, refused);
                let enter = &mut self.enter_sizes;
                let (space, entered) = hollow_strip::show(ctx, bar, &shown, unit, enter);
                strip = space;
                let typed = [
                    (Thickness::Walls, entered.walls),
                    (Thickness::Bottom, entered.bottom),
                ];
                let mut is_as_asked = true;
                for (of, thickness) in typed {
                    if let Some(thickness) = thickness {
                        is_as_asked &= hollower.set(of, thickness);
                    }
                }
                if entered.toggles_bottom {
                    hollower.toggle_bottom(mesh);
                }
                // Whoever typed something else should see what it came to first.
                is_edit_done = entered.is_done && is_as_asked;
                if entered.is_cancelled {
                    self.selection.end_edit();
                }
            } else if let Some((body, work)) = work_on(edited, &mut self.digging) {
                let trial = hole_trial(work);
                let is_refused = trial.is_some_and(|trial| self.trials.has_refused(&trial));
                let refused = (self.mover.failure(body), !is_refused);
                let clash = clash_told(&self.clashes, body, &self.past.names);
                let enter = &mut self.enter_sizes;
                match work {
                    HoleWork::Repeating(drilling) => {
                        let shown = repeat_strip::Shown {
                            clash,
                            ..drilled_on(drilling, &self.past.names, refused)
                        };
                        let (space, entered) = repeat_strip::show(ctx, bar, &shown, unit, enter);
                        strip = space;
                        if let Some(takes_all) = entered.takes_all {
                            drilling.set_takes_all(takes_all, unit);
                        }
                        if let Some(along) = entered.along {
                            drilling.set_along(along);
                        }
                        entered.lay_out(drilling.row_mut());
                        is_edit_done = entered.is_done;
                        if entered.is_cancelled {
                            self.selection.end_edit();
                        }
                    }
                    HoleWork::Drawing(drawn) => {
                        let scale = f64::from(ctx.pixels_per_point());
                        let arrow = drawn.tip();
                        let arrow =
                            arrow.and_then(|tip| handles::arrow_from(camera, viewport, tip, scale));
                        let shown = draw_strip::Shown {
                            has_arrow: arrow.is_some(),
                            clash,
                            ..drawn_in(drawn, &self.past.names, refused)
                        };
                        let (space, entered) = draw_strip::show(ctx, bar, &shown, unit, enter);
                        strip = space;
                        is_edit_done = entered.draw(drawn);
                        if drawn.changed().is_none() {
                            self.manner = drawn.manner();
                        }
                        faced = entered.looks_straight.then(|| drawn.facing());
                        if entered.is_cancelled {
                            self.selection.end_edit();
                        }
                    }
                    HoleWork::Changing(digging) => {
                        let shown = dug_out(digging, &self.past.names, refused);
                        let (space, entered) = hole_strip::show(ctx, bar, &shown, unit, enter);
                        strip = space;
                        if let Some((number, length)) = entered.typed {
                            digging.set(number, length);
                        }
                        if let Some(polygon) = entered.polygon {
                            digging.set_polygon(polygon);
                        }
                        is_edit_done = entered.is_done;
                        if entered.is_cancelled {
                            self.selection.end_edit();
                        }
                    }
                }
            } else if let Some(row) = self
                .repeating
                .as_mut()
                .filter(|row| is_repeating && row.is_mirrored())
            {
                let shown = mirrored(row, &self.past.names);
                let enter = &mut self.enter_sizes;
                let (space, entered) = mirror_strip::show(ctx, bar, &shown, unit, enter);
                strip = space;
                if let Some(makes_copy) = entered.makes_copy {
                    row.set_makes_more(makes_copy);
                }
                if let Some(between) = entered.between {
                    row.set_gap(between);
                }
                if let Some(overall) = entered.overall {
                    row.set_overall(overall);
                }
                is_row_done = entered.is_done;
                if entered.is_cancelled {
                    self.selection.end_edit();
                }
            } else if let Some(row) = self.repeating.as_mut().filter(|_| is_repeating) {
                let shown = lined_up(row, &self.past.names);
                let enter = &mut self.enter_sizes;
                let (space, entered) = repeat_strip::show(ctx, bar, &shown, unit, enter);
                strip = space;
                if let Some(along) = entered.along {
                    row.set_along(along);
                }
                entered.lay_out(row);
                is_row_done = entered.is_done;
                if entered.is_cancelled {
                    self.selection.end_edit();
                }
            } else if let Some(Edited { body, index, edit }) = edited {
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
                    blends: self.edging.as_ref().map(|edging| {
                        let borders = edging.borders(self.bodies.as_made(index));
                        Blends {
                            blend: edging.blend(),
                            size: edging.size(),
                            count: edging.edges(borders).len(),
                            most: edging.most(borders),
                        }
                    }),
                };
                let objection = self.mitring.and_then(|it| it.objection(&sizes.own));
                let objection = objection.or_else(|| {
                    let edging = self.edging.as_ref()?;
                    edging.objection(edging.borders(self.bodies.as_made(index)), unit)
                });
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
                    Some(Entry::Done) => {
                        if !self.navigator.is_gripping() {
                            self.selection.end_edit();
                        }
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
                        is_edit_done = entered.is_done && objection.is_none();
                        None
                    }
                    Some(Entry::Blend(entered)) => {
                        if let Some((edging, borders)) = edging_on(&mut self.edging, &self.bodies) {
                            if let Some(blend) = entered.blend {
                                edging.set_blend(borders, blend);
                            }
                            if let Some(size) = entered.size {
                                edging.set_size(size);
                            }
                            // One that is not possible stays, with the reason, to be put right.
                            let is_possible = edging.blending(borders).is_some()
                                && self.mover.failure(body).is_none();
                            is_edit_done = entered.is_done && is_possible;
                        }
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
                let cutter = self.selection.get().map(|selected| selected.body);
                let overlapped = cutter.map(|_| overlapped_by(&self.carver, &self.past.names));
                let overlap = match overlapped.as_deref() {
                    _ if self.carver.is_unsure() => Overlap::Unsure,
                    None | Some([]) if self.carver.refused().is_some() => Overlap::Unknown,
                    None | Some([]) => Overlap::Nothing,
                    Some(names) => Overlap::With(names),
                };
                let hole = self.finder.found();
                let within = hole.map(|hole| {
                    hole.map(|hole| {
                        let name = hole_in(hole, &self.past.names);
                        (name, 1 + hole.row.len(), hole.feature(), hole.others.len())
                    })
                });
                let hollow = match &within {
                    _ if self.finder.is_unsure() => Hollow::Unsure,
                    Err(fixed) => Hollow::Fixed(fixed),
                    Ok(None) => Hollow::NoHole,
                    Ok(Some((_, _, Feature::Piece, copies))) => Hollow::Piece(*copies),
                    Ok(Some((name, together, Feature::Raised, _))) => Hollow::On(name, *together),
                    Ok(Some((name, together, Feature::Hole, _))) => Hollow::In(name, *together),
                };
                chosen = chosen.or(self.menu.show(ctx, target, overlap, hollow, unit));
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
            if can_copy && ui::is_pressed(ctx, egui::Key::F2) {
                chosen = Some(Choice::Rename);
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
                let sizes = self.shapes.sizes(&self.setup.sheet);
                Placed::new(kind, sizes, sheet.plane, point, camera.eye())
            });
            let placed = placed.or(self.shapes.awaited());
            if self.preview.as_ref().map(|preview| preview.placed) != placed {
                self.preview = placed.and_then(|placed| Preview::new(&self.gpu.device, placed));
            }
            if let Some(preview) = &self.preview {
                let found = joins_of((&preview.mesh, &preview.contact), None, &self.bodies);
                joins = found.flat_map(|(_, joins)| joins).collect();
            } else if let Some(Edited { index, .. }) = handled {
                let shown = self.bodies.shown(index);
                let found: Vec<_> = joins_of(shown, Some(index), &self.bodies).collect();
                let moving = self.mover.carried().filter(|_| is_carrying);
                let ways = moving.map_or_else(Vec::new, Carried::ways);
                if !ways.is_empty() {
                    let seen = Seen { camera, viewport };
                    let around = surroundings_of(&self.bodies, index, shown, seen);
                    let name = |body| name_in_line(&self.past.names, body);
                    let met;
                    (met, in_line_with) = met::gather(&found, around.in_line(&ways), |other| {
                        name(self.bodies.id(other))
                    });
                    let landed = moving.and_then(|moving| moving.anchor.zip(moving.landed));
                    notes.extend(landed.map(|(anchor, Goal { body, mark })| {
                        met::landing(anchor.kind, mark.kind, &name(Some(body)))
                    }));
                    notes.extend(met::describe(&met));
                }
                joins = found.into_iter().flat_map(|(_, joins)| joins).collect();
            } else if let Some(row) = self.repeating.as_ref().filter(|row| row.is_held())
                && let Some(Edited { index, .. }) = edited
            {
                let shown = row_shown(row, self.image.as_ref(), &self.bodies, index);
                let last = Change::Move(row.last()).apply(shown.mesh, shown.contact);
                if let Some((mesh, contact)) = &last {
                    let (last, seen) = ((mesh, contact), Seen { camera, viewport });
                    let found: Vec<_> = joins_of(last, Some(index), &self.bodies).collect();
                    let around = surroundings_of(&self.bodies, index, last, seen);
                    let in_line = around.in_line(&[row.along().direction()]);
                    let met;
                    (met, in_line_with) = met::gather(&found, in_line, |other| {
                        name_in_line(&self.past.names, self.bodies.id(other))
                    });
                    notes.extend(met::describe(&met));
                    joins = found.into_iter().flat_map(|(_, joins)| joins).collect();
                }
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
            chosen_view = compass::show(ctx, status, &mut self.setup.sheet.grid);
            sheet.workspace = self.setup.sheet;
            let screen = ctx.content_rect();
            covered = f64::from((screen.bottom() - bar.top()) * ctx.pixels_per_point());
            let room = screen.with_max_y(strip.top());
            let list = self.tools.show_history.then(|| {
                let room = history_list::room(screen, corner, [bar, strip]);
                history_list::show(ctx, &self.past, unit, room)
            });
            if let Some(list) = &list {
                listed = list.pointed_at;
                asked.extend(list.asked.clone());
            }
            let compass = ctx.memory(|memory| memory.area_rect(compass::compass_id()));
            let compass = compass.filter(|_| self.tools.show_objects);
            let objects = compass.map(|compass| {
                let room = object_list::room(screen, compass, [bar, strip]);
                let bodies: Vec<_> = self.bodies.in_order_made().collect();
                let selected = self.selection.all().iter().map(|selected| selected.body);
                let selected: Vec<_> = selected.collect();
                let objects = Objects {
                    bodies: &bodies,
                    names: &self.past.names,
                    merged: &self.past.merged,
                    selected: &selected,
                };
                let details = |body| details_of(&self.bodies, body);
                object_list::show(ctx, objects, details, &self.swatches, unit, room)
            });
            let compass = ctx.memory(|memory| memory.area_rect(compass::compass_id()));
            let compass = compass.filter(|_| self.tools.show_cut_list);
            if self.tools.show_cut_list || self.export.is_waiting() {
                let (list, cuts) = (&mut self.cut_list, &self.setup.cuts);
                follow_with(list, cuts, &self.bodies, &self.selection, &self.past);
                let is_there = list.is_up_to_date() && !self.kernel.is_busy();
                if self.export.is_waiting() && is_there {
                    self.export.go_on();
                    is_to_save = true;
                }
            }
            let cutting = compass.map(|compass| {
                let beside = list.as_ref().map_or(menu, |list| list.area);
                let room = cut_list::room(screen, compass, [bar, strip], beside);
                let (list, cuts) = (&mut self.cut_list, &mut self.setup.cuts);
                let message = message.as_ref().filter(|_| is_told_in_list);
                let message = message.map(|(message, _)| message.as_str());
                cut_list::show(ctx, list, cuts, pointed_out, unit, room, message)
            });
            if let Some(cutting) = &cutting {
                cut_from.clone_from(&cutting.pointed_at);
                if cutting.is_to_save {
                    // From the next frame on, the list has whatever was just typed.
                    self.export.ask(Format::CutList);
                    ctx.request_repaint();
                }
            }
            if let Some(objects) = &objects {
                listed = objects.pointed_at.or(listed);
                part = objects.part;
                on_object = objects.asked.clone();
            }
            let focus = self.focus.and_then(|body| self.bodies.index_of(body));
            // They would be in the way of the rings, and turning changes none of them.
            let is_turning = edited.is_some_and(|edited| edited.edit == Edit::Rotate);
            // Those along an edge would cover that and what is becoming of it.
            let is_blending = edited.is_some_and(|edited| edited.edit == Edit::Blend);
            let is_about_edge = is_blending || self.menu.edge(ctx).is_some();
            // Those of the cutter would cover the lines that show what goes.
            let is_in_the_way = is_turning
                || is_about_edge
                || is_cutting
                || is_digging
                || is_repeating
                || is_hollowing;
            let shows_sizes = self.tools.show_sizes && !is_in_the_way;
            let sized = focus.filter(|_| shows_sizes);
            // How high it comes to be is what matters most of a shape while that is being pulled out.
            let drawn = self.digging.as_ref().filter(|_| is_digging);
            let grown_on = drawn.filter(|work| work.is_pulled_out());
            let grown_on = grown_on.and_then(|work| self.bodies.index_of(work.body()));
            let told = told.filter(|_| is_turning || !is_in_the_way);
            let told = told.and_then(|body| self.bodies.index_of(body));
            let told = told.or(grown_on);
            let seen = Seen { camera, viewport };
            let carried = self.mover.carried().filter(|_| is_carrying).copied();
            // The pointer may have gone on to where there is no room any more.
            let carried = carried.map(|mut carried| {
                if let Some(change) = self.trials.fallback(carried.body) {
                    carried.change = change;
                }
                carried
            });
            let carried = carried.as_ref();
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
            let edging = self.edging.as_ref();
            let dot = edging.and_then(|edging| dot_of(edging, &self.bodies));
            let dot_at = dot.and_then(|dot| seen.place(dot, ctx.pixels_per_point()));
            space.taken.extend(dot_at.map(edge_marks::space));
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
            let blended = self.edging.as_ref();
            let blended = blended.filter(|edging| is_carrying && edging.is_held());
            let label = label.or(blended.zip(dot_at).map(|(edging, at)| {
                edge_marks::label(ctx, at, (edging.blend(), edging.size()), unit, room)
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
            let mut sizes = sized.or(told).map_or_else(SizeLabels::default, |body| {
                SizeLabels::place(
                    ctx,
                    camera,
                    viewport,
                    self.bodies.meshes(),
                    Measured {
                        body,
                        has_sizes: sized.is_some(),
                        has_heights: told == Some(body),
                    },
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
            sizes.taken.extend(objects.map(|objects| objects.area));
            sizes.taken.extend(cutting.map(|cutting| cutting.area));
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
            if let Some(Edited { index, edit, .. }) = handled {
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
                } else if edit == Edit::Blend {
                    if let Some(dot) = dot {
                        let is_lit = blended.is_some() || matches!(hovered, Some(Held::BlendDot));
                        edge_marks::show(ctx, seen, dot, is_lit);
                    }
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
                let is_dragging_dot = blended.is_some();
                if carried.is_some() || is_dragging_pivot || held.is_some() || is_dragging_dot {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() || is_on_sliding {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            }
            if is_cutting {
                let gone = self.carver.wanted().flat_map(|bite| &bite.outline);
                cut_outline::show(ctx, camera, viewport, gone);
            }
            if let Some(hollower) = &self.hollower
                && let Some(Edited { index, .. }) = edited.filter(|_| is_hollowing)
            {
                let lit = match hovered {
                    Some(Held::Wall(arrow)) => Some(arrow.of),
                    _ => None,
                };
                let lit = hollower.held().or(lit);
                let mesh = self.bodies.as_made(index).before_blends();
                let arrows =
                    wall_arrows(hollower, &self.bodies, seen, ctx.pixels_per_point().into())
                        .into_iter();
                let marks = arrows.map(|(arrow, handle)| {
                    let thickness = hollower.thickness(arrow.of);
                    let name = match arrow.of {
                        Thickness::Walls => "Walls",
                        Thickness::Bottom => hollower.bottom_name(mesh),
                    };
                    hollow_marks::Mark {
                        at: arrow.from + arrow.inwards * thickness,
                        arrow: handle,
                        words: format!("{name} {}", unit.describe(thickness)),
                        is_lit: lit == Some(arrow.of),
                    }
                });
                let marks: Vec<_> = marks.collect();
                let bounds = self.bodies.contacts()[index].bounds;
                taken.extend(hollow_marks::show(ctx, seen, &marks, bounds, room));
                if hollower.held().is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            }
            if let Some(work) = &self.digging {
                clash_marks::show(ctx, seen, &self.clashes);
                cut_outline::show_holes(ctx, camera, viewport, &work.outline(camera.eye()));
                let scale = f64::from(ctx.pixels_per_point());
                let tip = work.tip(camera.eye());
                let arrow = tip.and_then(|tip| handles::arrow_from(camera, viewport, tip, scale));
                let is_lit = match work {
                    HoleWork::Drawing(drawn) => is_on_arrow || drawn.is_pulling(),
                    _ => work.is_held() || hovered.is_some(),
                };
                let lit = arrow.filter(|_| is_lit);
                let lit = lit.map(|arrow| arrow.axis);
                taken.extend(move_arrows::show(ctx, arrow.as_slice(), lit, None));
                let beside = tip.map_or(0.0, |(tip, ..)| {
                    ROW_LINE_GAP
                        * scale
                        * camera.sight_to(tip).length()
                        * millimetres_per_pixel_at_unit_depth(viewport)
                });
                let mut labels = Vec::new();
                if let HoleWork::Drawing(drawn) = work {
                    let ray = camera.ray(self.navigator.cursor(), viewport);
                    let is_free = hovered.is_some() && !work.is_held() && !is_on_arrow;
                    let touched = drawn.touched(ray).filter(|_| is_free);
                    let lit = touched.map_or_else(Vec::new, |touch| drawn.lit(touch));
                    let marks = drawn.marks();
                    labels = trace_marks::show(ctx, seen, &marks, &lit, unit, room);
                }
                let measures = work.measures(camera.eye(), beside);
                labels.extend(measure_lines::show(
                    ctx,
                    seen,
                    &measures,
                    unit,
                    (room, &labels),
                ));
                taken.extend(labels);
                if work.is_held() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() {
                    let touched = drawing_touched(work, seen, self.navigator.cursor());
                    let touched = touched.filter(|_| !is_on_arrow);
                    ctx.set_cursor_icon(touched.unwrap_or(egui::CursorIcon::Grab));
                }
            }
            if let Some(row) = self.repeating.as_ref().filter(|_| is_repeating) {
                let scale = f64::from(ctx.pixels_per_point());
                let [near, far] = row.end().2;
                let depth = camera.sight_to(near.midpoint(far)).length();
                let beside =
                    ROW_LINE_GAP * scale * depth * millimetres_per_pixel_at_unit_depth(viewport);
                let arrow = row_arrow(row, seen, scale).filter(|_| row.makes_more());
                let hovered_by = match hovered {
                    Some(Held::Row(by, _)) => Some(by),
                    _ => None,
                };
                let is_lit = row.held_by().or(hovered_by) == Some(repeating::Hold::Last);
                let lit = arrow.filter(|_| is_lit).map(|arrow| arrow.axis);
                taken.extend(move_arrows::show(ctx, arrow.as_slice(), lit, None));
                let measures = row.measures(camera.eye(), beside);
                taken.extend(measure_lines::show(ctx, seen, &measures, unit, (room, &[])));
                if let Some(arrow) = arrow.filter(|_| !notes.is_empty()) {
                    taken.push(move_arrows::show_notes(ctx, &arrow, &notes, room));
                }
                if row.is_held() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
                } else if hovered.is_some() {
                    ctx.set_cursor_icon(egui::CursorIcon::Grab);
                }
            }
            if let Some(preview) = &self.preview {
                taken = floor_tags::show(
                    ctx,
                    camera,
                    viewport,
                    slice::from_ref(&preview.mesh),
                    (slice::from_ref(&preview.contact), &[false]),
                    &self.setup.sheet,
                    Space { room, taken },
                );
            }
            floor_tags::show(
                ctx,
                camera,
                viewport,
                self.bodies.meshes(),
                (self.bodies.contacts(), &quiet),
                &self.setup.sheet,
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
        if is_edit_done && !self.navigator.is_gripping() {
            self.keep_edit();
            self.window.request_redraw();
        }
        if is_row_done && !self.navigator.is_gripping() {
            self.keep_row();
            self.window.request_redraw();
        }
        self.see_to_materials(on_materials);
        if let Some((body, ask)) = on_object.filter(|_| !self.navigator.is_gripping()) {
            self.see_to_object(&ctx, body, ask);
        }
        if let Some(choice) = chosen {
            self.choose(choice);
        }
        if let Some(reply) = reply {
            self.reply(reply);
        }
        if is_to_save {
            self.save_cut_list();
            self.cut_list.scope = self.scope_before.take().unwrap_or(self.cut_list.scope);
        }
        // A name just typed comes before whatever had to wait for that, which does not go on if the
        // name cannot be: nobody would see why.
        let put_off = self.put_off.take();
        let is_rename = matches!(&on_project, Some(project_menu::Ask::Wish(Wish::Rename(_))));
        if let Some(ask) = on_project {
            self.grant(ask);
        }
        if let Some(ask) = put_off.filter(|_| !(is_rename && self.project.has_failed())) {
            self.grant(ask);
        }
        if let Some(asked) = preferred {
            self.prefer(asked);
        }
        self.follow_trials();
        self.follow_cut();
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
        self.navigator.set_workspace(self.setup.sheet);
        if let Some(view) = chosen_view {
            self.navigator.show(view, self.bodies.meshes());
        }
        if let Some((ways, middle)) = faced {
            self.navigator.face(ways, middle);
            self.window.request_redraw();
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
            self.setup.sheet,
            self.tools.locked_plane,
            &with_preview(
                &without_marks(self.bodies.contacts(), &quiet),
                self.preview.as_ref(),
            ),
        );
        // The colour of what is selected would hide what it is made of. Its edges still stand out.
        let part = part
            .and_then(|part| self.outline_of(part))
            .map(<[_]>::to_vec);
        let part = part.or_else(|| (!cut_from.is_empty()).then(|| self.outlines_of(&cut_from)));
        // One part of it could not be told from the rest either.
        let is_tinted = !MaterialPanel::is_open(&ctx) && part.is_none();
        let selected = if let Some(edging) = &self.edging {
            self.new_faces(edging).into_iter().collect()
        } else if is_tinted && self.digging.is_none() && self.hollower.is_none() {
            self.selected_parts()
        } else {
            Vec::new()
        };
        let cursor = cursor.filter(|&cursor| ui::is_over_viewport(&ctx, cursor));
        if let Some(outline) = part {
            guides.light(camera, size.as_dvec2(), outline.into_iter());
        } else {
            self.light_edges(&mut guides, cursor, listed, size.as_dvec2());
        }
        let row = self.repeating.as_ref().or(self.repeated.as_ref());
        let row = row.and_then(|row| {
            let index = self.bodies.index_of(row.body())?;
            let shown = row_shown(row, self.image.as_ref(), &self.bodies, index);
            // What is flipped over is not there any more, but for its edges.
            Some((shown, (!row.makes_more()).then_some(index)))
        });
        let flipped = row.as_ref().and_then(|(_, flipped)| *flipped);
        let new = self.preview.iter().map(|preview| Ghost {
            mesh: &preview.upload,
            kind: GhostKind::New,
            places: &[DVec3::ZERO],
        });
        let copies = row.iter().map(|(shown, _)| Ghost {
            mesh: shown.upload,
            kind: GhostKind::Copy,
            places: &shown.places,
        });
        let mirrors = row.iter().filter_map(|(shown, _)| shown.glass.as_ref());
        let mirrors = mirrors.map(|(image, away)| Ghost {
            mesh: &image.glass_upload,
            kind: GhostKind::Mirror,
            places: slice::from_ref(away),
        });
        let ghosts: Vec<_> = new.chain(copies).chain(mirrors).collect();
        let cutter = self.edited().filter(|_| self.is_cutting());
        self.scene.draw(
            &self.gpu.queue,
            &mut encoder,
            &self.targets,
            &scene_view,
            &Scene {
                bodies: self.bodies.uploads(),
                selected: &selected,
                // Its faces would cover the lines that show what goes.
                only_edges: cutter.map(|it| it.index).or(flipped),
                ghosts: &ghosts,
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
        if self.edging.is_some() && self.tools.shape.is_none() {
            // A near miss must not cost all the edges chosen so far.
            let edge = self.edge_under(click.cursor).and_then(|(index, edge)| {
                let edge = blends::ref_to(&self.bodies.as_made(index).borders, edge)?;
                Some((edge, self.point_at(click.cursor, index)))
            });
            if let Some(((edging, borders), (edge, near))) =
                edging_on(&mut self.edging, &self.bodies).zip(edge)
            {
                edging.toggle(borders, edge, near);
                // The size is what comes next.
                self.enter_sizes = true;
                if edging.edges(borders).is_empty() {
                    let body = edging.body;
                    restore(&mut self.bodies, &self.mover, &self.gpu.device, body);
                }
            }
            return;
        }
        if self.hollower.is_some() && self.tools.shape.is_none() {
            let face = self.side_under(click.cursor);
            if let Some((hollower, face)) = self.hollower.as_mut().zip(face)
                && let Some(index) = self.bodies.index_of(hollower.body)
            {
                hollower.toggle(self.bodies.as_made(index).before_blends(), face);
                self.window.request_redraw();
            }
            // A near miss must not end it.
            return;
        }
        let is_strip_open = self.digging.is_some() || self.repeating.is_some();
        if is_strip_open && self.tools.shape.is_none() {
            // Nor must a click beside it lose what was done to a hole, or a row.
            let ray = camera.ray(click.cursor, self.viewport());
            if let Some(drawn) = drawn_on(&mut self.digging) {
                drawn.toggle(ray);
            }
            return;
        }
        if self.is_cutting() {
            // A near miss must not end it.
            let site = self.bite_under(click.cursor).map(|bite| bite.site);
            if let Some(site) = site {
                self.carver.toggle(site);
            }
            return;
        }
        let Some(kind) = self.tools.shape else {
            self.selection
                .click(click, self.selectable_at(click.cursor));
            return;
        };
        let cursor = Some(click.cursor);
        let pointing = sheet.pointed_at(camera, viewport, cursor, &[], self.tools.snap);
        // Off the sheet there is nowhere to put it.
        if let Some(point) = pointing.point() {
            let sizes = self.shapes.sizes(&self.setup.sheet);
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
        let bore = self.bore_under(click.cursor);
        let bored = bore.map(|spot| Selected {
            body: spot.body,
            part: Part::Whole,
        });
        let on = cornered
            .or(bored)
            .or_else(|| self.selectable_at(click.cursor));
        let Some(on) = on.filter(|_| self.tools.shape.is_none()) else {
            return;
        };
        self.select_for_menu(on);
        let [x, y] = click.cursor.as_vec2().to_array();
        let at = egui::pos2(x, y) / ctx.pixels_per_point();
        let ray = self.navigator.camera().ray(click.cursor, self.viewport());
        let shown = self.bodies.index_of(on.body);
        let shown = shown.map(|index| (self.bodies.shown(index), sizes_of(&self.bodies, index)));
        let face = shown
            .as_ref()
            .and_then(|((mesh, _), _)| mesh.face_under(ray));
        let face = face.map(|(_, face)| face);
        let is_end = shown
            .as_ref()
            .zip(face)
            .is_some_and(|(((mesh, _), sizes), face)| {
                Timber::end_of(mesh, &sizes.own, face).is_some()
            });
        let bore = bore.filter(|spot| spot.body == on.body);
        let surface = shown
            .as_ref()
            .and_then(|((mesh, _), _)| mesh.surface_under(ray));
        let hollow = bore.or(surface.map(|(at, look)| HoleSpot {
            body: on.body,
            at,
            look,
        }));
        let corner = corner.or_else(|| self.corner_at(click.cursor, on.body));
        // Around a corner there is no telling which of its edges is meant.
        let edge = self.edge_under(click.cursor).filter(|_| corner.is_none());
        let edge = edge.filter(|(index, _)| self.bodies.id(*index) == Some(on.body));
        let made = self.bodies.index_of(on.body);
        let made = made.map(|index| &self.bodies.as_made(index).borders);
        let around = made
            .zip(face)
            .map_or(0, |(borders, face)| blends::around(borders, face).count());
        let blended = shown.as_ref().zip(face).and_then(|(((mesh, _), _), face)| {
            let mut blends = mesh.blends.iter();
            blends.find(|blended| blended.faces.contains(&face))
        });
        let side = shown.zip(face).map(|(((mesh, _), _), face)| {
            let side = mirror::facing(mesh, face);
            side.map_or_else(Side::Unfit, |(axis, end)| Side::Square(axis, end))
        });
        let is_flat = shown_side(&self.bodies, on.body, face).is_some();
        let near = self.bodies.index_of(on.body);
        let near = near.map(|index| self.point_at(click.cursor, index));
        let spot = Spot {
            near: near.unwrap_or_default(),
            face,
            is_flat,
            is_end,
            corner,
            edge: edge.map(|(_, edge)| edge),
            around,
            blended: blended.map(|blended| (blended.blending.blend, blended.run.len())),
            side: side.unwrap_or_default(),
            ..self.spot_beside(on.body)
        };
        self.look_for_hole(hollow);
        self.menu.open(ctx, at, spot);
    }

    /// Selects something that was right-clicked, unless it is already among what is selected.
    fn select_for_menu(&mut self, on: Selected) {
        let selected = self.selection.all();
        let is_selected =
            |selected: &Selected| selected.part == Part::Whole && selected.body == on.body;
        if !selected.iter().any(is_selected) {
            // Going on to another object is no reason to lose what was done to this one.
            self.keep_blend();
            self.keep_hollow();
            self.keep_hole();
            self.selection.select(on);
        }
    }

    /// Does what was asked for on the list of objects.
    fn see_to_object(&mut self, ctx: &egui::Context, body: BodyId, ask: Ask) {
        self.tools.shape = None;
        let part = Part::Whole;
        let whole = Selected { body, part };
        match ask {
            Ask::Select if self.selection.body() == Some(body) => {}
            Ask::Select => {
                self.keep_edit();
                self.selection.select(whole);
            }
            Ask::Toggle => {
                self.keep_edit();
                self.selection.toggle(body);
            }
            Ask::OpenMenu(at) => {
                self.select_for_menu(whole);
                let middle = self.bodies.index_of(body);
                let middle = middle.map(|index| self.bodies.contacts()[index].middle());
                // One that stayed in a hole stands for that, wherever it is asked about.
                self.look_for_hole(middle.map(|at| HoleSpot {
                    body,
                    at,
                    look: DVec3::Z,
                }));
                self.menu.open(ctx, at, self.spot_beside(body));
            }
            Ask::ChooseMaterial(at) => {
                self.keep_edit();
                self.select_for_menu(whole);
                let space = self.space_of_selected(ctx.pixels_per_point());
                self.materials.open(ctx, at, space);
            }
            Ask::Change(change) => self.change_from_list(body, change),
            Ask::ChangePart(part, change) => self.change_part(body, part, change),
            Ask::Rename(name) => self.kernel.send(KernelCommand::RenameBody { body, name }),
            Ask::RenamePart(part, name) => self.kernel.send(KernelCommand::ChangePart {
                whole: body,
                part,
                edit: Box::new(KernelCommand::RenameBody {
                    body: part.body,
                    name,
                }),
            }),
        }
        self.window.request_redraw();
    }

    fn look_for_hole(&mut self, spot: Option<HoleSpot>) {
        if let Some(look) = self.finder.look(spot) {
            self.kernel.send(look);
        }
    }

    /// Starts moving a hole or a shape that stands out, or giving it another size.
    fn start_digging(&mut self, hole: Hole) {
        if let Some(drawn) = Sketching::change(&hole, self.manner.from_middle) {
            self.start_on_hole(HoleWork::Drawing(drawn.into()));
        } else if hole.base.is_some() {
            log::warn!("The side that a shape stands on could not be found");
        } else if let Some(index) = self.bodies.index_of(hole.body) {
            let (mesh, contact) = self.bodies.standing_as_made(index);
            let digging = Digging::start(hole, mesh, contact);
            self.start_on_hole(HoleWork::Changing(digging.into()));
        }
    }

    /// Starts making a row of a hole.
    fn start_drilling(&mut self, hole: Hole) {
        if let Some(index) = self.bodies.index_of(hole.body) {
            let (mesh, contact) = self.bodies.standing_as_made(index);
            let unit = self.setup.sheet.unit;
            let drilling = Drilling::start(hole, mesh, contact, unit);
            self.start_on_hole(HoleWork::Repeating(drilling.into()));
        }
    }

    /// Starts drawing on a side of a body.
    fn start_drawing(&mut self, body: BodyId, face: u32) {
        let side = shown_side(&self.bodies, body, Some(face));
        let Some((side, index)) = side.zip(self.bodies.index_of(body)) else {
            return;
        };
        let (mesh, contact) = self.bodies.standing_as_made(index);
        let coat = Coat::on(mesh, &OwnBox::of(mesh, contact));
        let whole = (mesh.clone(), coat.map(|coat| coat.material));
        let cutter = self.shapes.number(1)[0];
        let near = self.menu.near();
        let drawn = Sketching::start((body, cutter), side, whole, near, self.manner);
        self.start_on_hole(HoleWork::Drawing(drawn.into()));
        // There is nothing to type before there is a shape.
        self.enter_sizes = false;
        self.kernel.send(KernelCommand::FindBoards { body });
    }

    fn start_on_hole(&mut self, work: HoleWork) {
        MaterialPanel::close(self.egui.egui_ctx());
        self.mover.forget_failure();
        self.selection.start_edit(work.body(), Edit::Hole);
        self.digging = Some(work);
        self.tools.select = true;
        self.enter_sizes = true;
    }

    /// Starts making a row of a body.
    fn start_repeating(&mut self, body: BodyId) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let bounds = self.bodies.contacts()[index].bounds;
        let (sheet, unit) = (&self.setup.sheet, self.setup.sheet.unit);
        let row = Repeating::start(body, bounds, sheet.sheet(WorkPlane::XY), unit);
        self.start_row(row, Edit::Repeat);
    }

    /// Starts making the mirror image of a body, with the mirror facing its side at that end.
    fn start_mirroring(&mut self, body: BodyId, facing: (Axis, End)) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let shown = self.bodies.shown(index);
        self.image = MirrorImage::new(&self.gpu.device, facing.0, shown);
        if self.image.is_none() {
            return;
        }
        let (sheet, unit) = (&self.setup.sheet, self.setup.sheet.unit);
        let sheet = sheet.sheet(WorkPlane::XY);
        let pair = Repeating::mirror(body, shown.1.bounds, facing, sheet, unit);
        self.start_row(pair, Edit::Mirror);
    }

    fn start_row(&mut self, row: Repeating, edit: Edit) {
        MaterialPanel::close(self.egui.egui_ctx());
        self.mover.forget_failure();
        self.selection.start_edit(row.body(), edit);
        self.repeating = Some(row);
        self.tools.select = true;
        self.enter_sizes = true;
    }

    /// What the menu is about if it is opened away from the body itself.
    fn spot_beside(&self, body: BodyId) -> Spot {
        let made = self.bodies.index_of(body);
        let made = made.map(|index| &self.bodies.as_made(index).borders);
        let material = self.material_subject().and_then(|subject| subject.material);
        Spot {
            has_edges: made.is_some_and(|borders| blends::sharp_edges(borders).next().is_some()),
            material: material.map_or("Mixed", Material::name),
            hollowable: self.hollowable(body),
            ..Spot::default()
        }
    }

    fn hollowable(&self, body: BodyId) -> Hollowable {
        // It will be hollow by the time that anything else is done to it.
        if self.hollower.as_ref().is_some_and(|it| it.body == body) {
            return Hollowable::Hollow;
        }
        let index = self.bodies.index_of(body);
        index.map_or_else(Hollowable::default, |index| {
            self.bodies.as_made(index).hollowable
        })
    }

    /// Gets a body ready for a change that was typed on the list of objects.
    fn prepare_for_list(&mut self, body: BodyId) {
        self.keep_edit();
        if self.selection.body() != Some(body) {
            // Why it is not possible is only said of a whole one.
            self.selection.select_body(body);
        }
    }

    /// One size of a part of a merged body as it stands.
    fn listed(&self, whole: BodyId, part: PartId, size: Size) -> Option<Listed> {
        let mut parts = self.past.merged.get(&whole)?.parts.iter();
        let part = parts.find(|own| own.id == part)?;
        part.sizes
            .into_iter()
            .flatten()
            .find(|own| own.size == size)
    }

    /// Gives a part of a merged body the new size that was typed on the list of objects.
    fn change_part(&mut self, whole: BodyId, part: PartId, change: Change) {
        self.prepare_for_list(whole);
        let objection = match change {
            Change::Resize { size, length, .. } => {
                let listed = self.listed(whole, part, size);
                let kept = listed.map_or(Kept::default(), |listed| listed.kept);
                length_objection(length, kept, self.setup.sheet.unit)
            }
            _ => None,
        };
        if let Some(reason) = objection {
            self.mover.refuse(whole, &reason);
            return;
        }
        self.mover.forget_failure();
        let edit = Box::new(change.command(part.body));
        self.kernel
            .send(KernelCommand::ChangePart { whole, part, edit });
    }

    /// Makes a change that was typed on the list of objects.
    fn change_from_list(&mut self, body: BodyId, change: Change) {
        self.prepare_for_list(body);
        let unit = self.setup.sheet.unit;
        let command = self
            .sizes(body)
            .and_then(|sizes| self.mover.ask(body, change, &sizes, unit));
        if let Some(command) = command {
            self.kernel.send(command);
            show_as_it_will_be(&mut self.bodies, &self.mover, &self.gpu.device, body);
        }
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
        // Keeping what is shown may give the edge another number, but not another name.
        let named = only.and_then(|body| Some((body, self.bodies.index_of(body)?)));
        let edge = named.and_then(|(_, index)| match choice {
            Choice::BlendEdge(_, edge) => {
                blends::ref_to(&self.bodies.as_made(index).borders, edge?)
            }
            _ => None,
        });
        let which = named.and_then(|(_, index)| match choice {
            Choice::ChangeBlend(face) | Choice::SharpenBlend(face) => {
                let all = &self.bodies.shown(index).0.blends;
                let made = all
                    .iter()
                    .position(|blended| blended.faces.contains(&face))?;
                Some(blends::blend_ref(all, made))
            }
            _ => None,
        });
        // Going on to something else with the same body is no reason to lose it.
        if choice != Choice::Delete {
            self.keep_edit();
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
            (Choice::Cut, Some(body)) => {
                MaterialPanel::close(self.egui.egui_ctx());
                self.selection.start_edit(body, Edit::Cut);
                self.tools.select = true;
            }
            (Choice::HollowOut(face), Some(body)) => self.start_hollowing(body, face),
            (Choice::Draw(face), Some(body)) => self.start_drawing(body, face),
            (Choice::ChangeHole, Some(_)) => {
                if let Ok(Some(hole)) = self.finder.found() {
                    self.start_digging(hole.clone());
                }
            }
            (Choice::RepeatHole, Some(_)) => {
                if let Ok(Some(hole)) = self.finder.found() {
                    self.start_drilling(hole.clone());
                }
            }
            (Choice::RemoveHole, Some(_)) => {
                if let Ok(Some(hole)) = self.finder.found() {
                    let gone = HoleEdit::Remove(hole.sites.clone());
                    let command = digging::asked_of(hole, gone);
                    self.mover.forget_failure();
                    self.kernel.send(command);
                }
            }
            (Choice::Mitre(face), Some(body)) => self.start_mitre(body, face),
            (Choice::BlendEdge(blend, _), Some(body)) => {
                self.start_blend(body, blend, edge.into_iter().collect());
            }
            (Choice::BlendAround(face), Some(body)) => self.start_blend_around(body, face),
            (Choice::ChangeBlend(_), Some(body)) => {
                if let Some(which) = which {
                    self.change_blend(body, which);
                }
            }
            (Choice::SharpenBlend(_), Some(body)) => {
                if let Some(which) = which {
                    self.mover.expect_other(body);
                    self.kernel
                        .send(KernelCommand::SharpenEdges { body, which });
                }
            }
            (Choice::Rename, Some(body)) => {
                self.tools.show_objects = true;
                object_list::start_naming(self.egui.egui_ctx(), body, &self.past.names);
            }
            (Choice::Repeat, Some(body)) => self.start_repeating(body),
            (Choice::Mirror(axis, end), Some(body)) => self.start_mirroring(body, (axis, end)),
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
            [(body, _)] => self.past.names.of(*body).map(str::to_owned),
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

    /// Starts rounding or bevelling edges of a body, or those that are clicked next.
    fn start_blend(&mut self, body: BodyId, blend: Blend, edges: Vec<EdgeRef>) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let [min, max] = sizes_of(&self.bodies, index).own.reach;
        let across = (max - min).min_element();
        let borders = &self.bodies.as_made(index).borders;
        let has_edges = !edges.is_empty();
        let edging = Edging::start(body, borders, edges, self.menu.near(), blend, across);
        self.take_up(edging);
        self.enter_sizes = has_edges;
    }

    /// Starts rounding all of the edges that go round a face of a body.
    fn start_blend_around(&mut self, body: BodyId, face: u32) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let borders = &self.bodies.as_made(index).borders;
        let edges = blends::around(borders, face);
        let edges = edges.filter_map(|edge| blends::ref_to(borders, edge.number));
        self.start_blend(body, Blend::Round, edges.collect());
    }

    /// Starts changing edges of a body that were rounded or bevelled before.
    fn change_blend(&mut self, body: BodyId, which: BlendRef) {
        let index = self.bodies.index_of(body);
        let made = index.map(|index| self.bodies.as_made(index));
        let edging = made.and_then(|mesh| Edging::change(body, which, mesh, self.menu.near()));
        self.take_up(edging);
        self.enter_sizes = true;
    }

    fn take_up(&mut self, edging: Option<Edging>) {
        self.edging = edging;
        if let Some(edging) = &self.edging {
            // It would show the body as it was before, only made of something else.
            MaterialPanel::close(self.egui.egui_ctx());
            self.selection.start_edit(edging.body, Edit::Blend);
            self.tools.select = true;
        }
    }

    /// Starts hollowing out a body from one of its sides.
    fn start_hollowing(&mut self, body: BodyId, face: u32) {
        let Some(index) = self.bodies.index_of(body) else {
            return;
        };
        let [min, max] = sizes_of(&self.bodies, index).own.reach;
        let across = (max - min).min_element();
        self.hollower = Some(Hollower::start(body, face, self.menu.near(), across));
        // It would only show what the solid one is made of.
        MaterialPanel::close(self.egui.egui_ctx());
        self.selection.start_edit(body, Edit::Hollow);
        self.tools.select = true;
        self.enter_sizes = true;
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
        let sheet = self.setup.sheet.sheet(WorkPlane::XY);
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

    /// The edge near the pointer that can be rounded or bevelled, and the index of its body. While
    /// that is being done, it can only be another one of the same body, as that was before,
    /// and none at all while something that was done before is being changed.
    fn edge_under(&self, cursor: DVec2) -> Option<(usize, u32)> {
        if self
            .edging
            .as_ref()
            .is_some_and(|it| it.changes().is_some())
        {
            return None;
        }
        let camera = self.navigator.camera();
        let aim = Aim {
            reach: BLEND_REACH * self.window.scale_factor(),
            ..self.aim(cursor, self.viewport())
        };
        let meshes = self.bodies.meshes();
        let (index, edge) = match &self.edging {
            None => edge_near(camera, aim, meshes)?,
            Some(edging) => {
                let index = self.bodies.index_of(edging.body)?;
                let made = slice::from_ref(self.bodies.as_made(index));
                let (_, edge) = edge_near(camera, aim, made)?;
                let ray = camera.ray(cursor, self.viewport());
                let body = made[0].nearest_to(ray);
                let is_other = |(other, _): &(usize, &Mesh)| *other != index;
                let mut others = meshes.iter().enumerate().filter(is_other);
                let is_hidden = others.any(|(_, other)| {
                    let distance = other.nearest_to(ray);
                    distance.is_some_and(|other| body.is_none_or(|body| other < body))
                });
                (!is_hidden).then_some((index, edge))?
            }
        };
        blends::ref_to(&self.bodies.as_made(index).borders, edge)?;
        Some((index, edge))
    }

    /// Where the pointer is on a body as that was before, or how far off that is if it is beside it.
    fn point_at(&self, cursor: DVec2, index: usize) -> DVec3 {
        let ray = self.navigator.camera().ray(cursor, self.viewport());
        let made = self.bodies.as_made(index);
        let distance = made.nearest_to(ray).unwrap_or_else(|| {
            let [min, max] = self.bodies.contacts()[index].bounds;
            (min.midpoint(max) - ray.origin).dot(ray.direction)
        });
        ray.origin + ray.direction * distance
    }

    /// What the edges in hand were made into, if that is shown: which one it is of all that was done
    /// to their body, and the index of that.
    fn blend_shown(&self, edging: &Edging) -> Option<(usize, usize)> {
        let index = self.bodies.index_of(edging.body)?;
        let all = &self.bodies.meshes()[index].blends;
        let which = match edging.changes() {
            Some(which) => blends::blend_at(all, which)?,
            None => {
                self.bodies.settled(index)?;
                all.len().checked_sub(1)?
            }
        };
        Some((index, which))
    }

    /// The faces that come about by rounding or bevelling the edges in hand.
    fn new_faces(&self, edging: &Edging) -> Option<(usize, Part)> {
        let (index, which) = self.blend_shown(edging)?;
        let Range { start, end } = self.bodies.meshes()[index].blends[which].faces;
        Some((
            index,
            Part::Faces {
                from: start,
                to: end,
            },
        ))
    }

    /// What to light up while edges of a body are being rounded or bevelled: the outline of what came
    /// of them, or the edges themselves until there is something. The one that the pointer is on
    /// stands out as well.
    fn lines_of_blend(&self, edging: &Edging, cursor: Option<DVec2>) -> Vec<[DVec3; 2]> {
        let Some(index) = self.bodies.index_of(edging.body) else {
            return Vec::new();
        };
        let made = &self.bodies.as_made(index).borders;
        let hovered = cursor.and_then(|cursor| self.edge_under(cursor));
        let hovered = hovered.map(|(_, edge)| edge);
        let hovered = self.menu.edge(self.egui.egui_ctx()).or(hovered);
        let hovered = made.iter().filter(|border| Some(border.edge) == hovered);
        let mut lines: Vec<_> = hovered.flat_map(Border::pieces).collect();
        if let Some((index, which)) = self.blend_shown(edging) {
            let shown = &self.bodies.meshes()[index];
            let around = blends::around_all(&shown.borders, &shown.blends[which].faces);
            lines.extend(around.flat_map(Border::pieces));
        } else {
            let chosen = edging.edges(edging.borders(self.bodies.as_made(index)));
            lines.extend(chosen.iter().flat_map(SharpEdge::pieces));
        }
        lines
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

    /// The edges of a part of the merged body that is selected, unless something is being done to
    /// that, which they would not go along with.
    fn outline_of(&self, part: PartId) -> Option<&[[DVec3; 2]]> {
        if self.selection.edited().is_some() {
            return None;
        }
        let body = self.selection.get()?.body;
        let merged = self.past.merged.get(&body)?;
        let part = merged.parts.iter().find(|own| own.id == part)?;
        Some(&part.outline)
    }

    /// The edges of parts on the cut list.
    fn outlines_of(&self, parts: &[Whereabouts]) -> Vec<[DVec3; 2]> {
        let mut edges = Vec::new();
        for part in parts {
            let merged = self.past.merged.get(&part.body);
            let board = part.board.and_then(|board| merged?.boards.get(board));
            if let Some(board) = board {
                edges.extend(&board.outline);
            } else if let Some(index) = self.bodies.index_of(part.body) {
                edges.extend(self.bodies.meshes()[index].pieces_of(Part::Whole));
            }
        }
        edges
    }

    /// The body that the pointer is on in the view, unless a shape is about to go there.
    fn body_pointed_at(&self, ctx: &egui::Context, cursor: DVec2) -> Option<BodyId> {
        if self.tools.shape.is_some() || !ui::is_over_viewport(ctx, cursor) {
            return None;
        }
        let aim = self.aim(cursor, self.viewport());
        let under = part_under(self.navigator.camera(), aim, self.bodies.meshes());
        self.bodies.id(under?.0)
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
        if let Some(edging) = &self.edging {
            let lit = self.lines_of_blend(edging, cursor).into_iter();
            guides.light(camera, viewport, lit);
            return;
        }
        if let Some(hollower) = &self.hollower
            && let Some(index) = self.bodies.index_of(hollower.body)
        {
            let borders = &self.bodies.as_made(index).borders;
            let around = |is_it: &dyn Fn(u32) -> bool| {
                let borders = borders.iter().filter(|border| is_it(border.face));
                borders.flat_map(Border::pieces).collect::<Vec<_>>()
            };
            let open = around(&|face| hollower.open().contains(&face));
            guides.mark_open(camera, viewport, open.into_iter());
            let hovered = cursor.and_then(|cursor| self.side_under(cursor));
            let hovered = around(&|face| Some(face) == hovered);
            guides.light(camera, viewport, hovered.into_iter());
            return;
        }
        if let Some(HoleWork::Drawing(drawn)) = &self.digging {
            let middle = drawn.side().place(drawn.side().middle(), 0.0);
            let depth = camera.sight_to(middle).length();
            let pixel = depth * millimetres_per_pixel_at_unit_depth(viewport);
            let sheet = &self.setup.sheet;
            let squares = easy_square(sheet.grid.spacings(sheet.unit), PAPER_SQUARES * pixel);
            let paper = drawn.paper(squares);
            guides.mark_paper(
                camera,
                viewport,
                [paper, drawn.paper_edges(), drawn.middle_lines()],
            );
        }
        if self.digging.is_some() {
            return;
        }
        if let Some(row) = self.repeating.as_ref().or(self.repeated.as_ref())
            && let Some(original) = self.bodies.index_of(row.body())
        {
            let shown = row_shown(row, self.image.as_ref(), &self.bodies, original);
            let edges = |mesh: &Mesh| mesh.pieces_of(Part::Whole).collect::<Vec<_>>();
            let own = edges(shown.mesh);
            if let Some((image, away)) = shown.glass {
                guides.mark_mirror(camera, viewport, image.glass.outline(away));
            }
            // What is there afterwards stands out among what is not.
            let before = edges(&meshes[original]).into_iter();
            if !row.makes_more() {
                guides.mark_copies(camera, viewport, before);
                guides.light(camera, viewport, own.into_iter());
                return;
            }
            let edges = shown.places.iter();
            let edges = edges.flat_map(|&by| own.iter().map(move |ends| ends.map(|end| end + by)));
            guides.mark_copies(camera, viewport, edges);
            guides.light(camera, viewport, before);
            return;
        }
        if self.is_cutting() {
            let gone = self.carver.wanted().flat_map(|bite| &bite.outline);
            guides.mark_cut(camera, viewport, gone.copied());
            let under = cursor.and_then(|cursor| self.bite_under(cursor));
            let under = under.map_or(&[][..], |bite| &bite.meshes);
            let cutter = self.edited().map(|edited| &meshes[edited.index]);
            let around = cutter.map(|mesh| mesh.silhouette(|point| camera.sight_to(point)));
            let lit = under.iter().chain(cutter);
            let lit = lit.flat_map(|mesh| mesh.pieces_of(Part::Whole));
            guides.light(camera, viewport, lit.chain(around.into_iter().flatten()));
            return;
        }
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
        // The edge that the menu is open for, which stands out only if no other is lit.
        let edge = self.menu.edge(self.egui.egui_ctx()).map(Part::Edge);
        let edge = edge.and_then(|edge| {
            let body = self.selection.get()?.body;
            Some((self.bodies.index_of(body)?, edge))
        });
        let selected = edge.map_or_else(|| self.selected_parts(), |edge| vec![edge]);
        let lit = lit.chain(selected);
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
        let selected = self.selection.get();
        let selected = selected.and_then(|on| self.bodies.index_of(on.body));
        let focus = body_in_focus(
            camera, viewport, &bounds, pointed_at, selected, current, ahead,
        );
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

/// The edges being rounded or bevelled, and what goes round the faces of their body as that was
/// before.
fn edging_on<'a>(
    edging: &'a mut Option<Edging>,
    bodies: &'a Bodies<GpuMesh>,
) -> Option<(&'a mut Edging, &'a [Border])> {
    let edging = edging.as_mut()?;
    let borders = edging.borders(bodies.as_made(bodies.index_of(edging.body)?));
    Some((edging, borders))
}

/// Where the dot is to round or bevel edges by.
fn dot_of(edging: &Edging, bodies: &Bodies<GpuMesh>) -> Option<DVec3> {
    let index = bodies.index_of(edging.body)?;
    edging.dot(edging.borders(bodies.as_made(index)))
}

/// Shows a body without anything that was only being tried on it.
fn restore(bodies: &mut Bodies<GpuMesh>, mover: &Mover, device: &wgpu::Device, body: BodyId) {
    bodies.restore(body, |mesh| GpuMesh::upload(device, mesh));
    show_as_it_will_be(bodies, mover, device, body);
}

/// Puts back bodies that were shown with a hole changed.
fn fill_in(
    bodies: &mut Bodies<GpuMesh>,
    mover: &Mover,
    device: &wgpu::Device,
    dug: &mut Vec<BodyId>,
) {
    for body in dug.drain(..) {
        restore(bodies, mover, device, body);
    }
}

/// The arrows for how thick the walls are, each with where it is unless that is seen end-on.
fn wall_arrows(
    hollower: &Hollower,
    bodies: &Bodies<GpuMesh>,
    Seen { camera, viewport }: Seen<'_>,
    scale: f64,
) -> Vec<(Arrow, Option<Handle>)> {
    let Some(index) = bodies.index_of(hollower.body) else {
        return Vec::new();
    };
    let arrows = hollower.arrows(bodies.as_made(index).before_blends());
    let arrows = arrows.into_iter().map(|arrow| {
        let at = arrow.from + arrow.inwards * hollower.thickness(arrow.of);
        let axis = match arrow.of {
            Thickness::Walls => Axis::X,
            Thickness::Bottom => Axis::Z,
        };
        let base = (at, arrow.inwards, axis);
        (arrow, handles::arrow_from(camera, viewport, base, scale))
    });
    arrows.collect()
}

/// What to try out for a body to be hollowed out as it is wanted.
fn hollow_trial(hollower: &Hollower) -> Option<Trial> {
    Some(Trial::Hollow(hollower.body, hollower.hollowing()?))
}

/// What there is to say of a body being hollowed out, which is this `mesh` when solid.
fn hollowed_out(
    hollower: &Hollower,
    mesh: &Mesh,
    inside: Option<Inside>,
    refused: Option<&str>,
) -> hollow_strip::Shown {
    let state = if !hollower.may_have_bottom() {
        hollow_strip::Bottom::Missing
    } else if hollower.opposite().is_none() {
        hollow_strip::Bottom::Unsure
    } else if hollower.is_bottom_open() {
        hollow_strip::Bottom::Open
    } else {
        hollow_strip::Bottom::Closed
    };
    hollow_strip::Shown {
        walls: hollower.walls(),
        bottom: hollower.bottom(),
        bottom_name: hollower.bottom_name(mesh),
        state,
        inside,
        note: hollower.note(),
        refused: hollower.refused().or(refused).map(str::to_owned),
    }
}

/// What to try out for a hole to be as it is wanted, unless it already is.
fn hole_trial(work: &HoleWork) -> Option<Trial> {
    Some(Trial::Hole(work.body(), work.command()?.into()))
}

/// The hole being changed, if that is what is being done to a body.
fn work_on(edited: Option<Edited>, work: &mut Option<HoleWork>) -> Option<(BodyId, &mut HoleWork)> {
    let edited = edited.filter(|edited| edited.edit == Edit::Hole)?;
    Some((edited.body, work.as_mut()?))
}

/// What is being drawn, if anything is.
fn drawn_on(work: &mut Option<HoleWork>) -> Option<&mut Sketching> {
    match work {
        Some(HoleWork::Drawing(drawn)) => Some(drawn),
        _ => None,
    }
}

/// A side of a body as it was made, if that is flat.
fn shown_side(bodies: &Bodies<GpuMesh>, body: BodyId, face: Option<u32>) -> Option<side::Side> {
    let (mesh, contact) = bodies.standing_as_made(bodies.index_of(body)?);
    side::Side::new(mesh, contact, face?)
}

/// What the pointer looks like on a side that is being drawn on.
fn drawing_touched(work: &HoleWork, seen: Seen<'_>, cursor: DVec2) -> Option<egui::CursorIcon> {
    let HoleWork::Drawing(drawn) = work else {
        return None;
    };
    let Seen { camera, viewport } = seen;
    Some(match drawn.touched(camera.ray(cursor, viewport))? {
        Touch::Blank => egui::CursorIcon::Crosshair,
        Touch::Shape | Touch::Edge(_) => egui::CursorIcon::Grab,
        Touch::Corner(at, middle) => {
            let off = camera.pixel_of(at, viewport)? - camera.pixel_of(middle, viewport)?;
            if off.x * off.y > 0.0 {
                egui::CursorIcon::ResizeNwSe
            } else {
                egui::CursorIcon::ResizeNeSw
            }
        }
    })
}

/// What a body is called.
fn titled(names: &Names, body: BodyId) -> String {
    object_list::title_of(names, body, names.given.get(&body))
}

/// What a piece is called, along with what its distances are measured on if there are any.
fn piece_of(piece: &Hole, names: &Names) -> String {
    let name = titled(names, piece.cutter);
    let is_loose = piece.base.as_ref().is_none_or(|base| base.is_loose);
    match piece.sites.first() {
        Some(site) if !is_loose => format!("{name}, on {}", titled(names, site.body)),
        _ => name,
    }
}

/// What a hole is in.
fn hole_in(hole: &Hole, names: &Names) -> String {
    if hole.is_piece {
        return piece_of(hole, names);
    }
    match &hole.board {
        Some((body, given)) => object_list::title_of(names, *body, given.as_ref()),
        None => titled(names, hole.body),
    }
}

/// What else changes along with a hole, if anything does.
fn changes_too(hole: &Hole, names: &Names) -> Option<String> {
    let beside = hole.beside.iter();
    let beside = beside.map(|(body, given)| object_list::title_of(names, *body, given.as_ref()));
    let others = hole.others.iter().map(|body| titled(names, *body));
    let others: Vec<_> = beside.chain(others).collect();
    (!others.is_empty()).then(|| ui::listed(&others))
}

/// The same in words, given what there are several of if more than one belongs together.
fn changes_with(hole: &Hole, names: &Names, several: &str) -> Option<String> {
    let together = 1 + hole.row.len();
    match (together, changes_too(hole, names)) {
        (1, None) => None,
        (1, Some(others)) => Some(format!("Changes {others} as well")),
        (_, None) => Some(format!("Changes all {together} {several}")),
        (_, Some(others)) => Some(format!(
            "Changes all {together} {several}, in {others} as well"
        )),
    }
}

/// What the strip says of a hole being changed.
fn dug_out(
    digging: &Digging,
    names: &Names,
    (refused, can_keep): (Option<&str>, bool),
) -> hole_strip::Shown {
    let hole = digging.hole();
    let others = changes_with(hole, names, "holes");
    // It has to fit, so another size of the hole is one of that too.
    let how = if digging.is_resized() {
        "changes size"
    } else {
        "goes"
    };
    let filled = hole.clearance.map(|_| titled(names, hole.cutter));
    let filled = filled.map(|filled| format!("{filled} {how} with it"));
    let also: Vec<_> = others.into_iter().chain(filled).collect();
    let also = (!also.is_empty()).then(|| also.join(", and "));
    let values = digging
        .numbers()
        .into_iter()
        .map(|number| hole_strip::Value {
            number,
            length: digging.length(number),
            limits: digging.limits(number),
        });
    hole_strip::Shown {
        body: hole_in(hole, names),
        also,
        is_round: digging.is_round(),
        slot: digging.slot(),
        polygon: digging.polygon(),
        is_through: digging.is_through(),
        is_slanted: digging.is_slanted(),
        values: values.collect(),
        refused: refused.map(str::to_owned),
        can_keep,
    }
}

/// What the strip says of a shape being drawn.
fn drawn_in(
    drawn: &Sketching,
    names: &Names,
    (refused, can_keep): (Option<&str>, bool),
) -> draw_strip::Shown {
    let named = drawn.named();
    let mut named = named.map(|(body, given)| object_list::title_of(names, *body, given.as_ref()));
    let on = named.next();
    let others: Vec<_> = named.collect();
    let is_merged = on.is_some();
    let also = (!others.is_empty()).then(|| format!("Cuts {} as well", ui::listed(&others)));
    let changed = drawn.changed();
    let changing = drawn.changing();
    let several = match changing {
        Some(Changing::Hole) => "holes",
        Some(Changing::Shape(_) | Changing::Piece(_)) | None => "shapes",
    };
    let also = also.or_else(|| changes_with(changed?, names, several));
    let on = on.or_else(|| Some(hole_in(changed?, names)));
    let values = drawn.numbers().into_iter();
    let values = values.map(|number| draw_strip::Value {
        number,
        length: drawn.length(number),
        limits: drawn.limits(number),
    });
    let wood = |material| Material::WOODS.contains(&material);
    draw_strip::Shown {
        changing,
        body: on.unwrap_or_else(|| titled(names, drawn.body())),
        also,
        is_merged,
        manner: drawn.manner(),
        has_shape: drawn.has_shape(),
        outline: drawn.told(),
        slot: drawn.slot(),
        centred: drawn.centred(),
        behind: drawn.behind(),
        is_wood: drawn.made_of.is_some_and(wood),
        is_out: drawn.is_out(),
        is_separate: drawn.is_separate,
        growth: drawn.growth().filter(|_| refused.is_none()),
        values: values.collect(),
        depth: drawn.depth(),
        depth_limits: drawn.depth_limits(),
        can_go_through: drawn.can_go_through(),
        has_arrow: false,
        clash: None,
        refused: refused.map(str::to_owned),
        // One that is there already can stay as it is.
        can_keep: can_keep
            && match changed {
                Some(_) => drawn.is_possible(),
                None => drawn.command().is_some(),
            },
    }
}

/// How many things in the way of a shape to name before it is only said how many more there are.
const MOST_CLASHES: usize = 3;

/// What a shape that stands out of a body runs into, if there is anything.
fn clash_told(clashes: &[Clash], on: BodyId, names: &Names) -> Option<String> {
    let bodies = clashes.iter().map(|clash| clash.body);
    let named = bodies.map(|body| {
        let name = titled(names, body);
        if body == on {
            format!("another part of {name}")
        } else {
            name
        }
    });
    let mut named: Vec<_> = named.collect();
    if named.len() > MOST_CLASHES {
        let others = named.split_off(MOST_CLASHES - 1).len();
        named.push(format!("{others} others"));
    }
    (!named.is_empty()).then(|| format!("Overlaps {}. You can still keep it.", ui::listed(&named)))
}

/// How a row that is not there yet is shown.
struct RowShown<'a> {
    /// What each one after the first looks like, where the first is.
    mesh: &'a Mesh,
    contact: &'a FloorContact,
    upload: &'a GpuMesh,
    /// How far from there they are.
    places: Vec<DVec3>,
    /// The mirror, if there is one, and how far that is from the middle of the body.
    glass: Option<(&'a MirrorImage, DVec3)>,
}

/// How to show a row of the body at `index`, or its `image`.
fn row_shown<'a>(
    row: &Repeating,
    image: Option<&'a MirrorImage>,
    bodies: &'a Bodies<GpuMesh>,
    index: usize,
) -> RowShown<'a> {
    let image = image.filter(|_| row.is_mirrored());
    let (mesh, contact) = bodies.shown(index);
    RowShown {
        mesh: image.map_or(mesh, |image| &image.mesh),
        contact: image.map_or(contact, |image| &image.contact),
        upload: image.map_or(&bodies.uploads()[index], |image| &image.upload),
        places: row.places(),
        glass: image.map(|image| (image, row.last() / 2.0)),
    }
}

/// What the strip says of a mirror image being made.
fn mirrored(pair: &Repeating, names: &Names) -> mirror_strip::Shown {
    let repeat_strip::Shown {
        name,
        gap,
        overall,
        fit,
        ..
    } = lined_up(pair, names);
    mirror_strip::Shown {
        body: name,
        makes_copy: pair.makes_more(),
        between: gap,
        overall,
        fit,
        objection: pair.objection(),
    }
}

/// What the strip says of a row of holes being made.
fn drilled_on(
    drilling: &Drilling,
    names: &Names,
    (refused, can_keep): (Option<&str>, bool),
) -> repeat_strip::Shown {
    let (hole, row) = (drilling.digging().hole(), drilling.row());
    let others = changes_too(hole, names).map(|others| format!("Changes {others} as well"));
    let all = drilling.all();
    let together = all.filter(|_| drilling.takes_all()).unwrap_or(1);
    let stays = hole.clearance.map(|_| titled(names, hole.cutter));
    let stays = stays.map(|stays| format!("{stays} stays in the first"));
    let also: Vec<_> = others.into_iter().chain(stays).collect();
    repeat_strip::Shown {
        of: if drilling.digging().is_raised() {
            repeat_strip::Of::Shapes(together)
        } else {
            repeat_strip::Of::Holes(together)
        },
        all,
        name: hole_in(hole, names),
        also: (!also.is_empty()).then(|| also.join(", and ")),
        along: drilling.along(),
        ways: drilling.ways(),
        fit: drilling.fit(),
        objection: refused.map(str::to_owned),
        can_keep,
        ..laid_out(row)
    }
}

/// What the strip says of a row being made.
fn lined_up(row: &Repeating, names: &Names) -> repeat_strip::Shown {
    repeat_strip::Shown {
        name: titled(names, row.body()),
        ..laid_out(row)
    }
}

/// The same of a row of anything.
fn laid_out(row: &Repeating) -> repeat_strip::Shown {
    repeat_strip::Shown {
        of: repeat_strip::Of::Bodies,
        all: None,
        name: String::new(),
        also: None,
        number: row.number(),
        most: row.most(),
        along: row.along(),
        ways: Axis::ALL.to_vec(),
        gap: repeat_strip::Value {
            length: row.gap(),
            limits: row.gap_limits(),
        },
        overall: repeat_strip::Value {
            length: row.overall(),
            limits: row.overall_limits(),
        },
        fit: row.fit(),
        objection: row.objection().map(str::to_owned),
        clash: None,
        can_keep: row.objection().is_none(),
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

/// What the list of objects says of a body.
fn details_of(bodies: &Bodies<GpuMesh>, body: BodyId) -> Option<Details> {
    let index = bodies.index_of(body)?;
    let (mesh, sizes) = (bodies.as_made(index), sizes_of(bodies, index));
    let color = mesh.vertices.first()?.color;
    Some(Details {
        sizes: sizes.listed(),
        material: Coat::on(mesh, &sizes.own).map(|coat| coat.material),
        color: object_list::to_shown(color),
    })
}

/// Keeps the cut list up to date with the objects that it is for.
fn follow_with(
    list: &mut CutList,
    cuts: &Cuts,
    shown: &Bodies<GpuMesh>,
    selection: &Selection,
    past: &Past,
) {
    let bodies = match list.scope {
        Scope::All => shown.in_order_made().collect(),
        Scope::Selected => selected_of(shown, selection),
    };
    list.follow(&bodies, cuts, |bodies| {
        let parts = bodies
            .iter()
            .flat_map(|&body| cut_parts_of(shown, past, body));
        parts.collect()
    });
}

fn selected_of(shown: &Bodies<GpuMesh>, selection: &Selection) -> Vec<BodyId> {
    let is_selected = |body: &BodyId| selection.all().iter().any(|own| own.body == *body);
    shown.in_order_made().filter(is_selected).collect()
}

/// The bodies that are selected, or all of them if none is.
fn exported(shown: &Bodies<GpuMesh>, selection: &Selection) -> Vec<BodyId> {
    if selection.all().is_empty() {
        shown.in_order_made().collect()
    } else {
        selected_of(shown, selection)
    }
}

/// What a body has to be cut in, which for a merged one is each part of it. One that something was cut
/// out of comes from a piece as large as it was before.
fn cut_parts_of(bodies: &Bodies<GpuMesh>, past: &Past, body: BodyId) -> Vec<CutPart> {
    let merged = past.merged.get(&body);
    if let Some(merged) = merged.filter(|merged| !merged.is_resized) {
        let is_one = merged.boards.len() == 1;
        let boards = merged.boards.iter().enumerate();
        let boards = boards.map(|(index, board)| CutPart {
            at: Whereabouts {
                body,
                board: (!is_one).then_some(index),
            },
            name: if is_one {
                object_list::title_of(&past.names, body, past.names.given.get(&body))
            } else {
                object_list::title_of(&past.names, board.body, board.given.as_ref())
            },
            size: board.size,
            round_about: board.round_about,
            made_of: board.made_of,
        });
        return boards.collect();
    }
    let Some(index) = bodies.index_of(body) else {
        return Vec::new();
    };
    let (mesh, contact) = bodies.standing_as_made(index);
    let own = OwnBox::of(mesh, contact);
    vec![CutPart {
        at: Whereabouts { body, board: None },
        name: object_list::title_of(&past.names, body, past.names.given.get(&body)),
        size: own.reach[1] - own.reach[0],
        round_about: round_about(mesh, contact, &own),
        made_of: Coat::on(mesh, &own).map(|coat| (coat.material, coat.along)),
    }]
}

/// What the strip says of a cut with a body.
fn cutting_with(carver: &Carver, cutter: BodyId, names: &Names) -> Cutting {
    let title = |body| object_list::title_of(names, body, names.given.get(&body));
    let cuts = carver.wanted().map(|bite| {
        let (body, given) = &bite.named;
        let name = object_list::title_of(names, *body, given.as_ref());
        Cut {
            // There is no telling its boards apart any more.
            name: if bite.is_all_of_it {
                format!("all of {name}")
            } else {
                name
            },
            pieces: bite.pieces.clone(),
            is_through: bite.is_through,
        }
    });
    let refused = carver.refused().map(|(body, reason)| match body {
        Some(body) => format!("{} cannot be cut. {reason}", title(body)),
        None => reason.to_owned(),
    });
    Cutting {
        cutter: title(cutter),
        cuts: cuts.collect(),
        none: if carver.is_unsure() || carver.refused().is_some() {
            ""
        } else if carver.bites().is_empty() {
            "Overlaps nothing"
        } else {
            "Click an object to cut"
        },
        refused,
        keeps: carver.keeps(),
        clearance: carver.clearance().unwrap_or_default(),
        can_cut: carver.may_cut(),
    }
}

/// What each of the bodies that there is something to cut out of is called.
fn overlapped_by(carver: &Carver, names: &Names) -> Vec<String> {
    let mut bodies: Vec<_> = carver.bites().iter().map(|bite| bite.site.body).collect();
    bodies.dedup();
    let title = |body| object_list::title_of(names, body, names.given.get(&body));
    bodies.into_iter().map(title).collect()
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

/// What to call another body that something has come to.
fn name_in_line(names: &Names, body: Option<BodyId>) -> String {
    let name = body.and_then(|body| names.of(body));
    name.unwrap_or("another object").to_owned()
}

/// The arrow to drag the last one of a row by.
fn row_arrow(row: &Repeating, Seen { camera, viewport }: Seen<'_>, scale: f64) -> Option<Handle> {
    let (axis, end, bounds) = row.end();
    handles::arrow(camera, viewport, bounds, (axis, end), scale)
}

/// All that the body at `index`, or a copy of it that is shown like this, can be pulled to by the
/// others in view.
fn surroundings_of<'a>(
    bodies: &'a Bodies<GpuMesh>,
    index: usize,
    (mesh, contact): (&'a Mesh, &'a FloorContact),
    Seen { camera, viewport }: Seen<'_>,
) -> Surroundings<'a> {
    let others = (0..bodies.meshes().len()).filter(|&other| other != index);
    let others = others.map(|other| (other, bodies.shown(other)));
    let others = others.filter(|(_, (_, contact))| camera.has_in_view(contact.bounds, viewport));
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
        Edit::Size
        | Edit::Rotate
        | Edit::Mitre
        | Edit::Blend
        | Edit::Hollow
        | Edit::Cut
        | Edit::Hole
        | Edit::Repeat
        | Edit::Mirror => Vec::new(),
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
        Held::Body(..)
        | Held::EndEdge(..)
        | Held::BlendDot
        | Held::Wall(_)
        | Held::Hole
        | Held::Row(..) => None,
    });
    turn_rings::show(ctx, seen, &rings, lit, carried, is_stepping, room)
}

/// Has a window for choosing something start in the first of some places that is there.
fn starting_in(dialog: FileDialog, places: Vec<PathBuf>) -> FileDialog {
    match places.into_iter().find(|place| place.is_dir()) {
        Some(place) => dialog.set_directory(place),
        None => dialog,
    }
}

/// How the project stands at the moment.
fn now<'a>(past: &'a Past, setup: &'a Setup, kernel: &Kernel) -> Now<'a> {
    let is_busy = kernel.is_busy();
    Now {
        past,
        setup,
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
