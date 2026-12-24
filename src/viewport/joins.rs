//! Finds where two bodies touch or nearly do, and how far out of line their sides are there. This
//! works on what is shown, so that it can follow a body that is being dragged.

use glam::{DVec2, DVec3};

use super::box_edges::Edge;
use super::faces::{Body, Flat, FlatFace, Region, SAME, is_same_way};
use super::floor_contact::FloorContact;
use super::mesh::Mesh;

/// What is out by less than this share of the smaller body looks like a mistake. Anything more is
/// taken to be meant.
const NEARLY: f64 = 0.1;
/// How near to a line, in millimetres, a point on it can be expected to be.
const ON_LINE: f64 = 0.05;

/// A flat area where two bodies face each other, and are together or nearly.
#[derive(Clone, Debug)]
pub struct Join {
    /// Which way the first body faces the second.
    pub towards: DVec3,
    /// How far apart they are, in millimetres. It is less than nothing if they overlap.
    pub apart: f64,
    /// Triangles that cover it, on the first body. There are none if it is too intricate to fill in
    /// quickly.
    pub area: Vec<[DVec3; 3]>,
    /// The lines around it, on the first body.
    pub outline: Vec<[DVec3; 2]>,
    /// Where a side of one body carries on as a side of the other. There are none unless they touch.
    pub sides: Vec<Side>,
}

impl Join {
    pub fn is_touching(&self) -> bool {
        self.apart == 0.0
    }

    /// Whether both bodies end together all the way round.
    pub fn is_flush(&self) -> bool {
        self.outline.iter().all(|[from, to]| {
            let middle = from.midpoint(*to);
            let mut flush = self.sides.iter().filter(|side| side.out == 0.0);
            flush.any(|Side { ends: [a, b], .. }| {
                let along = (b - a).normalize();
                let nearest = a + along * (middle - a).dot(along).clamp(0.0, a.distance(*b));
                nearest.distance(middle) < ON_LINE
            })
        })
    }
}

/// A stretch along which a side of one body meets one of the other that faces the same way.
#[derive(Clone, Copy, Debug)]
pub struct Side {
    /// On the body whose side is further in.
    pub ends: [DVec3; 2],
    /// Which way both sides face.
    pub outwards: DVec3,
    /// How far the other one sticks out, in millimetres.
    pub out: f64,
}

/// How well the sides of bodies that touch are in line.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Alignment {
    /// All the way round.
    Full,
    /// Exactly in places, and elsewhere so far out that it must be meant.
    Partial,
    /// Out by this much at the most.
    Out(f64),
}

/// How well all sides are in line, if any side of one body carries on as a side of another.
pub fn alignment(joins: &[Join]) -> Option<Alignment> {
    let sides = joins.iter().flat_map(|join| &join.sides);
    let furthest = sides.map(|side| side.out).reduce(f64::max)?;
    let mut touching = joins.iter().filter(|join| join.is_touching());
    Some(if furthest > 0.0 {
        Alignment::Out(furthest)
    } else if touching.all(Join::is_flush) {
        Alignment::Full
    } else {
        Alignment::Partial
    })
}

/// How far bodies reach into each other, where that looks like a mistake.
pub fn overlap_between(joins: &[Join]) -> Option<f64> {
    let overlaps = joins.iter().map(|join| -join.apart);
    overlaps.filter(|&overlap| overlap > 0.0).reduce(f64::max)
}

/// Every place where two bodies touch, or miss doing so by a little.
pub fn between(one: (&Mesh, &FloorContact), other: (&Mesh, &FloorContact)) -> Vec<Join> {
    let [one, other] = [one, other].map(|(mesh, contact)| Body::new(mesh, contact.bounds));
    if !are_near(&one, &other) {
        return Vec::new();
    }
    let [ours, theirs] = [&one, &other].map(Body::flat_faces);
    let pairs = ours
        .iter()
        .flat_map(|face| theirs.iter().map(move |facing| (face, facing)));
    pairs
        .filter_map(|(face, facing)| join([&one, &other], [face, facing]))
        .collect()
}

