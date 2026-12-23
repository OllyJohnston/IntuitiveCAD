//! Small corner panel with an opt-in frame-time readout.

use crate::frame_stats::FrameSummary;

#[derive(Default)]
pub struct StatsPanel {
    /// While on, the viewport redraws continuously so the figures stay live.
    pub show_stats: bool,
}

impl StatsPanel {
    pub fn show(&mut self, ctx: &egui::Context, summary: Option<FrameSummary>) {
        egui::Window::new("IntuitiveCAD")
            .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 12.0))
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.checkbox(&mut self.show_stats, "Show frame stats");
                if self.show_stats {
                    ui.monospace(readout(summary));
                }
            });
    }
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
                ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "Measuring… 0123456789 FPS ms Δ")),
                "{font:?} would draw empty boxes"
            );
        }
    }
}
