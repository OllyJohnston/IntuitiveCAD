//! Moving bodies by dragging or typing, and the wait for the kernel to follow.

use glam::DVec3;

use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, WorkPlane};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::{MIN_SLOPE, Ray, plane_under};

/// How far from the origin, in millimetres, a body can be moved.
pub const REACH: f64 = 100_000.0;

/// Where a body is said to be: its lowest corner along X, Y and Z, except that anything round is
/// placed by its middle. Its height is always that of its lowest point.
pub fn position_of(mesh: &Mesh, contact: &FloorContact) -> DVec3 {
    let [min, max] = contact.bounds;
    let is_whole = |bounds: [DVec3; 2]| {
        bounds[0].abs_diff_eq(min, ROUNDING) && bounds[1].abs_diff_eq(max, ROUNDING)
    };
    let round = mesh.rounds.iter().find(|round| is_whole(round.bounds()));
    let Some(round) = round else {
        return min;
    };
    let along = round.ends[1] - round.ends[0];
    let middle = min.midpoint(max);
    let across = |axis: usize| along[axis].abs() < ROUNDING;
    DVec3::new(
        if across(0) { middle.x } else { min.x },
        if across(1) { middle.y } else { min.y },
        min.z,
    )
}

/// How many millimetres apart two sums of the same lengths may come out.
const ROUNDING: f64 = 1e-6;

/// What the pointer has hold of, which decides the ways that a body can go.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Grip {
    /// An arrow.
    Arrow(Axis),
    /// The body itself, which slides level with a work plane.
    Body(WorkPlane),
}

impl Grip {
    pub fn moves_along(self, axis: Axis) -> bool {
        match self {
            Self::Arrow(own) => own == axis,
            Self::Body(plane) => plane.axes().contains(&axis),
        }
    }

    /// Which point the ray is aimed at, out of all those that `from` could be moved to. There is
    /// none when it is aimed too nearly along the way to go, or past the horizon.
    fn aimed_at(self, from: DVec3, ray: Ray) -> Option<DVec3> {
        let origin = ray.origin - from;
        match self {
            Self::Body(plane) => plane_under(Ray { origin, ..ray }, plane),
            Self::Arrow(axis) => {
                let along = axis.direction();
                let slant = along.dot(ray.direction);
                let spread = 1.0 - slant * slant;
                let ahead = -origin.dot(ray.direction);
                let distance = (slant * ahead + origin.dot(along)) / spread;
                let is_ahead = ahead + distance * slant > 0.0;
                (spread >= MIN_SLOPE * MIN_SLOPE && is_ahead).then(|| along * distance)
            }
        }
        .map(|by| from + by)
    }
}

#[derive(Clone, Copy, Debug)]
struct Carried {
    body: BodyId,
    grip: Grip,
    /// Where the body was.
    from: DVec3,
    /// The point that stays under the pointer.
    held: DVec3,
    by: DVec3,
}

#[derive(Debug, Default)]
pub struct Mover {
    carried: Option<Carried>,
    /// The moves that the kernel has yet to answer, in the order they were asked for.
    asked: Vec<(BodyId, DVec3)>,
    /// Why the last move was not possible, in words for the user.
    failure: Option<String>,
}

impl Mover {
    /// Takes hold of a body that is at `position`, near a point on it or on its arrow.
    pub fn grab(&mut self, body: BodyId, grip: Grip, position: DVec3, near: DVec3, ray: Ray) {
        self.carried = Some(Carried {
            body,
            grip,
            from: position,
            held: grip.aimed_at(near, ray).unwrap_or(near),
            by: DVec3::ZERO,
        });
    }

