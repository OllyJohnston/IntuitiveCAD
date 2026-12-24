//! Finds where two bodies touch or nearly do, and how far out of line their sides are there. This
//! works on what is shown, so that it can follow a body that is being dragged.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use glam::{DVec2, DVec3};

use super::box_edges::Edge;
use super::changes::rounding;
use super::floor_contact::FloorContact;
use super::mesh::Mesh;
use super::round::Round;

/// Exact lengths that are closer than this many millimetres are the same, as for the kernel.
const SAME: f64 = 1e-6;
/// The same for directions, of unit length, that single precision has rounded.
const SAME_WAY: f64 = 1e-6;
/// What is out by less than this share of the smaller body looks like a mistake. Anything more is
/// taken to be meant.
const NEARLY: f64 = 0.1;
/// How near to a line, in millimetres, a point on it can be expected to be.
const ON_LINE: f64 = 0.05;
/// How many pairs of triangles to compare at most for the sake of filling an area in.
const MOST_PAIRS: usize = 400_000;
/// Into how many strips to sort the triangles of a face at most.
const MOST_STRIPS: usize = 128;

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
    if !one.is_near(&other) {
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
    let inset = 4.0 * slack;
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

fn is_same_way(one: DVec3, other: DVec3) -> bool {
    one.abs_diff_eq(other, SAME_WAY)
}

struct Body<'a> {
    mesh: &'a Mesh,
    bounds: [DVec3; 2],
    /// How far off the corners of its triangles may be.
    slack: f64,
}

/// A face that is not round, by its number.
#[derive(Debug)]
struct FlatFace {
    number: u32,
    normal: DVec3,
    /// How far it is from the origin, the way that it faces.
    height: f64,
    /// Whether that is better than single precision.
    is_exact: bool,
}

impl<'a> Body<'a> {
    fn new(mesh: &'a Mesh, bounds: [DVec3; 2]) -> Self {
        Self {
            mesh,
            bounds,
            slack: rounding(bounds),
        }
    }

    /// A quick way to tell that there is nothing to find.
    fn is_near(&self, other: &Self) -> bool {
        let [size, other_size] = [self, other].map(|body| body.bounds[0].distance(body.bounds[1]));
        let reach = size.min(other_size) * NEARLY + self.slack.max(other.slack);
        let gap = (self.bounds[0] - other.bounds[1]).max(other.bounds[0] - self.bounds[1]);
        gap.max_element() <= reach
    }

    /// How far the body reaches from one side to the other.
    fn extent(&self, along: DVec3) -> f64 {
        let along_axis = along.abs().max_element() > 1.0 - SAME_WAY;
        if along_axis {
            return (self.bounds[1] - self.bounds[0]).dot(along.abs());
        }
        let vertices = self.mesh.vertices.iter();
        let heights = vertices.map(|vertex| vertex.position.as_dvec3().dot(along));
        let (min, max) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(min, max), height| {
            (min.min(height), max.max(height))
        });
        max - min
    }

    fn flat_faces(&self) -> Vec<FlatFace> {
        let faces = self.mesh.vertices.chunk_by(|a, b| a.face == b.face);
        faces
            .filter_map(|corners| {
                let first = corners[0];
                let is_flat = corners
                    .iter()
                    .all(|corner| corner.normal.abs_diff_eq(first.normal, SAME_WAY as f32));
                let points = || corners.iter().map(|corner| corner.position.as_dvec3());
                let normal = first.normal.as_dvec3().normalize();
                // One of the flat sides that only stand in for a round one.
                let is_stand_in = |round: &Round| {
                    let is_beside = normal.dot(round.axis()).abs() < 0.5;
                    is_beside && points().all(|point| self.is_on(round, point))
                };
                if !is_flat || self.mesh.rounds.iter().any(is_stand_in) {
                    return None;
                }
                let height = first.position.as_dvec3().dot(normal);
                let exact = self.exact_plane(normal, height);
                let (normal, height) = exact.unwrap_or((normal, height));
                Some(FlatFace {
                    number: first.face,
                    normal,
                    height,
                    is_exact: exact.is_some(),
                })
            })
            .collect()
    }

    fn is_on(&self, round: &Round, point: DVec3) -> bool {
        let away = (point - round.ends[0]).reject_from_normalized(round.axis());
        (away.length() - round.radius).abs() <= self.slack
    }

    /// What the exact edges and rims on a plane say of it.
    fn exact_plane(&self, normal: DVec3, height: f64) -> Option<(DVec3, f64)> {
        let edges = self.mesh.edges.iter();
        let edges = edges.flat_map(|edge| edge.faces.map(|face| (face, edge.ends[0])));
        let rims = self.mesh.rounds.iter().flat_map(|round| {
            let axis = round.axis();
            round
                .ends
                .into_iter()
                .flat_map(move |end| [(axis, end), (-axis, end)])
        });
        edges.chain(rims).find_map(|(faces, point)| {
            let exact = point.dot(faces);
            let is_there = is_same_way(faces, normal) && (exact - height).abs() <= self.slack;
            is_there.then_some((faces, exact))
        })
    }

    fn triangles_of(&self, face: &FlatFace) -> impl Iterator<Item = [DVec3; 3]> {
        let vertices = &self.mesh.vertices;
        let triangles = self.mesh.indices.as_chunks::<3>().0.iter();
        let own = move |corners: &&[u32; 3]| vertices[corners[0] as usize].face == face.number;
        let corner = |corner: u32| vertices[corner as usize].position.as_dvec3();
        triangles
            .filter(own)
            .map(move |corners| corners.map(corner))
    }

    /// The straight edges around a face, and which way the side beside each one looks.
    fn edges_of(&self, face: &FlatFace, slack: f64) -> Vec<(&'a Edge, DVec3)> {
        let is_there = |edge: &Edge| {
            let mut ends = edge.ends.iter();
            ends.all(|end| (end.dot(face.normal) - face.height).abs() <= slack)
        };
        let edges = self.mesh.edges.iter().filter(|edge| is_there(edge));
        edges
            .filter_map(|edge| {
                let [one, other] = edge.faces;
                match [one, other].map(|way| is_same_way(way, face.normal)) {
                    [true, false] => Some((edge, other)),
                    [false, true] => Some((edge, one)),
                    _ => None,
                }
            })
            .collect()
    }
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

