//! The pointer over the sheet, and the point it snaps to.
//!
//! The ring is the system's own pointer rather than a drawing. A drawing only moves once a frame is
//! finished, so it would always trail behind the hand.

use egui::{Color32, CustomCursorImage, LayerId, Pos2, Stroke};
use glam::{DVec2, DVec3};

use super::to_color;
use crate::viewport::camera::Camera;
use crate::viewport::guides::MARKER_COLOR;

/// To the middle of the ring's line, in points.
const RING_RADIUS: f32 = 5.5;
const RING_WIDTH: f32 = 2.0;
const DOT_RADIUS: f32 = 1.75;
/// A dark edge, so that the ring shows up on pale bodies too.
const EDGE_WIDTH: f32 = 1.0;
const EDGE_OPACITY: f32 = 0.6;
const SNAP_DOT_RADIUS: f32 = 3.5;
/// The ring's own dot stands for the snapped point while they are closer than this, in points.
const APART: f32 = 4.0;

#[derive(Default)]
pub struct Marker {
    /// The ring, and how many pixels to a point it was made for. Kept so that the system is only
    /// given it once.
    ring: Option<(f32, CustomCursorImage)>,
}

impl Marker {
    /// Turns the pointer into a ring and shows where it snaps to. `cursor` and `viewport` are in
    /// pixels.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        camera: &Camera,
        viewport: DVec2,
        cursor: DVec2,
        point: DVec3,
    ) {
        let scale = ctx.pixels_per_point();
        let ring = self.ring.take().filter(|(made_for, _)| *made_for == scale);
        let (_, image) = self
            .ring
            .insert(ring.unwrap_or_else(|| (scale, ring_image(scale))));
        ctx.set_cursor_image(Some(image.clone()));

        let Some(pixel) = camera.pixel_of(point, viewport) else {
            return;
        };
        if pixel.distance(cursor) as f32 > APART * scale {
            let [x, y] = pixel.as_vec2().to_array();
            ctx.layer_painter(LayerId::background()).circle(
                Pos2::new(x, y) / scale,
                SNAP_DOT_RADIUS,
                to_color(MARKER_COLOR),
                Stroke::new(EDGE_WIDTH, Color32::BLACK),
            );
        }
    }
}

/// A picture of the ring that points with its middle.
fn ring_image(scale: f32) -> CustomCursorImage {
    let outermost = (RING_RADIUS + RING_WIDTH / 2.0 + EDGE_WIDTH) * scale;
    let middle = (outermost + 0.5).ceil() as u16;
    let size = 2 * middle + 1;
    let rgba: Vec<u8> = (0..size)
        .flat_map(|y| (0..size).map(move |x| (x, y)))
        .flat_map(|(x, y)| {
            let [x, y] = [x, y].map(|along| f32::from(along) - f32::from(middle));
            ring_pixel(x.hypot(y), scale)
        })
        .collect();
    CustomCursorImage {
        rgba: rgba.into(),
        size: [size; 2],
        hotspot: [middle; 2],
    }
}

