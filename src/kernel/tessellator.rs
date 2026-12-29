//! Turns exact solids into the triangles and lines that the GPU draws.

use std::sync::Arc;

use cadrum::{Edge, Error, Face, Mesh as Triangles, Solid, Surface, SurfaceKind, Tessellation};
use glam::{DVec3, Vec3};

use super::blending::Blends;
use super::shape::{Shape, is_along};
use super::together;
use crate::viewport::axes::Axis;
use crate::viewport::blends::{Border, RoundSide};
use crate::viewport::box_edges;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::frame::OwnBox;
use crate::viewport::mesh::{Mesh, OutlineVertex, Sharp, Vertex, bounds_of};
use crate::viewport::round::Round;

/// Fine enough for curves to look round close up. Lines and triangles must share it, or the edges
/// of a round face would not lie on it.
pub const DETAIL: Tessellation = Tessellation {
    deflection_linear: 0.1,
    deflection_angular: 0.1,
    relative_linear: false,
};

/// Half as fine all the way round, which takes a quarter of the time where a face is round both ways.
const DRAFT: Tessellation = Tessellation {
    deflection_angular: 0.2,
    ..DETAIL
};

/// Enough to see where small holes are going to be.
const ROUGH: Tessellation = Tessellation {
    deflection_angular: 0.4,
    ..DETAIL
};

/// How many round holes a body can have before each of them is drawn with half as many sides. The time
/// that the library takes for a flat face grows with the square of all that is around its holes.
const FEW_HOLES: usize = 8;

/// The sine of the angle, about a tenth of a degree, below which two faces run smoothly together.
const SMOOTH: f64 = 2e-3;

/// How far from an edge, in millimetres, to look for the inside of the body.
const CLEARANCE: f64 = 1e-4;

/// The cosine of the angle from which two directions are too much alike to count round one from the
/// other.
const ALIKE: f64 = 0.8;

/// How far, in millimetres, a line may stray and still be straight.
const STRAIGHT: f64 = 1e-7;

pub fn mesh_of(shape: &Shape) -> Result<Mesh, Error> {
    mesh_in(shape, detail_for(&shape.solid))
}

/// How finely to draw a body, which is never further from what it is than the rest are allowed to be.
fn detail_for(solid: &Solid) -> Tessellation {
    let holes = solid.iter_face().filter_map(round_of);
    let holes = holes.filter(|round| round.is_hole);
    if holes.count() > FEW_HOLES {
        DRAFT
    } else {
        DETAIL
    }
}

/// Draws several bodies, with the library at work on all of them at the same time.
pub fn meshes_of(shapes: &[&Shape]) -> Vec<Result<Mesh, Error>> {
    draw_together(shapes, mesh_of)
}

/// The same for bodies that are still being dragged.
pub fn drafts_of(shapes: &[&Shape]) -> Vec<Result<Mesh, Error>> {
    draw_together(shapes, draft_of)
}

fn draw_together(
    shapes: &[&Shape],
    draw: impl Fn(&Shape) -> Result<Mesh, Error> + Sync,
) -> Vec<Result<Mesh, Error>> {
    if Shape::are_apart(shapes.iter().map(|shape| vec![*shape])) {
        let shapes = shapes.iter().map(|shape| shape.same());
        together::each(shapes.collect(), |shape| draw(&shape))
    } else {
        shapes.iter().map(|shape| draw(shape)).collect()
    }
}

/// Draws a shape that is still being dragged, in time for the next one.
pub fn draft_of(shape: &Shape) -> Result<Mesh, Error> {
    mesh_in(shape, draft_detail_for(&shape.solid))
}

fn draft_detail_for(solid: &Solid) -> Tessellation {
    let is_slow = solid.iter_face().any(|face| {
        let surface = face.surface();
        surface.is_some_and(|surface| matches!(surface.kind, SurfaceKind::Torus { .. }))
    });
    match detail_for(solid) {
        DRAFT => ROUGH,
        _ if is_slow => DRAFT,
        detail => detail,
    }
}

