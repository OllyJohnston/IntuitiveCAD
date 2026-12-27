//! A dashed outline of what is about to be cut away, which shows through everything: nearly all of it
//! is inside of something.

use egui::{LayerId, Shape, Stroke};
use glam::{DVec2, DVec3};

use super::{to_color, to_point};
use crate::viewport::camera::Camera;
use crate::viewport::guides::OVERHANG_COLOR;

const WIDTH: f32 = 1.25;
const DASH: f32 = 5.0;
const GAP: f32 = 3.5;

pub fn show<'a>(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    lines: impl IntoIterator<Item = &'a [DVec3; 2]>,
) {
    let painter = ctx.layer_painter(LayerId::background());
    let stroke = Stroke::new(WIDTH, to_color(OVERHANG_COLOR));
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
