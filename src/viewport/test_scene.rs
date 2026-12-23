//! Placeholder scene until kernel solids replace it in Phase 3.

use glam::Vec3;

use super::mesh::Mesh;

const BLOCK_COLOR: Vec3 = Vec3::new(0.38, 0.40, 0.44);

/// One body on the floor, and three blocks around it that are not quite.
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
    ]
}

/// Two interpenetrating boxes, so correct depth testing is visible at a glance.
fn overlapping_boxes() -> Mesh {
    let mut mesh = Mesh::default();
    mesh.push_box(
        Vec3::new(-25.0, -25.0, 0.0),
        Vec3::new(25.0, 25.0, 30.0),
        Vec3::new(0.33, 0.42, 0.55),
    );
    mesh.push_box(
        Vec3::new(-10.0, -40.0, 10.0),
        Vec3::new(10.0, 40.0, 50.0),
        Vec3::new(0.80, 0.32, 0.08),
    );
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
        let expected = [0.0, 0.02, 15.0, -0.5];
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
