//! Viewport camera in double-precision millimetres: orbit, pan, zoom, fly and standard views.
//!
//! The world is Z-up. At zero yaw and pitch the camera looks along +Y with +X to its right.

use std::f64::consts::{FRAC_PI_2, PI, TAU};
use std::time::Duration;

use glam::{DMat3, DMat4, DVec2, DVec3, DVec4, FloatExt, Mat4};

use super::axes::WorkPlane;

use super::picking::Ray;

/// The four sides of the window, and the plane in front of the camera.
const WINDOW_SIDES: usize = 5;
const VERTICAL_FOV: f64 = 45.0_f64.to_radians();
const NEAR_PLANE: f64 = 0.1;
/// How far an orthographic view reaches in front of and behind its pivot, beyond `distance`.
const ORTHOGRAPHIC_REACH: f64 = 100_000.0;
const DISTANCE_LIMITS: (f64, f64) = (1.0, 1_000_000.0);
/// Less of a horizontal part of a direction than this is none.
const LEVEL: f64 = 1e-9;
/// How close to the floor the camera may come while it is above it.
const FLOOR_CLEARANCE: f64 = 1.0;
/// How steeply the camera looks down, at least, after being brought up from below the floor.
const SURFACING_PITCH: f64 = -20.0_f64.to_radians();
/// How quickly the camera rises back above the floor, as a rate per second.
const RISE_RATE: f64 = 12.0;
/// Within this of the clearance the last of a rise is taken in one step.
const RISE_SNAP: f64 = 0.01;
/// How quickly the camera glides back to see more, as a rate per second.
const RETREAT_RATE: f64 = 12.0;
/// Within this share of the distance, the last of a retreat is taken in one step.
const RETREAT_SNAP: f64 = 1e-3;
/// How much further back to go than would only just show something.
const VIEW_MARGIN: f64 = 1.1;
/// The least of the window's height to fit things into, however much of it is covered.
const LEAST_CLEAR_SHARE: f64 = 0.2;
/// Less than this is rounding error, not a camera that still has to move.
const HEIGHT_TOLERANCE: f64 = 1e-6;
const FRAMING_DIRECTION: DVec3 = DVec3::new(95.0, -125.0, 75.0);
const TRANSITION: Duration = Duration::from_millis(350);
/// Fly speed, in pivot distances per second.
const FLY_RATE: f64 = 0.6;
/// The slowest fly speed, in mm/s.
const MIN_FLY_SPEED: f64 = 20.0;
const SPRINT_FACTOR: f64 = 3.0;

/// A direction to look at the model from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StandardView {
    Top,
    Bottom,
    Front,
    Back,
    Left,
    Right,
}

impl StandardView {
    pub const ALL: [Self; 6] = [
        Self::Top,
        Self::Bottom,
        Self::Front,
        Self::Back,
        Self::Left,
        Self::Right,
    ];

    pub fn name(self) -> &'static str {
        match self {
            Self::Top => "Top",
            Self::Bottom => "Bottom",
            Self::Front => "Front",
            Self::Back => "Back",
            Self::Left => "Left",
            Self::Right => "Right",
        }
    }

    /// The one that is seen face on.
    pub fn plane(self) -> WorkPlane {
        match self {
            Self::Top | Self::Bottom => WorkPlane::XY,
            Self::Front | Self::Back => WorkPlane::XZ,
            Self::Left | Self::Right => WorkPlane::YZ,
        }
    }

    fn heading(self) -> Heading {
        let (yaw, pitch) = match self {
            Self::Top => (0.0, -FRAC_PI_2),
            Self::Bottom => (0.0, FRAC_PI_2),
            Self::Front => (0.0, 0.0),
            Self::Back => (PI, 0.0),
            Self::Left => (-FRAC_PI_2, 0.0),
            Self::Right => (FRAC_PI_2, 0.0),
        };
        Heading { yaw, pitch }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Projection {
    Perspective,
    Orthographic,
}

impl Projection {
    pub fn name(self) -> &'static str {
        match self {
            Self::Perspective => "Perspective",
            Self::Orthographic => "Orthographic",
        }
    }
}

/// Where the camera points. Yaw turns left about +Z; pitch looks up, to ±90° inclusive.
#[derive(Clone, Copy, Debug)]
struct Heading {
    yaw: f64,
    pitch: f64,
}

impl Heading {
    /// Right, up and forward. Right depends on yaw alone, so looking straight down is well defined.
    fn basis(self) -> DMat3 {
        let (yaw_sin, yaw_cos) = self.yaw.sin_cos();
        let (pitch_sin, pitch_cos) = self.pitch.sin_cos();
        let right = DVec3::new(yaw_cos, yaw_sin, 0.0);
        let forward = DVec3::new(-yaw_sin * pitch_cos, yaw_cos * pitch_cos, pitch_sin);
        DMat3::from_cols(right, right.cross(forward), forward)
    }

    /// Turns by radians to the right and up, stopping at straight up and straight down.
    fn turned(self, turn: DVec2) -> Self {
        Self {
            yaw: self.yaw - turn.x,
            pitch: (self.pitch + turn.y).clamp(-FRAC_PI_2, FRAC_PI_2),
        }
    }

    /// The same direction as `self`, expressed within half a turn of `reference`.
    fn nearest_to(self, reference: Self) -> Self {
        let turn = (self.yaw - reference.yaw + PI).rem_euclid(TAU) - PI;
        Self {
            yaw: reference.yaw + turn,
            pitch: self.pitch,
        }
    }

    fn lerp(self, end: Self, t: f64) -> Self {
        Self {
            yaw: self.yaw.lerp(end.yaw, t),
            pitch: self.pitch.lerp(end.pitch, t),
        }
    }

    fn matches(self, other: Self) -> bool {
        let other = other.nearest_to(self);
        (self.yaw - other.yaw).abs() < 1e-9 && (self.pitch - other.pitch).abs() < 1e-9
    }
}

/// An animated change of heading.
#[derive(Clone, Copy, Debug)]
struct Turn {
    from: Heading,
    to: Heading,
    /// 0 at `from`, 1 at `to`.
    progress: f64,
}

/// An animated sideways move, applied bit by bit so that panning meanwhile still works.
#[derive(Clone, Copy, Debug)]
struct Glide {
    shift: DVec3,
    progress: f64,
}

/// Looks at `pivot` from `distance` away. Orthographic scale also follows `distance`, so
/// changing projection keeps whatever is level with the pivot the same size.
pub struct Camera {
    pivot: DVec3,
    distance: f64,
    heading: Heading,
    turn: Option<Turn>,
    glide: Option<Glide>,
    /// The pivot distance being glided back to.
    retreat: Option<f64>,
    projection: Projection,
    /// 0 when fully orthographic, 1 when fully perspective, between while changing.
    projection_progress: f64,
    floor_locked: bool,
    /// Set by the Bottom view, the one way to pass beneath a locked floor.
    allowed_beneath: bool,
}

