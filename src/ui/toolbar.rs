//! Toolbar along the bottom, for the tools and switches used while working.

use egui::{Align2, Rect, Vec2};

use super::{BACKDROP, MARGIN};

pub fn toolbar_id() -> egui::Id {
    egui::Id::unique("toolbar")
}

/// Draws the toolbar, applies any changes made with it, and returns the space it takes up.
pub fn show(ctx: &egui::Context, floor_locked: &mut bool) -> Rect {
    egui::Area::new(toolbar_id())
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(8)
                .inner_margin(10)
                .show(ui, |ui| {
                    ui.horizontal(|ui| ui.checkbox(floor_locked, "Stay above floor (G)"));
                });
        })
        .response
        .rect
}