fn mesh_in(shape: &Shape, detail: Tessellation) -> Result<Mesh, Error> {
    let mut mesh = Mesh::default();
    add_faces(&mut mesh, shape, &Solid::mesh([&shape.solid], detail)?);
    add_edges(&mut mesh, shape, detail);
    mesh.rounds = shape.solid.iter_face().filter_map(round_of).collect();
    mesh.middle = Some(shape.solid.center());
    mesh.finishes.clone_from(&shape.finishes);
    let faces = shape.solid.iter_face();
    let undersides = faces.filter_map(|face| furthest_on(face, DVec3::NEG_Z));
    let is_level = |[from, to]: &[DVec3; 2]| (from.z - to.z).abs() < STRAIGHT;
    mesh.undersides = undersides.filter(is_level).collect();
    mesh.borders = borders_of(shape);
    let has_raised = !shape.names.raised.is_empty();
    if (has_raised || shape.names.polygon.is_some() || shape.is_partly_round())
        && let Some(contact) = FloorContact::of(&mesh)
    {
        let own = OwnBox::of(&mesh, &contact);
        mesh.standing_out = shape.standing_out(&own);
        mesh.round_ends = shape.round_ends(&own);
        mesh.polygon = shape.even_sides(&own);
    }
    if let Some(blended) = &shape.blended {
        mesh.sharp = Some(sharp_of(blended)?);
        mesh.blends.clone_from(&blended.all);
    }
    mesh.sort_triangles();
    Ok(mesh)
}

/// What a body with rounded or bevelled edges was before those.
fn sharp_of(blended: &Blends) -> Result<Arc<Sharp>, Error> {
    let mesh = mesh_of(&blended.sharp)?;
    let sharp = Sharp::new(mesh).ok_or(Error::NotOne(0))?;
    Ok(Arc::new(sharp))
}

/// All that goes round each of the flat faces.
pub fn borders_of(shape: &Shape) -> Vec<Border> {
    let faces = shape.solid.iter_face().filter(|face| {
        let surface = face.surface();
        surface.is_some_and(|surface| surface.kind == SurfaceKind::Plane)
    });
    let beside = shape.faces_beside_edges();
    let borders = faces.flat_map(|face| {
        face.iter_edge().filter_map(|edge| {
            let points = edge.approximation_segments(DETAIL);
            let middle = middle_of(edge, &points);
            let points = straight_ends(&points).map_or(points, Vec::from);
            let look = face.project(middle).1;
            let mut others = beside[&edge.id()].iter();
            let other = others.find(|other| other.id() != face.id());
            let near = points.len() / 2;
            let along = (points[near] - points[near - 1]).try_normalize()?;
            let beside = middle + look.cross(along) * CLEARANCE;
            Some(Border {
                beside: other.map(|other| shape.names.faces[&other.id()]),
                face: shape.names.faces[&face.id()],
                edge: shape.names.edges[&edge.id()],
                points,
                look,
                is_left: is_on(face, beside),
                round: other.and_then(|other| round_beside(shape, other, edge, middle, look)),
            })
        })
    });
    borders.collect()
}

/// Whether a point is on a face or as good as.
fn is_on(face: &Face, point: DVec3) -> bool {
    face.project(point).0.distance(point) < CLEARANCE / 2.0
}

/// A round face as seen from an edge of it with this point halfway along, if a flat face that looks
/// this way meets it square on there.
fn round_beside(
    shape: &Shape,
    face: &Face,
    edge: &Edge,
    halfway: DVec3,
    look: DVec3,
) -> Option<RoundSide> {
    let Surface {
        origin,
        axis_z: axis,
        kind: SurfaceKind::Cylinder { radius },
        ..
    } = face.surface()?
    else {
        return None;
    };
    if !is_along(look, axis) {
        return None;
    }
    let is_there = |way: &DVec3| is_on(face, halfway + *way * CLEARANCE);
    let along = [axis, -axis].into_iter().find(is_there)?;
    let middle = origin + axis * (halfway - origin).dot(axis);
    let height = |point: &DVec3| (point - middle).dot(along);
    let mut others = Vec::new();
    let mut furthest: f64 = 0.0;
    for other in face.iter_edge().filter(|other| other.id() != edge.id()) {
        let points = other.approximation_segments(DETAIL);
        let heights = points.iter().map(height);
        let (low, high) = heights.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
            (low.min(at), high.max(at))
        });
        if high < STRAIGHT {
            continue;
        }
        furthest = furthest.max(high);
        // One that starts from the same height goes along with the rim until it is over.
        let nearest = if low < STRAIGHT { high } else { low };
        others.push((shape.names.edges[&other.id()], middle + along * nearest));
    }
    let mut ways = shape.frame.directions().into_iter();
    let aside = ways.find(|way| way.dot(along).abs() < ALIKE)?;
    Some(RoundSide {
        face: shape.names.faces[&face.id()],
        axis: [middle, middle + along * furthest],
        start: middle + aside.reject_from_normalized(along).normalize() * radius,
        others,
    })
}

