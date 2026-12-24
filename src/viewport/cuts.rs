//! How to saw the sloping sides of a body, each in one straight cut.

use std::cmp::Ordering;

use glam::DVec3;

use super::axes::Axis;
use super::box_edges::Edge;
use super::changes::rounding;
use super::corners::{Corner, PLAIN, SAME_WAY};
use super::mesh::Mesh;

/// How far, in millimetres, a body may stick out past a side that still counts as flat.
const FLAT: f64 = 1e-3;

/// How to saw one slope, with a flat side that it is an edge of lying on the table of the saw.
#[derive(Clone, Copy, Debug)]
pub struct Cut {
    /// Where the slope meets that side, as an index into the edges of the body.
    pub slope: usize,
    /// Which way the slope looks.
    pub outwards: DVec3,
    /// What a saw that reads nothing for a square cut is set to, in degrees.
    pub setting: f64,
    /// What to hold against the fence, unless either end of the slope will do.
    pub fence: Option<Fence>,
}

/// A side that lies flat against the fence of the saw.
#[derive(Clone, Copy, Debug)]
pub struct Fence {
    /// Where it meets the table.
    pub edge: Edge,
    /// Which way it looks, which is towards the fence.
    pub outwards: DVec3,
}

impl Cut {
    /// The slopes that a saw can cut, each held in the way that needs the smaller setting. Another
    /// slope is only held if there is nothing else to hold.
    pub fn of(body: &Mesh) -> Vec<Self> {
        let slopes = body.edges.iter().enumerate();
        let slopes = slopes.filter(|(_, edge)| is_slope(body, edge));
        let cuts = slopes.flat_map(|(slope, edge)| {
            edge.faces.map(|table| {
                let ways = Way::all(body, edge, table);
                let best = ways.first()?;
                let is_either = ways.get(1).is_some_and(|other| best.is_as_good_as(other));
                Some(Self {
                    slope,
                    outwards: beside(edge, table),
                    setting: best.setting,
                    fence: (!is_either).then_some(best.fence),
                })
            })
        });
        cuts.flatten().collect()
    }
}

/// One way to hold a body to cut a slope.
#[derive(Clone, Copy)]
struct Way {
    setting: f64,
    fence: Fence,
    /// Whether the side against the fence is a slope too, and so may have yet to be cut.
    is_on_slope: bool,
}

impl Way {
    /// At most one for either end of the slope, best first, with the given side of the body on the
    /// table.
    fn all(body: &Mesh, slope: &Edge, table: DVec3) -> Vec<Self> {
        if !is_sawn_flat(body, slope, table) {
            return Vec::new();
        }
        let ways = body.edges.iter().filter_map(|edge| {
            let corner = Corner::between(slope, true, edge)?;
            let is_here = corner.face.abs_diff_eq(table, SAME_WAY);
            let can_be_held = is_here && !corner.is_plain() && is_sawn_flat(body, edge, table);
            can_be_held.then(|| Self {
                setting: corner.saw_setting(),
                fence: Fence {
                    edge: *edge,
                    outwards: beside(edge, table),
                },
                is_on_slope: is_slope(body, edge),
            })
        });
        let mut ways: Vec<_> = ways.collect();
        ways.sort_by(Self::compare);
        ways
    }

    fn is_as_good_as(&self, other: &Self) -> bool {
        self.is_on_slope == other.is_on_slope && (self.setting - other.setting).abs() < PLAIN
    }

    fn compare(&self, other: &Self) -> Ordering {
        let by_setting = self.setting.total_cmp(&other.setting);
        self.is_on_slope.cmp(&other.is_on_slope).then(by_setting)
    }
}

/// Whether an edge runs along none of the ways that the sides of its body look.
fn is_slope(body: &Mesh, edge: &Edge) -> bool {
    let mut axes = Axis::ALL.iter();
    !axes.any(|axis| edge.is_along(body.frame.direction(*axis)))
}

/// Which way the other side at an edge of the given one looks.
fn beside(edge: &Edge, face: DVec3) -> DVec3 {
    let [first, second] = edge.faces;
    if first.abs_diff_eq(face, SAME_WAY) {
        second
    } else {
        first
    }
}

