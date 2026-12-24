//! The opening scene made by hand, to check the kernel and everything drawn over its bodies against.

use glam::{DVec3, Vec3};

use super::box_edges::{Edge, edges_of};
use super::mesh::Mesh;

const BLOCK_COLOR: Vec3 = Vec3::new(0.38, 0.40, 0.44);

/// One body on the floor, three blocks around it that are not quite, and a ramp that is.
pub fn bodies() -> Vec<Mesh> {
    let block = |x: f32, y: f32, bottom: f32| {
        let mut mesh = Mesh::default();
        let corner = Vec3::new(x, y, bottom);
        mesh.push_box(corner, corner + Vec3::new(30.0, 30.0, 20.0), BLOCK_COLOR);
        mesh
    };
    vec![
        overlapping_boxes(),
        block(60.0, -70.0, 0.02),
        block(60.0, 30.0, 15.0),
        block(-90.0, -70.0, -0.5),
        ramp(),
    ]
}

/// A slice of a triangle with sides of 30, 40 and 50 mm, none of them alike.
fn ramp() -> Mesh {
    profiled([[20.0, 0.0], [60.0, 0.0], [60.0, 30.0]], [-90.0, -70.0])
}

/// A body with exact edges that is the same all along X. The corners of its outline are at a Y and a
/// Z, and go counter-clockwise as seen from the right.
pub fn profiled<const N: usize>(outline: [[f32; 2]; N], [left, right]: [f32; 2]) -> Mesh {
    let side = |x: f32| outline.map(|[y, z]| Vec3::new(x, y, z));
    let (near, far) = (side(right), side(left));
    let mut mesh = Mesh::default();
    mesh.push_face(&near, BLOCK_COLOR);
    let mut behind = far;
    behind.reverse();
    mesh.push_face(&behind, BLOCK_COLOR);
    let outwards = |corner: usize| {
        let along = (near[(corner + 1) % N] - near[corner]).as_dvec3();
        along.cross(DVec3::X).normalize()
    };
    for corner in 0..N {
        let next = (corner + 1) % N;
        mesh.push_face(
            &[far[corner], far[next], near[next], near[corner]],
            BLOCK_COLOR,
        );
        let mut push_edge = |ends: [Vec3; 2], faces: [DVec3; 2]| {
            let ends = ends.map(|end| end.as_dvec3());
            mesh.edges.push(Edge { ends, faces });
        };
        push_edge([near[corner], near[next]], [DVec3::X, outwards(corner)]);
        push_edge([far[corner], far[next]], [-DVec3::X, outwards(corner)]);
        push_edge([far[next], near[next]], [outwards(corner), outwards(next)]);
    }
    mesh
}

/// Two interpenetrating boxes, so correct depth testing is visible at a glance.
fn overlapping_boxes() -> Mesh {
    let wide = [Vec3::new(-25.0, -25.0, 0.0), Vec3::new(25.0, 25.0, 30.0)];
    let upright = [Vec3::new(-10.0, -40.0, 10.0), Vec3::new(10.0, 40.0, 50.0)];
    let mut mesh = Mesh::default();
    mesh.push_box(wide[0], wide[1], Vec3::new(0.33, 0.42, 0.55));
    mesh.push_box(upright[0], upright[1], Vec3::new(0.30, 0.22, 0.52));
    for part in [wide, upright] {
        let part = part.map(|corner| corner.as_dvec3());
        let edges = std::mem::take(&mut mesh.edges);
        mesh.edges = edges
            .into_iter()
            .flat_map(|edge| outside(edge, part))
            .collect();
    }
    mesh
}

/// What is left of an edge along an axis once the stretch buried in a box is taken out.
fn outside(edge: Edge, [min, max]: [DVec3; 2]) -> impl Iterator<Item = Edge> {
    let along = edge.direction();
    let [from, to] = edge.ends;
    let is_inside = |axis: usize| min[axis] < from[axis] && from[axis] < max[axis];
    let may_be_buried = (0..3).all(|axis| along[axis] != 0.0 || is_inside(axis));
    let [start, end] = [from, to].map(|point| point.dot(along));
    let [enters, leaves] = if may_be_buried {
        [min, max].map(|corner| corner.dot(along).clamp(start, end))
    } else {
        [end, end]
    };
    [[start, enters], [leaves, end]]
        .into_iter()
        .filter(|[start, end]| start < end)
        .map(move |ends| Edge {
            ends: ends.map(|at| from + along * (at - start)),
            ..edge
        })
}

