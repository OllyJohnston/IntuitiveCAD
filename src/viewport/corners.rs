//! Corners of flat sides that are not square, and how wide each one is.

use glam::DVec3;

use super::box_edges::Edge;

/// Points closer than this many millimetres are the same.
const SAME_POINT: f64 = 1e-5;
/// The sine of the widest angle between two directions that count as the same.
const SAME_WAY: f64 = 1e-6;
/// An angle this near to a square corner, a straight line or nothing, in degrees, is one.
const PLAIN: f64 = 0.005;

/// Where two straight edges of a flat side meet.
#[derive(Clone, Copy, Debug)]
pub struct Corner {
    pub at: DVec3,
    /// Which way its side of the body looks, outwards.
    pub face: DVec3,
    /// The length of the shorter edge.
    pub reach: f64,
    /// In radians, and never more than half a turn, even where the body fills the wider part.
    angle: f64,
    /// Which way the first edge leaves the corner, and square to that, towards the second.
    axes: [DVec3; 2],
}

impl Corner {
    /// Every corner of a body with these edges that says something about a slope.
    pub fn among(edges: &[&Edge]) -> Vec<Self> {
        let pairs = (1..).zip(edges).flat_map(|(next, first)| {
            let others = edges[next..].iter();
            others.filter_map(|second| Self::between(first, second))
        });
        pairs.filter(|corner| !corner.is_plain()).collect()
    }

    fn between(first: &Edge, second: &Edge) -> Option<Self> {
        let [a, b] = [first, second].map(|edge| edge.ends);
        let is_shared = |[a, b]: &[DVec3; 2]| a.distance_squared(*b) < SAME_POINT * SAME_POINT;
        let ends = [[a[0], b[0]], [a[0], b[1]], [a[1], b[0]], [a[1], b[1]]];
        let at = ends.into_iter().find(is_shared)?[0];
        let looks_the_same = |face: &DVec3| {
            let mut others = second.faces.iter();
            others.any(|other| face.distance_squared(*other) < SAME_WAY * SAME_WAY)
        };
        let face = first.faces.into_iter().find(looks_the_same)?;
        let [along, other] = [first, second].map(|edge| edge.leaving(at));
        let across = other.reject_from_normalized(along);
        Some(Self {
            at,
            face,
            reach: first.length().min(second.length()),
            angle: across.length().atan2(other.dot(along)),
            axes: [along, across.normalize_or_zero()],
        })
    }

    pub fn degrees(&self) -> f64 {
        self.angle.to_degrees()
    }

    /// The direction that is this share of the way round from the first edge to the second.
    pub fn towards(&self, share: f64) -> DVec3 {
        let (sine, cosine) = (self.angle * share).sin_cos();
        self.axes[0] * cosine + self.axes[1] * sine
    }

    fn is_plain(&self) -> bool {
        let from_square = self.degrees() % 90.0;
        from_square < PLAIN || from_square > 90.0 - PLAIN
    }
}

#[cfg(test)]
mod tests {
    use super::super::axes::Axis;
    use super::super::changes::{Change, End, Size};
    use super::super::floor_contact::FloorContact;
    use super::super::mesh::Mesh;
    use super::super::rotation::Rotation;
    use super::super::test_scene;
    use super::*;

    fn ramp() -> Mesh {
        test_scene::bodies().remove(4)
    }

    fn corners(mesh: &Mesh) -> Vec<Corner> {
        Corner::among(&mesh.edges.iter().collect::<Vec<_>>())
    }

    /// The angles on the side that looks along X, or did before the body was turned.
    fn angles(mesh: &Mesh, face: DVec3) -> Vec<f64> {
        let on_face = corners(mesh).into_iter().filter(|corner| {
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
        assert_eq!(corners(&ramp).len(), 4, "and none that is square");
        let foot = corners(&ramp)
            .into_iter()
            .find(|corner| corner.at == DVec3::new(-70.0, 20.0, 0.0))
            .expect("the thin end");
        assert_eq!(foot.reach, 40.0);
        let mut ends = [0.0, 1.0].map(|share| foot.towards(share));
        ends.sort_by(|a, b| a.z.total_cmp(&b.z));
        assert!(ends[0].abs_diff_eq(DVec3::Y, 1e-9), "{ends:?}");
        assert!(ends[1].abs_diff_eq(DVec3::new(0.0, 0.8, 0.6), 1e-9));
        let half = foot.towards(0.5);
        assert!((half.dot(ends[0]) - half.dot(ends[1])).abs() < 1e-9);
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
        assert!(corners(&block).is_empty());
        assert!(corners(&turned(&block).0).is_empty(), "still square");
    }

    #[test]
    fn sides_that_all_but_run_on_or_are_all_but_square_have_no_angle() {
        let corner = |degrees: f64| {
            let (sine, cosine) = degrees.to_radians().sin_cos();
            let edge = |towards: DVec3| Edge {
                ends: [DVec3::ZERO, towards * 10.0],
                faces: [DVec3::X, towards.cross(DVec3::X)],
            };
            let edges = [edge(DVec3::Y), edge(DVec3::new(0.0, cosine, sine))];
            Corner::among(&edges.iter().collect::<Vec<_>>()).len()
        };
        for degrees in [0.001, 89.999, 90.0, 90.001, 179.999] {
            assert_eq!(corner(degrees), 0, "{degrees}");
        }
        for degrees in [0.1, 5.0, 89.9, 90.1, 135.0, 179.9] {
            assert_eq!(corner(degrees), 1, "{degrees}");
        }
    }
}
