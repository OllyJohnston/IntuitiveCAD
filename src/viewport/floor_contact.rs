//! Works out exactly how a body stands on the floor (Z = 0), so that nobody has to look underneath.

use std::collections::BTreeMap;
use std::slice;

use glam::{DVec2, DVec3};

use super::box_edges::Edge;
use super::mesh::{Mesh, bounds_of};
use super::picking::{Ray, is_in_sight};
use super::round::Round;

/// Nearer the floor than this many millimetres is touching it: finer than single precision can
/// place a vertex a metre away, and far finer than anything can be made.
const TOLERANCE: f64 = 1e-5;

/// How far from an edge, in millimetres, to look past it.
const CLEARANCE: f64 = 1e-3;

/// Where a body's lowest point is, in millimetres from the floor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Standing {
    Touching,
    Above(f64),
    Below(f64),
}

impl Standing {
    /// Mint, yellow or pink as an sRGB colour, chosen to stand apart from the axes and grids.
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::Touching => [60, 255, 170],
            Self::Above(_) => [255, 225, 40],
            Self::Below(_) => [255, 70, 150],
        }
    }
}

/// How one body meets the floor, or fails to.
#[derive(Clone, Debug)]
pub struct FloorContact {
    pub standing: Standing,
    /// The edges, on the floor, of the area touched, hovered over or cut through.
    pub outline: Vec<[DVec2; 2]>,
    /// The outermost of the body's lowest points.
    pub corners: Vec<DVec3>,
    /// The box that encloses the body.
    pub bounds: [DVec3; 2],
}

impl FloorContact {
    /// The middle of the bounds.
    pub fn middle(&self) -> DVec3 {
        self.bounds[0].midpoint(self.bounds[1])
    }

    /// Returns `None` for a mesh with no triangles.
    pub fn of(mesh: &Mesh) -> Option<Self> {
        let mut points: Vec<_> = mesh.triangles().flatten().collect();
        let corners = mesh.reach.or_else(|| bounds_of(points.iter().copied()))?;
        // Round sides reach a little beyond the flat triangles that stand in for them.
        let round_sides = || mesh.rounds.iter().filter(|round| !round.is_hole);
        let reach = round_sides().flat_map(Round::bounds);
        let [min, max] = bounds_of(corners.into_iter().chain(reach))?;
        let standing = match min.z {
            z if z.abs() <= TOLERANCE => Standing::Touching,
            z if z > 0.0 => Standing::Above(z),
            z => Standing::Below(-z),
        };
        let passes_through = matches!(standing, Standing::Below(_)) && max.z > TOLERANCE;
        let partly_round = mesh.undersides.iter().copied();
        let lowest = || {
            let round = round_sides().filter_map(Round::lowest);
            round.chain(partly_round.clone())
        };
        let resting: Vec<_> = lowest()
            .filter(|ends| ends.iter().all(|end| is_level(*end, min.z)))
            .collect();
        let mut outline: Vec<_> = if passes_through {
            mesh.triangles().filter_map(cut_by_floor).collect()
        } else {
            base_outline(mesh, min.z)
        };
        if !passes_through {
            outline.extend(resting.iter().map(|ends| ends.map(DVec3::truncate)));
        }
        points.extend(lowest().flatten());
        points.retain(|point| is_level(*point, min.z));
        Some(Self {
            standing,
            outline,
            corners: outermost(&points),
            bounds: [min, max],
        })
    }

    /// The move that puts the body's lowest point exactly on the floor.
    pub fn to_floor(&self) -> DVec3 {
        DVec3::NEG_Z * self.bounds[0].z
    }
}

