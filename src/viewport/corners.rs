//! Corners of flat sides that are not square, and how wide each one is.

use std::f64::consts::PI;

use glam::DVec3;

use super::axes::Axis;
use super::box_edges::Edge;
use super::mesh::Mesh;

/// Points closer than this many millimetres are the same.
const SAME_POINT: f64 = 1e-5;
/// Two lengths this near to each other are the same, in millimetres.
const SAME_LENGTH: f64 = 1e-4;
/// The sine of the widest angle between two directions that count as the same.
pub(super) const SAME_WAY: f64 = 1e-6;
/// An angle this near to a square corner, a straight line or nothing, in degrees, is one.
pub(super) const PLAIN: f64 = 0.005;

/// Where two straight edges of a flat side meet.
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub at: DVec3,
    /// Which way its side of the body looks, outwards.
    pub face: DVec3,
    /// The length of the shorter edge.
    pub reach: f64,
    /// Whether the body fills the wider part around it, so that the angle is of the empty part.
    pub is_inward: bool,
    /// In radians, and never more than half a turn.
    angle: f64,
    /// Which way the first edge leaves the corner, and square to that, towards the second.
    axes: [DVec3; 2],
}

/// Puts those together that go all round a shape with equal sides, as one of them says it all.
pub fn all_round(mut left: Vec<Corner>) -> Vec<Vec<Corner>> {
    let mut groups = Vec::new();
    while !left.is_empty() {
        let mut group = vec![left.remove(0)];
        let mut others = left.clone();
        let mut next = 0;
        while let Some(corner) = group.get(next).copied() {
            let (like, unlike): (Vec<_>, _) =
                others.into_iter().partition(|other| corner.is_like(other));
            group.extend(like);
            others = unlike;
            next += 1;
        }
        let beside = |corner: &Corner| group.iter().filter(|on| corner.is_like(on)).count();
        if group.iter().all(|corner| beside(corner) == 2) {
            left = others;
        } else {
            group.truncate(1);
        }
        groups.push(group);
    }
    groups
}

impl Corner {
    /// Every corner of a body that says something about a slope.
    pub fn of(body: &Mesh) -> Vec<Self> {
        let edges: Vec<_> = body.edges.iter().chain(&body.hollows).collect();
        let pairs = edges.iter().enumerate().flat_map(|(index, first)| {
            let sticks_out = index < body.edges.len();
            let others = edges[index + 1..].iter();
            others.filter_map(move |second| Self::between(first, sticks_out, second))
        });
        pairs.filter(|corner| !corner.is_plain()).collect()
    }

    /// Whether another one is at the far end of one of its edges, with the same angle and equal edges.
    fn is_like(&self, other: &Self) -> bool {
        self.face.distance_squared(other.face) < SAME_WAY * SAME_WAY
            && self.is_inward == other.is_inward
            && (self.degrees() - other.degrees()).abs() < PLAIN
            && (self.reach - other.reach).abs() < SAME_LENGTH
            && (self.at.distance(other.at) - self.reach).abs() < SAME_LENGTH
    }

    /// Where two edges meet, if they are of the same flat side. `sticks_out` is of the first one.
    pub(super) fn between(first: &Edge, sticks_out: bool, second: &Edge) -> Option<Self> {
        let [a, b] = [first, second].map(|edge| edge.ends);
        let is_shared = |[a, b]: &[DVec3; 2]| a.distance_squared(*b) < SAME_POINT * SAME_POINT;
        let ends = [[a[0], b[0]], [a[0], b[1]], [a[1], b[0]], [a[1], b[1]]];
        let at = ends.into_iter().find(is_shared)?[0];
        let looks_the_same = |face: &DVec3| {
            let mut others = second.faces.iter();
            others.any(|other| face.distance_squared(*other) < SAME_WAY * SAME_WAY)
        };
        let shared = first.faces.iter().position(looks_the_same)?;
        let (face, beside) = (first.faces[shared], first.faces[1 - shared]);
        let [along, other] = [first, second].map(|edge| edge.leaving(at));
        let across = other.reject_from_normalized(along);
        Some(Self {
            at,
            face,
            reach: first.length().min(second.length()),
            // The body is behind the side beside an edge that sticks out, and in front of it else.
            is_inward: (other.dot(beside) < 0.0) != sticks_out,
            angle: across.length().atan2(other.dot(along)),
            axes: [along, across.normalize_or_zero()],
        })
    }

