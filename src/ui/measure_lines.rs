//! Distances on lines between what they are measured from and to, such as from an edge to a hole.

use egui::{Align2, LayerId, Pos2, Rect, Stroke, Vec2};

use super::drag_label::{DragLabel, GAP};
use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH};
use super::turn_rings::Seen;
use super::{BACKDROP, shift_into, to_color, to_point};
use crate::units::LengthUnit;
use crate::viewport::measure::Measure;

/// Half as long as the marks at either end of a line, in points.
const TICK: f32 = 5.0;
/// Between two labels, in points.
const LABEL_GAP: f32 = 2.0;

/// Draws the lines and their numbers in the `room`, clear of what was there `before`, and returns the
/// space that those take up.
pub fn show(
    ctx: &egui::Context,
    Seen { camera, viewport }: Seen<'_>,
    measures: &[Measure],
    unit: LengthUnit,
    (room, before): (Rect, &[Rect]),
) -> Vec<Rect> {
    let painter = ctx.layer_painter(LayerId::background());
    let seen = measures.iter().filter_map(|measure| {
        let place = |at| {
            let pixel = camera.pixel_of(at, viewport)?;
            Some(to_point(pixel, ctx.pixels_per_point()))
        };
        let ends = [place(measure.ends[0])?, place(measure.ends[1])?];
        let out = measure
            .out
            .and_then(|[from, to]| Some([place(from)?, place(to)?]));
        Some((measure, ends, out))
    });
    let labels = seen.map(|(measure, [from, to], out)| {
        let color = to_color(measure.along.color());
        let across = (to - from).normalized().rot90() * TICK;
        let ticks = [from, to].map(|end| [end - across, end + across]);
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, color)] {
            for line in [[from, to], ticks[0], ticks[1]] {
                painter.line_segment(line, Stroke::new(width, color));
            }
        }
        let length = unit.describe(measure.length);
        let text = match measure.name {
            Some(name) => format!("{name} {length}"),
            None => length,
        };
        let beside = beside(from, to);
        let mut label = DragLabel::place(ctx, beside, Align2::LEFT_CENTER, color, text, room);
        // Seen along the way out, there is no telling which way that is.
        let out = out.filter(|[from, to]| from.distance(*to) > 1.0);
        let Some([from, to]) = out else {
            return (label, Vec2::DOWN);
        };
        let out = (to - from).normalized();
        place_past(&mut label, to, out, room);
        (label, out)
    });
    // None of the lines may go across a label.
    let labels: Vec<_> = labels.collect();
    let mut taken = before.to_vec();
    for (mut label, out) in labels {
        // Two short ones can end up in one place.
        keep_clear(&mut label, out, &taken);
        taken.push(label.show(ctx));
    }
    taken.split_off(before.len())
}

/// Puts a label further `out` than a place.
pub(super) fn place_past(label: &mut DragLabel, from: Pos2, out: Vec2, room: Rect) {
    let size = label.space.size();
    let space = Rect::from_center_size(past(from, out, size), size);
    label.space = space.translate(shift_into(room, space));
}

/// Moves a label on `out` if it is over one that is there already.
pub(super) fn keep_clear(label: &mut DragLabel, out: Vec2, taken: &[Rect]) {
    if let Some(other) = taken.iter().find(|other| other.intersects(label.space)) {
        label.space = label.space.translate(clear_of(*other, label.space, out));
    }
}

/// Half way along a line, a little towards its start, where the label is clear of the hole.
fn beside(from: Pos2, to: Pos2) -> Pos2 {
    from.lerp(to, 0.4)
}

/// Where the middle of a label of this size goes to be all further `out` than a place.
fn past(from: Pos2, out: Vec2, size: Vec2) -> Pos2 {
    from + out * (GAP + out.abs().dot(size / 2.0))
}

/// How far `out` a label has to move to no longer be over another.
fn clear_of(other: Rect, label: Rect, out: Vec2) -> Vec2 {
    let room = (other.size() + label.size()) / 2.0 + Vec2::splat(LABEL_GAP);
    let from = label.center() - other.center();
    let until = |room: f32, from: f32, out: f32| (room - from * out.signum()) / out.abs();
    let sideways = until(room.x, from.x, out.x);
    let upright = until(room.y, from.y, out.y);
    out * sideways.min(upright)
}

#[cfg(test)]
mod tests {
    use egui::pos2;

    use super::*;

    #[test]
    fn labels_are_past_the_outermost_line_and_beside_each_other() {
        let size = Vec2::new(50.0, 20.0);
        let from = pos2(100.0, 100.0);
        for out in [Vec2::X, Vec2::Y, -Vec2::Y, Vec2::new(0.6, -0.8)] {
            let first = Rect::from_center_size(past(from, out, size), size);
            for corner in [first.left_top(), first.right_top(), first.left_bottom()] {
                assert!((corner - from).dot(out) >= 0.0, "{out} {first}");
            }
            let second = first.translate(clear_of(first, first, out));
            assert!(!second.intersects(first), "{out} {second}");
            assert!((second.center() - first.center()).dot(out) > 0.0);
        }
    }
}
