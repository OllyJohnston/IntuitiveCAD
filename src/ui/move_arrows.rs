//! The arrows to drag a selected body by, the point its position is measured at, and how far it
//! has come.

use std::iter;

use egui::{Align2, Color32, LayerId, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use glam::{DVec2, DVec3};

use super::drag_label::DragLabel;
use super::{to_color, to_point};
use crate::mover::Grip;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::Change;
use crate::viewport::handles::Handle;

const SHAFT_WIDTH: f32 = 4.5;
const HEAD_LENGTH: f32 = 17.0;
const HEAD_WIDTH: f32 = 17.0;
/// A dark edge, so that the arrows show up on pale bodies too. The one in hand has a bright one.
const EDGE_WIDTH: f32 = 1.5;
const EDGE: Color32 = Color32::from_black_alpha(200);
/// How far across the space around a tip is.
const TIP_ROOM: f32 = 30.0;
const DOT_RADIUS: f32 = 4.0;

/// The space along each arrow, for labels to keep clear of.
pub fn spaces(handles: &[Handle], scale: f32) -> Vec<Rect> {
    let steps = 0..=3_u8;
    let along = handles.iter().flat_map(|handle| {
        let [tail, tip] = handle.ends.map(|end| to_point(end, scale));
        let steps = steps.clone().map(|step| f32::from(step) / 3.0);
        steps.map(move |share| {
            Rect::from_center_size(tail.lerp(tip, share), Vec2::splat(HEAD_WIDTH))
        })
    });
    along.collect()
}

/// Draws the arrows, with the one that is `lit` standing out, and a dot at the pixel `origin`.
/// Returns the space around the tips, for labels to keep clear of.
pub fn show(
    ctx: &egui::Context,
    handles: &[Handle],
    lit: Option<Axis>,
    origin: Option<DVec2>,
) -> Vec<Rect> {
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    for handle in handles {
        let color = to_color(handle.axis.color());
        show_one(ctx, handle, color, lit == Some(handle.axis));
    }
    if let Some(origin) = origin {
        let edge = Stroke::new(EDGE_WIDTH, EDGE);
        painter.circle(to_point(origin, scale), DOT_RADIUS, Color32::WHITE, edge);
    }
    let tips = handles.iter().map(|handle| handle.ends[1]);
    tips.map(|tip| Rect::from_center_size(to_point(tip, scale), Vec2::splat(TIP_ROOM)))
        .collect()
}

/// Draws an arrow in some colour, and returns the space around its tip.
pub fn show_one(ctx: &egui::Context, handle: &Handle, color: Color32, is_lit: bool) -> Rect {
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    let [tail, tip] = handle.ends.map(|end| to_point(end, scale));
    let edge = if is_lit { Color32::WHITE } else { EDGE };
    arrow(&painter, tail, tip, edge, EDGE_WIDTH);
    arrow(&painter, tail, tip, color, 0.0);
    Rect::from_center_size(tip, Vec2::splat(TIP_ROOM))
}

/// An arrow that is `wider` all the way round.
fn arrow(painter: &Painter, tail: Pos2, tip: Pos2, color: Color32, wider: f32) {
    let along = (tip - tail).normalized();
    let aside = along.rot90();
    let neck = tip - along * HEAD_LENGTH.min((tip - tail).length() * 0.6);
    let shaft = Stroke::new(SHAFT_WIDTH + 2.0 * wider, color);
    painter.line_segment([tail - along * wider, neck], shaft);
    let half = aside * HEAD_WIDTH / 2.0;
    painter.add(Shape::convex_polygon(
        vec![tip, neck + half, neck - half],
        color,
        Stroke::new(2.0 * wider, color),
    ));
}

/// Says whatever is in `notes`, one thing to a line, beside an arrow. Returns the space that takes up.
pub fn show_notes(ctx: &egui::Context, arrow: &Handle, notes: &[String], room: Rect) -> Rect {
    let tip = to_point(arrow.ends[1], ctx.pixels_per_point());
    let (side, color) = (Align2::LEFT_CENTER, to_color(arrow.axis.color()));
    DragLabel::place(ctx, tip, side, color, notes.join("\n"), room).show(ctx)
}

/// Says how far a body has come and then whatever is in `notes`, one thing to a line, beside the arrow
/// it is dragged by or else beside its dot.
pub fn distance_label(
    ctx: &egui::Context,
    handles: &[Handle],
    origin: Option<DVec2>,
    (grip, change): (Grip, Option<Change>),
    notes: &[String],
    unit: LengthUnit,
    room: Rect,
) -> Option<DragLabel> {
    let scale = ctx.pixels_per_point();
    let (color, beside, side) = match grip {
        Grip::Arrow(axis) => {
            let handle = handles.iter().find(|handle| handle.axis == axis)?;
            let tip = to_point(handle.ends[1], scale);
            (to_color(axis.color()), tip, Align2::LEFT_CENTER)
        }
        Grip::Body(_) => (
            Color32::WHITE,
            to_point(origin?, scale),
            Align2::RIGHT_CENTER,
        ),
        Grip::Size(_) | Grip::Ring(_) => return None,
    };
    let by = match change {
        Some(Change::Move(by)) => by,
        _ => DVec3::ZERO,
    };
    let distance = wording(grip, by, unit);
    let lines: Vec<_> = iter::once(distance).chain(notes.iter().cloned()).collect();
    let text = lines.join("\n");
    Some(DragLabel::place(ctx, beside, side, color, text, room))
}

fn wording(grip: Grip, by: DVec3, unit: LengthUnit) -> String {
    let along = |axis: Axis| unit.describe_change(by[axis as usize]);
    match grip {
        Grip::Arrow(axis) => along(axis),
        Grip::Body(plane) => {
            // Going onto a point of another body can take it off the plane.
            let is_told =
                |axis: &Axis| plane.axes().contains(axis) || unit.figure(by[*axis as usize]) != "0";
            let told = Axis::ALL.into_iter().filter(is_told);
            let told = told.map(|axis| format!("{} {}", axis.name(), along(axis)));
            told.collect::<Vec<_>>().join("   ")
        }
        Grip::Size(_) | Grip::Ring(_) => String::new(),
    }
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;
    use crate::ui::drag_label::GAP;
    use crate::ui::test_support::Screen;
    use crate::viewport::axes::WorkPlane;

    const UNIT: LengthUnit = LengthUnit::Millimetre;

    #[test]
    fn the_distance_says_which_way() {
        let by = DVec3::new(5.0, -3.25, 15.0);
        let said = |grip, unit| wording(grip, by, unit);
        assert_eq!(said(Grip::Arrow(Axis::Z), UNIT), "+15 mm");
        assert_eq!(said(Grip::Arrow(Axis::Y), UNIT), "-3.25 mm");
        assert_eq!(
            said(Grip::Arrow(Axis::Z), LengthUnit::Centimetre),
            "+1.5 cm"
        );
        let slide = said(Grip::Body(WorkPlane::XY), UNIT);
        assert_eq!(slide, "X +5 mm   Y -3.25 mm   Z +15 mm");
        // Sliding level with a plane goes no other way, but for rounding.
        let level = DVec3::new(5.0, 0.0, 1e-12);
        let slide = wording(Grip::Body(WorkPlane::XY), level, UNIT);
        assert_eq!(slide, "X +5 mm   Y 0 mm");
        assert_eq!(wording(Grip::Arrow(Axis::X), DVec3::ZERO, UNIT), "0 mm");
    }

    #[test]
    fn no_label_fits_across_an_arrow() {
        let ends = [DVec2::new(300.0, 160.0), DVec2::new(340.0, 100.0)];
        let handle = Handle {
            axis: Axis::Z,
            base: DVec3::ZERO,
            ends,
        };
        let spaces = spaces(&[handle], 1.0);
        for share in 0..=20 {
            let point = to_point(ends[0].lerp(ends[1], f64::from(share) / 20.0), 1.0);
            let label = Rect::from_center_size(point, vec2(60.0, 20.0));
            assert!(spaces.iter().any(|space| space.intersects(label)));
        }
    }

    #[test]
    fn the_distance_is_beside_the_arrow_and_stays_in_the_room() {
        let mut screen = Screen::new(vec2(640.0, 400.0));
        let room = Rect::from_min_size(Pos2::ZERO, screen.size).with_max_y(300.0);
        for tip in [DVec2::new(300.0, 100.0), DVec2::new(635.0, 299.0)] {
            let handle = Handle {
                axis: Axis::Z,
                base: DVec3::ZERO,
                ends: [tip + DVec2::Y * 60.0, tip],
            };
            let mut label = None;
            screen.settle(&mut |ctx| {
                show(ctx, &[handle], Some(Axis::Z), None);
                let moved = (Grip::Arrow(Axis::Z), Some(Change::Move(DVec3::Z * 15.0)));
                let notes = ["Touching box 2".to_owned()];
                label = distance_label(ctx, &[handle], None, moved, &notes, UNIT, room)
                    .map(|label| label.show(ctx));
            });
            let label = label.expect("shown");
            assert!(
                screen.shows("+15 mm\nTouching box 2") && room.contains_rect(label),
                "{label}"
            );
            let tip = Pos2::new(tip.x as f32, tip.y as f32);
            assert!(label.distance_to_pos(tip) <= GAP + 0.5);
        }
    }
}