/// A plane, and how to go from space to a sheet of paper on it and back.
struct Flat {
    normal: DVec3,
    origin: DVec3,
    u: DVec3,
    v: DVec3,
}

impl Flat {
    fn new(normal: DVec3, height: f64) -> Self {
        let (u, v) = normal.any_orthonormal_pair();
        let origin = normal * height;
        Self {
            normal,
            origin,
            u,
            v,
        }
    }

    fn lay(&self, point: DVec3) -> DVec2 {
        self.lay_way(point - self.origin)
    }

    fn lay_way(&self, way: DVec3) -> DVec2 {
        DVec2::new(way.dot(self.u), way.dot(self.v))
    }

    fn lift(&self, point: DVec2) -> DVec3 {
        self.origin + self.u * point.x + self.v * point.y
    }
}

/// A flat area on that paper, as triangles that go round the same way.
struct Region {
    triangles: Vec<Triangle>,
    /// Which triangles reach into each of some strips of equal width, from left to right.
    strips: Vec<Vec<usize>>,
    left: f64,
    strip_width: f64,
}

struct Triangle {
    corners: [DVec2; 3],
    bounds: [DVec2; 2],
}

impl Triangle {
    fn new([a, b, c]: [DVec2; 3]) -> Self {
        let corners = if (b - a).perp_dot(c - a) < 0.0 {
            [a, c, b]
        } else {
            [a, b, c]
        };
        Self {
            corners,
            bounds: [a.min(b).min(c), a.max(b).max(c)],
        }
    }

    fn is_clear_of(&self, [min, max]: [DVec2; 2]) -> bool {
        self.bounds[0].cmpgt(max).any() || self.bounds[1].cmplt(min).any()
    }

    /// Each side, going round with the inside on the left.
    fn sides(&self) -> [[DVec2; 2]; 3] {
        let [a, b, c] = self.corners;
        [[a, b], [b, c], [c, a]]
    }

    /// From where to where along a line it is inside, as shares of the line.
    fn span([from, to]: [DVec2; 2], sides: [[DVec2; 2]; 3]) -> Option<[f64; 2]> {
        let mut span = [0.0_f64, 1.0_f64];
        for [a, b] in sides {
            let along = (b - a).normalize_or_zero();
            let [start, end] = [from, to].map(|point| along.perp_dot(point - a));
            match (start >= 0.0, end >= 0.0) {
                (true, true) => {}
                (false, false) => return None,
                (is_in, _) => {
                    let crossing = start / (start - end);
                    if is_in {
                        span[1] = span[1].min(crossing);
                    } else {
                        span[0] = span[0].max(crossing);
                    }
                }
            }
        }
        (span[0] < span[1]).then_some(span)
    }

    /// Triangles that cover what this has in common with another one.
    fn shared_with(&self, other: &Self) -> impl Iterator<Item = [DVec2; 3]> {
        let mut shared = self.corners.to_vec();
        for [a, b] in other.sides() {
            let inside = |point: DVec2| (b - a).perp_dot(point - a);
            let before = shared.iter().copied().cycle().skip(shared.len().max(1) - 1);
            shared = before
                .zip(&shared)
                .flat_map(|(from, &to)| {
                    let (start, end) = (inside(from), inside(to));
                    let crossing = ((start < 0.0) != (end < 0.0))
                        .then(|| from.lerp(to, start / (start - end)));
                    crossing.into_iter().chain((end >= 0.0).then_some(to))
                })
                .collect();
        }
        let first = shared.first().copied().unwrap_or_default();
        let rest: Vec<_> = shared.into_iter().skip(1).collect();
        (1..rest.len()).map(move |next| [first, rest[next - 1], rest[next]])
    }
}

