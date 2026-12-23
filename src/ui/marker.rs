//! Marks the point on the sheet that the pointer is over.

use egui::{Color32, LayerId, Pos2, Stroke};
use glam::{DVec2, DVec3};

use super::to_color;
use crate::viewport::camera::Camera;
use crate::viewport::guides::MARKER_COLOR;

const RADIUS: f32 = 5.5;
const DOT_RADIUS: f32 = 2.0;
const RING_WIDTH: f32 = 2.0;

/// Draws a ring around `point` beneath the panels. `viewport` is in pixels.
pub fn show(ctx: &egui::Context, camera: &Camera, viewport: DVec2, point: DVec3) {
    let Some(pixel) = camera.pixel_of(point, viewport) else {
        return;
    };
    let [x, y] = pixel.as_vec2().to_array();
    let at = Pos2::new(x, y) / ctx.pixels_per_point();
    let painter = ctx.layer_painter(LayerId::background());
    painter.circle_stroke(at, RADIUS, Stroke::new(RING_WIDTH, to_color(MARKER_COLOR)));
    painter.circle_filled(at, DOT_RADIUS, Color32::WHITE);
}

#[cfg(test)]
mod tests {
    use egui::{RawInput, Shape};

    use super::*;

    #[test]
    fn the_ring_is_centred_on_the_point_at_any_scale() {
        let camera = Camera::close_up();
        let viewport = DVec2::new(1280.0, 800.0);
        let point = DVec3::new(20.0, -45.0, 0.0);
        let expected = camera.pixel_of(point, viewport).unwrap().as_vec2();
        for scale in [1.0, 1.5] {
            let ctx = egui::Context::default();
            ctx.set_pixels_per_point(scale);
            for frame in 0..2 {
                let mut output = ctx.run_pass(RawInput::default(), |ctx| {
                    show(ctx, &camera, viewport, point);
                });
                output.textures_delta.clear();
                let centers: Vec<_> = output
                    .shapes
                    .iter()
                    .filter_map(|clipped| match &clipped.shape {
                        Shape::Circle(circle) => Some(circle.center * scale),
                        _ => None,
                    })
                    .collect();
                // The scale only applies from the second frame.
                if frame == 1 {
                    assert_eq!(centers.len(), 2);
                    for center in centers {
                        assert!((center.x - expected.x).hypot(center.y - expected.y) < 0.01);
                    }
                }
            }
        }
    }
}
