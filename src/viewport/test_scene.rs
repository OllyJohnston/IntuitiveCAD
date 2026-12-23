//! Placeholder scene until kernel solids replace it in Phase 3.

use glam::Vec3;

use super::mesh::Mesh;

/// Two interpenetrating boxes, so correct depth testing is visible at a glance.
pub fn mesh() -> Mesh {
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

    use super::super::camera::Camera;
    use super::*;

    #[test]
    fn whole_scene_is_in_the_opening_view_at_common_window_shapes() {
        for viewport in [(1024.0, 768.0), (1920.0, 1080.0), (3840.0, 1080.0)] {
            let transform = Camera::default().view_projection(DVec2::from(viewport));
            for vertex in mesh().vertices {
                let ndc = transform.project_point3(vertex.position);
                assert!(
                    ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0,
                    "{ndc} at {viewport:?}"
                );
                assert!((0.0..=1.0).contains(&ndc.z), "{ndc} at {viewport:?}");
            }
        }
    }
}
