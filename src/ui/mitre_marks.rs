//! The squares to slope the end of a timber by, and an outline of what that takes off.

use egui::{Align2, Color32, LayerId, Pos2, Rect, Stroke, StrokeKind, Vec2};
use glam::DVec2;

use super::angle_marks::OUTSIDE_COLOR;
use super::drag_label::DragLabel;
use super::size_handles::{BEFORE, EDGE_WIDTH, LIT_EDGE_WIDTH, ROOM, SQUARE, dashed};
use super::to_point;
use crate::units::degrees;
use crate::viewport::camera::Camera;
use crate::viewport::changes::End;
use crate::viewport::handles::EndHandle;
use crate::viewport::timber::{Facing, Timber};

const PLAIN: Color32 = Color32::from_rgb(120, 124, 134);
/// How far, in millimetres, a corner must be from where it was for that to show.
const LEAST_GAP: f64 = 1e-3;

/// The space around each square, for labels to keep clear of.
pub fn spaces(handles: &[EndHandle], scale: f32) -> Vec<Rect> {
    let space =
        |handle: &EndHandle| Rect::from_center_size(to_point(handle.at, scale), Vec2::splat(ROOM));
    handles.iter().map(space).collect()
}

/// Draws the squares, with that of the short side in a colour of its own and the one `hovered`
/// standing out.
pub fn show(ctx: &egui::Context, handles: &[EndHandle], short: Facing, hovered: Option<Facing>) {
    let painter = ctx.layer_painter(LayerId::background());
    for handle in handles {
        let at = to_point(handle.at, ctx.pixels_per_point());
        let color = if handle.side == short {
            OUTSIDE_COLOR
        } else {
            PLAIN
        };
        let is_lit = hovered == Some(handle.side);
        let width = if is_lit { LIT_EDGE_WIDTH } else { EDGE_WIDTH };
        let square = Rect::from_center_size(at, Vec2::splat(SQUARE));
        let edge = Stroke::new(width, Color32::WHITE);
        painter.rect(square, 1, color, edge, StrokeKind::Outside);
    }
}

/// Draws a dashed line round what a sloping end leaves out, compared with a square one.
pub fn show_taken_off(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    timber: &Timber,
    end: End,
) {
    let painter = ctx.layer_painter(LayerId::background());
    let corners = timber.end_corners(end);
    let is_off = |index: usize| {
        let [now, square] = corners[index];
        now.distance(square) > LEAST_GAP
    };
    let around = (0..corners.len()).map(|index| (index, (index + 1) % corners.len()));
    let around = around.filter(|&(one, next)| is_off(one) || is_off(next));
    let around = around.map(|(one, next)| [corners[one][1], corners[next][1]]);
    let along = (0..corners.len()).filter(|&index| is_off(index));
    let along = along.map(|index| corners[index]);
    for ends in around.chain(along) {
        if let [Some(from), Some(to)] = ends.map(|end| camera.pixel_of(end, viewport)) {
            let ends = [from, to].map(|end| to_point(end, ctx.pixels_per_point()));
            dashed(&painter, ends, BEFORE);
        }
    }
}

/// Says beside the square being dragged how far the end slopes by now.
pub fn label(ctx: &egui::Context, held: &EndHandle, cut: f64, room: Rect) -> DragLabel {
    let beside: Pos2 = to_point(held.at, ctx.pixels_per_point());
    let text = format!("Cut {}°", degrees(cut));
    DragLabel::place(ctx, beside, Align2::LEFT_CENTER, OUTSIDE_COLOR, text, room)
}
