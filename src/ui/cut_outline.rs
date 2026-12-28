//! Dashed outlines of what is about to be cut away or added, which show through everything: nearly all of it is
//! inside of something.

use egui::{Color32, LayerId, Shape, Stroke};
use glam::{DVec2, DVec3};

use super::join_marks::green;
use super::{to_color, to_point};
use crate::digging::Outline;
use crate::viewport::camera::Camera;
use crate::viewport::guides::OVERHANG_COLOR;

/// What is further in than the opening of a hole, or further out than the foot of what stands out.
const INSIDE_COLOR: Color32 = Color32::from_rgb(70, 190, 255);
/// The box around something with round ends, which is not there itself.
const AROUND_COLOR: Color32 = Color32::from_rgba_premultiplied(90, 90, 90, 90);
const WIDTH: f32 = 1.25;
const DASH: f32 = 5.0;
const GAP: f32 = 3.5;

/// Shows holes, with where they open in another colour than what is further in. Where something stands
/// out it is green instead, as it is wherever two things meet.
pub fn show_holes(ctx: &egui::Context, camera: &Camera, viewport: DVec2, holes: &Outline) {
    show_in(ctx, camera, viewport, &holes.around, AROUND_COLOR);
    show_in(ctx, camera, viewport, &holes.inside, INSIDE_COLOR);
    show_in(ctx, camera, viewport, &holes.foot, green());
    show(ctx, camera, viewport, &holes.opening);
}

pub fn show<'a>(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    lines: impl IntoIterator<Item = &'a [DVec3; 2]>,
) {
    show_in(ctx, camera, viewport, lines, to_color(OVERHANG_COLOR));
}

fn show_in<'a>(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    lines: impl IntoIterator<Item = &'a [DVec3; 2]>,
    color: Color32,
) {
    let painter = ctx.layer_painter(LayerId::background());
    let stroke = Stroke::new(WIDTH, color);
    for path in joined(lines) {
        let points = path.iter().map(|&point| camera.pixel_of(point, viewport));
        let points: Vec<_> = points.collect();
        // Behind the camera nothing has a place on screen.
        for seen in points.split(Option::is_none) {
            let seen = seen.iter().flatten();
            let seen: Vec<_> = seen
                .map(|&pixel| to_point(pixel, ctx.pixels_per_point()))
                .collect();
            painter.extend(Shape::dashed_line(&seen, stroke, DASH, GAP));
        }
    }
}

/// Lines that go on from one another as one, so that the dashes round a curve are even.
fn joined<'a>(lines: impl IntoIterator<Item = &'a [DVec3; 2]>) -> Vec<Vec<DVec3>> {
    let mut paths: Vec<Vec<DVec3>> = Vec::new();
    for &[from, to] in lines {
        match paths.last_mut().filter(|path| path.last() == Some(&from)) {
            Some(path) => path.push(to),
            None => paths.push(vec![from, to]),
        }
    }
    paths
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_curve_is_one_line_and_what_is_apart_is_not() {
        let [a, b, c, d] = [0.0, 1.0, 2.0, 3.0].map(DVec3::splat);
        let lines = [[a, b], [b, c], [a, d], [c, d]];
        assert_eq!(joined(&lines), [vec![a, b, c], vec![a, d], vec![c, d]]);
    }
}
