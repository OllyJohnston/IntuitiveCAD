//! Distances on lines between what they are measured from and to, such as from an edge to a hole.

use egui::{Align2, LayerId, Pos2, Rect, Stroke, Vec2};

use super::drag_label::DragLabel;
use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH};
use super::turn_rings::Seen;
use super::{BACKDROP, to_color, to_point};
use crate::units::LengthUnit;
use crate::viewport::measure::Measure;

/// Half as long as the marks at either end of a line, in points.
const TICK: f32 = 5.0;

/// Draws the lines and their numbers, and returns the space that those take up.
pub fn show(
    ctx: &egui::Context,
    Seen { camera, viewport }: Seen<'_>,
    measures: &[Measure],
    unit: LengthUnit,
    room: Rect,
) -> Vec<Rect> {
    let painter = ctx.layer_painter(LayerId::background());
    let seen = measures.iter().filter_map(|measure| {
        let place = |at| {
            let pixel = camera.pixel_of(at, viewport)?;
            Some(to_point(pixel, ctx.pixels_per_point()))
        };
        Some((measure, [place(measure.ends[0])?, place(measure.ends[1])?]))
    });
    let labels = seen.map(|(measure, [from, to])| {
        let color = to_color(measure.along.color());
        let across = (to - from).normalized().rot90() * TICK;
        let ticks = [from, to].map(|end| [end - across, end + across]);
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, color)] {
            for line in [[from, to], ticks[0], ticks[1]] {
                painter.line_segment(line, Stroke::new(width, color));
            }
        }
        let beside = beside(from, to);
        let text = unit.describe(measure.length);
        DragLabel::place(ctx, beside, Align2::LEFT_CENTER, color, text, room)
    });
    let mut taken: Vec<Rect> = Vec::new();
    for mut label in labels {
        // Two short ones can end up in one place.
        if let Some(other) = taken.iter().find(|other| other.intersects(label.space)) {
            let down = other.bottom() - label.space.top() + 2.0;
            label.space = label.space.translate(Vec2::new(0.0, down));
        }
        taken.push(label.show(ctx));
    }
    taken
}

/// Half way along a line, a little towards its start, where the label is clear of the hole.
fn beside(from: Pos2, to: Pos2) -> Pos2 {
    from.lerp(to, 0.4)
}