impl Camera {
    pub fn looking_at(target: DVec3, eye: DVec3) -> Self {
        let offset = target - eye;
        Self {
            pivot: target,
            distance: offset.length(),
            heading: Heading {
                yaw: (-offset.x).atan2(offset.y),
                pitch: (offset.z / offset.length()).asin(),
            },
            turn: None,
            glide: None,
            retreat: None,
            projection: Projection::Perspective,
            projection_progress: 1.0,
            floor_locked: false,
            allowed_beneath: false,
        }
    }

    /// Looks down from the front right, far enough back to see the whole box.
    pub fn framing(min: DVec3, max: DVec3) -> Self {
        let radius = (max - min).length() / 2.0;
        let distance = radius / (VERTICAL_FOV / 2.0).sin() * VIEW_MARGIN;
        let center = (min + max) / 2.0;
        Self::looking_at(center, center + FRAMING_DIRECTION.normalize() * distance)
    }

    pub fn eye(&self) -> DVec3 {
        self.pivot - self.forward() * self.distance
    }

    pub fn projection(&self) -> Projection {
        self.projection
    }

    /// World to clip space, with reversed-Z depth.
    ///
    /// Both projections agree at the pivot, so blending their depth rows gives a true
    /// perspective whose viewpoint recedes to infinity as it becomes orthographic.
    pub fn clip_from_world(&self, viewport: DVec2) -> DMat4 {
        let perspective = self.perspectivity();
        let orthographic = (1.0 - perspective) * self.distance;
        let depth_range = 2.0 * self.orthographic_reach();
        let half_extent = half_extent_at_unit_depth(viewport);
        let projection = DMat4::from_cols(
            DVec4::X / half_extent.x,
            DVec4::Y / half_extent.y,
            DVec4::new(0.0, 0.0, orthographic / depth_range, -perspective),
            DVec4::new(
                0.0,
                0.0,
                perspective * NEAR_PLANE + orthographic / 2.0,
                orthographic,
            ),
        );
        let basis = self.heading.basis();
        let to_view = DMat3::from_cols(basis.x_axis, basis.y_axis, -basis.z_axis).transpose();
        let view = DMat4::from_mat3(to_view) * DMat4::from_translation(-self.eye());
        projection * view
    }

    /// Where a point appears, in pixels from the top left, unless it is behind the camera.
    pub fn pixel_of(&self, point: DVec3, viewport: DVec2) -> Option<DVec2> {
        let clip = self.clip_from_world(viewport) * point.extend(1.0);
        let ndc = clip.truncate() / clip.w;
        (clip.w > 0.0 && ndc.z <= 1.0)
            .then(|| DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * viewport)
    }

    /// How far, in pixels, something at a point goes on screen for each millimetre along X, Y and Z.
    pub fn pixels_per_millimetre(&self, point: DVec3, viewport: DVec2) -> Option<[DVec2; 3]> {
        let from = self.pixel_of(point, viewport)?;
        // Short enough for perspective to make no difference.
        let step = self.sight_to(point).length() * 1e-4;
        let along = |axis: DVec3| {
            let to = self.pixel_of(point + axis * step, viewport)?;
            Some((to - from) / step)
        };
        Some([along(DVec3::X)?, along(DVec3::Y)?, along(DVec3::Z)?])
    }

    /// Whether a box, given by two opposite corners, will be wholly in view once any movement
    /// has finished. `covered` is how many pixels along the bottom of the window are hidden.
    pub fn sees(&self, bounds: [DVec3; 2], viewport: DVec2, covered: f64) -> bool {
        self.retreat.unwrap_or(self.distance) >= self.distance_to_see(bounds, viewport, covered)
    }

    /// Glides back until a whole box is in view, keeping the angle. Never moves closer.
    pub fn back_off_to_see(&mut self, bounds: [DVec3; 2], viewport: DVec2, covered: f64) {
        if !self.sees(bounds, viewport, covered) {
            let distance = self.distance_to_see(bounds, viewport, covered) * VIEW_MARGIN;
            self.retreat = Some(distance.min(DISTANCE_LIMITS.1));
        }
    }

    /// The least pivot distance at which every corner of a box is inside the window.
    fn distance_to_see(&self, bounds: [DVec3; 2], viewport: DVec2, covered: f64) -> f64 {
        let heading = self.aimed();
        let to_view = heading.basis().transpose();
        let perspective = self.target_progress();
        // Kept clear at the top as well, so that the box stays in the middle.
        let clear = (1.0 - 2.0 * covered / viewport.y).max(LEAST_CLEAR_SHARE);
        let half_extent = half_extent_at_unit_depth(viewport) * DVec2::new(1.0, clear);
        corners_of(bounds)
            .map(|corner| {
                let corner = to_view * (corner - self.pivot);
                // Half the window covers the extent times the depth, which in perspective is
                // the pivot's distance plus how far the corner is beyond it.
                let depth = (corner.truncate().abs() / half_extent).max_element();
                depth.max(NEAR_PLANE) - perspective * corner.z
            })
            .fold(0.0, f64::max)
    }

    /// Whether any part of a box, given by two opposite corners, may be inside the window.
    pub fn has_in_view(&self, bounds: [DVec3; 2], viewport: DVec2) -> bool {
        let corners: Vec<_> = corners_of(bounds)
            .map(|corner| self.depths_in_window(corner, viewport))
            .collect();
        // All of it is outside only if all of it is beyond the same side.
        (0..WINDOW_SIDES).all(|side| corners.iter().any(|depths| depths[side] >= 0.0))
    }

    /// How far inside each side of the window, and in front of the camera, a point is.
    fn depths_in_window(&self, point: DVec3, viewport: DVec2) -> [f64; WINDOW_SIDES] {
        let clip = self.clip_from_world(viewport) * point.extend(1.0);
        [
            clip.w + clip.x,
            clip.w - clip.x,
            clip.w + clip.y,
            clip.w - clip.y,
            clip.w - clip.z,
        ]
    }

    /// The part of a line that lands inside the window, as shares of the way along it.
    pub fn visible_span(&self, line: [DVec3; 2], viewport: DVec2) -> Option<[f64; 2]> {
        let [from, to] = line.map(|end| self.depths_in_window(end, viewport));
        let [mut start, mut end] = [0.0_f64, 1.0_f64];
        for (from, to) in from.into_iter().zip(to) {
            let crossing = from / (from - to);
            match (from >= 0.0, to >= 0.0) {
                (true, true) => {}
                (true, false) => end = end.min(crossing),
                (false, true) => start = start.max(crossing),
                (false, false) => return None,
            }
        }
        (start < end).then_some([start, end])
    }

    /// The same transform in the single precision the GPU uses.
    pub fn view_projection(&self, viewport: DVec2) -> Mat4 {
        self.clip_from_world(viewport).as_mat4()
    }

    /// The line of sight through a cursor position in pixels from the top left.
    pub fn ray(&self, cursor: DVec2, viewport: DVec2) -> Ray {
        let perspective = self.perspectivity();
        let offset = self.pivot_plane_offset(cursor, viewport);
        let slope = offset * perspective / self.distance;
        let viewpoint_depth =
            (self.distance * (1.0 - 1.0 / perspective)).max(-self.orthographic_reach());
        let start = offset + slope * (viewpoint_depth - self.distance);
        let basis = self.heading.basis();
        Ray {
            origin: self.eye() + basis * start.extend(viewpoint_depth),
            direction: (basis * slope.extend(1.0)).normalize(),
        }
    }