    /// Follows the pointer in whole steps from the origin, so that a body comes to rest exactly on
    /// the floor. Where the pointer aims at nothing, the body stays where it was.
    pub fn carry(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        let Some(carried) = &mut self.carried else {
            return;
        };
        let Some(aimed_at) = carried.grip.aimed_at(carried.held, ray) else {
            return;
        };
        let wanted = carried.from + aimed_at - carried.held;
        for axis in Axis::ALL {
            if carried.grip.moves_along(axis) {
                let axis = axis as usize;
                let to = snap.round(wanted[axis], unit).clamp(-REACH, REACH);
                carried.by[axis] = to - carried.from[axis];
            }
        }
    }

    /// Lets go of a body where it is, and works out what to ask of the kernel.
    pub fn release(&mut self) -> Option<KernelCommand> {
        let carried = self.carried.take()?;
        self.move_by(carried.body, carried.by)
    }

    /// Puts back what was being carried.
    pub fn cancel(&mut self) {
        self.carried = None;
    }

    /// Works out what to ask of the kernel to move a body, unless it is there already.
    pub fn move_by(&mut self, body: BodyId, by: DVec3) -> Option<KernelCommand> {
        if by == DVec3::ZERO {
            return None;
        }
        self.expect(body, by);
        Some(KernelCommand::MoveBody { body, by })
    }

    /// Works out what to ask of the kernel to put a body on the floor, which is this far away.
    pub fn snap_to_floor(&mut self, body: BodyId, to_floor: DVec3) -> KernelCommand {
        self.expect(body, to_floor);
        KernelCommand::SnapToFloor { body }
    }

    /// Takes note of a move that the kernel is about to be asked for.
    fn expect(&mut self, body: BodyId, by: DVec3) {
        self.failure = None;
        if let Some(carried) = self.carried.as_mut().filter(|carried| carried.body == body) {
            carried.from += by;
        }
        self.asked.push((body, by));
    }

    /// What is being carried, and how far it has come.
    pub fn carried(&self) -> Option<(BodyId, Grip, DVec3)> {
        self.carried
            .map(|carried| (carried.body, carried.grip, carried.by))
    }

    /// How far a body is from where the kernel last said it was.
    pub fn offset(&self, body: BodyId) -> DVec3 {
        let asked = self.asked.iter().copied();
        let carried = self.carried.map(|carried| (carried.body, carried.by));
        asked
            .chain(carried)
            .filter(|(moved, _)| *moved == body)
            .map(|(_, by)| by)
            .sum()
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn forget_failure(&mut self) {
        self.failure = None;
    }

    /// Takes note of what the kernel has done, which it does in the order it was asked.
    pub fn hear(&mut self, result: &KernelResult) {
        match result {
            KernelResult::MeshUpdate { body, .. } => {
                self.answer(*body);
            }
            KernelResult::KernelError {
                body: Some(body),
                message,
                ..
            } => {
                if self.answer(*body) {
                    self.failure = Some(message.clone());
                }
            }
            KernelResult::BodyDeleted { body } => self.forget(*body),
            KernelResult::Rebuilt { updated, removed } => {
                removed.iter().for_each(|&body| self.forget(body));
                // It may not be where it was taken hold of.
                self.carried
                    .take_if(|carried| updated.iter().any(|updated| updated.body == carried.body));
            }
            KernelResult::KernelError { body: None, .. } | KernelResult::ExportComplete { .. } => {}
        }
    }

    /// Lets go of a body that is no longer there.
    fn forget(&mut self, body: BodyId) {
        self.asked.retain(|(moved, _)| *moved != body);
        self.carried.take_if(|carried| carried.body == body);
    }

    /// Crosses off the first move of a body, and reports whether there was one.
    fn answer(&mut self, body: BodyId) -> bool {
        let first = self.asked.iter().position(|(moved, _)| *moved == body);
        first.map(|index| self.asked.remove(index)).is_some()
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, Vec3};

    use super::*;
    use crate::kernel::protocol::Updated;
    use crate::snap::Step;
    use crate::viewport::camera::Camera;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const BODY: BodyId = BodyId(4);
    const OTHER: BodyId = BodyId(5);
    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const FREE: Snap = Snap {
        is_on: false,
        step: Step::Preset(1),
    };
    const HELD: DVec3 = DVec3::new(12.0, -8.0, 20.0);

    fn whole() -> Snap {
        Snap::default()
    }

    fn towards(camera: &Camera, point: DVec3) -> Ray {
        let pixel = camera.pixel_of(point, VIEWPORT).expect("in front");
        camera.ray(pixel, VIEWPORT)
    }

    /// Takes hold of a body at `from`, and carries it until the point held is under `to`.
    fn carried(grip: Grip, from: DVec3, to: DVec3, snap: Snap) -> Mover {
        let camera = Camera::close_up();
        let mut mover = Mover::default();
        mover.grab(BODY, grip, from, HELD, towards(&camera, HELD));
        mover.carry(towards(&camera, to), snap, UNIT);
        mover
    }

    fn by(mover: &Mover) -> DVec3 {
        mover.carried().expect("held").2
    }

    fn answer(body: BodyId) -> KernelResult {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::ONE, Vec3::ONE);
        KernelResult::MeshUpdate {
            body,
            contact: FloorContact::of(&mesh).expect("not empty"),
            mesh: mesh.into(),
            consumed: None,
        }
    }

