//! How far apart solids are.

use std::collections::HashMap;

use cadrum::{Error, Face, Solid, SurfaceKind};
use glam::DVec3;

use super::tessellator::DETAIL;

/// How far the triangles that stand in for a curved face can be from it. Those of a flat one are
/// exactly on it.
const STRAY: f64 = DETAIL.deflection_linear;

/// Gaps closer together than this many millimetres are the same.
const SAME: f64 = 1e-9;

/// Groups with no more triangles than this are not divided any further.
const LEAF: usize = 4;

/// Closing in on the nearest points ends once a round of it gains less than this, in millimetres.
const SETTLED: f64 = 1e-7;
const MOST_ROUNDS: usize = 100;

/// How far beneath a face to look from, in millimetres.
const DEPTH: f64 = 50.0;

/// The smallest gap between any two of these, in millimetres, if there are as many as two.
pub fn smallest_gap(solids: &[Solid]) -> Result<Option<f64>, Error> {
    let surfaces = solids.iter().map(Surface::of);
    let surfaces: Vec<_> = surfaces.collect::<Result<_, _>>()?;
    let pairs = surfaces.iter().enumerate();
    let pairs = pairs.flat_map(|(index, a)| surfaces[index + 1..].iter().map(move |b| (a, b)));
    Ok(pairs.map(|(a, b)| a.gap_to(b)).min_by(f64::total_cmp))
}

/// A box, by its lowest and highest corners.
#[derive(Clone, Copy)]
struct Bounds([DVec3; 2]);

impl Bounds {
    fn of(points: impl Iterator<Item = DVec3>) -> Self {
        let empty = [DVec3::INFINITY, DVec3::NEG_INFINITY];
        Self(points.fold(empty, |[min, max], point| [min.min(point), max.max(point)]))
    }

    fn size(self) -> f64 {
        self.0[0].distance_squared(self.0[1])
    }

    fn distance_to(self, other: Self) -> f64 {
        let ([min, max], [other_min, other_max]) = (self.0, other.0);
        let apart = (other_min - max).max(min - other_max);
        apart.max(DVec3::ZERO).length()
    }
}

struct Facet {
    corners: [DVec3; 3],
    bounds: Bounds,
    /// The place of the face that it stands in for, and how far from that it can be.
    face: usize,
    stray: f64,
}

/// Triangles that are near one another, in groups within groups.
struct Group {
    bounds: Bounds,
    /// How far any of them can be from its face.
    stray: f64,
    contents: Contents,
}

enum Contents {
    Halves(Box<[Group; 2]>),
    Facets(Vec<Facet>),
}

impl Group {
    fn of(mut facets: Vec<Facet>) -> Self {
        let bounds = Bounds::of(facets.iter().flat_map(|facet| facet.corners));
        let stray = facets.iter().map(|facet| facet.stray);
        Self {
            bounds,
            stray: stray.fold(0.0, f64::max),
            contents: if facets.len() <= LEAF {
                Contents::Facets(facets)
            } else {
                let longest = (bounds.0[1] - bounds.0[0]).max_position();
                let middle = |facet: &Facet| facet.corners.iter().sum::<DVec3>()[longest];
                let half = facets.len() / 2;
                facets.select_nth_unstable_by(half, |a, b| middle(a).total_cmp(&middle(b)));
                let rest = facets.split_off(half);
                Contents::Halves(Box::new([Self::of(facets), Self::of(rest)]))
            },
        }
    }
}

/// The outside of a solid.
struct Surface<'a> {
    faces: Vec<&'a Face>,
    facets: Group,
}

impl<'a> Surface<'a> {
    fn of(solid: &'a Solid) -> Result<Self, Error> {
        let faces: Vec<_> = solid.iter_face().collect();
        let places = faces.iter().enumerate();
        let places: HashMap<_, _> = places.map(|(place, face)| (face.id(), place)).collect();
        let is_flat =
            |face: &&Face| matches!(face.surface(), Some(s) if s.kind == SurfaceKind::Plane);
        let strays = faces
            .iter()
            .map(|face| if is_flat(face) { 0.0 } else { STRAY });
        let strays: Vec<_> = strays.collect();
        let mesh = Solid::mesh([solid], DETAIL)?;
        let triangles = mesh.indices.as_chunks::<3>().0.iter();
        let facets = triangles.zip(&mesh.face_ids).map(|(triangle, id)| {
            let corners = triangle.map(|corner| mesh.vertices[corner]);
            let face = places[id];
            Facet {
                corners,
                bounds: Bounds::of(corners.into_iter()),
                face,
                stray: strays[face],
            }
        });
        let facets = Group::of(facets.collect());
        Ok(Self { faces, facets })
    }