fn add_faces(mesh: &mut Mesh, shape: &Shape, source: &Triangles) {
    // Partly round sides reach a little beyond the flat triangles that stand in for them.
    let ways = Axis::ALL.map(Axis::direction);
    let ways = ways.into_iter().chain(shape.frame.directions());
    let ways: Vec<_> = ways.flat_map(|way| [way, -way]).collect();
    // A round side that goes all the way round is known exactly without this.
    let faces = shape.solid.iter_face();
    let furthest = faces
        .filter(|face| round_of(face).is_none())
        .flat_map(|face| {
            let ways = ways.iter();
            ways.filter_map(move |&way| furthest_on(face, way))
        });
    let furthest: Vec<_> = furthest.flatten().collect();
    let points = || source.vertices.iter().chain(&furthest).copied();
    mesh.reach = bounds_of(points());
    mesh.frame = shape.frame;
    mesh.own_reach = bounds_of(points().map(|point| shape.frame.to_own(point)));
    mesh.vertices = source
        .vertices
        .iter()
        .zip(&source.normals)
        .map(|(position, normal)| Vertex {
            position: position.as_vec3(),
            normal: normal.as_vec3(),
            color: Vec3::ONE,
            face: 0,
        })
        .collect();
    let triangles = source.indices.as_chunks::<3>().0;
    for (triangle, id) in triangles.iter().zip(&source.face_ids) {
        for &corner in triangle {
            let vertex = &mut mesh.vertices[corner];
            vertex.face = shape.names.faces[id];
            if let Some(color) = source.colormap.get(id) {
                vertex.color = Vec3::new(color.r, color.g, color.b);
            }
        }
    }
    mesh.indices = source.indices.iter().map(|&index| index as u32).collect();
}

fn add_edges(mesh: &mut Mesh, shape: &Shape, detail: Tessellation) {
    let Shape { solid, names, .. } = shape;
    let beside = shape.faces_beside_edges();
    for edge in solid.iter_edge() {
        // A seam, where a round face meets itself, has only one face beside it.
        let Some(&[a, b]) = beside.get(&edge.id()).map(Vec::as_slice) else {
            continue;
        };
        let points = edge.approximation_segments(detail);
        let middle = middle_of(edge, &points);
        let faces = [a, b].map(|face| face.project(middle).1);
        if faces[0].cross(faces[1]).length() < SMOOTH {
            continue;
        }
        let number = names.edges[&edge.id()];
        let end = |point: &DVec3| OutlineVertex {
            position: point.as_vec3(),
            edge: number,
        };
        let pieces = points.array_windows::<2>();
        mesh.outline
            .extend(pieces.flat_map(|piece| piece.each_ref().map(end)));
        let Some(ends) = straight_ends(&points) else {
            continue;
        };
        // Between two faces that look apart lies the outside of an edge that sticks out, and the
        // inside of one that is a corner to reach into.
        let sticks_out = !solid.contains(middle + (faces[0] - faces[1]) * CLEARANCE);
        let kind = if sticks_out {
            &mut mesh.edges
        } else {
            &mut mesh.hollows
        };
        kind.push(box_edges::Edge { ends, faces });
    }
    if !shape.is_of_a_piece() {
        // The parts still have a seam between them, which cuts edges in two that are really one.
        box_edges::join_up(&mut mesh.edges);
        box_edges::join_up(&mut mesh.hollows);
    }
}

/// The line, or the point twice over, where a round face goes furthest in one direction. There is none
/// for a round side that goes all the way round, which is known exactly without this.
fn furthest_on(face: &Face, way: DVec3) -> Option<[DVec3; 2]> {
    let Surface {
        origin,
        axis_z: axis,
        kind,
        ..
    } = face.surface()?;
    let is_there = |point: &DVec3| face.project(*point).0.distance(*point) < STRAIGHT;
    let is_outside = |point: DVec3| face.project(point).1.dot(way) > 0.0;
    match kind {
        SurfaceKind::Sphere { radius } => {
            let point = origin + way * radius;
            (is_there(&point) && is_outside(point)).then_some([point; 2])
        }
        SurfaceKind::Cylinder { radius } if round_of(face).is_none() => {
            let out = way.reject_from_normalized(axis).try_normalize()? * radius;
            let ends = face
                .iter_edge()
                .flat_map(|edge| [edge.start_point(), edge.end_point()]);
            let along = ends.map(|end| (end - origin).dot(axis));
            let (low, high) = along.fold((f64::INFINITY, f64::NEG_INFINITY), |(low, high), at| {
                (low.min(at), high.max(at))
            });
            let ends = [low, high].map(|along| origin + axis * along + out);
            let is_whole = ends.iter().all(is_there) && is_outside(ends[0]);
            is_whole.then_some(ends)
        }
        SurfaceKind::Torus {
            major_radius,
            minor_radius,
        } => {
            let out = way.reject_from_normalized(axis).try_normalize()?;
            let point = origin + out * major_radius + way * minor_radius;
            (is_there(&point) && is_outside(point)).then_some([point; 2])
        }
        SurfaceKind::Cone { .. } => {
            let out = way.reject_from_normalized(axis).try_normalize()?;
            // A slope is straight, so it goes furthest where it ends.
            let ends = face.iter_edge().filter_map(|edge| {
                let along = height_along(&edge.approximation_segments(DETAIL), origin, axis)?;
                let middle = origin + axis * along;
                Some(middle + out * edge.start_point().distance(middle))
            });
            let ends: Vec<_> = ends
                .filter(|end| is_there(end) && is_outside(*end))
                .collect();
            let far = ends.iter().map(|end| end.dot(way)).reduce(f64::max)?;
            let mut furthest = ends.iter().filter(|end| far - end.dot(way) < STRAIGHT);
            let first = *furthest.next()?;
            Some([first, *furthest.next_back().unwrap_or(&first)])
        }
        _ => None,
    }
}

