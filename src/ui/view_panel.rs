//! Corner panel for how the scene is viewed: the floor lock and an opt-in frame-time readout.

use crate::frame_stats::FrameSummary;
use crate::viewport::axes::UNDERSIDE_COLOR;

const UNDERSIDE: egui::Color32 =
    egui::Color32::from_rgb(UNDERSIDE_COLOR[0], UNDERSIDE_COLOR[1], UNDERSIDE_COLOR[2]);

/// How the camera stands relative to the floor.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FloorView {
    pub locked: bool,
    pub beneath: bool,
}

pub fn view_panel_id() -> egui::Id {
    egui::Id::unique("view panel")
}

#[derive(Default)]
pub struct ViewPanel {
    /// While on, the viewport redraws continuously so the figures stay live.
    pub show_stats: bool,
}

impl ViewPanel {
    /// Draws the panel and returns whether the floor should now be locked.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        summary: Option<FrameSummary>,
        floor: FloorView,
    ) -> bool {
        let mut locked = floor.locked;
        egui::Window::new("IntuitiveCAD")
            .id(view_panel_id())
            .anchor(egui::Align2::LEFT_TOP, egui::vec2(12.0, 12.0))
            .resizable(false)
            .collapsible(false)
            .show(ctx, |ui| {
                ui.checkbox(&mut locked, "Stay above floor (G)");
                // Always one line, so the panel never shifts under the pointer.
                if floor.beneath {
                    ui.colored_label(UNDERSIDE, "Below the floor");
                } else {
                    ui.weak("Above the floor");
                }
                ui.checkbox(&mut self.show_stats, "Show frame stats");
                if self.show_stats {
                    ui.monospace(readout(summary));
                }
            });
        locked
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
                ctx.fonts_mut(|fonts| fonts.has_glyphs(&font, "Measuring… 0123456789 FPS ms Δ·×")),
                "{font:?} would draw empty boxes"
            );
        }
    }
}
