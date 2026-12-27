//! Turns mouse and keyboard input into camera movement.

use std::collections::HashSet;
use std::time::{Duration, Instant};

use glam::{DVec2, DVec3};
use winit::event::{ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::keyboard::{KeyCode, ModifiersState, PhysicalKey};

use super::camera::{Camera, Projection, StandardView};
use super::mesh::{Mesh, center_of};
use super::picking::{body_under, surface_under};
use super::sheet::Sheet;
use crate::workspace::Workspace;

const ZOOM_PER_LINE: f64 = 0.85;
const PIXELS_PER_LINE: f64 = 40.0;
const LOOK_RADIANS_PER_COUNT: f64 = 0.0015;
/// How far the pointer must travel, in pixels, before a press counts as a drag and not a click.
const DRAG_THRESHOLD: f64 = 4.0;
/// How far the mouse itself must travel, in its own counts, to look around even though the pointer
/// is up against the edge of the screen. Far enough that no click is this unsteady.
const LOOK_THRESHOLD: f64 = 40.0;
const FLOOR_LOCK_KEY: KeyCode = KeyCode::KeyG;
/// A stalled frame must not become a leap across the scene.
const LONGEST_STEP: Duration = Duration::from_millis(100);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DragKind {
    Look,
    Orbit,
    Pan,
    /// Something other than the view follows the pointer.
    Carry,
}

/// What the pointer is over when something happens.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Over {
    /// A panel, which has any new press, key or scrolling to itself.
    Panel,
    /// Something to carry with the left button.
    Grip,
    View,
}

/// What a held mouse button is doing, until that same button is released.
#[derive(Clone, Copy, Debug)]
struct Drag {
    button: MouseButton,
    kind: DragKind,
    /// The point to orbit around or pull along.
    anchor: DVec3,
    /// The pointer position the view has caught up with.
    applied_to: DVec2,
    /// How far the mouse itself has moved, in its own counts.
    travelled: DVec2,
    /// Whether this has gone far enough to be more than a click.
    started: bool,
    /// Whether Ctrl was down at the start.
    with_ctrl: bool,
}

/// The left or right button going down and up again in one place.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Click {
    pub button: MouseButton,
    pub at: Instant,
    /// In pixels from the top left of the viewport.
    pub cursor: DVec2,
    /// Whether Ctrl was down as the button was, which often comes up only after the key.
    pub with_ctrl: bool,
}

pub struct Navigator {
    camera: Camera,
    viewport: DVec2,
    cursor: DVec2,
    drag: Option<Drag>,
    clicks: Vec<Click>,
    held_keys: HashSet<KeyCode>,
    modifiers: ModifiersState,
    last_advance: Option<Instant>,
    /// Whether the whole workspace was in view before it last began to change.
    saw_workspace: bool,
    /// What to look at while there is no body.
    workspace: Workspace,
    /// Can be pointed at like a body, but unlike the endless floor.
    locked_sheet: Option<Sheet>,
}

impl Navigator {
    pub fn new(camera: Camera, viewport: DVec2) -> Self {
        Self {
            camera,
            viewport,
            cursor: viewport / 2.0,
            drag: None,
            clicks: Vec::new(),
            held_keys: HashSet::new(),
            modifiers: ModifiersState::empty(),
            last_advance: None,
            saw_workspace: false,
            workspace: Workspace::default(),
            locked_sheet: None,
        }
    }

    pub fn camera(&self) -> &Camera {
        &self.camera
    }

    /// The pointer's position in pixels from the top left of the viewport.
    pub fn cursor(&self) -> DVec2 {
        self.cursor
    }

    /// The body being pointed at, or straight ahead while looking around. While the view is being
    /// dragged the pointer passes over bodies without pointing at them.
    pub fn pointed_at(&self, bodies: &[Mesh]) -> Option<usize> {
        if self.is_dragging() && !self.is_looking() {
            return None;
        }
        let aim = self.aim(self.is_looking());
        body_under(self.camera.ray(aim, self.viewport), bodies)
    }

    /// The body in the middle of the view.
    pub fn straight_ahead(&self, bodies: &[Mesh]) -> Option<usize> {
        body_under(self.camera.ray(self.viewport / 2.0, self.viewport), bodies)
    }

    /// Turns to a standard view of the model, or toggles its projection if already there.
    pub fn show(&mut self, view: StandardView, bodies: &[Mesh]) {
        let center = if bodies.is_empty() {
            let [low, high] = self.workspace.sheet(view.plane());
            (low + high) / 2.0
        } else {
            self.view_center(bodies)
        };
        self.camera.center_on(center);
        self.camera.show(view);
    }

    /// Turns the view square to a side of a body, which has these ways along it and out of it, with a
    /// point on that in the middle.
    pub fn face(&mut self, ways: [DVec3; 3], middle: DVec3) {
        self.camera.center_on(middle);
        self.camera.face(ways);
    }

    /// Starts afresh with a view of everything between two corners, still kept above the floor if it
    /// was.
    pub fn frame(&mut self, min: DVec3, max: DVec3) {
        let is_locked = self.camera.is_floor_locked();
        self.camera = Camera::framing(min, max);
        self.camera.lock_floor(is_locked);
    }

    /// Keeps the camera above the floor, or lets it pass through.
    pub fn lock_floor(&mut self, locked: bool, bodies: &[Mesh]) {
        // Coming up from below turns about the model rather than wherever the pivot was left.
        self.camera.focus_on(self.view_center(bodies));
        self.camera.lock_floor(locked);
    }

    /// Backs off if the workspace outgrows a view it was wholly in, so that a close-up of some
    /// detail is left alone. While `mid_edit`, the view from before the edit still decides.
    /// `covered` is how many pixels along the bottom are hidden by a panel.
    pub fn follow_workspace(
        &mut self,
        before: [DVec3; 2],
        after: [DVec3; 2],
        covered: f64,
        mid_edit: bool,
    ) {
        if !mid_edit {
            self.saw_workspace = self.camera.sees(before, self.viewport, covered);
        }
        if self.saw_workspace && after != before {
            self.camera.back_off_to_see(after, self.viewport, covered);
        }
    }

    pub fn set_viewport(&mut self, viewport: DVec2) {
        self.viewport = viewport;
    }

    pub fn set_workspace(&mut self, workspace: Workspace) {
        self.workspace = workspace;
    }

    pub fn set_locked_sheet(&mut self, sheet: Option<Sheet>) {
        self.locked_sheet = sheet;
    }

    /// While looking around, the pointer should be hidden and held still.
    pub fn is_looking(&self) -> bool {
        self.has_started(DragKind::Look)
    }

    /// Whether the pointer has hold of something other than the view, though it may not have moved
    /// yet.
    pub fn is_gripping(&self) -> bool {
        self.drag.is_some_and(|drag| drag.kind == DragKind::Carry)
    }