/// Whether the side at an edge of the one on the table stands upright on it, with nothing of the
/// body sticking out past it, so that a saw could cut it or a fence hold it.
fn is_sawn_flat(body: &Mesh, edge: &Edge, table: DVec3) -> bool {
    let outwards = beside(edge, table);
    let mut points = body
        .vertices
        .iter()
        .map(|vertex| vertex.position.as_dvec3());
    outwards.dot(table).abs() < SAME_WAY
        && points.all(|point| {
            let spare = FLAT.max(rounding([point; 2]));
            (point - edge.ends[0]).dot(outwards) <= spare
        })
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::super::changes::{Change, End, Size};
    use super::super::floor_contact::FloorContact;
    use super::super::rotation::Rotation;
    use super::super::test_scene;
    use super::*;

    /// 40 mm deep along Y, 30 mm high, and upright at the far end.
    fn ramp() -> Mesh {
        test_scene::bodies().remove(4)
    }

    fn changed(mesh: &Mesh, change: Change) -> Mesh {
        let contact = FloorContact::of(mesh).expect("not empty");
        change.apply(mesh, &contact).expect("something is left").0
    }

    fn ramp_of_height(length: f64) -> Mesh {
        let size = Size::Stretched(Axis::Z, End::Max);
        let called = Axis::Z;
        let change = Change::Resize {
            size,
            called,
            length,
        };
        changed(&ramp(), change)
    }

    /// Makes the body stick out as far as this point.
    fn sticking_out(mut body: Mesh, to: Vec3) -> Mesh {
        let mut vertex = body.vertices[0];
        vertex.position = to;
        body.vertices.push(vertex);
        body
    }

    /// Asserts that the slope is cut the same way whichever flat end is on the table.
    #[track_caller]
    fn assert_cut(body: &Mesh, setting: f64, held: Option<(f64, DVec3)>) {
        let cuts = Cut::of(body);
        assert_eq!(cuts.len(), 2, "{cuts:?}");
        assert_ne!(cuts[0].slope, cuts[1].slope);
        let longest = body.edges.iter().map(Edge::length).fold(0.0, f64::max);
        for cut in cuts {
            assert!((body.edges[cut.slope].length() - longest).abs() < 1e-6);
            assert!((cut.setting - setting).abs() < 1e-3, "{}", cut.setting);
            assert_eq!(cut.fence.is_some(), held.is_some());
            for (fence, (length, outwards)) in cut.fence.iter().zip(held) {
                assert!((fence.edge.length() - length).abs() < 1e-6);
                assert!(fence.outwards.abs_diff_eq(outwards, 1e-6));
            }
        }
    }

    #[test]
    fn the_side_that_needs_the_smaller_setting_goes_against_the_fence() {
        assert_cut(&ramp(), 36.870, Some((30.0, DVec3::Y)));
        assert_cut(&ramp_of_height(36.0), 41.987, Some((36.0, DVec3::Y)));
        assert_cut(&ramp_of_height(50.0), 38.660, Some((40.0, -DVec3::Z)));
    }

    #[test]
    fn halfway_to_square_either_side_goes_against_the_fence() {
        assert_cut(&ramp_of_height(40.0), 45.0, None);
        // Closer to that than anybody could read.
        assert_cut(&ramp_of_height(40.001), 45.0, None);
    }

    #[test]
    fn a_side_that_something_sticks_out_past_is_never_held_against_the_fence() {
        // Past the upright end, but beneath the slope as that carries on.
        let beyond = Vec3::new(-80.0, 65.0, 10.0);
        let foot = Some((40.0, -DVec3::Z));
        assert_cut(&sticking_out(ramp(), beyond), 53.130, foot);
        assert_cut(&sticking_out(ramp_of_height(40.0), beyond), 45.0, foot);
    }

    #[test]
    fn a_slope_that_the_body_sticks_out_past_or_with_no_side_to_hold_has_no_cut() {
        let above = Vec3::new(-80.0, 40.0, 40.0);
        let beyond = Vec3::new(-80.0, 65.0, 10.0);
        let beneath = Vec3::new(-80.0, 40.0, -5.0);
        assert!(Cut::of(&sticking_out(ramp(), above)).is_empty());
        let neither = sticking_out(sticking_out(ramp(), beyond), beneath);
        assert!(Cut::of(&neither).is_empty());
    }

    #[test]
    fn turning_and_moving_a_body_changes_none_of_its_cuts() {
        let first = Rotation::new(Axis::X, 25.0, None).expect("a turn");
        let second = Rotation::new(Axis::Z, 40.0, None).expect("a turn");
        let once = changed(&ramp(), Change::Rotate(first));
        let twice = changed(&once, Change::Rotate(second));
        let outwards = second.matrix() * first.matrix() * DVec3::Y;
        assert_cut(&twice, 36.870, Some((30.0, outwards)));
        // Until its long side is level, and the others are the ones that slope.
        let level = Rotation::new(Axis::X, -36.870, None).expect("a turn");
        let outwards = level.matrix() * DVec3::Y;
        let turned = changed(&ramp(), Change::Rotate(level));
        assert_cut(&turned, 36.870, Some((30.0, outwards)));
    }

    #[test]
    fn a_block_has_no_cuts_however_it_is_turned() {
        let block = test_scene::block([[5.0, 6.0, 7.0], [10.0, 20.0, 30.0]]);
        assert!(Cut::of(&block).is_empty());
        let turn = Rotation::new(Axis::X, 25.0, None).expect("a turn");
        assert!(Cut::of(&changed(&block, Change::Rotate(turn))).is_empty());
    }

    #[test]
    fn a_slope_that_leans_over_the_table_as_well_has_no_cut() {
        let mut ramp = ramp();
        for edge in &mut ramp.edges {
            for face in &mut edge.faces {
                if face.y < -0.1 && face.z > 0.1 {
                    *face = (*face + DVec3::X * 0.2).normalize();
                }
            }
        }
        assert!(Cut::of(&ramp).is_empty());
    }
}