/// Lines straight down to the floor from the ends of a body's raised undersides, flat or right round,
/// wherever nothing is in the way. The lowest part of the body has none, as its standing already says
/// where that is.
pub fn drops(body: &Mesh) -> Vec<[DVec3; 2]> {
    let heights = body.triangles().flatten().map(|corner| corner.z);
    let edges = body.edges.iter().filter(|edge| is_beneath(edge));
    let rounds = body.rounds.iter().filter(|round| !round.is_hole);
    let rounds = rounds.filter_map(Round::lowest);
    let level_rounds = rounds.clone().filter(|[from, to]| is_level(*from, to.z));
    // Triangles that stand in for a round side can stop just short of how low it goes.
    let heights = heights.chain(rounds.flatten().map(|end| end.z));
    let lowest = heights.fold(f64::INFINITY, f64::min);
    edges
        .map(|edge| edge.ends)
        .chain(level_rounds)
        .flat_map(|[from, to]| {
            let along = (to - from).normalize() * CLEARANCE;
            [(from, from + along), (to, to - along)]
        })
        .filter(|(end, _)| end.z > TOLERANCE && !is_level(*end, lowest))
        // Clear of any part that the edge runs into.
        .filter(|(_, clear)| {
            let down = Ray {
                origin: clear - DVec3::Z * CLEARANCE,
                direction: -DVec3::Z,
            };
            is_in_sight(down, clear.with_z(0.0), slice::from_ref(body), 0.0)
        })
        .map(|(end, _)| [end, end.with_z(0.0)])
        .collect()
}

/// Whether the body lies wholly above a level edge, at least close to it.
fn is_beneath(edge: &Edge) -> bool {
    let along = edge.direction();
    let [a, b] = edge.faces;
    // Straight down lies between the ways that the two faces look.
    let between = a.cross(b).dot(along);
    let is_between = |part: f64| part / between >= -TOLERANCE;
    is_level(edge.ends[0], edge.ends[1].z)
        && is_between(DVec3::NEG_Z.cross(b).dot(along))
        && is_between(a.cross(DVec3::NEG_Z).dot(along))
}

/// Exact points and the corners of triangles, which are rounded to single precision, can be told
/// apart less and less finely the higher up they are.
fn is_level(point: DVec3, height: f64) -> bool {
    let rounding = height.abs() * f64::from(f32::EPSILON);
    (point.z - height).abs() <= TOLERANCE.max(rounding)
}

/// The edges around the flat areas at `height`, and any single edges that lie there.
fn base_outline(mesh: &Mesh, height: f64) -> Vec<[DVec2; 2]> {
    // Faces do not share vertices, so edges are matched by where they are.
    let key = |point: DVec2| (point / TOLERANCE).round().as_i64vec2().to_array();
    let mut edges = BTreeMap::new();
    for triangle in mesh.triangles() {
        let is_flat = triangle.iter().all(|corner| is_level(*corner, height));
        let [a, b, c] = triangle;
        for edge in [[a, b], [b, c], [c, a]] {
            if edge.iter().all(|end| is_level(*end, height)) {
                let edge = edge.map(DVec3::truncate);
                let mut id = edge.map(key);
                id.sort_unstable();
                edges.entry(id).or_insert((edge, 0)).1 += u32::from(is_flat);
            }
        }
    }
    // An edge between two flat triangles is inside the area rather than around it.
    edges
        .into_values()
        .filter(|(_, flat_neighbours)| *flat_neighbours < 2)
        .map(|(edge, _)| edge)
        .collect()
}

/// The line along which a triangle passes through the floor.
fn cut_by_floor([a, b, c]: [DVec3; 3]) -> Option<[DVec2; 2]> {
    let mut crossings = [(a, b), (b, c), (c, a)]
        .into_iter()
        .filter(|(from, to)| (from.z > 0.0) != (to.z > 0.0))
        .map(|(from, to)| from.lerp(to, from.z / (from.z - to.z)).truncate());
    Some([crossings.next()?, crossings.next()?])
}

