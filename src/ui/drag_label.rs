//! The label that says what has come of a drag so far, beside whatever is dragged.

use std::sync::Arc;

use egui::{
    Align2, Color32, FontId, Galley, LayerId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2,
};

use super::BACKDROP;

const TEXT_SIZE: f32 = 13.0;
const TEXT_PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Between a label and what it is about.
pub const GAP: f32 = 12.0;

/// Worked out before other labels are placed, so that they can keep clear of it.
pub struct DragLabel {
    /// The space it takes up.
    pub space: Rect,
    color: Color32,
    text: Arc<Galley>,
}

impl DragLabel {
    /// Puts a label to the right of a point, or to its left for [`Align2::RIGHT_CENTER`], but inside
    /// `room`.
    pub fn place(
        ctx: &egui::Context,
        beside: Pos2,
        side: Align2,
        color: Color32,
        text: String,
        room: Rect,
    ) -> Self {
        let font = FontId::proportional(TEXT_SIZE);
        let text = painter(ctx).layout_no_wrap(text, font, Color32::WHITE);
        let size = text.size() + 2.0 * TEXT_PADDING;
        let away = if side == Align2::RIGHT_CENTER {
            -GAP
        } else {
            GAP
        };
        let space = side.anchor_size(beside + Vec2::new(away, 0.0), size);
        let space = space.translate(super::shift_into(room, space));
        Self { space, color, text }
    }

    /// Draws it, and returns the space it takes up.
    pub fn show(self, ctx: &egui::Context) -> Rect {
        let painter = painter(ctx);
        let edge = Stroke::new(1.0, self.color);
        painter.rect(self.space, 4, BACKDROP, edge, StrokeKind::Inside);
        painter.galley(self.space.min + TEXT_PADDING, self.text, Color32::WHITE);
        self.space
    }
}

fn painter(ctx: &egui::Context) -> Painter {
    ctx.layer_painter(LayerId::background())
}