    pub fn degrees(&self) -> f64 {
        self.angle.to_degrees()
    }

    /// What a saw that reads nothing for a square cut is set to, in degrees, to cut one of the edges
    /// off along the other.
    pub fn saw_setting(&self) -> f64 {
        (90.0 - self.degrees()).abs()
    }

    /// The corners between either edge carried on past this one and the other edge, best first.
    /// Each starts at the edge carried on.
    pub fn outside(&self) -> [Self; 2] {
        let mut outside = [self.carried_on(), self.reversed().carried_on()];
        // The plain edge rather than the slope, or else the one that does not run into the floor.
        outside.sort_by(|a, b| {
            let is_plain = |corner: &Self| Axis::ALL.iter().any(|axis| corner.starts_along(*axis));
            let rises = b.axes[0].z.total_cmp(&a.axes[0].z);
            is_plain(b).cmp(&is_plain(a)).then(rises)
        });
        outside
    }

    /// The corner between the first edge carried on past this one and the second edge.
    fn carried_on(self) -> Self {
        let [along, across] = self.axes;
        Self {
            angle: PI - self.angle,
            axes: [-along, across],
            ..self
        }
    }

    /// The same corner from the second edge to the first.
    fn reversed(self) -> Self {
        let [along, across] = self.axes;
        let (sine, cosine) = self.angle.sin_cos();
        Self {
            axes: [self.towards(1.0), along * sine - across * cosine],
            ..self
        }
    }

    fn starts_along(&self, axis: Axis) -> bool {
        axis.direction().cross(self.axes[0]).length() < SAME_WAY
    }

    /// The direction that is this share of the way round from the first edge to the second.
    pub fn towards(&self, share: f64) -> DVec3 {
        let (sine, cosine) = (self.angle * share).sin_cos();
        self.axes[0] * cosine + self.axes[1] * sine
    }

    pub(super) fn is_plain(&self) -> bool {
        let from_square = self.degrees() % 90.0;
        from_square < PLAIN || from_square > 90.0 - PLAIN
    }
}

#[cfg(test)]
mod tests {
    use super::super::changes::{Change, End, Size};
    use super::super::floor_contact::FloorContact;
    use super::super::rotation::Rotation;
    use super::super::test_scene;
    use super::*;

    fn ramp() -> Mesh {
        test_scene::bodies().remove(4)
    }

    /// The thin end of the side of the ramp that looks along X, and the end above that.
    const FOOT: DVec3 = DVec3::new(-70.0, 20.0, 0.0);
    const TOP: DVec3 = DVec3::new(-70.0, 60.0, 30.0);

    fn corner_at(mesh: &Mesh, place: DVec3) -> Corner {
        let mut corners = Corner::of(mesh).into_iter();
        let is_there = |corner: &Corner| corner.at.abs_diff_eq(place, 1e-9);
        corners.find(is_there).expect("a corner there")
    }

    /// The angles on the side that looks along X, or did before the body was turned.
    fn angles(mesh: &Mesh, face: DVec3) -> Vec<f64> {
        let on_face = Corner::of(mesh).into_iter().filter(|corner| {
            let gap = corner.face - face;
            gap.length() < 1e-9
        });
        let mut angles: Vec<_> = on_face.map(|corner| corner.degrees()).collect();
        angles.sort_by(f64::total_cmp);
        angles
    }

    fn changed(mesh: &Mesh, change: Change) -> Mesh {
        let contact = FloorContact::of(mesh).expect("not empty");
        change.apply(mesh, &contact).expect("something is left").0
    }