/// The points that reach furthest towards each diagonal, which for a rectangle are its corners.
fn outermost(points: &[DVec3]) -> Vec<DVec3> {
    let mut outermost: Vec<DVec3> = Vec::new();
    for (x, y) in [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)] {
        let reach = |point: &DVec3| point.x * x + point.y * y;
        let furthest = points
            .iter()
            .copied()
            .max_by(|a, b| reach(a).total_cmp(&reach(b)));
        outermost.extend(furthest.filter(|point| !outermost.contains(point)));
    }
    outermost
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::super::test_scene;
    use super::*;

    fn block(bottom: f32, top: f32) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(
            Vec3::new(-10.0, -20.0, bottom),
            Vec3::new(10.0, 20.0, top),
            Vec3::ONE,
        );
        mesh
    }

    fn tetrahedron(corners: [[f32; 3]; 4]) -> Mesh {
        let mut mesh = Mesh::default();
        let color = Vec3::ONE;
        for face in [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]] {
            let first = mesh.vertices.len() as u32;
            mesh.vertices
                .extend(face.map(|corner| super::super::mesh::Vertex {
                    position: corners[corner].into(),
                    normal: Vec3::Z,
                    color,
                    face: 0,
                }));
            mesh.indices.extend([first, first + 1, first + 2]);
        }
        mesh
    }

    fn contact(mesh: &Mesh) -> FloorContact {
        FloorContact::of(mesh).expect("the mesh has triangles")
    }

    fn length(outline: &[[DVec2; 2]]) -> f64 {
        outline.iter().map(|[a, b]| a.distance(*b)).sum()
    }

    #[test]
    fn standing_is_exact_however_small_the_gap() {
        assert_eq!(contact(&block(0.0, 30.0)).standing, Standing::Touching);
        for gap in [0.0001_f32, 0.02, 10.0] {
            match contact(&block(gap, 30.0)).standing {
                Standing::Above(found) => assert_eq!(found, f64::from(gap)),
                other => panic!("{gap}: {other:?}"),
            }
            match contact(&block(-gap, 30.0)).standing {
                Standing::Below(found) => assert_eq!(found, f64::from(gap)),
                other => panic!("{gap}: {other:?}"),
            }
        }
    }

    #[test]
    fn a_rod_lying_on_the_floor_touches_it_along_a_line() {
        let radius = 7.5;
        for gap in [0.0, 3.0] {
            let middle = |x: f64| DVec3::new(x, 4.0, radius + gap);
            let ends = [middle(-10.0), middle(30.0)];
            // Its flat sides fall well short of the round one that they stand in for.
            let mut rod = Mesh::rod(ends, radius * 0.99, Vec3::ONE);
            rod.rounds[0].radius = radius;
            let contact = contact(&rod);
            let expected = if gap == 0.0 {
                Standing::Touching
            } else {
                Standing::Above(gap)
            };
            assert_eq!(contact.standing, expected);
            let [min, max] = contact.bounds;
            assert_eq!(min, DVec3::new(-10.0, 4.0 - radius, gap));
            assert_eq!(max, DVec3::new(30.0, 4.0 + radius, 2.0 * radius + gap));
            let ends = [DVec2::new(-10.0, 4.0), DVec2::new(30.0, 4.0)];
            assert!(contact.outline.contains(&ends), "{:?}", contact.outline);
            assert!(contact.corners.contains(&ends[0].extend(gap)));
        }
    }

    #[test]
    fn rounding_in_single_precision_still_touches() {
        assert_eq!(contact(&block(1e-6, 30.0)).standing, Standing::Touching);
        assert_eq!(contact(&block(-1e-6, 30.0)).standing, Standing::Touching);
    }

    #[test]
    fn outline_follows_the_edges_of_the_base_and_not_its_triangles() {
        for bottom in [0.0, 0.02, 12.0] {
            let outline = contact(&block(bottom, 30.0)).outline;
            assert_eq!(outline.len(), 4, "{bottom}: {outline:?}");
            assert_eq!(length(&outline), 120.0);
        }
    }

    #[test]
    fn separate_feet_are_each_outlined() {
        let mut mesh = block(0.0, 5.0);
        mesh.push_box(
            Vec3::new(50.0, 0.0, 0.0),
            Vec3::new(60.0, 10.0, 5.0),
            Vec3::ONE,
        );
        // A raised part is not part of the footprint.
        mesh.push_box(
            Vec3::new(-10.0, 0.0, 5.0),
            Vec3::new(90.0, 10.0, 9.0),
            Vec3::ONE,
        );
        assert_eq!(length(&contact(&mesh).outline), 120.0 + 40.0);
    }

    #[test]
    fn a_sunken_body_is_outlined_where_it_passes_through() {
        // Narrows towards the bottom, so its base is smaller than its cut through the floor.
        let wedge = tetrahedron([
            [0.0, 0.0, -10.0],
            [-20.0, -20.0, 10.0],
            [20.0, -20.0, 10.0],
            [0.0, 20.0, 10.0],
        ]);
        let contact = contact(&wedge);
        assert_eq!(contact.standing, Standing::Below(10.0));
        assert_eq!(contact.outline.len(), 3);
        // Half way up, each side is half as long as at the top.
        let perimeter = 40.0 + 2.0 * DVec2::new(20.0, 40.0).length();
        assert!((length(&contact.outline) - perimeter / 2.0).abs() < 1e-6);
    }

    #[test]
    fn a_body_wholly_below_shows_its_base_on_the_floor() {
        let contact = contact(&block(-30.0, -5.0));
        assert_eq!(contact.standing, Standing::Below(30.0));
        assert_eq!(length(&contact.outline), 120.0);
    }

    #[test]
    fn standing_on_an_edge_or_a_point_counts_as_touching() {
        let on_edge = contact(&tetrahedron([
            [-5.0, 0.0, 0.0],
            [5.0, 0.0, 0.0],
            [0.0, 5.0, 8.0],
            [0.0, -5.0, 8.0],
        ]));
        assert_eq!(on_edge.standing, Standing::Touching);
        assert_eq!(length(&on_edge.outline), 10.0);
        let on_point = contact(&tetrahedron([
            [3.0, 4.0, 0.0],
            [5.0, 0.0, 9.0],
            [0.0, 5.0, 8.0],
            [0.0, -5.0, 8.0],
        ]));
        assert_eq!(on_point.standing, Standing::Touching);
        assert!(on_point.outline.is_empty());
        assert_eq!(on_point.corners, [DVec3::new(3.0, 4.0, 0.0)]);
    }

    #[test]
    fn corners_are_the_outermost_lowest_points() {
        let mut corners = contact(&block(7.0, 30.0)).corners;
        corners.sort_by(|a, b| (a.x, a.y).partial_cmp(&(b.x, b.y)).unwrap());
        let expected = [(-10.0, -20.0), (-10.0, 20.0), (10.0, -20.0), (10.0, 20.0)];
        assert_eq!(corners, expected.map(|(x, y)| DVec3::new(x, y, 7.0)));
    }

    /// Where the drops start, in order.
    fn drops_from(mesh: &Mesh) -> Vec<[f64; 3]> {
        let mut starts = Vec::new();
        for [from, to] in drops(mesh) {
            assert_eq!(to, from.with_z(0.0));
            starts.push(from.to_array());
        }
        starts.sort_by(|a, b| a.partial_cmp(b).unwrap());
        starts.dedup();
        starts
    }

    #[test]
    fn a_part_held_up_by_another_drops_to_the_floor_where_it_sticks_out() {
        let joined = &test_scene::bodies()[0];
        let expected = [
            [-10.0, -40.0, 10.0],
            [-10.0, -25.0, 10.0],
            [-10.0, 25.0, 10.0],
            [-10.0, 40.0, 10.0],
            [10.0, -40.0, 10.0],
            [10.0, -25.0, 10.0],
            [10.0, 25.0, 10.0],
            [10.0, 40.0, 10.0],
        ];
        assert_eq!(drops_from(joined), expected);
    }

    #[test]
    fn a_plain_body_has_no_drops_however_it_stands() {
        for bottom in [-5.0, 0.0, 12.0] {
            assert!(drops_from(&block(bottom, 30.0)).is_empty(), "{bottom}");
        }
        assert!(drops_from(&test_scene::bodies()[4]).is_empty());
        assert!(drops_from(&Mesh::default()).is_empty());
    }

    #[test]
    fn nothing_drops_through_a_part_beneath() {
        // A wide shelf low down, and a narrow one straight above it.
        let mut mesh = block(0.0, 5.0);
        mesh.push_box(
            Vec3::new(-5.0, -5.0, 20.0),
            Vec3::new(5.0, 5.0, 30.0),
            Vec3::ONE,
        );
        assert!(drops_from(&mesh).is_empty());
    }

    #[test]
    fn a_round_peg_drops_from_along_its_lowest_line() {
        let peg = |lift: f64, rise: f64| {
            let ends = [
                DVec3::new(10.0, 0.0, lift),
                DVec3::new(40.0, 0.0, lift + rise),
            ];
            let mut mesh = Mesh::rod(ends, 8.0, Vec3::ONE);
            let (min, max) = (Vec3::new(-10.0, -20.0, 0.0), Vec3::new(10.0, 20.0, 60.0));
            mesh.push_box(min, max, Vec3::ONE);
            drops_from(&mesh)
        };
        assert_eq!(peg(30.0, 0.0), [[10.0, 0.0, 22.0], [40.0, 0.0, 22.0]]);
        assert!(peg(8.0, 0.0).is_empty(), "it rests on the floor too");
        assert!(peg(30.0, 5.0).is_empty(), "it is not level");
        // Nor is there anything to tell of a round groove, which can have only air where it is lowest.
        let mut grooved = block(0.0, 60.0);
        grooved.rounds.push(Round {
            ends: [DVec3::new(200.0, 0.0, 30.0), DVec3::new(220.0, 0.0, 30.0)],
            radius: 8.0,
            is_hole: true,
        });
        assert!(drops_from(&grooved).is_empty());
    }

    #[test]
    fn a_part_resting_on_its_edge_drops_from_that_edge_alone() {
        let mut mesh = block(0.0, 5.0);
        let (left, right) = (DVec3::new(50.0, 0.0, 8.0), DVec3::new(70.0, 0.0, 8.0));
        let up = |y: f64| DVec3::new(0.0, y, 6.0);
        let slope = |y: f64| DVec3::new(0.0, y, -1.0).normalize();
        let edge = |ends, faces| Edge { ends, faces };
        mesh.edges.extend([
            edge([left, right], [slope(1.0), slope(-1.0)]),
            edge([left + up(6.0), right + up(6.0)], [slope(1.0), DVec3::Z]),
            edge([left + up(-6.0), right + up(-6.0)], [slope(-1.0), DVec3::Z]),
        ]);
        assert_eq!(drops_from(&mesh), [left.to_array(), right.to_array()]);
    }

    #[test]
    fn an_empty_mesh_stands_nowhere() {
        assert!(FloorContact::of(&Mesh::default()).is_none());
    }

    #[test]
    fn a_leaning_cylinder_stands_on_one_point_of_its_rim() {
        let along = DVec3::new(30.0, 0.0, 40.0);
        let base = DVec3::new(100.0, 20.0, 0.0);
        let low = DVec3::new(100.0 + 8.0 * 0.8, 20.0, -8.0 * 0.6);
        for lift in [0.0, -low.z, 12.0] {
            let base = base + DVec3::Z * lift;
            let rod = Mesh::rod([base, base + along], 8.0, Vec3::ONE);
            let corners = FloorContact::of(&rod).expect("not empty").corners;
            let is_low = |corner: &DVec3| corner.abs_diff_eq(low + DVec3::Z * lift, 1e-5);
            assert!(
                !corners.is_empty() && corners.iter().all(is_low),
                "{corners:?}"
            );
        }
    }
}