    /// Which way `point` is seen from, however far away the viewpoint is. Not of unit length.
    pub fn sight_to(&self, point: DVec3) -> DVec3 {
        let parallel = self.forward() * self.distance;
        parallel.lerp(point - self.eye(), self.perspectivity())
    }

    /// The point under the cursor that is level with the pivot.
    pub fn pivot_plane_point(&self, cursor: DVec2, viewport: DVec2) -> DVec3 {
        self.pivot + self.heading.basis() * self.pivot_plane_offset(cursor, viewport).extend(0.0)
    }

    /// Brings the pivot level with `point` without changing the picture.
    pub fn focus_on(&mut self, point: DVec3) {
        let depth = (point - self.eye()).dot(self.forward());
        if self.perspectivity() == 1.0 {
            self.set_distance_from_eye(depth.clamp(DISTANCE_LIMITS.0, DISTANCE_LIMITS.1));
        } else if self.perspectivity() == 0.0 {
            self.pivot += self.forward() * (depth - self.distance);
        }
    }

    /// Glides until `point` is the pivot, in the middle of the view.
    pub fn center_on(&mut self, point: DVec3) {
        self.focus_on(point);
        self.glide = Some(Glide {
            shift: point - self.pivot,
            progress: 0.0,
        });
    }

    /// Turns around `anchor` for a drag in pixels; a drag of the full height is half a turn.
    pub fn orbit(&mut self, anchor: DVec3, drag: DVec2, viewport: DVec2) {
        self.navigate_freely();
        let lowest = self.lowest_eye_height();
        let turn = DVec2::new(drag.x, -drag.y) * PI / viewport.y;
        // Yaw never changes the eye's height, so only pitch can meet the floor.
        self.rotate_about(anchor, DVec2::new(turn.x, 0.0));
        let start = (self.pivot, self.heading);
        self.rotate_about(anchor, DVec2::new(0.0, turn.y));
        if self.eye().z < lowest {
            let (mut allowed, mut blocked) = (0.0, turn.y);
            for _ in 0..32 {
                let middle = (allowed + blocked) / 2.0;
                (self.pivot, self.heading) = start;
                self.rotate_about(anchor, DVec2::new(0.0, middle));
                if self.eye().z < lowest {
                    blocked = middle;
                } else {
                    allowed = middle;
                }
            }
            (self.pivot, self.heading) = start;
            self.rotate_about(anchor, DVec2::new(0.0, allowed));
        }
        self.finish_move(lowest);
    }

    /// Slides sideways so that `anchor` follows a drag in pixels.
    pub fn pan(&mut self, anchor: DVec3, drag: DVec2, viewport: DVec2) {
        let lowest = self.lowest_eye_height();
        let depth = (anchor - self.eye()).dot(self.forward());
        let effective_depth = self.distance.lerp(depth, self.perspectivity());
        let millimetres = drag * millimetres_per_pixel_at_unit_depth(viewport);
        let basis = self.heading.basis();
        self.pivot +=
            (basis.y_axis * millimetres.y - basis.x_axis * millimetres.x) * effective_depth;
        self.finish_move(lowest);
    }

    /// Scales the view about `anchor`, which stays put on screen. Below 1 moves closer, stopping
    /// at a locked floor, as sliding along it would carry `anchor` away.
    pub fn zoom(&mut self, anchor: DVec3, scale: f64) {
        self.scale_about(anchor, scale.max(self.least_scale_above_floor(anchor)));
    }

    /// The scale about `anchor` that would bring the eye down to the lowest it may go.
    fn least_scale_above_floor(&self, anchor: DVec3) -> f64 {
        let drop = self.eye().z - anchor.z;
        if drop > 0.0 {
            ((self.lowest_eye_height() - anchor.z) / drop).max(0.0)
        } else {
            0.0
        }
    }

    fn scale_about(&mut self, anchor: DVec3, scale: f64) {
        let lowest = self.lowest_eye_height();
        let distance = (self.distance * scale).clamp(DISTANCE_LIMITS.0, DISTANCE_LIMITS.1);
        self.pivot = anchor + (self.pivot - anchor) * (distance / self.distance);
        self.distance = distance;
        self.retreat = None;
        self.finish_move(lowest);
    }

    /// Zooms where there is no surface to approach, so moving closer must never slow to a halt.
    pub fn dolly(&mut self, towards: DVec3, scale: f64) {
        let distance = self.distance;
        self.scale_about(towards, scale);
        if scale < 1.0 && self.perspectivity() == 1.0 {
            self.set_distance_from_eye(distance);
        }
    }

    /// Turns the head by radians to the right and up, without moving the eye.
    pub fn look(&mut self, turn: DVec2) {
        self.navigate_freely();
        let eye = self.eye();
        self.heading = self.heading.turned(turn);
        self.pivot = eye + self.forward() * self.distance;
    }

    /// Moves the eye right (x), horizontally ahead (y) and vertically up (z).
    pub fn fly(&mut self, direction: DVec3, sprint: bool, elapsed: Duration) {
        self.navigate_freely();
        let lowest = self.lowest_eye_height();
        let to_world = DMat3::from_rotation_z(self.heading.yaw);
        self.pivot += to_world * direction.normalize_or_zero() * self.stride(sprint, elapsed);
        self.finish_move(lowest);
    }

    /// Moves across the screen, keeping the projection and any turn in progress. Ahead (y) and
    /// up (z) both go up the screen, as moving into a flat view would change nothing.
    pub fn slide(&mut self, direction: DVec3, sprint: bool, elapsed: Duration) {
        let lowest = self.lowest_eye_height();
        let across = DVec2::new(direction.x, direction.y + direction.z).normalize_or_zero();
        self.pivot += self.heading.basis() * across.extend(0.0) * self.stride(sprint, elapsed);
        self.finish_move(lowest);
    }

    /// How far to fly in the time given, in millimetres.
    fn stride(&self, sprint: bool, elapsed: Duration) -> f64 {
        let speed = (self.distance * FLY_RATE).max(MIN_FLY_SPEED);
        speed * if sprint { SPRINT_FACTOR } else { 1.0 } * elapsed.as_secs_f64()
    }

    /// Turns to a standard orthographic view, or toggles projection if already there.
    pub fn show(&mut self, view: StandardView) {
        let is_there = self.aimed().matches(view.heading());
        if is_there && self.projection == Projection::Orthographic {
            self.projection = Projection::Perspective;
        } else {
            self.turn_to(view.heading());
        }
        self.allowed_beneath = view == StandardView::Bottom;
    }

    /// Turns until something that looks `out` is seen face on, with one of two ways along it level.
    pub fn face(&mut self, [u, v, out]: [DVec3; 3]) {
        let forward = -out;
        let aimed = self.aimed();
        let pitch = forward.z.clamp(-1.0, 1.0).asin();
        let is_overhead = forward.truncate().length() < LEVEL;
        let ways = [u, v, -u, -v];
        let yaws = ways.map(|right| right.y.atan2(right.x));
        // Straight up or down any side of it can be at the bottom, so that takes the least turning.
        let level = yaws.map(|yaw| Heading { yaw, pitch }.nearest_to(aimed));
        let heading = if is_overhead {
            let off = |heading: &Heading| (heading.yaw - aimed.yaw).abs();
            let nearest = level.into_iter().min_by(|a, b| off(a).total_cmp(&off(b)));
            nearest.expect("four ways")
        } else {
            let yaw = (-forward.x).atan2(forward.y);
            Heading { yaw, pitch }
        };
        self.turn_to(heading);
        self.allowed_beneath = heading.pitch > 0.0;
    }