    fn refusal(body: BodyId) -> KernelResult {
        KernelResult::KernelError {
            body: Some(body),
            command: "MoveBody",
            message: "Too far.".into(),
        }
    }

    #[test]
    fn an_arrow_moves_a_body_one_way_only_and_keeps_up_with_the_pointer() {
        for axis in Axis::ALL {
            for distance in [-9.25, 0.5, 14.75] {
                let to = HELD + axis.direction() * distance;
                let mover = carried(Grip::Arrow(axis), DVec3::ZERO, to, FREE);
                let expected = axis.direction() * distance;
                assert!(by(&mover).abs_diff_eq(expected, 1e-9), "{}", by(&mover));
                // Aiming to one side makes no difference to the others.
                let aside = to + axis.direction().any_orthonormal_vector() * 5.0;
                let mover = carried(Grip::Arrow(axis), DVec3::ZERO, aside, FREE);
                assert!(by(&mover).reject_from_normalized(axis.direction()) == DVec3::ZERO);
            }
        }
    }

    #[test]
    fn a_body_slides_level_with_the_plane_it_is_moved_on() {
        for plane in WorkPlane::ALL {
            let [u, v] = plane.axes().map(Axis::direction);
            let expected = u * 6.5 - v * 3.25;
            let mover = carried(Grip::Body(plane), DVec3::ZERO, HELD + expected, FREE);
            assert!(by(&mover).abs_diff_eq(expected, 1e-9), "{plane:?}");
        }
        let hovering = DVec3::new(0.0, 0.0, 0.02);
        let on_floor = Grip::Body(WorkPlane::XY);
        let mover = carried(on_floor, hovering, HELD + DVec3::X * 7.0, whole());
        assert_eq!(by(&mover), DVec3::X * 7.0);
    }

    #[test]
    fn a_body_comes_to_rest_on_whole_steps_and_exactly_on_the_floor() {
        let up = Grip::Arrow(Axis::Z);
        let hovering = DVec3::new(0.3, 0.4, 0.02);
        let mover = carried(up, hovering, HELD + DVec3::Z * 0.3, whole());
        assert_eq!(hovering + by(&mover), hovering.with_z(0.0));
        let mover = carried(up, hovering, HELD + DVec3::Z * 14.9, whole());
        assert_eq!((hovering + by(&mover)).z, 15.0);
        // Only the ways that it is moved.
        let mover = carried(
            Grip::Body(WorkPlane::XZ),
            hovering,
            HELD + DVec3::X * 5.4,
            whole(),
        );
        assert_eq!(hovering + by(&mover), DVec3::new(6.0, 0.4, 0.0));
    }

