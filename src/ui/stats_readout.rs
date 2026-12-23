//! Corner readout of how quickly frames are being drawn.

use egui::{Align2, Rect, Vec2};

use super::{BACKDROP, MARGIN};
use crate::frame_stats::FrameSummary;

/// Returns the space it takes up.
pub fn show(ctx: &egui::Context, summary: Option<FrameSummary>) -> Rect {
    let shown = egui::Area::new(egui::Id::unique("frame stats"))
        .anchor(Align2::LEFT_TOP, Vec2::splat(MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(8)
                .inner_margin(8)
                .show(ui, |ui| {
                    let text = egui::RichText::new(readout(summary)).monospace();
                    ui.add(egui::Label::new(text).extend());
                });
        });
    shown.response.rect
}

fn readout(summary: Option<FrameSummary>) -> String {
    let Some(summary) = summary else {
        return "Measuring…".to_owned();
    };
    let milliseconds = |duration: std::time::Duration| duration.as_secs_f64() * 1000.0;
    format!(
        "{:>6.1} FPS\n{:>6.2} ms mean\n{:>6.2} ms worst",
        summary.fps,
        milliseconds(summary.mean),
        milliseconds(summary.worst),
    )
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn readout_shows_fps_and_frame_times() {
        let summary = FrameSummary {
            fps: 144.0,
            mean: Duration::from_micros(6_940),
            worst: Duration::from_micros(7_500),
        };
        assert_eq!(
            readout(Some(summary)),
            " 144.0 FPS\n  6.94 ms mean\n  7.50 ms worst"
        );
        assert_eq!(readout(None), "Measuring…");
    }

    #[test]
    fn every_figure_keeps_to_its_own_line() {
        let ctx = egui::Context::default();
        let summary = FrameSummary {
            fps: 57.6,
            mean: Duration::from_micros(17_360),
            worst: Duration::from_micros(100_500),
        };
        let mut rows = 0;
        // The panel starts out only as wide as the words shown before the first figures.
        for summary in [None, None, Some(summary), Some(summary)] {
            let mut output = ctx.run_pass(Default::default(), |ctx| {
                show(ctx, summary);
            });
            output.textures_delta.clear();
            for clipped in output.shapes {
                if let egui::Shape::Text(text) = clipped.shape {
                    rows = text.galley.rows.len();
                }
            }
        }
        assert_eq!(rows, 3);
    }

    #[test]
    fn every_character_shown_has_a_glyph() {
        let ctx = egui::Context::default();
        ctx.run_pass(Default::default(), |_| {})
            .textures_delta
            .clear();
        for font in [
            egui::FontId::proportional(14.0),
            egui::FontId::monospace(14.0),
        ] {
            assert!(
                ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "Measuring… 0123456789 FPS ms Δ·/")),
                "{font:?} would draw empty boxes"
            );
        }
    }
}
