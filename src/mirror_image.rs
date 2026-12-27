//! What is shown of a mirror image until it is made.

use glam::{DVec3, Vec3};

use crate::viewport::axes::Axis;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;
use crate::viewport::mirror::Mirror;
use crate::viewport::picking::Ray;
use crate::viewport::renderer::GpuMesh;

/// How far the mirror goes on past the body on every side, as a share of how large that is.
const MARGIN: f64 = 0.08;
const GLASS_COLOR: Vec3 = Vec3::new(0.62, 0.8, 1.0);

/// The image of a body in a mirror that goes right through the middle of it, to be shown wherever it
/// will be.
pub struct MirrorImage {
    pub mesh: Mesh,
    pub contact: FloorContact,
    pub upload: GpuMesh,
    pub glass: Glass,
    pub glass_upload: GpuMesh,
}

impl MirrorImage {
    pub fn new(
        device: &wgpu::Device,
        axis: Axis,
        (mesh, contact): (&Mesh, &FloorContact),
    ) -> Option<Self> {
        let (mesh, contact) = Mirror { axis, by: 0.0 }.apply(mesh, contact)?;
        let glass = Glass::new(axis, contact.bounds);
        Some(Self {
            upload: GpuMesh::upload(device, &mesh),
            glass_upload: GpuMesh::upload(device, &glass.mesh()),
            glass,
            mesh,
            contact,
        })
    }
}

/// As much of a mirror as is drawn.
#[derive(Clone, Copy, Debug)]
pub struct Glass {
    axis: Axis,
    /// Its corners, one after another.
    corners: [DVec3; 4],
}

impl Glass {
    /// One through the middle of a box, and a little larger than that.
    fn new(axis: Axis, [min, max]: [DVec3; 2]) -> Self {
        let middle = min.midpoint(max)[axis as usize];
        let margin = DVec3::splat((max - min).max_element() * MARGIN);
        let [mut low, mut high] = [min - margin, max + margin];
        if min.z >= 0.0 {
            // It stands on the floor, rather than going through that.
            low.z = low.z.max(0.0);
        }
        (low[axis as usize], high[axis as usize]) = (middle, middle);
        let [across, up] = match axis {
            Axis::X => [DVec3::Y, DVec3::Z],
            Axis::Y => [DVec3::X, DVec3::Z],
            Axis::Z => [DVec3::X, DVec3::Y],
        };
        let size = high - low;
        let [across, up] = [size * across, size * up];
        Self {
            axis,
            corners: [low, low + across, low + across + up, low + up],
        }
    }

    /// Its edges, this far from where it was made.
    pub fn outline(&self, away: DVec3) -> impl Iterator<Item = [DVec3; 2]> {
        let [a, b, c, d] = self.corners.map(|corner| corner + away);
        [[a, b], [b, c], [c, d], [d, a]].into_iter()
    }

    /// How far along a ray it is, if that goes through it.
    pub fn nearest_to(&self, ray: Ray, away: DVec3) -> Option<f64> {
        let [low, _, high, _] = self.corners.map(|corner| corner + away);
        let along = self.axis.direction();
        let distance = (low - ray.origin).dot(along) / ray.direction.dot(along);
        let at = ray.at(distance);
        let is_on = Axis::ALL.into_iter().all(|axis| {
            let axis = axis as usize;
            axis == self.axis as usize || (low[axis]..=high[axis]).contains(&at[axis])
        });
        (distance.is_finite() && distance > 0.0 && is_on).then_some(distance)
    }

    /// Two faces, so that it is there from both sides.
    fn mesh(&self) -> Mesh {
        let mut mesh = Mesh::default();
        let corners = self.corners.map(|corner| corner.as_vec3());
        mesh.push_face(&corners, GLASS_COLOR);
        let [a, b, c, d] = corners;
        mesh.push_face(&[d, c, b, a], GLASS_COLOR);
        mesh
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SIDE: [DVec3; 2] = [DVec3::ZERO, DVec3::new(18.0, 300.0, 700.0)];

    #[test]
    fn a_mirror_goes_through_the_middle_and_stands_on_the_floor() {
        let glass = Glass::new(Axis::X, SIDE);
        let edges: Vec<_> = glass.outline(DVec3::X * 100.0).collect();
        assert_eq!(edges.len(), 4);
        for corner in edges.iter().flatten() {
            assert_eq!(corner.x, 109.0);
            assert!(corner.z == 0.0 || corner.z > 700.0, "{corner}");
            assert!(!(0.0..=300.0).contains(&corner.y), "{corner}");
        }
        let sunk = SIDE.map(|corner| corner - DVec3::Z * 50.0);
        let lowest = Glass::new(Axis::Y, sunk).corners[0].z;
        assert!(lowest < -50.0, "it goes past the body everywhere: {lowest}");
        assert_eq!(glass.mesh().triangles().count(), 4);
    }

    #[test]
    fn a_mirror_is_hit_only_within_its_edges_and_from_either_side() {
        let glass = Glass::new(Axis::X, SIDE);
        let away = DVec3::X * 100.0;
        let ray = |x: f64, y: f64, way: f64| Ray {
            origin: DVec3::new(x, y, 300.0),
            direction: DVec3::X * way,
        };
        assert_eq!(glass.nearest_to(ray(0.0, 150.0, 1.0), away), Some(109.0));
        assert_eq!(glass.nearest_to(ray(200.0, 150.0, -1.0), away), Some(91.0));
        assert_eq!(glass.nearest_to(ray(200.0, 150.0, 1.0), away), None);
        assert_eq!(glass.nearest_to(ray(0.0, 400.0, 1.0), away), None);
        let beside = Ray {
            direction: DVec3::Y,
            ..ray(0.0, 0.0, 1.0)
        };
        assert_eq!(glass.nearest_to(beside, away), None);
    }
}
