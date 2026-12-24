//! The flat faces of a body, and how areas on the same plane lie over each other.

use std::collections::HashSet;
use std::ops::RangeInclusive;

use glam::{DVec2, DVec3};

use super::box_edges::Edge;
use super::changes::rounding;
use super::mesh::Mesh;
use super::round::Round;

/// Exact lengths that are closer than this many millimetres are the same, as for the kernel.
pub const SAME: f64 = 1e-6;
/// The same for directions, of unit length, that single precision has rounded.
const SAME_WAY: f64 = 1e-6;
/// How many pairs of triangles to compare at most for the sake of filling an area in.
const MOST_PAIRS: usize = 400_000;
/// Into how many strips to sort the triangles of a face at most.
const MOST_STRIPS: usize = 128;

pub fn is_same_way(one: DVec3, other: DVec3) -> bool {
    one.abs_diff_eq(other, SAME_WAY)
}

pub struct Body<'a> {
    pub mesh: &'a Mesh,
    pub bounds: [DVec3; 2],
    /// How far off the corners of its triangles may be.
    pub slack: f64,
}

/// A face that is not round, by its number.
#[derive(Debug)]
pub struct FlatFace {
    pub number: u32,
    pub normal: DVec3,
    /// How far it is from the origin, the way that it faces.
    pub height: f64,
    /// Whether that is better than single precision.
    pub is_exact: bool,
}

impl<'a> Body<'a> {
    pub fn new(mesh: &'a Mesh, bounds: [DVec3; 2]) -> Self {
        Self {
            mesh,
            bounds,
            slack: rounding(bounds),
        }
    }

    /// How far apart the boxes around two bodies are along each axis, or less than nothing where they
    /// overlap.
    pub fn gap_to(&self, other: &Self) -> DVec3 {
        (self.bounds[0] - other.bounds[1]).max(other.bounds[0] - self.bounds[1])
    }

    /// How far into an area to look for whether another body has a share in it, so that corners which
    /// are a little off do not count.
    pub fn inset_with(&self, other: &Self) -> f64 {
        4.0 * self.slack.max(other.slack)
    }

    /// How far the body reaches from one side to the other.
    pub fn extent(&self, along: DVec3) -> f64 {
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

    pub fn flat_faces(&self) -> Vec<FlatFace> {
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

    pub fn is_on(&self, round: &Round, point: DVec3) -> bool {
        let away = (point - round.ends[0]).reject_from_normalized(round.axis());
        (away.length() - round.radius).abs() <= self.slack
    }

    /// What the exact edges and rims on a plane say of it.
    pub fn exact_plane(&self, normal: DVec3, height: f64) -> Option<(DVec3, f64)> {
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

    pub fn triangles_of(&self, face: &FlatFace) -> impl Iterator<Item = [DVec3; 3]> {
        let vertices = &self.mesh.vertices;
        let triangles = self.mesh.indices.as_chunks::<3>().0.iter();
        let own = move |corners: &&[u32; 3]| vertices[corners[0] as usize].face == face.number;
        let corner = |corner: u32| vertices[corner as usize].position.as_dvec3();
        triangles
            .filter(own)
            .map(move |corners| corners.map(corner))
    }

    /// The straight edges around a face, and which way the side beside each one looks.
    pub fn edges_of(&self, face: &FlatFace, slack: f64) -> Vec<(&'a Edge, DVec3)> {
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

/// A plane, and how to go from space to a sheet of paper on it and back.
pub struct Flat {
    pub normal: DVec3,
    pub origin: DVec3,
    pub u: DVec3,
    pub v: DVec3,
}

impl Flat {
    pub fn new(normal: DVec3, height: f64) -> Self {
        let (u, v) = normal.any_orthonormal_pair();
        let origin = normal * height;
        Self {
            normal,
            origin,
            u,
            v,
        }
    }

    pub fn lay(&self, point: DVec3) -> DVec2 {
        self.lay_way(point - self.origin)
    }

    pub fn lay_way(&self, way: DVec3) -> DVec2 {
        DVec2::new(way.dot(self.u), way.dot(self.v))
    }

    pub fn lift(&self, point: DVec2) -> DVec3 {
        self.origin + self.u * point.x + self.v * point.y
    }
}

/// A flat area on that paper, as triangles that go round the same way.
pub struct Region {
    triangles: Vec<Triangle>,
    /// Which triangles reach into each of some strips of equal width, from left to right.
    strips: Vec<Vec<usize>>,
    left: f64,
    strip_width: f64,
}

pub struct Triangle {
    corners: [DVec2; 3],
    bounds: [DVec2; 2],
}

impl Triangle {
    pub fn new([a, b, c]: [DVec2; 3]) -> Self {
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

    pub fn is_clear_of(&self, [min, max]: [DVec2; 2]) -> bool {
        self.bounds[0].cmpgt(max).any() || self.bounds[1].cmplt(min).any()
    }

    /// Each side, going round with the inside on the left.
    pub fn sides(&self) -> [[DVec2; 2]; 3] {
        let [a, b, c] = self.corners;
        [[a, b], [b, c], [c, a]]
    }

    /// From where to where along a line it is inside, as shares of the line.
    pub fn span([from, to]: [DVec2; 2], sides: [[DVec2; 2]; 3]) -> Option<[f64; 2]> {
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
    pub fn shared_with(&self, other: &Self) -> impl Iterator<Item = [DVec2; 3]> {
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
    pub fn new(triangles: impl Iterator<Item = [DVec3; 3]>, flat: &Flat) -> Self {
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

    pub fn strips_across(&self, [min, max]: [DVec2; 2]) -> RangeInclusive<usize> {
        let strip = |x: f64| {
            let strip = ((x - self.left) / self.strip_width) as usize;
            strip.min(self.strips.len() - 1)
        };
        strip(min.x)..=strip(max.x)
    }

    /// The sides of triangles that have no other on their far side.
    pub fn boundary(&self) -> impl Iterator<Item = [DVec2; 2]> {
        // Triangles beside each other have exactly the same corners.
        let key = |ends: [DVec2; 2]| ends.map(|end| (end + 0.0).to_array().map(f64::to_bits));
        let sides = self.triangles.iter().flat_map(Triangle::sides);
        let all: HashSet<_> = sides.clone().map(key).collect();
        sides.filter(move |&[from, to]| !all.contains(&key([to, from])))
    }

    /// The parts of the boundary that have some of another area just inside them.
    pub fn boundary_within(&self, other: &Self, inset: f64) -> impl Iterator<Item = [DVec2; 2]> {
        self.boundary().flat_map(move |ends| {
            let inwards = (ends[1] - ends[0]).normalize_or_zero().perp() * inset;
            other.clip(ends, inwards, inset)
        })
    }

    /// The stretches of a line that would be inside if it were a little to one side.
    pub fn clip(&self, ends: [DVec2; 2], shift: DVec2, least: f64) -> Vec<[DVec2; 2]> {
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
    pub fn shared_with(&self, other: &Self) -> Vec<[DVec2; 3]> {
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