impl Region {
    fn new(triangles: impl Iterator<Item = [DVec3; 3]>, flat: &Flat) -> Self {
        let lay = |corners: [DVec3; 3]| Triangle::new(corners.map(|corner| flat.lay(corner)));
        let triangles: Vec<_> = triangles.map(lay).collect();
        let [mut left, mut right] = [f64::INFINITY, f64::NEG_INFINITY];
        for Triangle { bounds, .. } in &triangles {
            left = left.min(bounds[0].x);
            right = right.max(bounds[1].x);
        }
        let count = triangles.len().clamp(1, MOST_STRIPS);
        let mut region = Self {
            strip_width: (right - left) / count as f64,
            strips: vec![Vec::new(); count],
            triangles,
            left,
        };
        for (index, triangle) in region.triangles.iter().enumerate() {
            let reached = region.strips_across(triangle.bounds);
            for strip in &mut region.strips[reached] {
                strip.push(index);
            }
        }
        region
    }

    fn strips_across(&self, [min, max]: [DVec2; 2]) -> RangeInclusive<usize> {
        let strip = |x: f64| {
            let strip = ((x - self.left) / self.strip_width) as usize;
            strip.min(self.strips.len() - 1)
        };
        strip(min.x)..=strip(max.x)
    }

    /// The sides of triangles that have no other on their far side.
    fn boundary(&self) -> impl Iterator<Item = [DVec2; 2]> {
        // Triangles beside each other have exactly the same corners.
        let key = |ends: [DVec2; 2]| ends.map(|end| (end + 0.0).to_array().map(f64::to_bits));
        let sides = self.triangles.iter().flat_map(Triangle::sides);
        let all: HashSet<_> = sides.clone().map(key).collect();
        sides.filter(move |&[from, to]| !all.contains(&key([to, from])))
    }

    /// The parts of the boundary that have some of another area just inside them.
    fn boundary_within(&self, other: &Self, inset: f64) -> impl Iterator<Item = [DVec2; 2]> {
        self.boundary().flat_map(move |ends| {
            let inwards = (ends[1] - ends[0]).normalize_or_zero().perp() * inset;
            other.clip(ends, inwards, inset)
        })
    }

    /// The stretches of a line that would be inside if it were a little to one side.
    fn clip(&self, ends: [DVec2; 2], shift: DVec2, least: f64) -> Vec<[DVec2; 2]> {
        let shifted = ends.map(|end| end + shift);
        let bounds = [shifted[0].min(shifted[1]), shifted[0].max(shifted[1])];
        // Meeting the same triangle in more than one strip does no harm.
        let near = self.strips[self.strips_across(bounds)].iter().flatten();
        let near = near.map(|&index| &self.triangles[index]);
        let near = near.filter(|triangle| !triangle.is_clear_of(bounds));
        let mut spans: Vec<_> = near
            .filter_map(|triangle| Triangle::span(shifted, triangle.sides()))
            .collect();
        spans.sort_by(|a, b| a[0].total_cmp(&b[0]));
        let least = least / ends[0].distance(ends[1]);
        let mut joined: Vec<[f64; 2]> = Vec::new();
        for [start, end] in spans {
            match joined.last_mut() {
                Some(last) if start <= last[1] + least => last[1] = last[1].max(end),
                _ => joined.push([start, end]),
            }
        }
        joined.retain(|[start, end]| end - start > 2.0 * least);
        let place = |share: f64| ends[0].lerp(ends[1], share);
        joined.into_iter().map(|span| span.map(place)).collect()
    }

    /// Triangles that cover what this has in common with another area, unless there are too many.
    fn shared_with(&self, other: &Self) -> Vec<[DVec2; 3]> {
        if self.triangles.len() * other.triangles.len() > MOST_PAIRS {
            return Vec::new();
        }
        let pairs = self.triangles.iter().flat_map(|triangle| {
            let near = other.triangles.iter();
            let near = near.filter(|other| !other.is_clear_of(triangle.bounds));
            near.map(move |other| (triangle, other))
        });
        pairs
            .flat_map(|(triangle, other)| triangle.shared_with(other))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use glam::{DQuat, Vec3};

    use super::*;
    use crate::viewport::box_edges::edges_of;
    use crate::viewport::changes::Change;

    /// Where a block starts, and its size.
    type Block = [[f64; 3]; 2];

    const FIRST: Block = [[0.0; 3], [30.0, 30.0, 20.0]];

    fn block([min, size]: Block) -> Mesh {
        let [min, size] = [min, size].map(DVec3::from_array);
        let [x, y] = [DVec3::X * size.x, DVec3::Y * size.y];
        let outline = [min, min + x, min + x + y, min + y];
        let mut mesh = Mesh::prism(&outline, DVec3::Z * size.z, Vec3::ONE);
        mesh.edges = edges_of([min, min + size]).collect();
        mesh
    }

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
        let turn = DQuat::from_axis_angle(DVec3::new(1.0, 2.0, 3.0).normalize(), 0.5);
        let mut turned = mesh.reshaped(|point| turn * point);
        for vertex in &mut turned.vertices {
            vertex.normal = (turn * vertex.normal.as_dvec3()).as_vec3();
        }
        for edge in &mut turned.edges {
            edge.faces = edge.faces.map(|face| turn * face);
        }
        turned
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