/// A quick way to tell that there is nothing to find.
fn are_near(one: &Body<'_>, other: &Body<'_>) -> bool {
    let [size, other_size] = [one, other].map(|body| body.bounds[0].distance(body.bounds[1]));
    let reach = size.min(other_size) * NEARLY + one.slack.max(other.slack);
    one.gap_to(other).max_element() <= reach
}

fn join(bodies: [&Body<'_>; 2], [face, facing]: [&FlatFace; 2]) -> Option<Join> {
    if !is_same_way(face.normal, -facing.normal) {
        return None;
    }
    let slack = bodies[0].slack.max(bodies[1].slack);
    let is_exact = face.is_exact && facing.is_exact;
    let towards = face.normal;
    let apart = -facing.height - face.height;
    let apart = if apart.abs() <= if is_exact { SAME } else { slack } {
        0.0
    } else {
        apart
    };
    if apart != 0.0 && !is_nearly(apart, towards, bodies) {
        return None;
    }
    let flat = Flat::new(towards, face.height);
    let ours = Region::new(bodies[0].triangles_of(face), &flat);
    let theirs = Region::new(bodies[1].triangles_of(facing), &flat);
    let inset = bodies[0].inset_with(bodies[1]);
    let shared = ours.boundary_within(&theirs, inset);
    let outline: Vec<_> = shared.chain(theirs.boundary_within(&ours, inset)).collect();
    if outline.is_empty() {
        return None;
    }
    let (area, sides) = if apart == 0.0 {
        let sides = [
            bodies[0].edges_of(face, slack),
            bodies[1].edges_of(facing, slack),
        ];
        let sides = shared_sides(bodies, sides, [&ours, &theirs], &flat, inset);
        (ours.shared_with(&theirs), sides)
    } else {
        Default::default()
    };
    let lift = |point: DVec2| flat.lift(point);
    Some(Join {
        towards,
        apart,
        area: area.into_iter().map(|corners| corners.map(lift)).collect(),
        outline: outline.into_iter().map(|ends| ends.map(lift)).collect(),
        sides,
    })
}

/// Whether a distance is short enough, next to the bodies, to look like a mistake.
fn is_nearly(distance: f64, along: DVec3, bodies: [&Body<'_>; 2]) -> bool {
    let [one, other] = bodies.map(|body| body.extent(along) * NEARLY + body.slack);
    distance.abs() <= one.min(other)
}

/// Pairs up the edges around two faces that touch, wherever the sides beside them look the same way
/// and are in line or nearly.
fn shared_sides(
    bodies: [&Body<'_>; 2],
    [ours, theirs]: [Vec<(&Edge, DVec3)>; 2],
    regions: [&Region; 2],
    flat: &Flat,
    inset: f64,
) -> Vec<Side> {
    let mut sides = Vec::new();
    let pairs = ours
        .iter()
        .flat_map(|our| theirs.iter().map(move |their| (our, their)));
    for (&(our, looks), &(their, other_looks)) in pairs {
        if !is_same_way(looks, other_looks) {
            continue;
        }
        let Some(outwards) = looks.reject_from_normalized(flat.normal).try_normalize() else {
            continue;
        };
        let out = (their.ends[0] - our.ends[0]).dot(outwards);
        let (inner, further, region) = if out >= 0.0 {
            (our, their, regions[1])
        } else {
            (their, our, regions[0])
        };
        let out = if out.abs() <= SAME { 0.0 } else { out.abs() };
        if out != 0.0 && !is_nearly(out, outwards, bodies) {
            continue;
        }
        let inner = inner.ends.map(|end| flat.lay(end));
        let further = further.ends.map(|end| flat.lay(end));
        let shared = overlap(inner, further);
        // The area has to reach the inner edge, rather than end somewhere before it.
        let inwards = -flat.lay_way(outwards) * inset;
        let within = shared
            .into_iter()
            .flat_map(|ends| region.clip(ends, inwards, inset));
        sides.extend(within.map(|ends| Side {
            ends: ends.map(|end| flat.lift(end)),
            outwards,
            out,
        }));
    }
    sides
}

/// The stretch of a line that is beside another one along the same way.
fn overlap(line: [DVec2; 2], beside: [DVec2; 2]) -> Option<[DVec2; 2]> {
    let [from, to] = line;
    let along = to - from;
    let share = |point: DVec2| (point - from).dot(along) / along.length_squared();
    let [a, b] = beside.map(share);
    let [start, end] = [a.min(b).max(0.0), a.max(b).min(1.0)];
    (start < end).then(|| [start, end].map(|share| from + along * share))
}

#[cfg(test)]
mod tests {
    use glam::{DMat3, Vec3};

    use super::*;
    use crate::viewport::changes::Change;
    use crate::viewport::test_scene::{Block, block};

    const FIRST: Block = [[0.0; 3], [30.0, 30.0, 20.0]];

    fn joins(one: &Mesh, other: &Mesh) -> Vec<Join> {
        let [on, other_on] = [one, other].map(|mesh| FloorContact::of(mesh).expect("not empty"));
        let found = between((one, &on), (other, &other_on));
        let turned = between((other, &other_on), (one, &on));
        let told = |joins: &[Join]| {
            let mut told: Vec<_> = joins.iter().map(|join| (area(join), outs(join))).collect();
            told.sort_by(|a, b| a.0.total_cmp(&b.0));
            told
        };
        for (one, other) in told(&found).into_iter().zip(told(&turned)) {
            assert!((one.0 - other.0).abs() < 0.01 && one.1 == other.1);
        }
        assert_eq!(found.len(), turned.len(), "whichever comes first");
        found
    }

    fn beside_first(other: Block) -> Vec<Join> {
        joins(&block(FIRST), &block(other))
    }

    fn area(join: &Join) -> f64 {
        let area = |[a, b, c]: &[DVec3; 3]| (b - a).cross(c - a).length() / 2.0;
        join.area.iter().map(area).sum()
    }

    /// How far out each side is, in micrometres.
    fn outs(join: &Join) -> Vec<i64> {
        let mut outs: Vec<_> = join
            .sides
            .iter()
            .map(|side| (side.out * 1000.0).round() as i64)
            .collect();
        outs.sort_unstable();
        outs
    }

    fn only(joins: Vec<Join>) -> Join {
        let [join] = <[Join; 1]>::try_from(joins).expect("one place");
        join
    }

    #[test]
    fn blocks_side_by_side_touch_and_all_four_sides_line_up() {
        let join = only(beside_first([[0.0, 30.0, 0.0], [30.0, 30.0, 20.0]]));
        assert!(join.is_touching());
        assert!((area(&join) - 600.0).abs() < 1e-3);
        assert_eq!(outs(&join), [0; 4]);
        let points = join
            .area
            .iter()
            .flatten()
            .chain(join.outline.iter().flatten());
        assert!(points.copied().all(|point| (point.y - 30.0).abs() < 1e-9));
    }

    #[test]
    fn blocks_a_little_out_say_so_on_both_sides() {
        for out in [1.0, -1.0, 0.001, 3.0] {
            let join = only(beside_first([[out, 30.0, 0.0], [30.0, 30.0, 20.0]]));
            assert!(join.is_touching());
            let by = (out.abs() * 1000.0) as i64;
            assert_eq!(outs(&join), [0, 0, by, by]);
            assert!((area(&join) - (30.0 - out.abs()) * 20.0).abs() < 0.01);
            for side in join.sides.iter().filter(|side| side.out > 0.0) {
                // One on either side, each on the block that is further in there.
                let end = side.ends[0];
                let expected = if (side.outwards.x > 0.0) == (out > 0.0) {
                    15.0 + 15.0 * side.outwards.x
                } else {
                    15.0 + 15.0 * side.outwards.x + out
                };
                assert!((end.x - expected).abs() < 1e-9, "{side:?} {out}");
                assert!((side.ends[0].distance(side.ends[1]) - 20.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn a_big_step_is_taken_to_be_meant() {
        // The foot of an L.
        let join = only(beside_first([[0.0, 0.0, 20.0], [30.0, 8.0, 60.0]]));
        assert_eq!(outs(&join), [0; 3]);
        let join = only(beside_first([[3.1, 30.0, 0.0], [30.0, 30.0, 20.0]]));
        assert_eq!(outs(&join), [0; 2]);
        // In the middle of a big face nothing lines up.
        let join = only(beside_first([[10.0, 10.0, 20.0], [8.0, 8.0, 8.0]]));
        assert_eq!(outs(&join), [0; 0]);
        assert!((area(&join) - 64.0).abs() < 1e-3);
    }

    #[test]
    fn a_tenth_of_a_thin_board_still_counts() {
        let board = |x| block([[x, 0.0, 0.0], [10.0, 200.0, 300.0]]);
        let foot = block([[0.0, 0.0, -10.0], [10.0, 200.0, 10.0]]);
        assert_eq!(outs(&only(joins(&foot, &board(1.0)))), [0, 0, 1000, 1000]);
        assert_eq!(outs(&only(joins(&foot, &board(1.1)))), [0, 0]);
    }

    #[test]
    fn a_small_gap_or_overlap_is_told_exactly() {
        for (gap, height) in [
            (1.0, 0.0),
            (0.001, 0.0),
            (-1.0, 0.0),
            (3.0, 7.0),
            (-0.02, 0.0),
        ] {
            let join = only(beside_first([
                [1.0, 30.0 + gap, height],
                [30.0, 30.0, 20.0],
            ]));
            assert!((join.apart - gap).abs() < 1e-9, "{gap} {}", join.apart);
            assert!(!join.is_touching() && join.sides.is_empty());
            let long: f64 = join.outline.iter().map(|[a, b]| a.distance(*b)).sum();
            let around = 2.0 * (29.0 + 20.0 - height);
            assert!(long >= around - 0.01, "{long} {around}");
        }
        for gap in [3.1, -3.1, 500.0] {
            assert!(beside_first([[0.0, 30.0 + gap, 0.0], [30.0; 3]]).is_empty());
        }
    }

    #[test]
    fn meeting_along_an_edge_or_at_a_corner_is_not_touching() {
        for min in [[30.0, 30.0, 0.0], [30.0, 30.0, 20.0], [0.0, 30.0, 20.0]] {
            let joins = beside_first([min, [30.0, 30.0, 20.0]]);
            assert!(joins.is_empty(), "{min:?} {joins:?}");
        }
    }

    #[test]
    fn a_cylinder_on_a_block_touches_and_has_no_sides_to_line_up() {
        let base = DVec3::new(15.0, 15.0, 20.0);
        let rod = Mesh::rod([base, base + DVec3::Z * 9.0], 8.0, Vec3::ONE);
        let join = only(joins(&block(FIRST), &rod));
        assert!(join.is_touching() && join.sides.is_empty());
        assert!((area(&join) - 64.0 * std::f64::consts::PI).abs() < 0.5);
        let long: f64 = join.outline.iter().map(|[a, b]| a.distance(*b)).sum();
        assert!((long - 16.0 * std::f64::consts::PI).abs() < 0.1, "{long}");
    }

    #[test]
    fn an_intricate_area_is_not_filled_in_but_has_all_of_its_outline() {
        let strip = |x: f64| {
            let corner = |right: f64, y: f64| DVec3::new(x + right, y, 0.0);
            let [a, b, c, d] = [
                corner(0.0, 0.0),
                corner(0.25, 0.0),
                corner(0.25, 40.0),
                corner(0.0, 40.0),
            ];
            [[a, b, c], [a, c, d]]
        };
        for (count, is_filled) in [(20, true), (800, false)] {
            let strips = (0..count).flat_map(|index| strip(f64::from(index) * 0.5));
            let region = Region::new(strips, &Flat::new(DVec3::Z, 0.0));
            let outline = region.boundary_within(&region, 1e-4);
            let long: f64 = outline.map(|[a, b]| a.distance(b)).sum();
            let around = f64::from(count) * 2.0 * 40.25;
            assert!((long - around).abs() < 0.1, "{long} {around}");
            assert_eq!(!region.shared_with(&region).is_empty(), is_filled);
        }
    }

    #[test]
    fn a_cylinder_lying_down_has_no_flat_side_to_touch_with() {
        for gap in [0.0, 0.01, 1.0] {
            let end = DVec3::new(2.0, 15.0, 28.0 + gap);
            let rod = Mesh::rod([end, end + DVec3::X * 20.0], 8.0, Vec3::ONE);
            assert!(joins(&block(FIRST), &rod).is_empty(), "{gap}");
        }
    }

    /// The same body turned about a slanting line.
    fn turned(mesh: &Mesh) -> Mesh {
        let turn = DMat3::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.5);
        mesh.turned(turn, DVec3::ZERO)
    }

    #[test]
    fn turned_blocks_are_told_the_same() {
        for (out, gap) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0), (2.0, -0.5)] {
            let other = block([[out, 30.0 + gap, 0.0], [30.0, 30.0, 20.0]]);
            let join = only(joins(&turned(&block(FIRST)), &turned(&other)));
            assert!((join.apart - gap).abs() < 1e-9);
            if gap == 0.0 {
                let by = (out * 1000.0) as i64;
                assert_eq!(outs(&join), [0, 0, by, by]);
                assert!((area(&join) - (30.0 - out) * 20.0).abs() < 0.01);
            }
        }
    }

    #[test]
    fn far_from_the_middle_and_after_a_move_nothing_changes() {
        let far = DVec3::new(50_000.0, -31_234.567, 777.7);
        for out in [0.0, 1.0] {
            let other = block([[out - 5.0, 37.0, 0.0], [30.0, 30.0, 20.0]]);
            let moved = |mesh: &Mesh, by| {
                let contact = FloorContact::of(mesh).expect("not empty");
                Change::Move(by).apply(mesh, &contact).expect("moved").0
            };
            let other = moved(&other, far + DVec3::new(5.0, -7.0, 0.0));
            let join = only(joins(&moved(&block(FIRST), far), &other));
            assert!(join.is_touching());
            let by = (out * 1000.0) as i64;
            assert_eq!(outs(&join), [0, 0, by, by]);
        }
    }

    #[test]
    fn the_worst_of_all_sides_is_the_one_to_tell() {
        let at = |x, z| beside_first([[x, 30.0, z], [30.0, 30.0, 20.0]]);
        assert_eq!(alignment(&at(0.0, 0.0)), Some(Alignment::Full));
        assert_eq!(alignment(&at(10.0, 0.0)), Some(Alignment::Partial));
        assert_eq!(alignment(&at(10.0, 9.0)), None);
        assert_eq!(alignment(&[]), None);
        let Some(Alignment::Out(out)) = alignment(&at(1.0, 1.5)) else {
            panic!("the sides are out");
        };
        assert!((out - 1.5).abs() < 1e-9);
        // Two of them, one in line and one not.
        let both = [at(0.0, 0.0), at(0.5, 0.0)].concat();
        assert_eq!(alignment(&both), Some(Alignment::Out(0.5)));
    }

    #[test]
    fn only_a_slight_overlap_is_told() {
        let by = |gap: f64| overlap_between(&beside_first([[0.0, 30.0 + gap, 0.0], [30.0; 3]]));
        assert!((by(-1.0).expect("an overlap") - 1.0).abs() < 1e-9);
        assert_eq!([by(0.0), by(1.0), by(-12.0)], [None; 3]);
    }
}