    #[track_caller]
    fn assert_close(found: &[f64], expected: &[f64]) {
        assert_eq!(found.len(), expected.len(), "{found:?}");
        for (found, expected) in found.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-3, "{found} not {expected}");
        }
    }

    #[test]
    fn a_ramp_has_an_angle_at_each_end_of_its_long_side() {
        let ramp = ramp();
        for face in [DVec3::X, -DVec3::X] {
            assert_close(&angles(&ramp, face), &[36.870, 53.130]);
        }
        assert_eq!(Corner::of(&ramp).len(), 4, "and none that is square");
        let foot = corner_at(&ramp, FOOT);
        assert_eq!(foot.reach, 40.0);
        let mut ends = [0.0, 1.0].map(|share| foot.towards(share));
        ends.sort_by(|a, b| a.z.total_cmp(&b.z));
        assert!(ends[0].abs_diff_eq(DVec3::Y, 1e-9), "{ends:?}");
        assert!(ends[1].abs_diff_eq(DVec3::new(0.0, 0.8, 0.6), 1e-9));
        let half = foot.towards(0.5);
        assert!((half.dot(ends[0]) - half.dot(ends[1])).abs() < 1e-9);
    }

    #[test]
    fn outside_a_corner_is_the_rest_of_the_way_round_from_the_edge_carried_on() {
        let ramp = ramp();
        for (place, carried_on, slope, expected) in [
            (FOOT, -DVec3::Y, DVec3::new(0.0, 0.8, 0.6), 143.130),
            (TOP, DVec3::Z, DVec3::new(0.0, -0.8, -0.6), 126.870),
        ] {
            let corner = corner_at(&ramp, place);
            assert!(!corner.is_inward);
            let [best, other] = corner.outside();
            for outside in [best, other] {
                assert_close(&[outside.degrees()], &[expected]);
                assert_eq!(outside.at, place);
            }
            assert!(best.towards(0.0).abs_diff_eq(carried_on, 1e-9));
            assert!(best.towards(1.0).abs_diff_eq(slope, 1e-9));
            assert!(other.towards(0.0).abs_diff_eq(-slope, 1e-9));
            assert!(other.towards(1.0).abs_diff_eq(-carried_on, 1e-9));
        }
    }

    #[test]
    fn of_two_slopes_the_one_to_carry_on_is_the_one_that_then_rises() {
        let turn = Rotation::new(Axis::X, 25.0, None).expect("a turn");
        for corner in Corner::of(&changed(&ramp(), Change::Rotate(turn))) {
            let [best, other] = corner.outside().map(|outside| outside.towards(0.0).z);
            assert!(best > other, "{best} and {other}");
        }
    }

    #[test]
    fn a_saw_is_set_to_how_far_a_corner_is_from_square() {
        let ramp = ramp();
        for (place, expected) in [(FOOT, 53.130), (TOP, 36.870)] {
            let corner = corner_at(&ramp, place);
            for corner in [[corner; 2], corner.outside()].concat() {
                assert_close(&[corner.saw_setting()], &[expected]);
            }
        }
    }

    #[test]
    fn a_ramp_being_stretched_has_its_new_angles_at_once() {
        for (length, expected) in [(36.0, [41.987, 48.013]), (40.0, [45.0, 45.0])] {
            let stretched = changed(
                &ramp(),
                Change::Resize {
                    size: Size::Stretched(Axis::Z, End::Max),
                    called: Axis::Z,
                    length,
                },
            );
            assert_close(&angles(&stretched, DVec3::X), &expected);
        }
    }

    #[test]
    fn turning_a_body_changes_none_of_its_angles() {
        let turned = |mesh: &Mesh| {
            let first = Rotation::new(Axis::X, 25.0, None).expect("a turn");
            let second = Rotation::new(Axis::Z, 40.0, None).expect("a turn");
            let once = changed(mesh, Change::Rotate(first));
            let face = second.matrix() * DVec3::X;
            (changed(&once, Change::Rotate(second)), face)
        };
        let (ramp, face) = turned(&ramp());
        assert_close(&angles(&ramp, face), &[36.870, 53.130]);
        let block = test_scene::block([[5.0, 6.0, 7.0], [10.0, 20.0, 30.0]]);
        assert!(Corner::of(&block).is_empty());
        assert!(Corner::of(&turned(&block).0).is_empty(), "still square");
    }

    #[test]
    fn sides_that_all_but_run_on_or_are_all_but_square_have_no_angle() {
        let corner = |degrees: f64| {
            let (sine, cosine) = degrees.to_radians().sin_cos();
            let edge = |towards: DVec3| Edge {
                ends: [DVec3::ZERO, towards * 10.0],
                faces: [DVec3::X, towards.cross(DVec3::X)],
            };
            let mut body = Mesh::default();
            body.edges = vec![edge(DVec3::Y), edge(DVec3::new(0.0, cosine, sine))];
            Corner::of(&body).len()
        };
        for degrees in [0.001, 89.999, 90.0, 90.001, 179.999] {
            assert_eq!(corner(degrees), 0, "{degrees}");
        }
        for degrees in [0.1, 5.0, 89.9, 90.1, 135.0, 179.9] {
            assert_eq!(corner(degrees), 1, "{degrees}");
        }
    }
}