/// The round side that a face is, if it goes all the way round between two level rims.
fn round_of(face: &Face) -> Option<Round> {
    let Surface {
        origin,
        axis_z: axis,
        kind: SurfaceKind::Cylinder { radius },
        ..
    } = face.surface()?
    else {
        return None;
    };
    let rims: Vec<_> = face
        .iter_edge()
        .filter_map(|edge| rim_height(edge, origin, axis))
        .collect();
    let low = rims.iter().copied().reduce(f64::min)?;
    let high = rims.iter().copied().reduce(f64::max)?;
    if high - low < STRAIGHT {
        return None;
    }
    let point = face.iter_edge().next()?.start_point();
    let outwards = (point - origin).reject_from_normalized(axis);
    Some(Round {
        ends: [low, high].map(|height| origin + axis * height),
        radius,
        is_hole: face.project(point).1.dot(outwards) < 0.0,
    })
}

/// How far along an axis an edge is, if it goes all the way round it in a level circle.
fn rim_height(edge: &Edge, origin: DVec3, axis: DVec3) -> Option<f64> {
    let points = edge.approximation_segments(DETAIL);
    let (first, last) = points.first().zip(points.last())?;
    let is_closed = first.distance(*last) < STRAIGHT;
    is_closed.then(|| height_along(&points, origin, axis))?
}

/// How far along an axis these points are, if that is the same for them all.
fn height_along(points: &[DVec3], origin: DVec3, axis: DVec3) -> Option<f64> {
    let height = |point: &DVec3| (point - origin).dot(axis);
    let first = height(points.first()?);
    let is_level = |point| (height(point) - first).abs() < STRAIGHT;
    points.iter().all(is_level).then_some(first)
}

/// A point on the edge itself, about halfway along.
fn middle_of(edge: &Edge, points: &[DVec3]) -> DVec3 {
    let last = points.len() - 1;
    let near = points[last / 2].midpoint(points[last.div_ceil(2)]);
    edge.project(near).0
}