    /// Finds the triangles nearest to one another, and then the points on the faces themselves.
    fn gap_to(&self, other: &Self) -> f64 {
        let mut search = Search {
            gap: f64::INFINITY,
            found: HashMap::new(),
        };
        search.compare(&self.facets, &other.facets);
        let Search { mut gap, found } = search;
        for ([a, b], Near { points, stray }) in found {
            if length(points) - stray < gap - SAME {
                gap = gap.min(close_in(self.faces[a], other.faces[b], points));
            }
        }
        gap
    }
}

/// The nearest points found so far on the triangles of two faces.
struct Near {
    points: [DVec3; 2],
    /// How far they can be from the faces, all told.
    stray: f64,
}

struct Search {
    /// The solids are no further apart than this.
    gap: f64,
    /// What may be nearer still, by the places of the two faces.
    found: HashMap<[usize; 2], Near>,
}

impl Search {
    /// Looks at the triangles of two groups, leaving out all that cannot be any nearer.
    fn compare(&mut self, a: &Group, b: &Group) {
        if a.bounds.distance_to(b.bounds) - a.stray - b.stray >= self.gap - SAME {
            return;
        }
        let nearest_first = |[one, two]: &'_ [Group; 2], other: &Group| {
            two.bounds.distance_to(other.bounds) < one.bounds.distance_to(other.bounds)
        };
        match (&a.contents, &b.contents) {
            (Contents::Facets(ours), Contents::Facets(theirs)) => {
                for our in ours {
                    theirs.iter().for_each(|their| self.measure(our, their));
                }
            }
            (Contents::Halves(halves), other)
                if a.bounds.size() >= b.bounds.size() || matches!(other, Contents::Facets(_)) =>
            {
                let second = usize::from(nearest_first(halves, b));
                self.compare(&halves[second], b);
                self.compare(&halves[1 - second], b);
            }
            (_, Contents::Halves(halves)) => {
                let second = usize::from(nearest_first(halves, a));
                self.compare(a, &halves[second]);
                self.compare(a, &halves[1 - second]);
            }
            (Contents::Halves(_), Contents::Facets(_)) => unreachable!("divided above"),
        }
    }

    fn measure(&mut self, our: &Facet, their: &Facet) {
        let stray = our.stray + their.stray;
        let faces = [our.face, their.face];
        let nearest = self.found.get(&faces);
        // Other triangles of the same two faces only matter if they are nearer still.
        let nearest = nearest.map_or(f64::INFINITY, |near| length(near.points));
        let bound = our.bounds.distance_to(their.bounds);
        if bound - stray >= self.gap - SAME || bound >= nearest - SAME {
            return;
        }
        let points = nearest_points(our.corners, their.corners);
        self.gap = self.gap.min(length(points) + stray);
        // Nothing is left to find out about faces that are both flat.
        if stray > 0.0 && length(points) < nearest {
            self.found.insert(faces, Near { points, stray });
        }
    }
}

/// Works out the exact gap between two faces around two points that are nearly the nearest.
fn close_in(a: &Face, b: &Face, [_, on_b]: [DVec3; 2]) -> f64 {
    let (gap, on_b) = go_between(a, b, on_b, 0.0);
    gap.min(go_between(a, b, on_b, DEPTH).0)
}

