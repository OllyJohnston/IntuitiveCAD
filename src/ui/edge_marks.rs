//! The dot to round or bevel edges by.

use egui::{Align2, Color32, LayerId, Pos2, Rect, Stroke, Vec2};
use glam::DVec3;

use super::drag_label::DragLabel;
use super::to_color;
use super::turn_rings::Seen;
use crate::units::LengthUnit;
use crate::viewport::blends::Blend;
use crate::viewport::guides::MARKER_COLOR;

const RADIUS: f32 = 6.0;
const LIT_RADIUS: f32 = 8.0;
/// What to leave free around it, in points.
const ROOM: f32 = 24.0;
const DARK: Color32 = Color32::from_black_alpha(200);

/// The space around the dot, for labels to keep clear of.
pub fn space(at: Pos2) -> Rect {
    Rect::from_center_size(at, Vec2::splat(ROOM))
}

/// Draws the dot, standing out if the pointer is on it.
pub fn show(ctx: &egui::Context, seen: Seen<'_>, dot: DVec3, is_lit: bool) {
    if let Some(at) = seen.place(dot, ctx.pixels_per_point()) {
        let painter = ctx.layer_painter(LayerId::background());
        let radius = if is_lit { LIT_RADIUS } else { RADIUS };
        painter.circle(at, radius, to_color(MARKER_COLOR), Stroke::new(1.5, DARK));
    }
}

/// Says beside the dot being dragged how large the size is by now.
pub fn label(
    ctx: &egui::Context,
    beside: Pos2,
    (blend, size): (Blend, f64),
    unit: LengthUnit,
    room: Rect,
) -> DragLabel {
    let text = format!("{} {}", blend.name(), unit.describe(size));
    let color = to_color(MARKER_COLOR);
    DragLabel::place(ctx, beside, Align2::LEFT_CENTER, color, text, room)
}
