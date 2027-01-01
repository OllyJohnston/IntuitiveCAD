//! How thick the walls and the bottom of an object being hollowed out are, with the arrows to drag them.

use egui::{Align2, Color32, LayerId, Rect, Stroke, pos2};
use glam::DVec3;

use super::drag_label::DragLabel;
use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH};
use super::turn_rings::Seen;
use super::{BACKDROP, measure_lines, move_arrows, to_color, to_point};
use crate::viewport::guides::MARKER_COLOR;
use crate::viewport::handles::Handle;

/// Between the object and the label beside it, in points.
const AWAY: f32 = 24.0;
/// How much higher a label is than what it is about, in points.
const RISE: f32 = 36.0;

/// Of the lines to the labels, which must not look like part of an arrow.
const LEADER: Color32 = Color32::from_gray(200);

/// One thickness.
#[derive(Clone, Debug)]
pub struct Mark {
    /// The inner side of it.
    pub at: DVec3,
    /// What there is to drag, unless that is seen end-on.
    pub arrow: Option<Handle>,
    pub words: String,
    pub is_lit: bool,
}

/// Draws the marks of an object that reaches as far as this, and returns the space that they take up.
pub fn show(
    ctx: &egui::Context,
    Seen { camera, viewport }: Seen<'_>,
    marks: &[Mark],
    [min, max]: [DVec3; 2],
    room: Rect,
) -> Vec<Rect> {
    let place = |at| {
        Some(to_point(
            camera.pixel_of(at, viewport)?,
            ctx.pixels_per_point(),
        ))
    };
    let corners = (0..8).filter_map(|corner: u8| {
        let is_max = |bit: u8| corner & bit != 0;
        place(DVec3::select(
            glam::BVec3::new(is_max(1), is_max(2), is_max(4)),
            max,
            min,
        ))
    });
    let around = Rect::from_points(&corners.collect::<Vec<_>>());
    let painter = ctx.layer_painter(LayerId::background());
    let color = to_color(MARKER_COLOR);
    let mut taken: Vec<Rect> = Vec::new();
    let mut first_side = None;
    for mark in marks {
        let Some(at) = place(mark.at) else {
            continue;
        };
        // One on each side, so that neither line crosses the other label.
        let is_right = first_side.map_or(at.x >= around.center().x, |is_right: bool| !is_right);
        first_side = Some(is_right);
        let (x, side) = if is_right {
            (around.right() + AWAY, Align2::LEFT_CENTER)
        } else {
            (around.left() - AWAY, Align2::RIGHT_CENTER)
        };
        let beside = pos2(x, at.y - RISE);
        let mut label = DragLabel::place(ctx, beside, side, color, mark.words.clone(), room);
        measure_lines::keep_clear(&mut label, egui::Vec2::UP, &taken);
        let from = if is_right {
            label.space.left_center()
        } else {
            label.space.right_center()
        };
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, LEADER)] {
            painter.line_segment([from, at], Stroke::new(width, color));
        }
        taken.push(label.show(ctx));
    }
    let arrows = marks
        .iter()
        .filter_map(|mark| Some((mark.arrow.as_ref()?, mark.is_lit)));
    taken.extend(arrows.map(|(arrow, is_lit)| move_arrows::show_one(ctx, arrow, color, is_lit)));
    taken
}