/// Goes back and forth between two faces, each time to the point nearest to the last one, or to
/// one this deep beneath it. Returns the smallest gap on the way, and where it ended on `b`.
///
/// Round faces that all but touch lead one another along by tiny steps. From beneath, they are as
/// good as far apart, and the way straight across is still the same.
fn go_between(a: &Face, b: &Face, mut on_b: DVec3, depth: f64) -> (f64, DVec3) {
    let beneath = |point: DVec3, outwards: DVec3| point - outwards.normalize_or_zero() * depth;
    let (_, outwards) = b.project(on_b);
    let mut from_b = beneath(on_b, outwards);
    let mut gap = f64::INFINITY;
    for _ in 0..MOST_ROUNDS {
        let (on_a, outwards) = a.project(from_b);
        let (nearest, outwards_b) = b.project(beneath(on_a, outwards));
        on_b = nearest;
        from_b = beneath(on_b, outwards_b);
        let before = gap;
        gap = gap.min(on_a.distance(on_b));
        if before - gap < SETTLED {
            break;
        }
    }
    (gap, on_b)
}

fn length([from, to]: [DVec3; 2]) -> f64 {
    from.distance(to)
}

fn nearer(a: [DVec3; 2], b: [DVec3; 2]) -> [DVec3; 2] {
    if length(b) < length(a) { b } else { a }
}

/// The nearest point on each of two triangles that do not cut through one another.
fn nearest_points(a: [DVec3; 3], b: [DVec3; 3]) -> [DVec3; 2] {
    let from_a = a.map(|corner| [corner, nearest_on_triangle(corner, b)]);
    let from_b = b.map(|corner| [nearest_on_triangle(corner, a), corner]);
    let sides = |[a, b, c]: [DVec3; 3]| [[a, b], [b, c], [c, a]];
    let between = sides(a).into_iter();
    let between = between.flat_map(|side| sides(b).map(|other| nearest_on_lines(side, other)));
    let pairs = from_a.into_iter().chain(from_b).chain(between);
    pairs.reduce(nearer).expect("a triangle has corners")
}

fn nearest_on_triangle(point: DVec3, [a, b, c]: [DVec3; 3]) -> DVec3 {
    let normal = (b - a).cross(c - a);
    let is_inside = |from: DVec3, to: DVec3| (to - from).cross(point - from).dot(normal) >= 0.0;
    if normal != DVec3::ZERO && is_inside(a, b) && is_inside(b, c) && is_inside(c, a) {
        return point - normal * (point - a).dot(normal) / normal.length_squared();
    }
    let sides = [[a, b], [b, c], [c, a]].map(|side| [point, nearest_on_line(point, side)]);
    let [_, nearest] = sides.into_iter().reduce(nearer).expect("three sides");
    nearest
}

fn nearest_on_line(point: DVec3, [from, to]: [DVec3; 2]) -> DVec3 {
    let along = to - from;
    from + along * share((point - from).dot(along), along.length_squared())
}

/// How much of a whole something is, from none to all of it. Of nothing, there is none.
fn share(part: f64, whole: f64) -> f64 {
    if whole > 0.0 {
        (part / whole).clamp(0.0, 1.0)
    } else {
        0.0
    }
}

