//! Marks the room that a shape and what is in its way would both take up. That shows through
//! everything, as much of it is inside of something.

use egui::epaint::{Mesh as Fill, Vertex, WHITE_UV};
use egui::{Color32, LayerId, Shape, Stroke};
use glam::DVec3;

use super::turn_rings::Seen;
use super::{to_color, to_point};
use crate::kernel::protocol::Clash;
use crate::viewport::guides::OVERHANG_COLOR;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::Part;

const WIDTH: f32 = 1.5;
/// Light enough for what is there to be seen through it.
const TINT: f32 = 0.3;

pub fn show(ctx: &egui::Context, seen: Seen<'_>, clashes: &[Clash]) {
    let red = to_color(OVERHANG_COLOR);
    let painter = ctx.layer_painter(LayerId::background());
    let place = |at: DVec3| {
        let pixel = seen.camera.pixel_of(at, seen.viewport)?;
        Some(to_point(pixel, ctx.pixels_per_point()))
    };
    for mesh in clashes.iter().flat_map(|clash| &clash.shared) {
        let mut fill = Fill::default();
        for corners in facing(mesh, |at| seen.camera.sight_to(at)) {
            let [Some(a), Some(b), Some(c)] = corners.map(place) else {
                continue;
            };
            let first = fill.vertices.len() as u32;
            fill.vertices.extend([a, b, c].map(|pos| Vertex {
                pos,
                uv: WHITE_UV,
                color: tint(red),
            }));
            fill.add_triangle(first, first + 1, first + 2);
        }
        painter.add(Shape::mesh(fill));
        for ends in mesh.pieces_of(Part::Whole) {
            if let [Some(from), Some(to)] = ends.map(place) {
                painter.line_segment([from, to], Stroke::new(WIDTH, red));
            }
        }
    }
}

fn tint(color: Color32) -> Color32 {
    color.gamma_multiply(TINT)
}

/// The triangles that a viewer sees the outside of. With those at the back it would be twice as dark.
fn facing(mesh: &Mesh, sight_to: impl Fn(DVec3) -> DVec3) -> impl Iterator<Item = [DVec3; 3]> {
    let corners = mesh.triangles();
    corners.filter(move |[a, b, c]| (b - a).cross(c - a).dot(sight_to(*a)) < 0.0)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn only_the_sides_towards_the_viewer_are_filled() {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::splat(10.0), Vec3::ONE);
        for (eye, sides) in [
            (DVec3::new(5.0, 5.0, 50.0), 1),
            (DVec3::new(50.0, 5.0, 50.0), 2),
            (DVec3::splat(50.0), 3),
        ] {
            assert_eq!(facing(&mesh, |at| at - eye).count(), 2 * sides);
        }
    }
}