    #[test]
    fn a_body_stays_under_the_pointer_when_the_view_changes_on_the_way() {
        let mut camera = Camera::close_up();
        let mut mover = Mover::default();
        let grip = Grip::Body(WorkPlane::XY);
        mover.grab(BODY, grip, DVec3::ZERO, HELD, towards(&camera, HELD));
        let pointer = DVec2::new(700.0, 300.0);
        for _ in 0..5 {
            camera.zoom(DVec3::new(30.0, 10.0, 0.0), 0.9);
            mover.carry(camera.ray(pointer, VIEWPORT), FREE, UNIT);
            let shown = camera.pixel_of(HELD + by(&mover), VIEWPORT);
            assert!(shown.expect("in front").distance(pointer) < 1e-6);
        }
    }

    #[test]
    fn a_body_stays_put_while_the_pointer_aims_at_nothing() {
        for grip in [Grip::Body(WorkPlane::XY), Grip::Arrow(Axis::Y)] {
            let mut mover = carried(grip, DVec3::ZERO, HELD + DVec3::Y * 4.0, FREE);
            let before = by(&mover);
            for direction in [DVec3::Y, DVec3::new(0.0, 0.999, 0.01).normalize()] {
                let origin = DVec3::new(12.0, -200.0, 60.0);
                mover.carry(Ray { origin, direction }, FREE, UNIT);
                assert_eq!(by(&mover), before, "{grip:?} {direction}");
            }
            let away = Ray {
                origin: HELD + DVec3::Z * 50.0 - DVec3::Y * 50.0,
                direction: DVec3::new(0.0, -0.7, 0.7).normalize(),
            };
            mover.carry(away, FREE, UNIT);
            assert_eq!(by(&mover), before, "{grip:?} behind the eye");
        }
    }

    #[test]
    fn letting_go_asks_once_and_putting_back_asks_nothing() {
        let to = HELD + DVec3::X * 8.0;
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        let command = mover.release();
        assert!(matches!(
            command,
            Some(KernelCommand::MoveBody { body: BODY, by }) if by == DVec3::X * 8.0
        ));
        assert!(mover.release().is_none());
        assert_eq!(mover.offset(BODY), DVec3::X * 8.0, "it must not jump back");

        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        mover.cancel();
        assert_eq!(mover.offset(BODY), DVec3::ZERO);
        assert!(mover.release().is_none());

        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        assert!(mover.release().is_none(), "it went nowhere");
    }