/// Both ends of a line, if it is straight.
fn straight_ends(points: &[DVec3]) -> Option<[DVec3; 2]> {
    let (&from, &to) = points.first().zip(points.last())?;
    let along = (to - from).try_normalize()?;
    points
        .iter()
        .all(|&point| (point - from).reject_from_normalized(along).length() < STRAIGHT)
        .then_some([from, to])
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, HashSet};
    use std::f64::consts::PI;

    use glam::{DMat3, DVec2};

    use super::super::protocol::{Boolean, Fit};
    use super::super::shape::test_support::*;
    use super::*;
    use crate::ui::angle_marks::angle_marks;
    use crate::viewport::camera::Camera;
    use crate::viewport::corners::Corner;
    use crate::viewport::cuts::Cut;
    use crate::viewport::floor_contact::{FloorContact, drops};
    use crate::viewport::joins::{self, Alignment, Join};
    use crate::viewport::picking::Ray;

    const ORANGE: Vec3 = Vec3::new(0.80, 0.32, 0.08);

    fn meshed(shape: &Shape) -> Mesh {
        mesh_of(shape).expect("a good solid")
    }

    fn rod() -> Shape {
        Shape::cylinder(DVec3::ZERO, DVec3::Z * 30.0, 10.0, GREY).expect("a good rod")
    }

    /// Two boxes, the second sticking out of the first on two sides and the top.
    fn joined() -> Shape {
        let upright = Shape::cuboid(
            DVec3::new(5.0, -5.0, 10.0),
            DVec3::new(10.0, 30.0, 20.0),
            ORANGE,
        );
        let upright = upright.expect("a good box");
        cube(20.0)
            .combine(&[&upright], Boolean::Union)
            .expect("they overlap")
    }

    /// Checks that the triangles face outwards and close the body off, by the volume they enclose.
    fn assert_encloses(mesh: &Mesh, expected: f64, tolerance: f64) {
        let volume: f64 = mesh
            .triangles()
            .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
            .sum();
        assert!(
            (volume - expected).abs() < tolerance,
            "{volume} instead of {expected}"
        );
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = triangle.map(|index| mesh.vertices[index as usize]);
            let front = (b.position - a.position).cross(c.position - a.position);
            assert!(
                [a, b, c]
                    .iter()
                    .all(|corner| corner.normal.dot(front) > 0.0)
            );
            assert!(a.face == b.face && b.face == c.face);
        }
    }

    #[test]
    fn a_box_becomes_twelve_triangles_facing_outwards() {
        let mesh = meshed(&cube(20.0));
        assert_eq!(mesh.indices.len(), 36);
        assert_encloses(&mesh, 8000.0, 1e-2);
        let faces: HashSet<_> = mesh.vertices.iter().map(|vertex| vertex.face).collect();
        assert_eq!(faces.len(), 6);
    }

    #[test]
    fn a_body_looks_the_same_moved_on_screen_as_moved_by_the_kernel() {
        let by = DVec3::new(33.3, -71.9, 12.02);
        for shape in [joined(), rod()] {
            let shown = meshed(&shape).moved(by);
            let settled = meshed(&shape.moved_by(by).expect("within reach"));
            let near = |a: DVec3, b: DVec3| assert!(a.distance(b) < 1e-4, "{a} is not {b}");
            // Flat faces may be cut into triangles another way, which makes no difference to these.
            let [low, high] = settled.reach.expect("from the kernel");
            for step in 0..200 {
                let part = |stride: f64| (f64::from(step) * stride).fract();
                let across = DVec3::new(part(0.618), part(0.414), part(0.732));
                let target = low + (high - low) * across;
                let origin = target + DVec3::new(200.0, -150.0, 170.0);
                let direction = (target - origin).normalize();
                let ray = Ray { origin, direction };
                match (shown.nearest_to(ray), settled.nearest_to(ray)) {
                    (Some(shown), Some(settled)) => assert!((shown - settled).abs() < 1e-3),
                    (shown, settled) => assert_eq!(shown, settled),
                }
            }
            assert_eq!(shown.vertices.len(), settled.vertices.len());
            for (shown, settled) in shown.vertices.iter().zip(&settled.vertices) {
                near(shown.position.as_dvec3(), settled.position.as_dvec3());
                assert_eq!((shown.face, shown.color), (settled.face, settled.color));
            }
            assert_eq!(shown.outline.len(), settled.outline.len());
            for (shown, settled) in shown.outline.iter().zip(&settled.outline) {
                near(shown.position.as_dvec3(), settled.position.as_dvec3());
            }
            assert_eq!(shown.edges.len(), settled.edges.len());
            assert_eq!(shown.rounds.len(), settled.rounds.len());
            let ends = |mesh: &Mesh| -> Vec<DVec3> {
                let edges = mesh.edges.iter().flat_map(|edge| edge.ends);
                let rounds = mesh.rounds.iter().flat_map(|round| round.ends);
                let reach = mesh.reach.into_iter().flatten();
                edges.chain(rounds).chain(reach).collect()
            };
            for (shown, settled) in ends(&shown).into_iter().zip(ends(&settled)) {
                assert!(shown.distance(settled) < 1e-9, "{shown} is not {settled}");
            }
        }
    }

    #[test]
    fn only_the_raised_part_of_a_body_high_up_is_measured_from_the_floor() {
        for height in [0.1, 15.0, 300.3, 1000.1, 2500.7, 60_000.3] {
            let at = |x, y, z| DVec3::new(x, y, height + z);
            let block = Shape::cuboid(at(0.0, 0.0, 0.0), DVec3::splat(20.0), GREY);
            let block = block.expect("a good box");
            assert!(drops(&meshed(&block)).is_empty(), "{height}");

            let beam = Shape::cuboid(at(5.0, 5.0, 8.0), DVec3::new(40.0, 10.0, 5.0), GREY);
            let joined = block.combine(&[&beam.expect("a good box")], Boolean::Union);
            let drops = drops(&meshed(&joined.expect("they overlap")));
            assert!(!drops.is_empty(), "{height}");
            for [end, _] in drops {
                assert!((end.z - height - 8.0).abs() < 1e-6, "{end} at {height}");
            }
        }
    }

    #[test]
    fn a_ray_meets_a_mesh_where_it_meets_its_triangles() {
        let mesh = meshed(&rod());
        let mut unsorted = Mesh::default();
        unsorted.vertices.clone_from(&mesh.vertices);
        unsorted.indices.clone_from(&mesh.indices);
        for step in 0..100 {
            let aim = DVec3::new(
                f64::from(step) * 0.2 - 10.0,
                f64::from(step % 7) - 3.0,
                15.0,
            );
            for origin in [aim.with_z(60.0), DVec3::new(40.0, -50.0, 30.0)] {
                let direction = (aim - origin).normalize();
                let ray = Ray { origin, direction };
                assert_eq!(mesh.nearest_to(ray), unsorted.nearest_to(ray));
            }
        }
    }

    #[test]
    fn a_round_side_is_smooth_and_its_ends_are_flat() {
        let rod = rod();
        let mesh = meshed(&rod);
        assert_encloses(&mesh, PI * 100.0 * 30.0, 30.0);
        let top = rod.face_towards(DVec3::Z);
        for vertex in &mesh.vertices {
            let outwards = vertex.position.with_z(0.0) / 10.0;
            if vertex.face == top {
                assert_eq!(vertex.normal, Vec3::Z);
            } else if vertex.normal.z == 0.0 {
                assert!(vertex.normal.abs_diff_eq(outwards, 1e-5));
            }
        }
    }

    #[test]
    fn joined_bodies_face_outwards_and_each_part_keeps_its_color() {
        let mesh = meshed(&joined());
        // The upright part is buried for 20 of its 30 mm, and for the lower 10 of its 20 mm.
        assert_encloses(&mesh, 8000.0 + 6000.0 - 2000.0, 1e-1);
        let mut top_colors = HashSet::new();
        for vertex in &mesh.vertices {
            assert!(vertex.color == GREY || vertex.color == ORANGE);
            if vertex.normal == Vec3::Z {
                top_colors.insert((vertex.position.z as i32, vertex.color == ORANGE));
            }
        }
        assert_eq!(top_colors, HashSet::from([(20, false), (30, true)]));
    }

    #[test]
    fn faces_made_by_rounding_take_the_color_of_the_body() {
        let cube = cube(20.0);
        let edges = cube.edges_where(|middle| middle.z == 20.0);
        let mesh = meshed(&cube.fillet(&edges, 2.0).expect("a small radius"));
        assert!(mesh.vertices.iter().all(|vertex| vertex.color == GREY));
    }

    #[test]
    fn only_edges_that_stick_out_are_measured() {
        let mut lengths = BTreeMap::new();
        for edge in &meshed(&joined()).edges {
            *lengths.entry(edge.length().round() as u32).or_insert(0) += 1;
        }
        // Of the block: four uprights, the base, two whole edges on top and two cut in half.
        // Of the part through it: its ends, the sides of its top, and its underside where that shows.
        let expected = [(5, 4 + 4), (10, 4), (20, 4 + 4 + 2 + 4), (30, 2)];
        assert_eq!(lengths, expected.into());
        assert_eq!(meshed(&cube(20.0)).edges.len(), 12);
    }

    /// An upright wall on a plate, with a sloping rib between them that starts this far along X.
    fn bracket(rib_start: f64) -> Mesh {
        let block = |min: [f64; 3], size: [f64; 3]| {
            let [min, size] = [min, size].map(DVec3::from_array);
            Shape::cuboid(min, size, GREY).expect("a good block")
        };
        let plate = block([0.0, 0.0, -5.0], [40.0, 60.0, 5.0]);
        let wall = block([0.0, 50.0, 0.0], [40.0, 10.0, 60.0]);
        let outline = [[10.0, 0.0], [50.0, 0.0], [50.0, 30.0]];
        let outline = outline.map(|[y, z]| DVec3::new(rib_start, y, z));
        let rib = Shape::prism(&outline, DVec3::X * 10.0, GREY).expect("a good rib");
        let bracket = plate.combine(&[&wall, &rib], Boolean::Union);
        meshed(&bracket.expect("touching"))
    }

    fn angles(mesh: &Mesh) -> Vec<f64> {
        angles_where(mesh, |_| true)
    }

    fn angles_where(mesh: &Mesh, is_wanted: impl Fn(&Corner) -> bool) -> Vec<f64> {
        let corners = Corner::of(mesh).into_iter().filter(is_wanted);
        let mut angles: Vec<_> = corners.map(|corner| corner.degrees().round()).collect();
        angles.sort_by(f64::total_cmp);
        angles
    }

    #[test]
    fn a_rib_flush_with_a_plate_shows_how_far_its_slope_turns_from_what_it_runs_into() {
        // One of its sides carries straight on into the plate and the wall, so has no foot there.
        assert_eq!(angles(&bracket(0.0)), [37.0, 53.0, 127.0, 143.0]);
    }

    #[test]
    fn a_rib_on_a_plate_keeps_the_angles_at_both_ends_of_its_slope() {
        let bracket = bracket(15.0);
        let moved = bracket.moved(DVec3::new(3.0, 4.0, 5.0));
        let turned = bracket.turned(DMat3::from_rotation_z(0.5), DVec3::ONE);
        for mesh in [bracket, moved, turned] {
            assert_eq!(
                angles(&mesh),
                [37.0, 37.0, 53.0, 53.0],
                "on both sides of the rib"
            );
        }
    }

    #[test]
    fn only_a_corner_with_the_body_all_around_it_is_inward() {
        let flush = bracket(0.0);
        assert_eq!(
            angles_where(&flush, |corner| corner.is_inward),
            [127.0, 143.0]
        );
        let set_in = bracket(15.0);
        let turned = set_in.turned(DMat3::from_rotation_z(0.5), DVec3::ONE);
        for mesh in [set_in, turned] {
            assert!(Corner::of(&mesh).iter().all(|corner| !corner.is_inward));
        }
    }

    #[test]
    fn a_rib_has_its_angles_shown_against_what_it_is_joined_to() {
        for (rib_start, look, inside) in [
            (15.0, DVec3::X, vec!["36.87°", "53.13°"]),
            (15.0, -DVec3::X, vec!["36.87°", "53.13°"]),
            (0.0, -DVec3::X, vec![]),
        ] {
            let mut bracket = bracket(rib_start);
            bracket.sort_triangles();
            let middle = DVec3::new(rib_start + 5.0, 30.0, 12.0);
            let camera = Camera::looking_at(middle, middle + look * 130.0 + DVec3::Z * 25.0);
            let marks = angle_marks(&camera, DVec2::new(1280.0, 800.0), &[bracket], 0, 1.0);
            let place = format!("{rib_start} mm in, from {look}");
            let shown = marks.map(|marks| {
                assert!(marks.iter().all(|mark| !mark.arcs.is_empty()), "{place}");
                let mut words: Vec<_> = marks.into_iter().map(|mark| mark.text).collect();
                words.sort_unstable();
                words
            });
            assert_eq!(shown, [vec!["126.87°", "143.13°"], inside], "{place}");
        }
    }

    #[test]
    fn a_rib_joined_to_something_cannot_be_sawn_any_more() {
        for rib_start in [0.0, 15.0] {
            assert!(Cut::of(&bracket(rib_start)).is_empty(), "{rib_start} mm in");
        }
    }

    #[test]
    fn a_triangle_with_no_square_corner_has_a_cut_for_each_slope_and_none_for_its_base() {
        let outline = [[0.0, 0.0], [60.0, 0.0], [30.0, 40.0]];
        let outline = outline.map(|[y, z]| DVec3::new(0.0, y, z));
        let roof = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good roof");
        let roof = meshed(&roof);
        let cuts = Cut::of(&roof);
        assert_eq!(cuts.len(), 4, "both slopes, at both ends");
        for cut in cuts {
            assert!((roof.edges[cut.slope].length() - 50.0).abs() < 1e-9);
            // Holding the other slope takes only 16.26°, but that has yet to be cut itself.
            assert!((cut.setting - 36.870).abs() < 1e-3, "{}", cut.setting);
            let held = cut.fence.expect("one side to hold").edge;
            assert!((held.length() - 60.0).abs() < 1e-9);
        }
    }

    #[test]
    fn measured_edges_know_which_way_their_faces_look() {
        let middle = DVec3::splat(10.0);
        for edge in meshed(&cube(20.0)).edges {
            assert_eq!(edge.length(), 20.0);
            for face in edge.faces {
                assert!(face.dot(edge.direction()).abs() < 1e-12);
                assert!((edge.ends[0] - middle).dot(face) > 0.0);
            }
        }
    }

    #[test]
    fn a_cylinder_has_two_rims_and_no_line_down_its_side() {
        let mesh = meshed(&rod());
        assert!(mesh.edges.is_empty());
        let rims: HashSet<_> = mesh.outline.iter().map(|vertex| vertex.edge).collect();
        assert_eq!(rims.len(), 2);
        for [from, to] in mesh.outline.as_chunks::<2>().0 {
            assert_eq!(from.edge, to.edge);
            assert_eq!(from.position.z, to.position.z);
            // Short enough to look round.
            assert!(from.position.distance(to.position) < 1.1);
        }
    }

    #[test]
    fn round_sides_and_holes_are_known_exactly() {
        let base = DVec3::new(1.0, 2.0, 3.0);
        let along = DVec3::new(3.0, 4.0, 12.0);
        let tilted = Shape::cylinder(base, along, 2.5, GREY).expect("a good rod");
        let [round] = meshed(&tilted).rounds[..] else {
            panic!("a rod has one round side");
        };
        assert!(!round.is_hole);
        assert!((round.radius - 2.5).abs() < 1e-12);
        for end in [base, base + along] {
            assert!(round.ends.iter().any(|found| found.abs_diff_eq(end, 1e-9)));
        }

        let drill = Shape::cylinder(DVec3::new(10.0, 10.0, 5.0), DVec3::Z * 30.0, 4.0, GREY);
        let drilled = cube(20.0).combine(&[&drill.expect("a good drill")], Boolean::Subtract);
        let [hole] = meshed(&drilled.expect("a hole")).rounds[..] else {
            panic!("the hole is round");
        };
        assert!(hole.is_hole);
        let mut heights = hole.ends.map(|end| end.z);
        heights.sort_by(f64::total_cmp);
        assert!((heights[0] - 5.0).abs() < 1e-9 && (heights[1] - 20.0).abs() < 1e-9);

        let block = cube(20.0);
        let edge = block.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        let rounded = block.fillet(&edge, 4.0).expect("a small radius");
        assert!(
            meshed(&rounded).rounds.is_empty(),
            "only a quarter of the way"
        );
    }

    #[test]
    fn where_bodies_are_shown_to_touch_is_where_they_can_be_joined() {
        let block = |min: [f64; 3], size: [f64; 3]| {
            Shape::cuboid(min.into(), size.into(), GREY).expect("a good box")
        };
        let rod = |base: [f64; 3], along: DVec3| {
            Shape::cylinder(base.into(), along, 8.0, GREY).expect("a good rod")
        };
        let flat = block([0.1; 3], [100.0, 40.0, 10.0]);
        let size = [50.0, 40.0, 10.0];
        let bracket = block([0.1; 3], [10.0, 40.0, 60.0]);
        let bracket = bracket.combine(&[&flat], Boolean::Union).expect("an L");
        // What each is put against, how far apart they are if anything is shown, and how far out.
        for (body, other, apart, out) in [
            (&flat, block([0.1, 0.1, 10.1], size), Some(0.0), Some(0.0)),
            (&flat, block([0.1, 1.1, 10.1], size), Some(0.0), Some(1.0)),
            (&flat, block([20.0, 20.0, 10.1], size), Some(0.0), None),
            (&flat, block([100.1, 0.1, 10.1], size), None, None),
            (&flat, block([100.101, 0.1, 0.1], size), Some(0.001), None),
            (&flat, block([102.1, 0.1, 0.1], size), Some(2.0), None),
            (&flat, block([150.0, 0.1, 0.1], size), None, None),
            (
                &flat,
                rod([50.0, 20.0, 10.1], DVec3::Z * 30.0),
                Some(0.0),
                None,
            ),
            (&flat, rod([30.0, 20.0, 18.1], DVec3::X * 40.0), None, None),
            (&flat, rod([50.0, 48.1, -5.0], DVec3::Z * 40.0), None, None),
            // Tight in the corner, where the side against the wall is not one that lines up.
            (
                &bracket,
                block([10.1, 10.0, 10.1], [9.0; 3]),
                Some(0.0),
                None,
            ),
        ] {
            let meshes = [body, &other].map(meshed);
            let [one, two] = meshes.each_ref().map(|mesh| {
                let contact = FloorContact::of(mesh).expect("not empty");
                (mesh, contact)
            });
            let joins = joins::between((one.0, &one.1), (two.0, &two.1));
            let found = joins.iter().map(|join| join.apart).reduce(f64::min);
            assert_eq!(
                found.is_some(),
                apart.is_some(),
                "{apart:?} {out:?} {found:?}"
            );
            let same = |a: Option<f64>, b: Option<f64>| match a.zip(b) {
                Some((a, b)) => (a - b).abs() < 1e-9,
                None => a == b,
            };
            assert!(same(found, apart), "{found:?} {apart:?}");
            let furthest = joins::alignment(&joins).map(|alignment| match alignment {
                Alignment::Out(out) => out,
                Alignment::Full | Alignment::Partial => 0.0,
            });
            assert!(same(furthest, out), "{furthest:?} {out:?}");
            let fit = Shape::fit(&[body, &other]).expect("good shapes");
            let is_touching = joins.iter().any(Join::is_touching);
            assert_eq!(is_touching, fit == Fit::Touching, "{fit:?}");
        }
    }

    #[test]
    fn the_outline_has_every_sharp_edge_and_no_smooth_ones() {
        let edges_in = |shape: &Shape| {
            let edges: HashSet<_> = meshed(shape).outline.iter().map(|end| end.edge).collect();
            edges.len()
        };
        assert_eq!(edges_in(&cube(20.0)), 12);
        // Where the parts meet counts as well: three edges on either side and two on top.
        assert_eq!(edges_in(&joined()), 28 + 8);
        let cube = cube(20.0);
        let edge = cube.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        let rounded = cube.fillet(&edge, 4.0).expect("a small radius");
        // One upright gives way to an arc at either end. The sides run smoothly into the round.
        assert_eq!(edges_in(&rounded), 11 + 2);
    }
}