/// The colour and opacity of the ring at a distance from its middle, in pixels.
fn ring_pixel(distance: f32, scale: f32) -> [u8; 4] {
    // How much of a pixel lies within a shape, given how far inside its outline the middle is.
    let cover = |inside: f32| (inside + 0.5).clamp(0.0, 1.0);
    let ring = |width: f32| cover((width / 2.0 - (distance / scale - RING_RADIUS).abs()) * scale);
    let dot = |radius: f32| cover((radius - distance / scale) * scale);
    let lit = ring(RING_WIDTH).max(dot(DOT_RADIUS));
    let edge = EDGE_OPACITY * ring(RING_WIDTH + 2.0 * EDGE_WIDTH).max(dot(DOT_RADIUS + EDGE_WIDTH));
    let opacity = lit + edge * (1.0 - lit);
    let color = if distance < RING_RADIUS * scale / 2.0 {
        [255; 3]
    } else {
        MARKER_COLOR
    };
    // The edge is black, so it only dims the colour.
    let share = if opacity > 0.0 { lit / opacity } else { 0.0 };
    let [r, g, b] = color.map(|channel| (f32::from(channel) * share).round() as u8);
    [r, g, b, (opacity * 255.0).round() as u8]
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use egui::epaint::CircleShape;
    use egui::{RawInput, Shape};
    use winit::window::CustomCursor;

    use super::*;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    /// What is asked of the system pointer, and what is drawn, with the pointer `offset` pixels
    /// from the point it snaps to.
    fn shown(
        marker: &mut Marker,
        offset: DVec2,
        scale: f32,
    ) -> (Option<CustomCursorImage>, Vec<CircleShape>, Pos2) {
        let camera = Camera::close_up();
        let point = DVec3::new(20.0, -45.0, 0.0);
        let pixel = camera.pixel_of(point, VIEWPORT).unwrap();
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        // The scale only applies from the second frame.
        let mut last = None;
        for _ in 0..2 {
            let mut output = ctx.run_pass(RawInput::default(), |ctx| {
                marker.show(ctx, &camera, VIEWPORT, pixel + offset, point);
            });
            output.textures_delta.clear();
            let circles = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Circle(circle) => Some(circle),
                    _ => None,
                });
            last = Some((output.platform_output.cursor_image, circles.collect()));
        }
        let (image, circles) = last.unwrap();
        let [x, y] = pixel.as_vec2().to_array();
        (image, circles, Pos2::new(x, y) / scale)
    }

    fn pixel(image: &CustomCursorImage, x: u16, y: u16) -> [u8; 4] {
        let start = (usize::from(y) * usize::from(image.size[0]) + usize::from(x)) * 4;
        image.rgba[start..start + 4].try_into().unwrap()
    }

    #[test]
    fn the_ring_is_the_system_pointer_and_nothing_is_drawn_after_it() {
        for scale in [1.0, 1.5] {
            let (image, circles, _) = shown(&mut Marker::default(), DVec2::new(2.0, -1.0), scale);
            assert!(image.is_some());
            assert!(circles.is_empty(), "{circles:?}");
        }
    }

    #[test]
    fn a_snapped_point_away_from_the_pointer_gets_a_dot_of_its_own() {
        for scale in [1.0, 1.5] {
            let (image, circles, expected) =
                shown(&mut Marker::default(), DVec2::new(20.0, 9.0), scale);
            assert!(image.is_some());
            assert_eq!(circles.len(), 1);
            assert!(circles[0].center.distance(expected) < 0.01);
        }
    }

    #[test]
    fn the_system_is_given_the_ring_again_only_when_the_scale_changes() {
        let mut marker = Marker::default();
        let mut ring = |scale| shown(&mut marker, DVec2::ZERO, scale).0.unwrap();
        let (first, second) = (ring(1.0), ring(1.0));
        assert!(Arc::ptr_eq(&first.rgba, &second.rgba));
        let larger = ring(2.0);
        assert!(larger.size[0] > first.size[0] * 3 / 2);
    }

    #[test]
    fn the_ring_points_with_the_dot_in_its_middle() {
        for scale in [1.0, 1.25, 1.5, 2.0, 3.0] {
            let image = ring_image(scale);
            let [width, height] = image.size;
            assert_eq!(
                image.rgba.len(),
                usize::from(width) * usize::from(height) * 4
            );
            let [x, y] = image.hotspot;
            assert_eq!([width, height], [2 * x + 1, 2 * y + 1]);
            let accepted = CustomCursor::from_rgba(image.rgba.to_vec(), width, height, x, y);
            assert!(accepted.is_ok(), "{accepted:?}");
            assert_eq!(pixel(&image, x, y), [255; 4]);
            assert_eq!(pixel(&image, 0, 0)[3], 0, "corners are clear");
            let edge = pixel(&image, x, 0)[3];
            assert!(edge < 60, "cut off at the edge: {edge}");
            let on_ring = pixel(&image, x + (RING_RADIUS * scale).round() as u16, y);
            let [r, g, b] = MARKER_COLOR;
            let expected = [r, g, b, 255];
            for (shown, wanted) in on_ring.into_iter().zip(expected) {
                assert!(shown.abs_diff(wanted) < 40, "{scale}: {on_ring:?}");
            }
        }
    }
}