/// Where a block starts, and its size.
pub type Block = [[f64; 3]; 2];

/// A block with exact edges, as the kernel would send it.
pub fn block([min, size]: Block) -> Mesh {
    let [min, size] = [min, size].map(DVec3::from_array);
    let [x, y] = [DVec3::X * size.x, DVec3::Y * size.y];
    let outline = [min, min + x, min + x + y, min + y];
    let mut mesh = Mesh::prism(&outline, DVec3::Z * size.z, Vec3::ONE);
    mesh.edges = edges_of([min, min + size]).collect();
    mesh
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::super::axes::WorkPlane;
    use super::super::camera::Camera;
    use super::super::floor_contact::{FloorContact, Standing};
    use super::*;
    use crate::workspace::Workspace;

    #[test]
    fn edges_buried_where_two_parts_overlap_are_left_out() {
        let body = overlapping_boxes();
        let mut lengths = std::collections::BTreeMap::new();
        for edge in &body.edges {
            let length = edge.length().round() as u32;
            let axis = edge.axis().expect("boxes have no slopes");
            *lengths.entry((axis as usize, length)).or_insert(0) += 1;
        }
        let expected = [
            // Along X: either side of the upright part, both ends of it, and the wide part's base.
            ((0, 15), 4),
            ((0, 20), 4),
            ((0, 50), 2),
            // Along Y: the upright part's underside where it sticks out, the wide part, and the top.
            ((1, 15), 4),
            ((1, 50), 4),
            ((1, 80), 2),
            // Both heights.
            ((2, 30), 4),
            ((2, 40), 4),
        ];
        assert_eq!(lengths, expected.into());
    }

    #[test]
    fn the_ramp_is_closed_and_its_edges_lie_between_its_faces() {
        let ramp = ramp();
        let middle = DVec3::new(-80.0, 45.0, 10.0);
        for vertex in &ramp.vertices {
            let outwards = vertex.position.as_dvec3() - middle;
            assert!(outwards.dot(vertex.normal.as_dvec3()) > 0.0);
        }
        // Two triangles for the ends and two for each of the three sides.
        assert_eq!(ramp.indices.len(), 3 * 8);
        assert_eq!(ramp.edges.len(), 9);
        for edge in &ramp.edges {
            for face in edge.faces {
                assert!(face.dot(edge.direction()).abs() < 1e-12);
                assert!((edge.ends[0] - middle).dot(face) > 0.0);
            }
        }
        let mut lengths: Vec<_> = ramp.edges.iter().map(Edge::length).collect();
        lengths.sort_by(f64::total_cmp);
        let expected = [20.0, 20.0, 20.0, 30.0, 30.0, 40.0, 40.0, 50.0, 50.0];
        assert_eq!(lengths, expected);
    }

    #[test]
    fn samples_cover_every_way_of_standing() {
        let standings = bodies()
            .iter()
            .map(|body| FloorContact::of(body).expect("not empty").standing)
            .map(|standing| match standing {
                Standing::Touching => 0.0,
                Standing::Above(gap) => gap,
                Standing::Below(depth) => -depth,
            })
            .collect::<Vec<_>>();
        let expected = [0.0, 0.02, 15.0, -0.5, 0.0];
        for (found, expected) in standings.iter().zip(expected) {
            assert!((found - expected).abs() < 1e-6, "{standings:?}");
        }
    }

    #[test]
    fn whole_scene_is_in_the_opening_view_at_common_window_shapes() {
        let [min, max] = Workspace::default().sheet(WorkPlane::XY);
        let opening_view = Camera::framing(min, max);
        let corners =
            [min, max, min.with_x(max.x), min.with_y(max.y)].map(|corner| corner.as_vec3());
        for viewport in [(1024.0, 768.0), (1920.0, 1080.0), (3840.0, 1080.0)] {
            let transform = opening_view.view_projection(DVec2::from(viewport));
            let bodies = bodies();
            let vertices = bodies.iter().flat_map(|body| &body.vertices);
            for point in vertices.map(|vertex| vertex.position).chain(corners) {
                let ndc = transform.project_point3(point);
                assert!(
                    ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0,
                    "{ndc} at {viewport:?}"
                );
                assert!((0.0..=1.0).contains(&ndc.z), "{ndc} at {viewport:?}");
            }
        }
    }
}