    /// Whether something other than the view is following the pointer.
    pub fn is_carrying(&self) -> bool {
        self.has_started(DragKind::Carry)
    }

    fn has_started(&self, kind: DragKind) -> bool {
        self.drag
            .is_some_and(|drag| drag.started && drag.kind == kind)
    }

    pub fn modifiers(&self) -> ModifiersState {
        self.modifiers
    }

    /// Whether anything is following the mouse. A button that has only just gone down may yet turn
    /// out to be a click.
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some_and(|drag| drag.started)
    }

    pub fn is_button_held(&self) -> bool {
        self.drag.is_some()
    }

    /// The clicks since this was last asked, oldest first.
    pub fn take_clicks(&mut self) -> Vec<Click> {
        std::mem::take(&mut self.clicks)
    }

    /// Whether the view is changing by itself, so frames are needed without further input.
    pub fn is_moving(&self) -> bool {
        self.camera.is_moving() || self.is_flying()
    }

    fn is_flying(&self) -> bool {
        self.fly_direction() != DVec3::ZERO
    }

    /// Handles one event, returning whether the view needs redrawing.
    ///
    /// Releases count whatever the pointer is over, so nothing stays held when a button comes up
    /// over a panel.
    pub fn window_event(&mut self, event: &WindowEvent, over: Over, bodies: &[Mesh]) -> bool {
        let ui_has_it = over == Over::Panel;
        match event {
            WindowEvent::MouseInput { state, button, .. } => {
                if *state == ElementState::Released {
                    self.release(*button);
                } else if !ui_has_it && self.drag.is_none() {
                    self.press(*button, over, bodies);
                }
                true
            }
            WindowEvent::CursorMoved { position, .. } => {
                self.move_cursor(DVec2::new(position.x, position.y))
            }
            WindowEvent::MouseWheel { delta, .. } if !ui_has_it && !self.is_pressing_wheel() => {
                self.scroll(lines(*delta), bodies);
                true
            }
            WindowEvent::KeyboardInput {
                event,
                is_synthetic,
                ..
            } => match (event.physical_key, event.state) {
                (PhysicalKey::Code(key), ElementState::Released) => {
                    self.key_released(key);
                    true
                }
                (PhysicalKey::Code(key), ElementState::Pressed)
                    if !ui_has_it && !event.repeat && !is_synthetic =>
                {
                    self.key_pressed(key, bodies)
                }
                _ => false,
            },
            WindowEvent::ModifiersChanged(modifiers) => {
                self.modifiers = modifiers.state();
                false
            }
            WindowEvent::Focused(false) => {
                self.drag = None;
                self.held_keys.clear();
                self.modifiers = ModifiersState::empty();
                true
            }
            _ => false,
        }
    }

    /// Handles raw mouse movement, which continues while the pointer is locked in place.
    pub fn mouse_motion(&mut self, delta: DVec2) -> bool {
        if let Some(drag) = &mut self.drag
            && drag.kind == DragKind::Look
        {
            drag.travelled += delta;
            drag.started |= drag.travelled.length() >= LOOK_THRESHOLD;
        }
        if self.is_looking() {
            // The view turns against the mouse, so the scene follows the hand as in orbit and pan.
            let turn = DVec2::new(-delta.x, delta.y) * LOOK_RADIANS_PER_COUNT;
            self.camera.look(turn);
        }
        self.is_looking()
    }

    /// Moves flight and animation on to `now`. Call once per frame.
    pub fn advance(&mut self, now: Instant) {
        if self.is_moving() {
            let elapsed = self.last_advance.map_or(Duration::ZERO, |last| {
                now.duration_since(last).min(LONGEST_STEP)
            });
            if self.is_flying() {
                self.fly(elapsed);
            }
            self.camera.advance(elapsed);
        }
        // Time spent still must not count towards the next movement.
        self.last_advance = self.is_moving().then_some(now);
    }

    fn fly(&mut self, elapsed: Duration) {
        let (direction, sprint) = (self.fly_direction(), self.modifiers.shift_key());
        // Moving about must not cost the user a flat view they chose.
        if self.camera.projection() == Projection::Orthographic && !self.is_looking() {
            self.camera.slide(direction, sprint, elapsed);
        } else {
            self.camera.fly(direction, sprint, elapsed);
        }
    }

    fn press(&mut self, button: MouseButton, over: Over, bodies: &[Mesh]) {
        let kind = match button {
            MouseButton::Right => DragKind::Look,
            MouseButton::Left if over == Over::Grip => DragKind::Carry,
            MouseButton::Left | MouseButton::Middle if self.modifiers.shift_key() => DragKind::Pan,
            MouseButton::Left | MouseButton::Middle => DragKind::Orbit,
            _ => return,
        };
        let anchor = self.anchor(self.aim(kind == DragKind::Look), bodies);
        // For looking, this makes flying speed follow the distance to whatever is ahead.
        self.camera.focus_on(anchor);
        self.drag = Some(Drag {
            button,
            kind,
            anchor,
            applied_to: self.cursor,
            travelled: DVec2::ZERO,
            started: kind == DragKind::Look && self.is_flying(),
            with_ctrl: self.modifiers.control_key(),
        });
    }

    fn release(&mut self, button: MouseButton) {
        let released = self.drag.take_if(|drag| drag.button == button);
        let can_click = |drag: &Drag| match drag.kind {
            DragKind::Look => true,
            DragKind::Orbit => drag.button == MouseButton::Left,
            // What is held is in front of whatever a click would reach.
            DragKind::Pan | DragKind::Carry => false,
        };
        if let Some(drag) = released.filter(|drag| can_click(drag) && !drag.started) {
            self.clicks.push(Click {
                button,
                at: Instant::now(),
                cursor: drag.applied_to,
                with_ctrl: drag.with_ctrl,
            });
        }
    }

    /// Doing something else with the right button held means that it is not for a click.
    fn start_looking(&mut self) {
        if let Some(drag) = &mut self.drag {
            drag.started |= drag.kind == DragKind::Look;
        }
    }

    /// Pressing the wheel often nudges it, which should not zoom.
    fn is_pressing_wheel(&self) -> bool {
        self.drag
            .is_some_and(|drag| drag.button == MouseButton::Middle)
    }

    /// The pixel being pointed at: straight ahead while looking, as the pointer is then hidden.
    fn aim(&self, looking: bool) -> DVec2 {
        if looking {
            self.viewport / 2.0
        } else {
            self.cursor
        }
    }

    fn move_cursor(&mut self, cursor: DVec2) -> bool {
        self.cursor = cursor;
        let Some(drag) = &mut self.drag else {
            return false;
        };
        let moved = cursor - drag.applied_to;
        let had_started = drag.started;
        drag.started |= moved.length() >= DRAG_THRESHOLD;
        if !drag.started {
            return false;
        }
        drag.applied_to = cursor;
        match drag.kind {
            DragKind::Orbit => self.camera.orbit(drag.anchor, moved, self.viewport),
            DragKind::Pan => self.camera.pan(drag.anchor, moved, self.viewport),
            // Looking follows raw mouse movement instead, as the pointer is locked from now on.
            DragKind::Look => return !had_started,
            DragKind::Carry => {}
        }
        true
    }

    fn scroll(&mut self, lines: f64, bodies: &[Mesh]) {
        if lines == 0.0 {
            return;
        }
        self.start_looking();
        let scale = ZOOM_PER_LINE.powf(lines);
        let aim = self.aim(self.is_looking());
        match self.surface_under(aim, bodies) {
            Some(point) => {
                self.camera.focus_on(point);
                self.camera.zoom(point, scale);
            }
            None => {
                let ahead = self.camera.pivot_plane_point(aim, self.viewport);
                self.camera.dolly(ahead, scale);
            }
        }
    }

    fn key_pressed(&mut self, key: KeyCode, bodies: &[Mesh]) -> bool {
        let shortcut = ModifiersState::CONTROL | ModifiersState::ALT | ModifiersState::SUPER;
        if self.modifiers.intersects(shortcut) {
            return false;
        }
        let was_flying = self.is_flying();
        self.held_keys.insert(key);
        if self.is_flying() {
            self.start_looking();
        }
        if self.is_flying() && !was_flying && self.drag.is_none() {
            // Flying speed follows the distance to whatever is ahead.
            self.camera
                .focus_on(self.anchor(self.viewport / 2.0, bodies));
        }
        if key == FLOOR_LOCK_KEY {
            self.lock_floor(!self.camera.is_floor_locked(), bodies);
            return true;
        }
        match standard_view(key) {
            Some(view) if self.drag.is_none() => {
                self.show(view, bodies);
                true
            }
            _ => self.is_moving(),
        }
    }

    fn key_released(&mut self, key: KeyCode) {
        self.held_keys.remove(&key);
    }

    /// Right (x), ahead (y) and up (z), from whichever movement keys are held.
    fn fly_direction(&self) -> DVec3 {
        let axis = |positive, negative| {
            let held = |key| f64::from(u8::from(self.held_keys.contains(&key)));
            held(positive) - held(negative)
        };
        DVec3::new(
            axis(KeyCode::KeyD, KeyCode::KeyA),
            axis(KeyCode::KeyW, KeyCode::KeyS),
            axis(KeyCode::KeyE, KeyCode::KeyQ),
        )
    }

    /// The nearest body under the cursor, or else the locked sheet, or else the floor.
    fn surface_under(&self, cursor: DVec2, bodies: &[Mesh]) -> Option<DVec3> {
        let ray = self.camera.ray(cursor, self.viewport);
        self.locked_sheet
            .filter(|_| body_under(ray, bodies).is_none())
            .and_then(|sheet| sheet.under(ray))
            .or_else(|| surface_under(ray, bodies))
    }

    /// The surface under the cursor, or failing that the point level with the pivot.
    fn anchor(&self, cursor: DVec2, bodies: &[Mesh]) -> DVec3 {
        self.surface_under(cursor, bodies)
            .unwrap_or_else(|| self.camera.pivot_plane_point(cursor, self.viewport))
    }

    /// What a standard view should turn about: the middle of the body straight ahead, keeping
    /// the detail being looked at, or else the whole model.
    fn view_center(&self, bodies: &[Mesh]) -> DVec3 {
        let ahead = self.camera.ray(self.viewport / 2.0, self.viewport);
        self.straight_ahead(bodies)
            .and_then(|body| center_of([&bodies[body]]))
            .map(|center| ahead.closest_to(center))
            .or_else(|| center_of(bodies))
            .unwrap_or_else(|| self.anchor(self.viewport / 2.0, bodies))
    }
}

