//! Draws the point that a body is moved by, and those on others that it can go to.

use egui::{Color32, LayerId, Painter, Pos2, Stroke};
use glam::DVec3;

use super::turn_rings::Seen;
use crate::viewport::landmarks::Landmark;

const RADIUS: f32 = 3.0;
const LIT_RADIUS: f32 = 5.0;
const DARK: Color32 = Color32::from_black_alpha(200);

/// Draws a small dot on each of these.
pub fn show(ctx: &egui::Context, seen: Seen<'_>, dots: impl IntoIterator<Item = Landmark>) {
    let painter = painter(ctx);
    for dot in dots {
        if let Some(at) = seen.place(dot.at, ctx.pixels_per_point()) {
            draw(&painter, at, RADIUS);
        }
    }
}

/// Draws the one that a body is moved by, which stands out.
pub fn show_lit(ctx: &egui::Context, seen: Seen<'_>, at: DVec3) {
    if let Some(at) = seen.place(at, ctx.pixels_per_point()) {
        draw(&painter(ctx), at, LIT_RADIUS);
    }
}

fn painter(ctx: &egui::Context) -> Painter {
    ctx.layer_painter(LayerId::background())
}

fn draw(painter: &Painter, at: Pos2, radius: f32) {
    painter.circle(at, radius, Color32::WHITE, Stroke::new(1.5, DARK));
}
