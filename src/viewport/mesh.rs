//! Triangle meshes in the layout the GPU consumes.

use bytemuck::{Pod, Zeroable};
use glam::Vec3;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    /// Linear RGB surface colour.
    pub color: Vec3,
}

impl Vertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3];

    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Self::ATTRIBUTES,
    };
}

/// An indexed triangle list with counter-clockwise front faces.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
}

impl Mesh {
    /// Adds a flat rectangle given its corners in counter-clockwise order seen from the front.
    pub fn push_quad(&mut self, corners: [Vec3; 4], color: Vec3) {
        let first = self.vertices.len() as u32;
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize();
        self.vertices.extend(corners.map(|position| Vertex {
            position,
            normal,
            color,
        }));
        self.indices
            .extend([0, 1, 2, 0, 2, 3].map(|offset| first + offset));
    }

    /// Adds an axis-aligned box spanning `min` to `max`.
    pub fn push_box(&mut self, min: Vec3, max: Vec3, color: Vec3) {
        let corner = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let (o, i) = (false, true);
        let faces = [
            [
                corner(i, o, o),
                corner(i, i, o),
                corner(i, i, i),
                corner(i, o, i),
            ],
            [
                corner(o, i, o),
                corner(o, o, o),
                corner(o, o, i),
                corner(o, i, i),
            ],
            [
                corner(i, i, o),
                corner(o, i, o),
                corner(o, i, i),
                corner(i, i, i),
            ],
            [
                corner(o, o, o),
                corner(i, o, o),
                corner(i, o, i),
                corner(o, o, i),
            ],
            [
                corner(o, o, i),
                corner(i, o, i),
                corner(i, i, i),
                corner(o, i, i),
            ],
            [
                corner(o, i, o),
                corner(i, i, o),
                corner(i, o, o),
                corner(o, o, o),
            ],
        ];
        for face in faces {
            self.push_quad(face, color);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn box_faces_all_point_outwards() {
        let (min, max) = (Vec3::new(-1.0, 2.0, 0.0), Vec3::new(5.0, 9.0, 3.0));
        let mut mesh = Mesh::default();
        mesh.push_box(min, max, Vec3::ONE);

        assert_eq!(mesh.indices.len(), 36);
        let center = (min + max) / 2.0;
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let winding_normal = (b.position - a.position).cross(c.position - a.position);
            assert!(winding_normal.dot(a.position - center) > 0.0);
            assert!(winding_normal.normalize().abs_diff_eq(a.normal, 1e-6));
        }
    }

    #[test]
    fn box_spans_exactly_its_corners() {
        let (min, max) = (Vec3::ZERO, Vec3::new(50.0, 40.0, 30.0));
        let mut mesh = Mesh::default();
        mesh.push_box(min, max, Vec3::ONE);
        let positions = || mesh.vertices.iter().map(|v| v.position);
        assert_eq!(positions().reduce(Vec3::min), Some(min));
        assert_eq!(positions().reduce(Vec3::max), Some(max));
    }
}