    #[test]
    fn moves_add_up_until_each_is_answered() {
        let mut mover = Mover::default();
        assert!(mover.move_by(BODY, DVec3::X).is_some());
        assert!(mover.move_by(BODY, DVec3::Y * 2.0).is_some());
        assert!(mover.move_by(OTHER, DVec3::Z).is_some());
        assert_eq!(mover.offset(BODY), DVec3::new(1.0, 2.0, 0.0));
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(BODY), DVec3::Y * 2.0);
        assert_eq!(mover.offset(OTHER), DVec3::Z);
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(BODY), DVec3::ZERO);
        // Something else about the body changed.
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(OTHER), DVec3::Z);
    }

    #[test]
    fn a_move_typed_just_before_a_drag_counts_towards_where_the_drag_ends() {
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        mover.move_by(BODY, DVec3::X * 0.25);
        let camera = Camera::close_up();
        mover.carry(towards(&camera, HELD + DVec3::X * 3.0), whole(), UNIT);
        assert_eq!(mover.offset(BODY), DVec3::X * 3.0);
    }

    #[test]
    fn a_refused_move_goes_back_and_says_why() {
        let mut mover = Mover::default();
        mover.hear(&refusal(BODY));
        assert_eq!(mover.failure(), None, "that was about something else");
        mover.move_by(BODY, DVec3::X);
        mover.hear(&refusal(BODY));
        assert_eq!(mover.offset(BODY), DVec3::ZERO);
        assert_eq!(mover.failure(), Some("Too far."));
        mover.move_by(BODY, DVec3::Y);
        assert_eq!(mover.failure(), None);
    }

    fn rebuilt(updated: &[BodyId], removed: &[BodyId]) -> KernelResult {
        let updated = updated.iter().map(|&body| {
            let KernelResult::MeshUpdate { mesh, contact, .. } = answer(body) else {
                unreachable!("a mesh");
            };
            Updated {
                body,
                mesh: *mesh,
                contact,
            }
        });
        KernelResult::Rebuilt {
            updated: updated.collect(),
            removed: removed.into(),
        }
    }

    #[test]
    fn undoing_something_does_not_answer_a_move_made_since() {
        let mut mover = Mover::default();
        mover.move_by(BODY, DVec3::X);
        mover.hear(&rebuilt(&[BODY], &[]));
        assert_eq!(mover.offset(BODY), DVec3::X);
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(BODY), DVec3::ZERO);
        mover.move_by(BODY, DVec3::X);
        mover.hear(&rebuilt(&[], &[BODY]));
        assert_eq!(mover.offset(BODY), DVec3::ZERO, "it is not there to move");
    }

    #[test]
    fn a_body_that_changes_while_it_is_carried_is_let_go_of() {
        let to = HELD + DVec3::X * 8.0;
        let carried = || carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        for result in [rebuilt(&[BODY], &[]), rebuilt(&[], &[BODY])] {
            let mut mover = carried();
            mover.hear(&result);
            assert!(mover.carried().is_none());
        }
        let mut mover = carried();
        mover.hear(&rebuilt(&[OTHER], &[]));
        assert!(mover.carried().is_some());
    }

    #[test]
    fn a_body_is_shown_on_the_floor_before_the_kernel_has_put_it_there() {
        let mut mover = Mover::default();
        mover.move_by(BODY, DVec3::X);
        let command = mover.snap_to_floor(BODY, DVec3::Z * -7.5);
        assert_eq!(command, KernelCommand::SnapToFloor { body: BODY });
        mover.move_by(BODY, DVec3::Y);
        assert_eq!(mover.offset(BODY), DVec3::new(1.0, 1.0, -7.5));
        // Each answer is for one of them, in turn.
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(BODY), DVec3::new(0.0, 1.0, -7.5));
        mover.hear(&answer(BODY));
        assert_eq!(mover.offset(BODY), DVec3::Y);
    }

    #[test]
    fn a_deleted_body_is_let_go_of() {
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        mover.move_by(BODY, DVec3::X);
        mover.hear(&KernelResult::BodyDeleted { body: BODY });
        assert_eq!(mover.offset(BODY), DVec3::ZERO);
        assert!(mover.carried().is_none());
    }

    #[test]
    fn a_box_is_placed_by_its_lowest_corner_and_a_cylinder_by_its_middle() {
        let place = |mesh: &Mesh| position_of(mesh, &FloorContact::of(mesh).expect("not empty"));
        let mut block = Mesh::default();
        // Across the axes, where the corner nearest the origin would keep changing.
        block.push_box(
            Vec3::new(-20.0, 5.0, 2.0),
            Vec3::new(10.0, 9.0, 8.0),
            Vec3::ONE,
        );
        assert_eq!(place(&block), DVec3::new(-20.0, 5.0, 2.0));

        let rod = |from: DVec3, along: DVec3| Mesh::rod([from, from + along], 4.0, Vec3::ONE);
        let base = DVec3::new(30.0, -12.0, 7.0);
        for (along, expected) in [
            (DVec3::Z * 25.0, base),
            (DVec3::X * 25.0, DVec3::new(30.0, -12.0, 3.0)),
            (DVec3::Y * -25.0, DVec3::new(30.0, -37.0, 3.0)),
        ] {
            let place = place(&rod(base, along));
            assert!(place.abs_diff_eq(expected, 1e-9), "{along}: {place}");
        }
    }
}