    /// Where it points once it has turned.
    fn aimed(&self) -> Heading {
        self.turn.map_or(self.heading, |turn| turn.to)
    }

    fn turn_to(&mut self, heading: Heading) {
        self.projection = Projection::Orthographic;
        if !self.aimed().matches(heading) {
            self.turn = Some(Turn {
                from: self.heading,
                to: heading.nearest_to(self.heading),
                progress: 0.0,
            });
        }
    }

    pub fn is_floor_locked(&self) -> bool {
        self.floor_locked
    }

    /// Keeps the camera above the floor from now on, or lets it pass through.
    ///
    /// Locking from beneath swings up around the pivot, so the model stays in view.
    pub fn lock_floor(&mut self, locked: bool) {
        self.floor_locked = locked;
        // An orthographic view from below was asked for by name, so it may stay.
        self.allowed_beneath =
            self.projection == Projection::Orthographic && self.heading.pitch > 0.0;
        if self.respects_floor() && self.eye().z < FLOOR_CLEARANCE {
            let highest_pitch = ((self.pivot.z - FLOOR_CLEARANCE) / self.distance)
                .clamp(-1.0, 1.0)
                .asin();
            self.turn = Some(Turn {
                from: self.heading,
                to: Heading {
                    yaw: self.heading.yaw,
                    pitch: highest_pitch.min(SURFACING_PITCH),
                },
                progress: 0.0,
            });
        }
    }

    /// Whether the floor is being seen from its underside.
    pub fn is_beneath_floor(&self) -> bool {
        match self.projection {
            Projection::Perspective => self.eye().z < 0.0,
            Projection::Orthographic => self.heading.pitch > 0.0,
        }
    }

    /// Whether the camera is animating and needs [`Self::advance`] each frame.
    pub fn is_moving(&self) -> bool {
        self.turn.is_some()
            || self.glide.is_some()
            || self.retreat.is_some()
            || self.projection_progress != self.target_progress()
            || self.rise_needed() > 0.0
    }

    /// Moves any animation on by `elapsed`.
    pub fn advance(&mut self, elapsed: Duration) {
        let step = elapsed.div_duration_f64(TRANSITION);
        let change = self.target_progress() - self.projection_progress;
        self.projection_progress += change.clamp(-step, step);

        if let Some(turn) = &mut self.turn {
            turn.progress = (turn.progress + step).min(1.0);
            self.heading = turn.from.lerp(turn.to, smoothstep(turn.progress));
            if turn.progress == 1.0 {
                self.heading = turn.to;
                self.turn = None;
            }
        }

        if let Some(glide) = &mut self.glide {
            let before = smoothstep(glide.progress);
            glide.progress = (glide.progress + step).min(1.0);
            self.pivot += glide.shift * (smoothstep(glide.progress) - before);
            self.glide.take_if(|glide| glide.progress == 1.0);
        }

        if let Some(target) = self.retreat {
            let lowest = self.lowest_eye_height();
            let remaining = target - self.distance;
            if remaining < target * RETREAT_SNAP {
                self.distance = target;
                self.retreat = None;
            } else {
                self.distance += remaining * (1.0 - (-RETREAT_RATE * elapsed.as_secs_f64()).exp());
            }
            self.finish_move(lowest);
        }

        let rise = self.rise_needed();
        self.pivot.z += if rise < RISE_SNAP {
            rise
        } else {
            rise * (1.0 - (-RISE_RATE * elapsed.as_secs_f64()).exp())
        };
    }

    /// The camera's right, up and forward directions.
    pub fn orientation(&self) -> DMat3 {
        self.heading.basis()
    }

    /// How far away the point being looked at is.
    pub fn distance(&self) -> f64 {
        self.distance
    }

    /// The standard view being shown or turned to, if any.
    pub fn standard_view(&self) -> Option<StandardView> {
        let heading = self.aimed();
        StandardView::ALL
            .into_iter()
            .find(|view| heading.matches(view.heading()))
    }

    fn forward(&self) -> DVec3 {
        self.heading.basis().z_axis
    }

    /// 0 when orthographic, 1 when in perspective, and between while changing.
    pub fn perspectivity(&self) -> f64 {
        smoothstep(self.projection_progress)
    }

    fn target_progress(&self) -> f64 {
        match self.projection {
            Projection::Perspective => 1.0,
            Projection::Orthographic => 0.0,
        }
    }

    fn orthographic_reach(&self) -> f64 {
        self.distance + ORTHOGRAPHIC_REACH
    }

    /// The cursor's offset right and up from the pivot, on the plane facing the camera.
    fn pivot_plane_offset(&self, cursor: DVec2, viewport: DVec2) -> DVec2 {
        let ndc = (cursor / viewport * 2.0 - 1.0) * DVec2::new(1.0, -1.0);
        ndc * half_extent_at_unit_depth(viewport) * self.distance
    }

    fn set_distance_from_eye(&mut self, distance: f64) {
        self.pivot = self.eye() + self.forward() * distance;
        self.distance = distance;
        self.retreat = None;
    }

    /// Turns the whole camera rigidly, so `anchor` keeps its place on screen.
    fn rotate_about(&mut self, anchor: DVec3, turn: DVec2) {
        let seen_from_camera = self.heading.basis().transpose() * (self.pivot - anchor);
        self.heading = self.heading.turned(turn);
        self.pivot = anchor + self.heading.basis() * seen_from_camera;
    }

    fn navigate_freely(&mut self) {
        self.turn = None;
        self.glide = None;
        self.retreat = None;
        self.projection = Projection::Perspective;
    }

    /// An orthographic view has no viewpoint that could pass through the floor.
    fn respects_floor(&self) -> bool {
        self.floor_locked && self.projection == Projection::Perspective && !self.allowed_beneath
    }

    /// How low the next move may take the eye. A camera already lower is not forced up at once.
    fn lowest_eye_height(&self) -> f64 {
        if self.respects_floor() {
            self.eye().z.min(FLOOR_CLEARANCE)
        } else {
            f64::NEG_INFINITY
        }
    }

    fn finish_move(&mut self, lowest_eye_height: f64) {
        self.pivot.z += (lowest_eye_height - self.eye().z).max(0.0);
        if self.projection == Projection::Perspective && self.eye().z >= FLOOR_CLEARANCE {
            self.allowed_beneath = false;
        }
    }

    fn rise_needed(&self) -> f64 {
        let missing = FLOOR_CLEARANCE - self.eye().z;
        let rising = self.respects_floor() && self.turn.is_none() && missing > HEIGHT_TOLERANCE;
        if rising { missing } else { 0.0 }
    }
}