fn lines(delta: MouseScrollDelta) -> f64 {
    match delta {
        MouseScrollDelta::LineDelta(_, lines) => f64::from(lines),
        MouseScrollDelta::PixelDelta(pixels) => pixels.y / PIXELS_PER_LINE,
    }
}

fn standard_view(key: KeyCode) -> Option<StandardView> {
    match key {
        KeyCode::Digit1 | KeyCode::Numpad1 => Some(StandardView::Top),
        KeyCode::Digit2 | KeyCode::Numpad2 => Some(StandardView::Bottom),
        KeyCode::Digit3 | KeyCode::Numpad3 => Some(StandardView::Front),
        KeyCode::Digit4 | KeyCode::Numpad4 => Some(StandardView::Back),
        KeyCode::Digit5 | KeyCode::Numpad5 => Some(StandardView::Left),
        KeyCode::Digit6 | KeyCode::Numpad6 => Some(StandardView::Right),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;
    use winit::dpi::PhysicalPosition;
    use winit::event::{DeviceId, TouchPhase};

    use super::super::axes::WorkPlane;
    use super::*;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const FRAME: Duration = Duration::from_millis(16);
    const IN_VIEWPORT: Over = Over::View;
    const OVER_UI: Over = Over::Panel;

    /// A navigator over a single box, with shorthand for the events winit would send.
    struct Rig {
        navigator: Navigator,
        bodies: Vec<Mesh>,
        now: Instant,
    }

    impl Rig {
        fn new() -> Self {
            let mut body = Mesh::default();
            body.push_box(
                Vec3::new(-25.0, -25.0, 0.0),
                Vec3::new(25.0, 25.0, 30.0),
                Vec3::ONE,
            );
            Self {
                navigator: Navigator::new(Camera::close_up(), VIEWPORT),
                bodies: vec![body],
                now: Instant::now(),
            }
        }

        fn send(&mut self, event: WindowEvent, over: Over) -> bool {
            self.navigator.window_event(&event, over, &self.bodies)
        }

        fn button(&mut self, button: MouseButton, state: ElementState, over: Over) {
            let device_id = DeviceId::dummy();
            self.send(
                WindowEvent::MouseInput {
                    device_id,
                    state,
                    button,
                },
                over,
            );
        }

        fn press(&mut self, button: MouseButton) {
            self.button(button, ElementState::Pressed, IN_VIEWPORT);
        }

        /// Holds the right button and moves the mouse just far enough to start looking around.
        fn look(&mut self) {
            self.press(MouseButton::Right);
            let cursor = self.navigator.cursor();
            self.move_to(cursor.x + DRAG_THRESHOLD, cursor.y);
            assert!(self.navigator.is_looking());
        }

        fn release(&mut self, button: MouseButton) {
            self.button(button, ElementState::Released, IN_VIEWPORT);
        }

        fn move_to(&mut self, x: f64, y: f64) -> bool {
            let event = WindowEvent::CursorMoved {
                device_id: DeviceId::dummy(),
                position: PhysicalPosition::new(x, y),
            };
            self.send(event, IN_VIEWPORT)
        }

        fn scroll(&mut self, lines: f32, over: Over) {
            let event = WindowEvent::MouseWheel {
                device_id: DeviceId::dummy(),
                delta: MouseScrollDelta::LineDelta(0.0, lines),
                phase: TouchPhase::Moved,
            };
            self.send(event, over);
        }

        fn hold(&mut self, modifiers: ModifiersState) {
            self.send(WindowEvent::ModifiersChanged(modifiers.into()), IN_VIEWPORT);
        }

        fn key(&mut self, key: KeyCode) -> bool {
            self.navigator.key_pressed(key, &self.bodies)
        }

        fn frames(&mut self, count: u32) {
            for _ in 0..count {
                self.navigator.advance(self.now);
                self.now += FRAME;
            }
        }

        fn eye(&self) -> DVec3 {
            self.navigator.camera.eye()
        }

        /// What is drawn at a pixel, which is where picking should find it.
        fn surface_at(&self, pixel: DVec2) -> DVec3 {
            surface_under(self.navigator.camera.ray(pixel, VIEWPORT), &self.bodies)
                .expect("a surface at that pixel")
        }

        fn pixel(&self, point: DVec3) -> DVec2 {
            let transform = self.navigator.camera.view_projection(VIEWPORT);
            let ndc = transform.project_point3(point.as_vec3()).as_dvec3();
            DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * VIEWPORT
        }

        fn show(&mut self, key: KeyCode) {
            self.key(key);
            self.frames(60);
        }

        fn is_orthographic(&self) -> bool {
            self.navigator.camera.projection() == Projection::Orthographic
        }
    }

    #[test]
    fn zooming_and_panning_hold_the_point_of_a_locked_sheet_under_the_pointer() {
        for plane in [WorkPlane::XZ, WorkPlane::YZ] {
            let sheet = Sheet {
                workspace: Workspace::default(),
                plane,
            };
            // Above the body, where the floor is far behind the sheet.
            let point = plane.axes()[0].direction() * 40.0 + DVec3::Z * 90.0;
            let mut rig = Rig::new();
            rig.navigator.set_locked_sheet(Some(sheet));
            let pointer = rig.pixel(point);
            rig.move_to(pointer.x, pointer.y);
            for lines in [1.0, 2.0, 1.0, -3.0] {
                rig.scroll(lines, IN_VIEWPORT);
                rig.frames(5);
                let drift = rig.pixel(point).distance(pointer);
                assert!(drift < 0.1, "{plane:?}: zooming moved it {drift} pixels");
            }
            rig.hold(ModifiersState::SHIFT);
            rig.press(MouseButton::Left);
            let moved = pointer + DVec2::new(60.0, -40.0);
            rig.move_to(moved.x, moved.y);
            let drift = rig.pixel(point).distance(moved);
            assert!(
                drift < 0.1,
                "{plane:?}: panning left it {drift} pixels away"
            );
        }
    }

    #[test]
    fn a_body_seen_through_a_locked_sheet_is_what_zooming_holds() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        let far = DVec3::new(0.0, -25.0 * eye.y.signum(), 28.0);
        let mut behind = Mesh::default();
        let (min, max) = (far.with_x(-10.0).with_z(0.0), far.with_x(10.0) + DVec3::Y);
        behind.push_box(min.min(max).as_vec3(), min.max(max).as_vec3(), Vec3::ONE);
        rig.bodies = vec![behind];
        rig.navigator.set_locked_sheet(Some(Sheet {
            workspace: Workspace::default(),
            plane: WorkPlane::XZ,
        }));
        let pointer = rig.pixel(far.with_z(15.0));
        let held = rig.surface_at(pointer);
        rig.move_to(pointer.x, pointer.y);
        rig.scroll(3.0, IN_VIEWPORT);
        assert!(rig.pixel(held).distance(pointer) < 0.1);
    }

    #[test]
    fn nothing_moves_without_input() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        rig.move_to(300.0, 300.0);
        rig.navigator.mouse_motion(DVec2::splat(50.0));
        rig.frames(5);
        assert_eq!(rig.eye(), eye);
        assert!(!rig.navigator.is_moving());
    }

    #[test]
    fn right_button_looks_around_without_moving_the_eye() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        rig.press(MouseButton::Right);
        assert!(!rig.navigator.is_looking(), "it may still be a click");
        assert!(rig.navigator.mouse_motion(DVec2::new(40.0, 10.0)));
        assert!(rig.navigator.is_looking());
        assert!(rig.eye().abs_diff_eq(eye, 1e-9));
        assert!(!rig.move_to(700.0, 420.0), "the locked pointer is ignored");

        rig.release(MouseButton::Right);
        assert!(!rig.navigator.is_looking());
        assert!(!rig.navigator.mouse_motion(DVec2::splat(50.0)));
    }

    #[test]
    fn looking_drags_the_scene_along_with_the_mouse() {
        for motion in [DVec2::X, DVec2::NEG_X, DVec2::Y, DVec2::NEG_Y] {
            let mut rig = Rig::new();
            let before = rig.pixel(BODY_CENTER);
            rig.press(MouseButton::Right);
            rig.navigator.mouse_motion(motion * 40.0);
            let moved = rig.pixel(BODY_CENTER) - before;
            assert!(moved.dot(motion) > 20.0, "{motion} moved it {moved}");
        }
    }

    #[test]
    fn movement_keys_fly_whether_or_not_a_button_is_held() {
        for button in [None, Some(MouseButton::Right), Some(MouseButton::Left)] {
            let mut rig = Rig::new();
            if let Some(button) = button {
                rig.press(button);
            }
            let start = rig.eye();
            assert!(rig.key(KeyCode::KeyE), "asks for the first frame");
            rig.frames(5);
            assert!(rig.eye().z > start.z + 1.0, "{button:?}");

            rig.navigator.key_released(KeyCode::KeyE);
            assert!(!rig.navigator.is_moving(), "{button:?} never comes to rest");
            let stopped = rig.eye();
            rig.frames(5);
            assert_eq!(rig.eye(), stopped);
        }
    }

    #[test]
    fn movement_keys_slide_a_flat_view_without_leaving_it() {
        for view in [KeyCode::Digit1, KeyCode::Digit3, KeyCode::Digit6] {
            for (key, scene_moves) in [
                (KeyCode::KeyW, DVec2::Y), // the view goes up, so the scene goes down
                (KeyCode::KeyS, DVec2::NEG_Y),
                (KeyCode::KeyD, DVec2::NEG_X),
                (KeyCode::KeyA, DVec2::X),
            ] {
                let mut rig = Rig::new();
                rig.show(view);
                let shown = rig.navigator.camera.standard_view();
                let before = rig.pixel(BODY_CENTER);
                rig.key(key);
                rig.frames(10);
                let moved = rig.pixel(BODY_CENTER) - before;
                assert!(
                    moved.normalize().dot(scene_moves) > 0.999,
                    "{key:?}: {moved}"
                );
                assert!(rig.is_orthographic());
                assert_eq!(rig.navigator.camera.standard_view(), shown);
            }
        }
    }

    #[test]
    fn a_view_key_is_obeyed_while_flying() {
        let mut rig = Rig::new();
        rig.key(KeyCode::KeyW);
        rig.frames(5);
        rig.show(KeyCode::Digit3);
        assert!(rig.is_orthographic());
        assert_eq!(
            rig.navigator.camera.standard_view(),
            Some(StandardView::Front)
        );
        assert!(
            rig.navigator
                .camera
                .orientation()
                .z_axis
                .abs_diff_eq(DVec3::Y, 1e-9)
        );
    }

    #[test]
    fn flying_speed_follows_the_distance_to_what_is_ahead() {
        let first_steps = |held: Option<MouseButton>| {
            let mut rig = Rig::new();
            rig.navigator.camera = Camera::looking_at(
                DVec3::new(0.0, 0.0, -4000.0), // far beyond the body
                DVec3::new(0.0, -100.0, 130.0),
            );
            if let Some(button) = held {
                rig.press(button);
            }
            let start = rig.eye();
            rig.key(KeyCode::KeyD);
            rig.frames(5);
            rig.eye().distance(start)
        };
        let (free, looking) = (first_steps(None), first_steps(Some(MouseButton::Right)));
        assert!((free - looking).abs() < 1e-6, "{free} and {looking}");
    }

    #[test]
    fn shortcuts_that_share_a_movement_key_do_not_fly() {
        let mut rig = Rig::new();
        rig.hold(ModifiersState::CONTROL);
        assert!(!rig.key(KeyCode::KeyS));
        assert!(!rig.navigator.is_moving());
    }

    #[test]
    fn each_movement_key_flies_its_own_way() {
        // From the start the camera faces roughly -X and +Y.
        let ahead = DVec3::new(-0.6, 0.8, 0.0);
        let right = DVec3::new(0.8, 0.6, 0.0);
        for (key, expected) in [
            (KeyCode::KeyW, ahead),
            (KeyCode::KeyS, -ahead),
            (KeyCode::KeyD, right),
            (KeyCode::KeyA, -right),
            (KeyCode::KeyE, DVec3::Z),
            (KeyCode::KeyQ, -DVec3::Z),
        ] {
            let mut rig = Rig::new();
            let start = rig.eye();
            rig.press(MouseButton::Right);
            rig.key(key);
            rig.frames(4);
            let direction = (rig.eye() - start).normalize();
            assert!(direction.dot(expected) > 0.99, "{key:?} went {direction}");
        }
    }

    #[test]
    fn shift_sprints() {
        let travelled = |modifiers| {
            let mut rig = Rig::new();
            let start = rig.eye();
            rig.press(MouseButton::Right);
            rig.hold(modifiers);
            rig.key(KeyCode::KeyD);
            rig.frames(10);
            rig.eye().distance(start)
        };
        assert!(travelled(ModifiersState::SHIFT) > 2.0 * travelled(ModifiersState::empty()));
    }

    #[test]
    fn first_step_after_a_pause_is_no_leap() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Right);
        rig.key(KeyCode::KeyD);
        rig.frames(3);
        rig.navigator.key_released(KeyCode::KeyD);
        rig.frames(1);
        rig.now += Duration::from_secs(60);

        rig.key(KeyCode::KeyD);
        let start = rig.eye();
        rig.frames(1);
        assert_eq!(rig.eye(), start);
        rig.now += Duration::from_secs(5); // a stall mid-flight
        rig.frames(1);
        assert!(rig.eye().distance(start) < 50.0);
    }

    #[test]
    fn middle_drag_orbits_the_surface_under_the_cursor() {
        let mut rig = Rig::new();
        rig.move_to(600.0, 420.0);
        let anchor = rig.surface_at(DVec2::new(600.0, 420.0));
        let distance = rig.eye().distance(anchor);
        rig.press(MouseButton::Middle);
        assert!(rig.move_to(760.0, 440.0));
        assert!(rig.eye().distance(DVec3::new(95.0, -125.0, 95.0)) > 20.0);
        assert!((rig.eye().distance(anchor) - distance).abs() < 1e-6);
        rig.release(MouseButton::Middle);
        assert!(!rig.move_to(100.0, 100.0));
    }

    #[test]
    fn shift_middle_drag_keeps_the_grabbed_surface_under_the_cursor() {
        let mut rig = Rig::new();
        rig.move_to(600.0, 420.0);
        let grabbed = rig.surface_at(DVec2::new(600.0, 420.0));
        rig.hold(ModifiersState::SHIFT);
        rig.press(MouseButton::Middle);
        rig.hold(ModifiersState::empty()); // letting go of Shift mid-drag changes nothing
        rig.move_to(650.0, 440.0);
        rig.move_to(680.0, 390.0);
        let now_there = rig.surface_at(DVec2::new(680.0, 390.0));
        assert!(now_there.abs_diff_eq(grabbed, 1e-6), "{now_there}");
    }

    #[test]
    fn scrolling_zooms_towards_the_surface_under_the_cursor() {
        let mut rig = Rig::new();
        let cursor = DVec2::new(560.0, 430.0);
        rig.move_to(cursor.x, cursor.y);
        let target = rig.surface_at(cursor);
        let distance = rig.eye().distance(target);
        rig.scroll(3.0, IN_VIEWPORT);
        assert!(rig.eye().distance(target) < distance * 0.7);
        assert!(rig.surface_at(cursor).abs_diff_eq(target, 1e-6));
        rig.scroll(-3.0, IN_VIEWPORT);
        assert!((rig.eye().distance(target) - distance).abs() < 1e-6);
    }

    /// On the corner of the box, well away from the middle of the view.
    const OFF_CENTER: DVec2 = DVec2::new(560.0, 430.0);

    /// A rig in a free view, then in two flat ones, with the pointer over something off-centre.
    fn rigs_pointing_off_center() -> [(Rig, DVec3); 3] {
        [None, Some(KeyCode::Digit1), Some(KeyCode::Digit3)].map(|view| {
            let mut rig = Rig::new();
            if let Some(view) = view {
                rig.show(view);
            }
            rig.move_to(OFF_CENTER.x, OFF_CENTER.y);
            let target = rig.surface_at(OFF_CENTER);
            (rig, target)
        })
    }

    #[test]
    fn what_is_pointed_at_stays_under_the_pointer_throughout_a_zoom() {
        for (mut rig, target) in rigs_pointing_off_center() {
            for lines in [1.0; 12].into_iter().chain([-1.0; 20]) {
                rig.scroll(lines, IN_VIEWPORT);
                for _ in 0..4 {
                    rig.frames(1);
                    let off = rig.pixel(target).distance(OFF_CENTER);
                    assert!(off < 0.5, "it is {off} pixels away");
                }
            }
        }
    }

    #[test]
    fn a_hand_that_drifts_while_scrolling_never_makes_the_view_slide() {
        for (mut rig, _) in rigs_pointing_off_center() {
            for step in 0..12 {
                let cursor = OFF_CENTER + DVec2::new(5.0, 3.0) * f64::from(step);
                rig.move_to(cursor.x, cursor.y);
                let target = rig.surface_at(cursor);
                rig.scroll(1.0, IN_VIEWPORT);
                rig.frames(4);
                let off = rig.pixel(target).distance(cursor);
                assert!(off < 0.5, "step {step}: it is {off} pixels away");
            }
        }
    }

    #[test]
    fn zooming_in_on_the_locked_floor_stops_there_without_sliding() {
        let mut rig = Rig::new();
        rig.key(KeyCode::KeyG);
        let cursor = DVec2::new(300.0, 600.0);
        rig.move_to(cursor.x, cursor.y);
        let target = rig.surface_at(cursor);
        assert!(target.z.abs() < 1e-9, "{target} is not on the floor");
        for _ in 0..60 {
            rig.scroll(1.0, IN_VIEWPORT);
            rig.frames(2);
            assert!(rig.eye().z >= 1.0 - 1e-6, "{}", rig.eye());
            let off = rig.pixel(target).distance(cursor);
            assert!(off < 0.5, "it is {off} pixels away");
        }
        assert!(rig.eye().z < 1.01, "{}", rig.eye());
        assert!(!rig.navigator.is_moving());
    }

    #[test]
    fn the_body_pointed_at_is_under_the_pointer_or_straight_ahead() {
        let mut rig = Rig::new();
        let pointed_at = |rig: &Rig| rig.navigator.pointed_at(&rig.bodies);
        rig.move_to(5.0, 5.0);
        assert_eq!(pointed_at(&rig), None);
        assert_eq!(rig.navigator.straight_ahead(&rig.bodies), Some(0));
        rig.look();
        assert_eq!(pointed_at(&rig), Some(0), "it is straight ahead");
        rig.release(MouseButton::Right);
        rig.move_to(OFF_CENTER.x, OFF_CENTER.y);
        assert_eq!(pointed_at(&rig), Some(0));
        rig.press(MouseButton::Left);
        assert_eq!(pointed_at(&rig), Some(0), "it may still be a click");
        rig.move_to(OFF_CENTER.x + 9.0, OFF_CENTER.y);
        assert_eq!(pointed_at(&rig), None, "the view is being dragged");
    }

    #[test]
    fn scrolling_sideways_does_nothing() {
        let (mut rig, target) = rigs_pointing_off_center().into_iter().next().unwrap();
        rig.scroll(0.0, IN_VIEWPORT);
        rig.frames(30);
        assert!(rig.pixel(target).distance(OFF_CENTER) < 0.01);
    }

    #[test]
    fn scrolling_at_the_sky_keeps_moving() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Right);
        rig.navigator.mouse_motion(DVec2::new(0.0, 500.0));
        rig.release(MouseButton::Right);
        let start = rig.eye();
        for _ in 0..40 {
            rig.scroll(1.0, IN_VIEWPORT);
        }
        assert!(rig.eye().distance(start) > 500.0);
    }

    #[test]
    fn number_keys_choose_views_from_either_part_of_the_keyboard() {
        for (digit, numpad, axis) in [
            (KeyCode::Digit1, KeyCode::Numpad1, DVec3::Z),
            (KeyCode::Digit2, KeyCode::Numpad2, DVec3::NEG_Z),
            (KeyCode::Digit3, KeyCode::Numpad3, DVec3::NEG_Y),
            (KeyCode::Digit4, KeyCode::Numpad4, DVec3::Y),
            (KeyCode::Digit5, KeyCode::Numpad5, DVec3::NEG_X),
            (KeyCode::Digit6, KeyCode::Numpad6, DVec3::X),
        ] {
            for key in [digit, numpad] {
                let mut rig = Rig::new();
                assert!(rig.key(key));
                assert!(rig.navigator.is_moving());
                rig.frames(60);
                assert!(!rig.navigator.is_moving());
                assert!(rig.is_orthographic());
                let sight = rig.navigator.camera.ray(VIEWPORT / 2.0, VIEWPORT).direction;
                assert!(
                    sight.abs_diff_eq(-axis, 1e-9),
                    "{key:?} looks along {sight}"
                );
            }
        }
    }

    #[test]
    fn view_keys_are_ignored_mid_drag_and_with_shortcuts() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Middle);
        assert!(!rig.key(KeyCode::Digit1));
        rig.release(MouseButton::Middle);
        for modifiers in [ModifiersState::CONTROL, ModifiersState::ALT] {
            rig.hold(modifiers);
            assert!(!rig.key(KeyCode::Digit1));
        }
        assert!(!rig.navigator.is_moving());
    }

    #[test]
    fn input_meant_for_the_ui_never_moves_the_camera() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        for button in [MouseButton::Right, MouseButton::Middle] {
            rig.button(button, ElementState::Pressed, OVER_UI);
            assert!(!rig.navigator.is_button_held());
        }
        rig.scroll(3.0, OVER_UI);
        assert_eq!(rig.eye(), eye);
    }

    #[test]
    fn a_button_that_stays_in_place_clicks() {
        let mut rig = Rig::new();
        rig.move_to(300.0, 200.0);
        rig.press(MouseButton::Left);
        assert!(!rig.navigator.is_dragging(), "it may still be a click");
        rig.move_to(302.0, 201.0);
        assert_eq!(rig.navigator.take_clicks(), []);
        rig.release(MouseButton::Left);
        let clicks = rig.navigator.take_clicks();
        let places: Vec<_> = clicks.iter().map(|click| click.cursor).collect();
        assert_eq!(places, [DVec2::new(300.0, 200.0)]);
        assert_eq!(rig.navigator.take_clicks(), [], "counted twice");

        rig.press(MouseButton::Left);
        rig.move_to(340.0, 200.0);
        assert!(rig.navigator.is_dragging());
        rig.move_to(302.0, 201.0);
        rig.release(MouseButton::Left);
        rig.press(MouseButton::Middle);
        rig.release(MouseButton::Middle);
        rig.hold(ModifiersState::SHIFT);
        rig.press(MouseButton::Left);
        rig.release(MouseButton::Left);
        rig.hold(ModifiersState::empty());
        rig.button(MouseButton::Left, ElementState::Pressed, OVER_UI);
        rig.release(MouseButton::Left);
        assert_eq!(rig.navigator.take_clicks(), []);
    }

    #[test]
    fn a_click_knows_whether_ctrl_was_held_as_it_began() {
        let mut rig = Rig::new();
        for (before, after) in [(false, false), (true, true), (true, false), (false, true)] {
            let hold = |rig: &mut Rig, is_held| {
                rig.hold(if is_held {
                    ModifiersState::CONTROL
                } else {
                    ModifiersState::empty()
                });
            };
            hold(&mut rig, before);
            rig.press(MouseButton::Left);
            hold(&mut rig, after);
            rig.release(MouseButton::Left);
            let clicks = rig.navigator.take_clicks();
            let held: Vec<_> = clicks.iter().map(|click| click.with_ctrl).collect();
            assert_eq!(held, [before]);
        }
    }

    fn buttons_clicked(rig: &mut Rig) -> Vec<MouseButton> {
        let clicks = rig.navigator.take_clicks();
        clicks.iter().map(|click| click.button).collect()
    }

    #[test]
    fn a_quick_right_click_leaves_the_view_alone() {
        let mut rig = Rig::new();
        let before = rig.pixel(BODY_CENTER);
        rig.move_to(300.0, 200.0);
        rig.press(MouseButton::Right);
        // An unsteady hand, as the mouse itself reports it and as the pointer shows it.
        rig.navigator.mouse_motion(DVec2::new(5.0, -3.0));
        rig.move_to(302.0, 199.0);
        assert!(!rig.navigator.is_looking(), "the pointer would vanish");
        rig.release(MouseButton::Right);
        let clicks = rig.navigator.take_clicks();
        assert_eq!(clicks.len(), 1);
        assert_eq!(clicks[0].button, MouseButton::Right);
        assert_eq!(clicks[0].cursor, DVec2::new(300.0, 200.0), "where it began");
        assert_eq!(rig.pixel(BODY_CENTER), before);
    }

    #[test]
    fn using_the_right_button_to_look_is_never_a_click() {
        let uses: [fn(&mut Rig); 4] = [
            |rig| {
                rig.move_to(330.0, 200.0);
            },
            // Against the edge of the screen the pointer cannot follow the mouse.
            |rig| {
                rig.navigator.mouse_motion(DVec2::X * 100.0);
            },
            |rig| rig.scroll(1.0, IN_VIEWPORT),
            |rig| {
                rig.key(KeyCode::KeyW);
                rig.navigator.key_released(KeyCode::KeyW);
            },
        ];
        for (index, act) in uses.into_iter().enumerate() {
            let mut rig = Rig::new();
            rig.move_to(300.0, 200.0);
            rig.press(MouseButton::Right);
            act(&mut rig);
            assert!(rig.navigator.is_looking(), "use {index}");
            rig.release(MouseButton::Right);
            assert_eq!(buttons_clicked(&mut rig), [], "use {index}");
        }
        let mut rig = Rig::new();
        rig.key(KeyCode::KeyD);
        rig.press(MouseButton::Right);
        rig.release(MouseButton::Right);
        assert_eq!(buttons_clicked(&mut rig), [], "already flying");
    }

    #[test]
    fn a_grip_is_carried_without_moving_the_view() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        rig.move_to(300.0, 200.0);
        rig.button(MouseButton::Left, ElementState::Pressed, Over::Grip);
        assert!(rig.navigator.is_gripping() && !rig.navigator.is_carrying());
        assert!(!rig.move_to(302.0, 200.0));
        assert!(rig.move_to(360.0, 240.0), "asks to be drawn");
        assert!(rig.navigator.is_carrying());
        assert_eq!(rig.eye(), eye);
        rig.release(MouseButton::Left);
        assert!(!rig.navigator.is_gripping());
        assert_eq!(buttons_clicked(&mut rig), []);

        rig.button(MouseButton::Left, ElementState::Pressed, Over::Grip);
        rig.release(MouseButton::Left);
        assert_eq!(buttons_clicked(&mut rig), [], "reaches what is behind");
        // The other buttons are for the view, whatever is under the pointer.
        rig.button(MouseButton::Right, ElementState::Pressed, Over::Grip);
        rig.move_to(500.0, 240.0);
        assert!(rig.navigator.is_looking());
    }

    #[test]
    fn a_drag_ends_even_when_released_over_the_ui() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Middle);
        rig.button(MouseButton::Middle, ElementState::Released, OVER_UI);
        assert!(!rig.navigator.is_button_held());
    }

    #[test]
    fn only_the_button_that_started_a_drag_ends_it() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Right);
        rig.press(MouseButton::Middle);
        rig.release(MouseButton::Middle);
        assert!(rig.navigator.is_button_held());
        rig.release(MouseButton::Right);
        assert!(!rig.navigator.is_button_held());
    }

    #[test]
    fn nudging_the_wheel_while_pressing_it_is_ignored() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Middle);
        let eye = rig.eye();
        rig.scroll(1.0, IN_VIEWPORT);
        assert_eq!(rig.eye(), eye);
    }

    #[test]
    fn losing_focus_lets_go_of_everything() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Right);
        rig.hold(ModifiersState::SHIFT);
        rig.key(KeyCode::KeyW);
        rig.send(WindowEvent::Focused(false), IN_VIEWPORT);
        assert!(!rig.navigator.is_button_held());
        rig.press(MouseButton::Right);
        assert!(!rig.navigator.is_moving(), "W is still held");
    }

    const BODY_CENTER: DVec3 = DVec3::new(0.0, 0.0, 15.0);
    const VIEW_KEYS: [KeyCode; 6] = [
        KeyCode::Digit1,
        KeyCode::Digit2,
        KeyCode::Digit3,
        KeyCode::Digit4,
        KeyCode::Digit5,
        KeyCode::Digit6,
    ];

    #[test]
    fn a_view_key_finds_the_model_when_it_is_not_in_the_middle() {
        for key in VIEW_KEYS {
            let mut rig = Rig::new();
            rig.press(MouseButton::Right);
            rig.navigator.mouse_motion(DVec2::new(250.0, 0.0)); // turn away, towards bare floor
            rig.release(MouseButton::Right);
            let offset = rig.pixel(BODY_CENTER).distance(VIEWPORT / 2.0);
            assert!(offset > 200.0, "only {offset} px away");
            rig.show(key);
            let shown = rig.pixel(BODY_CENTER);
            assert!(shown.abs_diff_eq(VIEWPORT / 2.0, 0.5), "{key:?}: {shown}");
        }
    }

    #[test]
    fn a_view_key_shows_the_middle_of_the_sheet_while_there_is_no_model() {
        let mut rig = Rig::new();
        rig.bodies.clear();
        let workspace = Workspace::default().resized(0, 300.0).resized(1, 200.0);
        rig.navigator.set_workspace(workspace);
        let middles = [0.0, 0.0, 150.0, 150.0, 100.0, 100.0];
        // Back to the first, which has to come down to the floor again.
        for (key, height) in VIEW_KEYS
            .into_iter()
            .zip(middles)
            .chain([(KeyCode::Digit1, 0.0)])
        {
            rig.show(key);
            let shown = rig.pixel(DVec3::Z * height);
            assert!(shown.abs_diff_eq(VIEWPORT / 2.0, 0.5), "{key:?}: {shown}");
        }
    }

    #[test]
    fn finding_the_model_is_a_glide_not_a_jump() {
        let mut rig = Rig::new();
        rig.press(MouseButton::Right);
        rig.navigator.mouse_motion(DVec2::new(250.0, 0.0));
        rig.release(MouseButton::Right);
        let mut previous = rig.pixel(BODY_CENTER);
        rig.key(KeyCode::Digit3);
        assert!(rig.pixel(BODY_CENTER).distance(previous) < 0.5);
        while rig.navigator.is_moving() {
            rig.frames(1);
            let current = rig.pixel(BODY_CENTER);
            assert!(
                current.distance(previous) < 120.0,
                "{previous} to {current}"
            );
            previous = current;
        }
    }

    #[test]
    fn going_through_the_views_does_not_drift() {
        let mut rig = Rig::new();
        let offset = |rig: &Rig| rig.pixel(BODY_CENTER).distance(VIEWPORT / 2.0);
        rig.show(KeyCode::Digit3);
        let mut previous = offset(&rig);
        for key in VIEW_KEYS.into_iter().chain([KeyCode::Digit3]) {
            rig.show(key);
            let current = offset(&rig);
            assert!(current < previous + 0.5, "{key:?}: {previous} to {current}");
            previous = current;
        }
        assert!(previous < 1.0, "ended {previous} px off centre");
    }

    #[test]
    fn a_view_key_stays_with_the_detail_being_looked_at() {
        let detail = DVec3::new(20.0, 0.0, 26.0);
        let mut rig = Rig::new();
        rig.show(KeyCode::Digit3);
        let from = rig.pixel(detail);
        rig.move_to(from.x, from.y);
        rig.hold(ModifiersState::SHIFT);
        rig.press(MouseButton::Middle);
        rig.move_to(VIEWPORT.x / 2.0, VIEWPORT.y / 2.0);
        rig.release(MouseButton::Middle);
        rig.hold(ModifiersState::empty());
        rig.show(KeyCode::Digit1);
        assert!(rig.pixel(detail).abs_diff_eq(VIEWPORT / 2.0, 0.5));
    }

    #[test]
    fn left_drag_orbits_and_shift_left_drag_pans_like_the_middle_button() {
        for modifiers in [ModifiersState::empty(), ModifiersState::SHIFT] {
            let eye_after = |button| {
                let mut rig = Rig::new();
                rig.move_to(600.0, 420.0);
                rig.hold(modifiers);
                rig.press(button);
                assert!(rig.move_to(680.0, 390.0));
                rig.release(button);
                assert!(!rig.move_to(100.0, 100.0));
                rig.eye()
            };
            let left = eye_after(MouseButton::Left);
            assert!(left.distance(Rig::new().eye()) > 5.0);
            assert_eq!(left, eye_after(MouseButton::Middle));
        }
    }

    #[test]
    fn a_click_with_an_unsteady_hand_changes_nothing() {
        let mut rig = Rig::new();
        rig.show(KeyCode::Digit3);
        let eye = rig.eye();
        rig.move_to(600.0, 420.0);
        rig.press(MouseButton::Left);
        rig.move_to(600.0, 420.0);
        rig.move_to(602.0, 421.0);
        rig.release(MouseButton::Left);
        assert!(rig.is_orthographic());
        assert!((rig.eye() - eye).with_y(0.0).length() < 1e-9);
    }

    #[test]
    fn scrolling_while_looking_moves_towards_what_is_straight_ahead() {
        let mut rig = Rig::new();
        let ahead = rig.surface_at(VIEWPORT / 2.0);
        let distance = rig.eye().distance(ahead);
        rig.move_to(200.0, 700.0); // where the hidden pointer was left does not matter
        rig.press(MouseButton::Right);
        rig.scroll(3.0, IN_VIEWPORT);
        assert!(rig.eye().distance(ahead) < distance * 0.7);
        assert!(rig.surface_at(VIEWPORT / 2.0).abs_diff_eq(ahead, 1e-6));
        rig.scroll(-3.0, IN_VIEWPORT);
        assert!((rig.eye().distance(ahead) - distance).abs() < 1e-6);
        assert!(rig.navigator.is_looking());
    }

    #[test]
    fn g_toggles_the_floor_lock_unless_it_is_a_shortcut() {
        let mut rig = Rig::new();
        assert!(rig.key(KeyCode::KeyG));
        assert!(rig.navigator.camera.is_floor_locked());
        rig.hold(ModifiersState::CONTROL);
        rig.key(KeyCode::KeyG);
        assert!(rig.navigator.camera.is_floor_locked());
        rig.hold(ModifiersState::empty());
        rig.key(KeyCode::KeyG);
        assert!(!rig.navigator.camera.is_floor_locked());
    }

    #[test]
    fn locking_the_floor_from_below_brings_the_body_back_into_view() {
        let mut rig = Rig::new();
        rig.move_to(640.0, 420.0);
        rig.press(MouseButton::Left);
        rig.move_to(640.0, 150.0);
        rig.release(MouseButton::Left);
        assert!(rig.eye().z < 0.0);
        rig.navigator.lock_floor(true, &rig.bodies);
        rig.frames(120);
        assert!(rig.eye().z > 0.0);
        let shown = rig.pixel(BODY_CENTER);
        assert!(shown.distance(VIEWPORT / 2.0) < 250.0, "{shown}");
    }

    fn workspace(side: f64) -> [DVec3; 2] {
        [
            DVec3::new(-side / 2.0, -side / 2.0, 0.0),
            DVec3::new(side / 2.0, side / 2.0, side),
        ]
    }

    #[test]
    fn a_growing_workspace_is_kept_in_view() {
        let mut rig = Rig::new();
        let [min, max] = workspace(250.0);
        rig.navigator.camera = Camera::framing(min, max);
        // Typing 3000 passes through smaller sizes, and through ones that do not fit.
        let sizes = [250.0, 3.0, 30.0, 300.0, 3000.0];
        for (index, pair) in sizes.windows(2).enumerate() {
            rig.navigator
                .follow_workspace(workspace(pair[0]), workspace(pair[1]), 44.0, index > 0);
        }
        rig.frames(120);
        assert!(rig.navigator.camera.sees(workspace(3000.0), VIEWPORT, 44.0));
        assert!(!rig.navigator.is_moving());
    }

    #[test]
    fn a_close_up_is_left_alone_when_the_workspace_changes() {
        let mut rig = Rig::new();
        let eye = rig.eye();
        assert!(!rig.navigator.camera.sees(workspace(250.0), VIEWPORT, 44.0));
        for (before, after, mid_edit) in [(250.0, 3.0, false), (3.0, 3000.0, true)] {
            rig.navigator
                .follow_workspace(workspace(before), workspace(after), 44.0, mid_edit);
        }
        rig.frames(60);
        assert_eq!(rig.eye(), eye);
    }
}