/// The nearest point on each of two lines that end.
fn nearest_on_lines(a: [DVec3; 2], b: [DVec3; 2]) -> [DVec3; 2] {
    let (along_a, along_b, between) = (a[1] - a[0], b[1] - b[0], b[0] - a[0]);
    let cross = along_a.cross(along_b);
    // Lines side by side never cross, but are as near at one end as anywhere.
    let share = share(between.cross(along_b).dot(cross), cross.length_squared());
    let on_b = nearest_on_line(a[0] + along_a * share, b);
    let on_a = nearest_on_line(on_b, a);
    let crossing = [on_a, nearest_on_line(on_a, b)];
    let ends = a.map(|end| [end, nearest_on_line(end, b)]);
    let others = b.map(|end| [nearest_on_line(end, a), end]);
    let ends = ends.into_iter().chain(others);
    ends.fold(crossing, nearer)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn block(min: [f64; 3], size: [f64; 3]) -> Solid {
        let min = DVec3::from_array(min);
        Solid::cube(min, min + DVec3::from_array(size))
    }

    fn rod(base: [f64; 3], along: DVec3, radius: f64) -> Solid {
        Solid::cylinder(radius, along).translate(DVec3::from_array(base))
    }

    fn assert_gap(name: &str, solids: [Solid; 2], expected: f64) {
        let [a, b] = &solids;
        for solids in [[a, b], [b, a]] {
            let solids = solids.map(Clone::clone);
            let gap = smallest_gap(&solids).expect("solids").expect("two");
            assert!((gap - expected).abs() < 1e-5, "{name}: {gap} {expected}");
        }
    }

    #[test]
    fn a_gap_is_measured_between_the_nearest_points() {
        let board = || block([0.0; 3], [100.0, 40.0, 10.0]);
        let rod = |base, along| rod(base, along, 8.0);
        let diagonal = 50.0_f64.sqrt();
        for (name, other, expected) in [
            (
                "side by side",
                block([102.0, 0.0, 0.0], [50.0, 40.0, 10.0]),
                2.0,
            ),
            (
                "a hair apart",
                block([100.001, 0.0, 0.0], [50.0, 40.0, 10.0]),
                0.001,
            ),
            (
                "above, off to a side",
                block([30.0, 10.0, 13.5], [5.0, 5.0, 5.0]),
                3.5,
            ),
            (
                "cater-cornered",
                block([105.0, 0.0, 15.0], [9.0, 40.0, 9.0]),
                diagonal,
            ),
            (
                "one edge",
                block([100.0, 0.0, 10.0], [50.0, 40.0, 10.0]),
                0.0,
            ),
            (
                "one corner",
                block([100.0, 40.0, 10.0], [50.0, 40.0, 10.0]),
                0.0,
            ),
            (
                "a rod beside",
                rod([110.0, 20.0, 0.0], DVec3::Z * 30.0),
                2.0,
            ),
            (
                "a rod across",
                rod([50.0, -20.0, 20.0], DVec3::Y * 90.0),
                2.0,
            ),
        ] {
            assert_gap(name, [board(), other], expected);
        }
    }

    #[test]
    fn edges_that_cross_are_measured_where_they_do() {
        // Two ridges, each a long block standing on one of its edges.
        let ridge = |along: DVec3, tip: f64, up: f64| {
            let across = along.any_orthonormal_vector();
            let across = if across.z.abs() > 0.5 {
                along.cross(across)
            } else {
                across
            };
            let corners = [
                DVec3::Z * tip,
                DVec3::Z * (tip + up) + across * 10.0,
                DVec3::Z * (tip + 2.0 * up),
                DVec3::Z * (tip + up) - across * 10.0,
            ];
            let outline = corners.map(|corner| corner - along * 50.0);
            let outline = cadrum::Edge::polygon(&outline).expect("four corners");
            Solid::extrude(&outline, along * 100.0).expect("a ridge")
        };
        let above = ridge(DVec3::new(0.6, 0.8, 0.0), 3.0, 10.0);
        assert_gap("crossed", [ridge(DVec3::X, 0.0, -10.0), above], 3.0);
    }

    #[test]
    fn round_sides_are_measured_exactly() {
        let still = || rod([0.0; 3], DVec3::Z * 40.0, 20.0);
        let turned = |degrees: f64, gap: f64| {
            let (y, x) = degrees.to_radians().sin_cos();
            DVec3::new(x, y, 0.0) * (35.0 + gap)
        };
        for degrees in [0.0, 3.0, 17.0, 90.0, 181.5] {
            for gap in [0.1, 2.0, 60.0] {
                let base = turned(degrees, gap).to_array();
                let beside = rod(base, DVec3::Z * 40.0, 15.0);
                assert_gap(&format!("{degrees} {gap}"), [still(), beside], gap);
            }
        }
        for gap in [0.0, 0.001, 3.0] {
            let huge = rod([0.0; 3], DVec3::Z * 40.0, 500.0);
            let beside = rod(turned(33.0, 765.0 + gap).to_array(), DVec3::Z * 40.0, 300.0);
            assert_gap(&format!("huge {gap}"), [huge, beside], gap);
        }
        let across = rod([-50.0, 35.5, 20.0], DVec3::X * 100.0, 15.0);
        assert_gap("at right angles", [still(), across], 0.5);
    }

    #[test]
    fn the_nearest_two_of_several_count() {
        let blocks = [0.0, 25.0, 48.0].map(|x| block([x, 0.0, 0.0], [20.0; 3]));
        let gap = |solids| smallest_gap(solids).expect("solids");
        assert!((gap(&blocks).expect("three") - 3.0).abs() < 1e-9);
        assert_eq!(gap(&blocks[..1]), None);
    }
}
