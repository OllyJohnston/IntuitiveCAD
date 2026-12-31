//! What is drawn over the view of an outline besides its shape: the sides so far and the next one, what
//! is chosen of it, and where two of its sides would cross.

use egui::{Align2, Color32, LayerId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::DVec3;

use super::drag_label::DragLabel;
use super::join_marks::green;
use super::turn_rings::Seen;
use super::{BACKDROP, measure_lines, to_color, to_point};
use crate::sketching::outlining::{Beside, Marks, NextSide};
use crate::units::{LengthUnit, corner_angle};
use crate::viewport::guides::OVERHANG_COLOR;

/// In points, like everything here.
const WIDTH: f32 = 1.5;
/// Of what cannot stay the way that it is.
const WRONG_WIDTH: f32 = 3.0;
const DASH: f32 = 5.0;
const DASH_GAP: f32 = 3.5;
/// Around where the outline began, and where two sides would cross.
const START_RADIUS: f32 = 5.0;
const MEETING_RADIUS: f32 = 8.0;
/// The mark at the end of a side that stays where it is.
const HELD_SIZE: f32 = 8.0;
/// Of what lights up under the pointer.
const LIT_COLOR: Color32 = Color32::from_rgba_premultiplied(170, 170, 170, 170);

/// Draws all of that along with the lines that the pointer is on, and returns the space that its labels
/// take up.
pub fn show(
    ctx: &egui::Context,
    seen: Seen<'_>,
    marks: &Marks,
    lit: &[[DVec3; 2]],
    unit: LengthUnit,
    room: Rect,
) -> Vec<Rect> {
    let view = View {
        seen,
        scale: ctx.pixels_per_point(),
        painter: ctx.layer_painter(LayerId::background()),
    };
    let red = to_color(OVERHANG_COLOR);
    view.lines(lit, Stroke::new(WIDTH, LIT_COLOR));
    view.lines(&marks.placed, Stroke::new(WIDTH, red));
    view.dashes(&marks.level, Stroke::new(WIDTH, green()));
    view.lines(&marks.chosen, Stroke::new(WIDTH, Color32::WHITE));
    view.lines(&marks.crossing, Stroke::new(WRONG_WIDTH, red));
    view.ring(marks.start, START_RADIUS, red);
    view.ring(marks.meeting, MEETING_RADIUS, red);
    let mut taken = Vec::new();
    let mut tell = |[at, further]: Beside, words: String| {
        let (Some(at), Some(further)) = (view.place(at), view.place(further)) else {
            return;
        };
        let mut label = DragLabel::place(ctx, at, Align2::LEFT_CENTER, Color32::WHITE, words, room);
        // Seen along the way out, there is no telling which way that is.
        let out = further - at;
        let out = if out.length() > 1.0 {
            out.normalized()
        } else {
            Vec2::DOWN
        };
        measure_lines::place_past(&mut label, at, out, room);
        measure_lines::keep_clear(&mut label, out, &taken);
        taken.push(label.show(ctx));
    };
    for (beside, length) in &marks.lengths {
        tell(*beside, unit.describe(*length));
    }
    if let Some(held) = marks.held {
        tell(held, "Held".into());
        if let Some(at) = view.place(held[0]) {
            let square = Rect::from_center_size(at, Vec2::splat(HELD_SIZE));
            let edge = Stroke::new(WIDTH, Color32::WHITE);
            view.painter
                .rect(square, 0, BACKDROP, edge, StrokeKind::Middle);
            taken.push(square);
        }
    }
    if let Some(next) = marks.next {
        if !next.is_blocked {
            view.dashes(&[next.ends], Stroke::new(WIDTH, red));
        }
        if let Some(at) = view.place(next.ends[1]) {
            let color = if next.is_blocked { red } else { Color32::WHITE };
            let words = described(&next, unit);
            let label = DragLabel::place(ctx, at, Align2::LEFT_CENTER, color, words, room);
            taken.push(label.show(ctx));
        }
    }
    taken
}

fn described(next: &NextSide, unit: LengthUnit) -> String {
    let length = unit.describe(next.length);
    match next.turned {
        Some(turned) => format!("{length}, {}", corner_angle(turned)),
        None => length,
    }
}

struct View<'a> {
    seen: Seen<'a>,
    scale: f32,
    painter: Painter,
}

impl View<'_> {
    fn place(&self, at: DVec3) -> Option<Pos2> {
        let pixel = self.seen.camera.pixel_of(at, self.seen.viewport)?;
        Some(to_point(pixel, self.scale))
    }

    /// Those that are not behind the camera.
    fn placed(&self, lines: &[[DVec3; 2]]) -> impl Iterator<Item = [Pos2; 2]> {
        let ends = lines.iter();
        ends.filter_map(|[from, to]| Some([self.place(*from)?, self.place(*to)?]))
    }

    fn lines(&self, lines: &[[DVec3; 2]], stroke: Stroke) {
        for ends in self.placed(lines) {
            self.painter.line_segment(ends, stroke);
        }
    }

    fn dashes(&self, lines: &[[DVec3; 2]], stroke: Stroke) {
        for ends in self.placed(lines) {
            self.painter
                .extend(Shape::dashed_line(&ends, stroke, DASH, DASH_GAP));
        }
    }

    fn ring(&self, at: Option<DVec3>, radius: f32, color: Color32) {
        if let Some(at) = at.and_then(|at| self.place(at)) {
            self.painter
                .circle_stroke(at, radius, Stroke::new(WIDTH, color));
        }
    }
}