/// All eight corners of a box, given two opposite ones.
pub fn corners_of([min, max]: [DVec3; 2]) -> impl Iterator<Item = DVec3> {
    (0..8).map(move |bits: u32| {
        let pick = |axis: usize| {
            if bits >> axis & 1 == 0 {
                min[axis]
            } else {
                max[axis]
            }
        };
        DVec3::new(pick(0), pick(1), pick(2))
    })
}

/// Half the visible width and height at one millimetre from a perspective viewpoint.
fn half_extent_at_unit_depth(viewport: DVec2) -> DVec2 {
    let half_height = (VERTICAL_FOV / 2.0).tan();
    DVec2::new(half_height * viewport.x / viewport.y, half_height)
}

/// How much of the world one pixel covers at one millimetre from a perspective viewpoint.
pub fn millimetres_per_pixel_at_unit_depth(viewport: DVec2) -> f64 {
    2.0 * half_extent_at_unit_depth(viewport).y / viewport.y
}

/// Eases from 0 to 1 as `t` does, starting and ending gently.
pub fn smoothstep(t: f64) -> f64 {
    let t = t.clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
impl Camera {
    /// A close view of a small body standing on the origin.
    pub fn close_up() -> Self {
        Self::looking_at(DVec3::new(0.0, 0.0, 20.0), DVec3::new(95.0, -125.0, 95.0))
    }
}

#[cfg(test)]
mod tests {
    use super::StandardView::*;
    use super::*;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const CENTER: DVec2 = DVec2::new(640.0, 400.0);
    const FRAME: Duration = Duration::from_millis(16);

    /// Runs any transition to its end, checking `each_frame` along the way.
    fn settle(camera: &mut Camera, mut each_frame: impl FnMut(&Camera)) {
        for _ in 0..200 {
            if !camera.is_moving() {
                return;
            }
            camera.advance(FRAME);
            each_frame(camera);
        }
        panic!("the camera never settled");
    }

    fn locked() -> Camera {
        let mut camera = Camera::close_up();
        camera.lock_floor(true);
        camera
    }

    fn showing(view: StandardView) -> Camera {
        let mut camera = Camera::close_up();
        camera.show(view);
        settle(&mut camera, |_| {});
        camera
    }

    fn ndc(camera: &Camera, point: DVec3) -> DVec3 {
        camera
            .view_projection(VIEWPORT)
            .project_point3(point.as_vec3())
            .as_dvec3()
    }

    fn pixel(camera: &Camera, point: DVec3) -> DVec2 {
        let ndc = ndc(camera, point);
        DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * VIEWPORT
    }

    #[track_caller]
    fn assert_same_pixel(actual: DVec2, expected: DVec2) {
        assert!(
            actual.abs_diff_eq(expected, 0.1),
            "{actual} is not {expected}"
        );
    }

    #[test]
    fn starts_where_it_is_told_looking_at_its_target() {
        let camera = Camera::close_up();
        assert!(
            camera
                .eye()
                .abs_diff_eq(DVec3::new(95.0, -125.0, 95.0), 1e-9)
        );
        assert_same_pixel(pixel(&camera, DVec3::new(0.0, 0.0, 20.0)), CENTER);
        assert_eq!(camera.projection(), Projection::Perspective);
        assert!(!camera.is_moving());
    }

    #[test]
    fn standard_views_have_the_conventional_axes_on_screen() {
        let axes = [
            (Top, DVec3::X, DVec3::Y),
            (Bottom, DVec3::X, DVec3::NEG_Y),
            (Front, DVec3::X, DVec3::Z),
            (Back, DVec3::NEG_X, DVec3::Z),
            (Left, DVec3::NEG_Y, DVec3::Z),
            (Right, DVec3::Y, DVec3::Z),
        ];
        for (view, right, up) in axes {
            let camera = showing(view);
            let origin = ndc(&camera, camera.pivot);
            let along = |axis: DVec3| {
                let offset = ndc(&camera, camera.pivot + axis * 10.0) - origin;
                assert!(offset.is_finite(), "{view:?}: {offset}");
                offset.truncate()
            };
            let (x, y) = (along(right), along(up));
            assert!(x.x > 0.01 && x.y.abs() < 1e-5, "{view:?} right: {x}");
            assert!(y.y > 0.01 && y.x.abs() < 1e-5, "{view:?} up: {y}");
        }
    }

    #[test]
    fn nearer_points_have_greater_depth_in_every_view_and_projection() {
        for view in StandardView::ALL {
            let mut camera = showing(view);
            for projection in [Projection::Orthographic, Projection::Perspective] {
                assert_eq!(camera.projection(), projection);
                let towards_eye = (camera.eye() - camera.pivot).normalize();
                let near = ndc(&camera, camera.pivot + towards_eye * 20.0).z;
                let far = ndc(&camera, camera.pivot - towards_eye * 500.0).z;
                assert!(1.0 > near && near > far && far > 0.0, "{near} > {far}");
                camera.show(view);
                settle(&mut camera, |_| {});
            }
        }
    }

    #[test]
    fn orthographic_view_ignores_distance_and_perspective_does_not() {
        let mut camera = showing(Front);
        let width = |camera: &Camera, depth: f64| {
            let near = camera.pivot + DVec3::Y * depth;
            pixel(camera, near + DVec3::X * 10.0).x - pixel(camera, near).x
        };
        assert!((width(&camera, 0.0) - width(&camera, 100.0)).abs() < 0.1);
        let scale_at_pivot = width(&camera, 0.0);

        camera.show(Front);
        settle(&mut camera, |_| {});
        assert!(width(&camera, 0.0) > width(&camera, 100.0) + 5.0);
        assert!((width(&camera, 0.0) - scale_at_pivot).abs() < 0.1);
    }

    #[test]
    fn repeating_a_view_toggles_its_projection() {
        let mut camera = showing(Right);
        assert_eq!(camera.projection(), Projection::Orthographic);
        camera.show(Right);
        assert_eq!(camera.projection(), Projection::Perspective);
        camera.show(Right);
        assert_eq!(camera.projection(), Projection::Orthographic);
        camera.show(Left);
        assert_eq!(camera.projection(), Projection::Orthographic);
    }

    #[test]
    fn transition_moves_gradually_the_short_way_and_ends_exactly() {
        let mut camera = showing(Back);
        camera.show(Right); // 180° to 90°
        let mut yaws = vec![camera.heading.yaw];
        settle(&mut camera, |camera| yaws.push(camera.heading.yaw));
        assert!(yaws.len() > 10, "only {} frames", yaws.len());
        let largest_step = yaws
            .windows(2)
            .map(|pair| (pair[1] - pair[0]).abs())
            .fold(0.0, f64::max);
        assert!(largest_step < 0.2, "jumped by {largest_step}");
        assert!(((yaws[0] - yaws[yaws.len() - 1]).abs() - FRAC_PI_2).abs() < 1e-12);

        camera.show(Back);
        settle(&mut camera, |_| {});
        camera.show(Left); // 180° to -90° is a quarter turn, not three
        let start = camera.heading.yaw;
        settle(&mut camera, |_| {});
        assert!((camera.heading.yaw - start).abs() < FRAC_PI_2 + 1e-9);
    }

    #[test]
    fn cursor_ray_passes_through_what_is_drawn_there() {
        let cursor = DVec2::new(900.0, 150.0);
        let mut camera = showing(Top);
        camera.show(Top);
        // Orthographic, part-way through the change, and perspective.
        for _ in 0..3 {
            let ray = camera.ray(cursor, VIEWPORT);
            assert!((ray.direction.length() - 1.0).abs() < 1e-12);
            let on_pivot_plane = camera.pivot_plane_point(cursor, VIEWPORT);
            assert_same_pixel(pixel(&camera, on_pivot_plane), cursor);
            assert_same_pixel(
                pixel(&camera, on_pivot_plane + ray.direction * 80.0),
                cursor,
            );
            let to_point = on_pivot_plane - ray.origin;
            assert!(to_point.dot(ray.direction) > 0.0);
            assert!(to_point.cross(ray.direction).length() < 1e-6);
            camera.advance(TRANSITION / 2);
        }
        assert!(!camera.is_moving());
    }

    #[test]
    fn focusing_does_not_change_the_picture() {
        let point = DVec3::new(10.0, -25.0, 30.0);
        for mut camera in [Camera::close_up(), showing(Top), showing(Left)] {
            let before = [DVec3::ZERO, point, DVec3::splat(40.0)].map(|p| pixel(&camera, p));
            camera.focus_on(point);
            let after = [DVec3::ZERO, point, DVec3::splat(40.0)].map(|p| pixel(&camera, p));
            for (after, before) in after.into_iter().zip(before) {
                assert_same_pixel(after, before);
            }
            let forward = (camera.pivot - camera.eye()).normalize();
            assert!((point - camera.pivot).dot(forward).abs() < 1e-9);
        }
    }

    #[test]
    fn zoom_and_orbit_keep_the_anchor_under_the_cursor() {
        let anchor = DVec3::new(10.0, -40.0, 50.0);
        for mut camera in [Camera::close_up(), showing(Top), showing(Front)] {
            camera.focus_on(anchor);
            let start = pixel(&camera, anchor);
            let distance = camera.distance;
            camera.zoom(anchor, 0.5);
            assert_same_pixel(pixel(&camera, anchor), start);
            assert!((camera.distance - distance * 0.5).abs() < 1e-9);
            camera.orbit(anchor, DVec2::new(70.0, 25.0), VIEWPORT);
            settle(&mut camera, |_| {});
            assert_same_pixel(pixel(&camera, anchor), start);
        }
    }

    #[test]
    fn panning_moves_the_anchor_with_the_cursor() {
        let anchor = DVec3::new(10.0, -40.0, 50.0);
        let drag = DVec2::new(60.0, -35.0);
        for mut camera in [Camera::close_up(), showing(Top), showing(Right)] {
            let start = pixel(&camera, anchor);
            camera.pan(anchor, drag, VIEWPORT);
            assert_same_pixel(pixel(&camera, anchor), start + drag);
        }
    }

    #[test]
    fn zoom_stops_at_its_limits_without_drifting() {
        let anchor = DVec3::new(0.0, 0.0, 50.0);
        let mut camera = Camera::close_up();
        camera.focus_on(anchor);
        let start = pixel(&camera, anchor);
        for (scale, limit) in [(0.5, DISTANCE_LIMITS.0), (2.0, DISTANCE_LIMITS.1)] {
            for _ in 0..40 {
                camera.zoom(anchor, scale);
            }
            assert!((camera.distance - limit).abs() < 1e-6);
            assert_same_pixel(pixel(&camera, anchor), start);
        }
    }

    #[test]
    fn dollying_through_empty_space_never_stalls() {
        let mut camera = Camera::close_up();
        camera.look(DVec2::new(0.0, 1.5)); // up at the sky
        let start = camera.eye();
        let mut last_step = f64::MAX;
        for _ in 0..30 {
            let before = camera.eye();
            let ahead = camera.pivot_plane_point(CENTER, VIEWPORT);
            camera.dolly(ahead, 0.8);
            last_step = camera.eye().distance(before);
        }
        assert!(last_step > 10.0, "slowed to {last_step} mm");
        assert!(camera.eye().distance(start) > 300.0);
    }

    #[test]
    fn dragging_right_and_down_turns_the_view_right_and_down() {
        let mut camera = showing(Front);
        camera.look(DVec2::new(0.1, -0.2));
        let forward = (camera.pivot - camera.eye()).normalize();
        assert!(forward.x > 0.05 && forward.z < -0.1, "{forward}");
    }

    #[test]
    fn looking_around_does_not_move_the_eye_and_stops_at_vertical() {
        let mut camera = Camera::close_up();
        let eye = camera.eye();
        for turn in [DVec2::new(3.0, 9.0), DVec2::new(-1.0, -20.0)] {
            camera.look(turn);
            assert!(camera.eye().abs_diff_eq(eye, 1e-9));
            assert!(camera.heading.pitch.abs() <= FRAC_PI_2);
        }
    }

    #[test]
    fn flying_forward_stays_level_even_when_looking_down() {
        let mut camera = Camera::close_up();
        camera.look(DVec2::new(0.0, -9.0));
        let before = camera.eye();
        camera.fly(DVec3::Y, false, FRAME);
        let step = camera.eye() - before;
        assert!(step.z.abs() < 1e-9 && step.length() > 0.1, "{step}");
    }

    #[test]
    fn fly_speed_is_independent_of_frame_rate_and_direction() {
        let travelled = |direction: DVec3, sprint, frames: u32| {
            let mut camera = Camera::close_up();
            let before = camera.eye();
            for _ in 0..frames {
                camera.fly(direction, sprint, Duration::from_secs(1) / frames);
            }
            camera.eye().distance(before)
        };
        let normal = travelled(DVec3::Y, false, 60);
        assert!((normal - travelled(DVec3::Y, false, 240)).abs() < 1e-3);
        assert!((normal - travelled(DVec3::new(1.0, 1.0, 0.0), false, 60)).abs() < 1e-3);
        assert!((normal * SPRINT_FACTOR - travelled(DVec3::Y, true, 60)).abs() < 1e-3);
        assert_eq!(travelled(DVec3::ZERO, false, 60), 0.0);
    }

    #[test]
    fn free_navigation_returns_to_perspective() {
        let moves: [fn(&mut Camera); 3] = [
            |camera| camera.orbit(DVec3::ZERO, DVec2::ONE, VIEWPORT),
            |camera| camera.look(DVec2::splat(0.1)),
            |camera| camera.fly(DVec3::X, false, FRAME),
        ];
        for free_move in moves {
            let mut camera = showing(Front);
            camera.pan(DVec3::ZERO, DVec2::ONE, VIEWPORT);
            camera.zoom(DVec3::ZERO, 0.9);
            assert_eq!(camera.projection(), Projection::Orthographic);
            free_move(&mut camera);
            assert_eq!(camera.projection(), Projection::Perspective);
        }
    }

    #[test]
    fn navigating_cancels_a_turn_in_progress() {
        let mut camera = Camera::close_up();
        camera.show(Top);
        camera.advance(FRAME * 5);
        camera.look(DVec2::new(0.0, 0.1));
        let heading = camera.heading;
        settle(&mut camera, |_| {});
        assert_eq!(camera.heading.pitch, heading.pitch);
    }

    #[test]
    fn locked_camera_never_passes_through_it() {
        let floor_point = DVec3::new(0.0, -30.0, 0.0);
        let moves: [fn(&mut Camera, DVec3); 5] = [
            |camera, _| camera.fly(DVec3::NEG_Z, true, Duration::from_millis(100)),
            |camera, floor| camera.orbit(floor, DVec2::new(3.0, -60.0), VIEWPORT),
            |camera, floor| camera.pan(floor, DVec2::new(0.0, -90.0), VIEWPORT),
            |camera, floor| camera.zoom(floor, 0.7),
            |camera, _| {
                let ahead = camera.pivot_plane_point(CENTER, VIEWPORT);
                camera.dolly(ahead, 0.5);
            },
        ];
        for (index, descend) in moves.into_iter().enumerate() {
            let mut camera = locked();
            for _ in 0..80 {
                descend(&mut camera, floor_point);
                let height = camera.eye().z;
                assert!(height >= FLOOR_CLEARANCE - 1e-9, "move {index}: {height}");
                assert!(!camera.is_moving(), "move {index} never settles");
            }
        }
    }

    #[test]
    fn resting_on_the_floor_is_not_mistaken_for_movement() {
        for step in 0..500 {
            let mut camera = locked();
            camera.look(DVec2::new(f64::from(step) * 0.01, f64::from(step) * -0.001));
            camera.fly(DVec3::NEG_Z, true, Duration::from_secs(1));
            assert!(!camera.is_moving(), "still moving at step {step}");
        }
    }

    #[test]
    fn any_side_can_be_faced_with_the_least_turning() {
        let [x, y, z] = [DVec3::X, DVec3::Y, DVec3::Z];
        let slope = DVec3::new(0.6, 0.0, 0.8);
        let turned = DVec3::new(0.8, 0.6, 0.0);
        for ways in [
            [x, z, -y],
            [y, z, x],
            [y, x, -z],
            [y, slope.cross(y), slope],
            [turned, z.cross(turned), z],
        ] {
            let mut camera = Camera::framing(DVec3::ZERO, DVec3::splat(100.0));
            camera.lock_floor(true);
            camera.face(ways);
            camera.advance(TRANSITION);
            camera.advance(TRANSITION);
            let seen = camera.orientation();
            assert!(seen.z_axis.abs_diff_eq(-ways[2], 1e-9), "{ways:?}");
            assert_eq!(camera.projection(), Projection::Orthographic);
            let level = [ways[0], ways[1]].map(|way| way.dot(seen.x_axis).abs());
            assert!(
                level.into_iter().any(|along| along > 1.0 - 1e-9),
                "{ways:?}"
            );
            // It is no more than an eighth of a turn from how it was, if it can be any way round.
            let before = Camera::framing(DVec3::ZERO, DVec3::splat(100.0)).orientation();
            if ways[2].z.abs() == 1.0 {
                assert!(before.x_axis.dot(seen.x_axis) > 0.7, "{ways:?}");
            }
            assert!(!camera.is_moving(), "the floor is not in its way: {ways:?}");
        }
    }

    #[test]
    fn only_the_bottom_view_goes_beneath_the_floor() {
        for view in [Top, Front, Back, Left, Right] {
            let mut camera = Camera::close_up();
            camera.focus_on(DVec3::ZERO);
            camera.show(view);
            settle(&mut camera, |camera| {
                assert!(camera.eye().z >= -1e-9, "{view:?}: {}", camera.eye().z);
            });
        }
        assert!(showing(Bottom).eye().z < 0.0);
    }

    #[test]
    fn bottom_view_goes_beneath_a_locked_floor_until_you_come_back_up() {
        let mut camera = showing(Bottom);
        camera.lock_floor(true);
        camera.orbit(DVec3::ZERO, DVec2::new(30.0, -40.0), VIEWPORT);
        settle(&mut camera, |_| {});
        assert!(camera.eye().z < 0.0, "pushed up to {}", camera.eye().z);

        for _ in 0..200 {
            camera.fly(DVec3::Z, true, Duration::from_millis(100));
        }
        assert!(camera.eye().z > 0.0);
        for _ in 0..400 {
            camera.fly(DVec3::NEG_Z, true, Duration::from_millis(100));
        }
        assert!(camera.eye().z >= FLOOR_CLEARANCE - 1e-9);
    }

    #[test]
    fn leaving_a_side_view_panned_below_a_locked_floor_rises_smoothly_above_it() {
        let mut camera = showing(Front);
        camera.lock_floor(true);
        camera.pan(DVec3::ZERO, DVec2::new(0.0, -600.0), VIEWPORT);
        assert!(camera.eye().z < -10.0, "{}", camera.eye().z);
        camera.show(Front);
        let mut previous = camera.eye().z;
        let start = previous;
        settle(&mut camera, |camera| {
            let height = camera.eye().z;
            assert!(height - previous < 0.4 * -start, "jumped to {height}");
            previous = height;
        });
        assert!(camera.eye().z >= FLOOR_CLEARANCE - 1e-9);
    }

    /// Orbited well below the floor, which starts unlocked.
    fn from_below() -> Camera {
        let mut camera = Camera::close_up();
        camera.orbit(DVec3::ZERO, DVec2::new(0.0, -300.0), VIEWPORT);
        camera
    }

    #[test]
    fn unlocked_camera_passes_freely_below_the_floor_and_back() {
        assert!(!Camera::close_up().is_floor_locked());
        assert!(!Camera::close_up().is_beneath_floor());
        let mut camera = from_below();
        assert!(camera.eye().z < -50.0, "{}", camera.eye().z);
        assert!(camera.is_beneath_floor());
        assert!(!camera.is_moving(), "nothing pushes it back");
        camera.orbit(DVec3::ZERO, DVec2::new(0.0, 300.0), VIEWPORT);
        assert!(!camera.is_beneath_floor());
    }

    #[test]
    fn locking_from_below_swings_above_with_the_model_still_in_view() {
        let mut camera = from_below();
        let pivot = camera.pivot;
        camera.lock_floor(true);
        let mut previous = camera.eye();
        settle(&mut camera, |camera| {
            let eye = camera.eye();
            assert!(eye.distance(previous) < 60.0, "{previous} to {eye}");
            previous = eye;
        });
        assert!(camera.eye().z >= FLOOR_CLEARANCE - 1e-9);
        assert!(!camera.is_beneath_floor());
        assert!(camera.pivot.abs_diff_eq(pivot, 1e-9), "{}", camera.pivot);
        assert!(camera.heading.pitch < -0.1, "looks down on the model");
    }

    #[test]
    fn locking_from_above_changes_nothing_you_can_see() {
        let mut camera = Camera::close_up();
        let eye = camera.eye();
        camera.lock_floor(true);
        assert!(camera.is_floor_locked());
        assert!(!camera.is_moving());
        assert_eq!(camera.eye(), eye);
    }

    #[test]
    fn locking_keeps_a_bottom_view_that_was_asked_for() {
        let mut camera = showing(Bottom);
        camera.lock_floor(true);
        assert!(!camera.is_moving());
        assert!(camera.is_beneath_floor());
    }

    #[test]
    fn side_views_are_not_beneath_the_floor() {
        for view in [Top, Front, Back, Left, Right] {
            let mut camera = showing(view);
            camera.pan(DVec3::ZERO, DVec2::new(0.0, -600.0), VIEWPORT);
            assert!(!camera.is_beneath_floor(), "{view:?}");
        }
    }

    fn volume(side: f64) -> [DVec3; 2] {
        [
            DVec3::new(-side / 2.0, -side / 2.0, 0.0),
            DVec3::new(side / 2.0, side / 2.0, side),
        ]
    }

    const LARGEST: f64 = crate::workspace::SIDE_LIMITS.1;

    /// Whether every corner really is drawn inside the window.
    fn all_on_screen(camera: &Camera, [min, max]: [DVec3; 2]) -> bool {
        corners_of([min, max]).all(|corner| {
            camera
                .pixel_of(corner, VIEWPORT)
                .is_some_and(|pixel| pixel.cmpge(DVec2::ZERO).all() && pixel.cmple(VIEWPORT).all())
        })
    }

    fn every_kind_of_view() -> Vec<Camera> {
        let [min, max] = volume(250.0);
        let mut below = Camera::framing(min, max);
        below.orbit(DVec3::ZERO, DVec2::new(100.0, -400.0), VIEWPORT);
        let flat = [StandardView::Top, StandardView::Front, StandardView::Bottom].map(|view| {
            let mut camera = Camera::framing(min, max);
            camera.show(view);
            settle(&mut camera, |_| {});
            camera
        });
        [Camera::framing(min, max), below]
            .into_iter()
            .chain(flat)
            .collect()
    }

    #[test]
    fn seeing_a_box_means_every_corner_is_on_screen() {
        for (index, camera) in every_kind_of_view().iter().enumerate() {
            for side in [50.0, 200.0, 250.0, 300.0, 400.0, 1000.0] {
                assert_eq!(
                    camera.sees(volume(side), VIEWPORT, 0.0),
                    all_on_screen(camera, volume(side)),
                    "view {index}, side {side}"
                );
            }
        }
    }

    #[test]
    fn backing_off_brings_the_whole_box_into_view_and_keeps_the_angle() {
        for (index, mut camera) in every_kind_of_view().into_iter().enumerate() {
            let (heading, projection) = (camera.orientation(), camera.projection());
            camera.back_off_to_see(volume(LARGEST), VIEWPORT, 0.0);
            assert!(camera.is_moving());
            assert!(
                camera.sees(volume(LARGEST), VIEWPORT, 0.0),
                "judged by where it is going"
            );
            settle(&mut camera, |_| {});
            assert!(all_on_screen(&camera, volume(LARGEST)), "view {index}");
            assert_eq!(camera.orientation(), heading);
            assert_eq!(camera.projection(), projection);
        }
    }

    /// The lowest a box reaches down the window, in pixels.
    fn lowest_pixel(camera: &Camera, [min, max]: [DVec3; 2], viewport: DVec2) -> f64 {
        corners_of([min, max])
            .map(|corner| camera.pixel_of(corner, viewport).expect("in front").y)
            .fold(0.0, f64::max)
    }

    #[test]
    fn a_bar_along_the_bottom_never_hides_the_box() {
        let [min, max] = volume(250.0);
        let opening = Camera::framing(min, max);
        assert!(opening.sees([min, max], VIEWPORT, 44.0));
        assert!(lowest_pixel(&opening, [min, max], VIEWPORT) < VIEWPORT.y - 44.0);
        for (viewport, bar) in [(VIEWPORT, 44.0), (DVec2::new(640.0, 400.0), 90.0)] {
            for mut camera in every_kind_of_view() {
                camera.back_off_to_see(volume(3000.0), viewport, bar);
                settle(&mut camera, |_| {});
                let lowest = lowest_pixel(&camera, volume(3000.0), viewport);
                assert!(lowest < viewport.y - bar, "{lowest} of {viewport}");
            }
        }
    }

    #[test]
    fn the_visible_span_of_a_line_ends_at_the_window() {
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(30.0, -90.0, 40.0));
        let whole = [DVec3::new(-5.0, 0.0, 0.0), DVec3::new(5.0, 0.0, 0.0)];
        assert_eq!(camera.visible_span(whole, VIEWPORT), Some([0.0, 1.0]));
        // From far off to the left to behind the camera.
        let long = [DVec3::new(-9e4, 9e4, 0.0), DVec3::new(30.0, -300.0, 0.0)];
        let [start, end] = camera
            .visible_span(long, VIEWPORT)
            .expect("crosses the view");
        assert!(0.0 < start && start < end && end < 1.0, "{start} to {end}");
        for (share, inwards) in [(start, 1e-7), (end, -1e-7)] {
            let on_screen = |share: f64| {
                camera
                    .pixel_of(long[0].lerp(long[1], share), VIEWPORT)
                    .is_some_and(|at| at.cmpge(DVec2::ZERO).all() && at.cmple(VIEWPORT).all())
            };
            assert!(on_screen(share + inwards) && !on_screen(share - inwards));
        }
        let behind = [
            DVec3::new(-5.0, -200.0, 90.0),
            DVec3::new(5.0, -200.0, 90.0),
        ];
        assert_eq!(camera.visible_span(behind, VIEWPORT), None);
    }

    #[test]
    fn backing_off_never_moves_closer() {
        for mut camera in every_kind_of_view() {
            let distance = camera.distance();
            camera.back_off_to_see(volume(10.0), VIEWPORT, 0.0);
            assert!(!camera.is_moving());
            assert_eq!(camera.distance(), distance);
        }
    }

    #[test]
    fn taking_control_stops_backing_off() {
        type Move = fn(&mut Camera);
        let moves: [Move; 3] = [
            |camera| camera.orbit(DVec3::ZERO, DVec2::new(5.0, 0.0), VIEWPORT),
            |camera| camera.zoom(DVec3::ZERO, 0.9),
            |camera| camera.look(DVec2::new(0.1, 0.0)),
        ];
        for take_control in moves {
            let [min, max] = volume(250.0);
            let mut camera = Camera::framing(min, max);
            camera.back_off_to_see(volume(LARGEST), VIEWPORT, 0.0);
            camera.advance(Duration::from_millis(16));
            take_control(&mut camera);
            assert!(!camera.is_moving());
        }
    }

    #[test]
    fn a_box_that_fills_the_window_is_in_view_and_one_beside_it_is_not() {
        let viewport = DVec2::new(1280.0, 800.0);
        let wall = [
            DVec3::new(-500.0, 0.0, -500.0),
            DVec3::new(500.0, 40.0, 500.0),
        ];
        // Close enough for every edge of it to be outside the window.
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(20.0, -60.0, 25.0));
        assert!(camera.has_in_view(wall, viewport));
        for (away, is_in_view) in [
            (DVec3::X * 1200.0, false),
            (DVec3::Z * 1200.0, false),
            (DVec3::Y * -1200.0, false),
            (DVec3::X * 495.0, true),
        ] {
            let bounds = wall.map(|corner| corner + away);
            assert_eq!(camera.has_in_view(bounds, viewport), is_in_view, "{away}");
        }
    }
}
