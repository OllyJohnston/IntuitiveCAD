//! The label that says what has come of a drag so far, beside whatever is dragged.

use egui::{Align2, Color32, FontId, LayerId, Pos2, Rect, Stroke, StrokeKind, Vec2};

use super::BACKDROP;

const TEXT_SIZE: f32 = 13.0;
const TEXT_PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Between a label and what it is about.
pub const GAP: f32 = 12.0;

/// Draws a label to the right of a point, or to its left for [`Align2::RIGHT_CENTER`], and returns
/// the space it takes up inside `room`.
pub fn show(
    ctx: &egui::Context,
    beside: Pos2,
    side: Align2,
    color: Color32,
    text: String,
    room: Rect,
) -> Rect {
    let painter = ctx.layer_painter(LayerId::background());
    let font = FontId::proportional(TEXT_SIZE);
    let text = painter.layout_no_wrap(text, font, Color32::WHITE);
    let size = text.size() + 2.0 * TEXT_PADDING;
    let away = if side == Align2::RIGHT_CENTER {
        -GAP
    } else {
        GAP
    };
    let label = side.anchor_size(beside + Vec2::new(away, 0.0), size);
    let label = label.translate(super::shift_into(room, label));
    let edge = Stroke::new(1.0, color);
    painter.rect(label, 4, BACKDROP, edge, StrokeKind::Inside);
    painter.galley(label.min + TEXT_PADDING, text, Color32::WHITE);
    label
}
