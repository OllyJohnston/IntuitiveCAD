//! Placeholder scene for Chunk 1.1. The camera (Chunk 1.2) and kernel solids (Phase 3) replace it.

use glam::camera::rh::proj::directx;
use glam::camera::rh::view::look_at_mat4;
use glam::{Mat4, Vec3};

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

const EYE: Vec3 = Vec3::new(95.0, -125.0, 95.0);
const TARGET: Vec3 = Vec3::new(0.0, 0.0, 20.0);
const VERTICAL_FOV: f32 = 45.0_f32.to_radians();
const NEAR_PLANE_MM: f32 = 0.1;

/// Fixed Z-up view. Reversed-Z spreads depth precision evenly from 0.1 mm to infinity.
pub fn view_projection(aspect_ratio: f32) -> Mat4 {
    directx::perspective_infinite_reverse(VERTICAL_FOV, aspect_ratio, NEAR_PLANE_MM)
        * look_at_mat4(EYE, TARGET, Vec3::Z)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn whole_scene_is_in_view_at_common_aspect_ratios() {
        for aspect_ratio in [4.0 / 3.0, 16.0 / 9.0, 32.0 / 9.0] {
            let transform = view_projection(aspect_ratio);
            for vertex in mesh().vertices {
                let ndc = transform.project_point3(vertex.position);
                assert!(
                    ndc.x.abs() < 1.0 && ndc.y.abs() < 1.0,
                    "{ndc} at {aspect_ratio}"
                );
                assert!((0.0..=1.0).contains(&ndc.z), "{ndc} at {aspect_ratio}");
            }
        }
    }

    #[test]
    fn nearer_points_have_greater_depth() {
        let transform = view_projection(1.0);
        let near = transform.project_point3(EYE * 0.5).z;
        let far = transform.project_point3(EYE * -0.5).z;
        assert!(near > far, "reversed-Z expects near {near} > far {far}");
    }
}
