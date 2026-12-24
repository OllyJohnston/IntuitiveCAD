//! The squares and the ring to change the size of a selected body by, and how far that has gone.

use egui::{Align2, Color32, LayerId, Painter, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::{DVec2, DVec3};

use super::drag_label::DragLabel;
use super::{to_color, to_point};
use crate::mover::{Carried, Grip};
use crate::units::{LengthUnit, percentage};
use crate::viewport::camera::Camera;
use crate::viewport::changes::Change;
use crate::viewport::handles::SizeHandle;
use crate::viewport::mesh::Mesh;
use crate::viewport::sizes::{Pull, Side};

pub(super) const SQUARE: f32 = 11.0;
const RING_RADIUS: f32 = 6.5;
const RING_WIDTH: f32 = 3.0;
/// A bright edge, so that they show up on bodies of any colour, which is thicker on the one in use.
pub(super) const EDGE_WIDTH: f32 = 1.5;
pub(super) const LIT_EDGE_WIDTH: f32 = 3.0;
/// How far across the space around each one is.
pub(super) const ROOM: f32 = 24.0;
/// How much around a corner its angle takes up.
const ANGLE_ROOM: f32 = 30.0;
const DARK: Color32 = Color32::from_black_alpha(200);
pub(super) const BEFORE: Color32 = Color32::from_rgba_premultiplied(190, 190, 190, 190);
const DASH: f32 = 5.0;
/// How far, in millimetres, something must move for that to be more than rounding.
const LEAST_MOVE: f64 = 1e-4;

/// The space around each one, for labels to keep clear of.
pub fn spaces(handles: &[SizeHandle], scale: f32) -> Vec<Rect> {
    let space =
        |handle: &SizeHandle| Rect::from_center_size(to_point(handle.at, scale), Vec2::splat(ROOM));
    handles.iter().map(space).collect()
}

/// Draws them, with the one that is `lit` standing out.
pub fn show(ctx: &egui::Context, handles: &[SizeHandle], lit: Option<Pull>) {
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    for handle in handles {
        let at = to_point(handle.at, scale);
        let is_lit = lit == Some(handle.pull);
        let edge_width = if is_lit { LIT_EDGE_WIDTH } else { EDGE_WIDTH };
        match handle.pull {
            Pull::Side(side) => {
                let square = Rect::from_center_size(at, Vec2::splat(SQUARE));
                let color = to_color(side.axis.color());
                let edge = Stroke::new(edge_width, Color32::WHITE);
                painter.rect(square, 1, color, edge, StrokeKind::Outside);
            }
            Pull::Corner(_) => {
                let around = Stroke::new(RING_WIDTH + 2.0 * EDGE_WIDTH, DARK);
                painter.circle_stroke(at, RING_RADIUS, around);
                let width = RING_WIDTH + edge_width - EDGE_WIDTH;
                painter.circle_stroke(at, RING_RADIUS, Stroke::new(width, Color32::WHITE));
            }
        }
    }
}

/// Says beside the handle what the size has come to, clear of the corners that have an angle if it
/// can be. They are in points.
pub fn change_label(
    ctx: &egui::Context,
    handle: &SizeHandle,
    carried: &Carried,
    corners: &[Pos2],
    unit: LengthUnit,
    room: Rect,
) -> Option<DragLabel> {
    let color = match handle.pull {
        Pull::Side(side) => to_color(side.axis.color()),
        Pull::Corner(_) => Color32::WHITE,
    };
    let beside = to_point(handle.at, ctx.pixels_per_point());
    let text = wording(carried, unit)?;
    let place = |side| DragLabel::place(ctx, beside, side, color, text.clone(), room);
    let is_clear = |label: &DragLabel| {
        let mut distances = corners.iter().map(|at| label.space.distance_to_pos(*at));
        distances.all(|distance| distance > ANGLE_ROOM)
    };
    let right = place(Align2::LEFT_CENTER);
    if is_clear(&right) {
        return Some(right);
    }
    Some(place(Align2::RIGHT_CENTER))
        .filter(is_clear)
        .or(Some(right))
}

fn wording(carried: &Carried, unit: LengthUnit) -> Option<String> {
    match carried.grip {
        Grip::Size(Pull::Side(Side { size, axis, .. })) => {
            let before = size.within(&carried.own);
            let length = match carried.change {
                Some(Change::Resize { length, .. }) => length,
                _ => before,
            };
            let by = unit.describe_change(length - before);
            Some(format!(
                "{} {}   {by}",
                size.name(axis),
                unit.describe(length)
            ))
        }
        Grip::Size(Pull::Corner(_)) => {
            let factor = match carried.change {
                Some(Change::Scale(factor)) => factor,
                _ => 1.0,
            };
            Some(format!("{}%", percentage(factor)))
        }
        Grip::Arrow(_) | Grip::Body(_) | Grip::Ring(_) => None,
    }
}

/// Draws a dashed line where the edges were that have moved since the body was taken hold of.
/// `before` is the body as it was, and `viewport` is in pixels.
pub fn show_before(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    before: &Mesh,
    carried: &Carried,
) {
    let Some(change) = carried.change else {
        return;
    };
    let is_turned = matches!(change, Change::Rotate(_));
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    for (_, ends) in before.pieces() {
        let moves = ends.map(|end| change.goes_to(end, &carried.own, carried.from) - end);
        if (is_turned || has_left(ends, moves))
            && let [Some(from), Some(to)] = ends.map(|end| camera.pixel_of(end, viewport))
        {
            dashed(&painter, [from, to].map(|end| to_point(end, scale)), BEFORE);
        }
    }
}

/// Whether an edge has gone from where it was once its ends have moved by this much. One that only
/// got longer or shorter at one end has not.
fn has_left([from, to]: [DVec3; 2], moves: [DVec3; 2]) -> bool {
    let along = (to - from).normalize_or_zero();
    let has_moved = |by: DVec3| by.length() > LEAST_MOVE;
    let is_off = |by: DVec3| has_moved(by.reject_from(along));
    moves.into_iter().all(has_moved) || moves.into_iter().any(is_off)
}

pub(super) fn dashed(painter: &Painter, ends: [Pos2; 2], color: Color32) {
    let stroke = Stroke::new(1.5, color);
    painter.extend(Shape::dashed_line(&ends, stroke, DASH, DASH));
}

#[cfg(test)]
mod tests {
    use egui::{pos2, vec2};
    use glam::Vec3;

    use super::*;
    use crate::kernel::protocol::BodyId;
    use crate::mover::{Aids, Mover};
    use crate::snap::Snap;
    use crate::ui::drag_label::GAP;
    use crate::ui::test_support::Screen;
    use crate::viewport::axes::Axis;
    use crate::viewport::changes::{End, Size};
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::handles::size_handles;
    use crate::viewport::sizes::Sizes;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const VIEWPORT: DVec2 = DVec2::new(640.0, 400.0);
    const RING: Pull = Pull::Corner([End::Max; 3]);

    fn block() -> Mesh {
        let outline = [[0.1, 0.1], [30.1, 0.1], [30.1, 20.1], [0.1, 20.1]];
        let outline = outline.map(|[x, y]| DVec3::new(x, y, 0.1));
        Mesh::prism(&outline, DVec3::Z * 10.0, Vec3::ONE)
    }

    fn sizes() -> Sizes {
        let mesh = block();
        Sizes::of(&mesh, &FloorContact::of(&mesh).expect("not empty"))
    }

    fn side(axis: Axis, end: End) -> Pull {
        let sizes = sizes();
        let mut sides = sizes.sides.into_iter();
        let side = sides.find(|side| (side.axis, side.end) == (axis, end));
        Pull::Side(side.expect("a flat side"))
    }

    fn carried(pull: Pull, change: Option<Change>) -> Carried {
        let mut mover = Mover::default();
        let camera = Camera::close_up();
        let ray = camera.ray(VIEWPORT / 2.0, VIEWPORT);
        let near = pull.place(&sizes()).expect("on the body");
        mover.grab(BodyId(1), Grip::Size(pull), &sizes(), near, ray);
        mover.carry(ray, Aids::steps(Snap::default(), UNIT));
        let mut carried = *mover.carried().expect("in hand");
        carried.change = change;
        carried
    }

    #[test]
    fn the_label_says_the_new_size_and_how_much_that_is_more_or_less() {
        let said = |pull, change| wording(&carried(pull, change), UNIT);
        let resize = |size, length| {
            Some(Change::Resize {
                size,
                called: Axis::X,
                length,
            })
        };
        for (end, length, expected) in [
            (End::Max, 45.0, "Width 45 mm   +15 mm"),
            (End::Min, 12.5, "Width 12.5 mm   -17.5 mm"),
        ] {
            let pull = side(Axis::X, end);
            let Pull::Side(flat) = pull else {
                unreachable!();
            };
            let label = said(pull, resize(flat.size, length));
            assert_eq!(label.as_deref(), Some(expected));
            // Before it has gone anywhere, and once it is back.
            assert_eq!(said(pull, None).as_deref(), Some("Width 30 mm   0 mm"));
        }
        let scaled = said(RING, Some(Change::Scale(1.5)));
        assert_eq!(scaled.as_deref(), Some("150%"));
        assert_eq!(said(RING, None).as_deref(), Some("100%"));
    }

    #[test]
    fn the_label_is_beside_the_square_and_stays_in_the_room() {
        let mut screen = Screen::new(vec2(640.0, 400.0));
        let room = Rect::from_min_size(Pos2::ZERO, screen.size).with_max_y(300.0);
        for at in [DVec2::new(300.0, 100.0), DVec2::new(635.0, 299.0)] {
            let handle = SizeHandle {
                pull: RING,
                place: DVec3::ZERO,
                at,
            };
            let carried = carried(RING, Some(Change::Scale(0.5)));
            let mut label = None;
            screen.settle(&mut |ctx| {
                let placed = change_label(ctx, &handle, &carried, &[], UNIT, room);
                label = placed.map(|label| label.show(ctx));
            });
            let label = label.expect("shown");
            assert!(screen.shows("50%") && room.contains_rect(label), "{label}");
            let at = pos2(at.x as f32, at.y as f32);
            assert!(label.distance_to_pos(at) <= GAP + 0.5);
        }
    }

    #[test]
    fn the_label_goes_to_the_left_if_that_keeps_it_off_a_corner_with_an_angle() {
        let mut screen = Screen::new(vec2(640.0, 400.0));
        let room = Rect::from_min_size(Pos2::ZERO, screen.size);
        let handle = SizeHandle {
            pull: RING,
            place: DVec3::ZERO,
            at: DVec2::new(300.0, 100.0),
        };
        let (left, right) = (pos2(230.0, 105.0), pos2(370.0, 105.0));
        let carried = carried(RING, Some(Change::Scale(0.5)));
        for (corners, is_left) in [
            (&[][..], false),
            (&[left], false),
            (&[right], true),
            (&[left, right], false),
            (&[pos2(370.0, 300.0)], false),
        ] {
            let mut label = None;
            screen.settle(&mut |ctx| {
                label = change_label(ctx, &handle, &carried, corners, UNIT, room);
            });
            let label = label.expect("shown").space;
            assert_eq!(label.right() < 300.0, is_left, "{label} for {corners:?}");
        }
    }

    #[test]
    fn the_one_in_use_stands_out() {
        let camera = Camera::close_up();
        let handles = size_handles(&camera, VIEWPORT, &sizes(), 1.0);
        assert!(handles.len() > 3, "squares and a ring");
        let mut screen = Screen::new(vec2(640.0, 400.0));
        let mut drawn = |lit| {
            screen.settle(&mut |ctx| {
                show(ctx, &handles, lit);
            });
            screen.shapes.clone()
        };
        let plain = drawn(None);
        for handle in &handles {
            assert_ne!(drawn(Some(handle.pull)), plain);
        }
    }

    #[test]
    fn a_dashed_line_is_left_where_the_edges_were_that_moved() {
        let pull = side(Axis::X, End::Max);
        let Pull::Side(Side { size, .. }) = pull else {
            unreachable!();
        };
        let camera = Camera::close_up();
        let mut screen = Screen::new(vec2(640.0, 400.0));
        let mut lines = |pull, change| {
            let carried = carried(pull, change);
            screen.settle(&mut |ctx| show_before(ctx, &camera, VIEWPORT, &block(), &carried));
            let dashes = screen.shapes.iter().map(|shape| match shape {
                Shape::LineSegment { points, .. } => (points[1] - points[0]).angle(),
                shape => panic!("{shape:?}"),
            });
            let mut dashes: Vec<f32> = dashes.collect();
            // Each edge gives a run of dashes that all go the same way.
            dashes.dedup_by(|a, b| (*a - *b).abs() < 1e-3);
            dashes.len()
        };
        assert_eq!(lines(pull, None), 0);
        let longer = Change::Resize {
            size,
            called: Axis::X,
            length: 45.0,
        };
        assert_eq!(lines(pull, Some(longer)), 4);
        // All but the three edges that meet at the point that stays.
        assert_eq!(lines(RING, Some(Change::Scale(1.5))), 9);
    }

    #[test]
    fn a_dashed_line_is_left_where_a_slope_was() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let ramp = Mesh::prism(&outline, DVec3::X * 20.0, Vec3::ONE);
        let sizes = Sizes::of(&ramp, &FloorContact::of(&ramp).expect("not empty"));
        let mut carried = carried(RING, None);
        (carried.own, carried.from) = (sizes.own, sizes.position);
        carried.change = Some(Change::Resize {
            size: Size::Stretched(Axis::Z, End::Max),
            called: Axis::Z,
            length: 45.0,
        });
        let camera = Camera::close_up();
        let mut screen = Screen::new(vec2(640.0, 400.0));
        screen.settle(&mut |ctx| show_before(ctx, &camera, VIEWPORT, &ramp, &carried));
        let dashes = screen.shapes.iter().map(|shape| match shape {
            Shape::LineSegment { points, .. } => *points,
            shape => panic!("{shape:?}"),
        });
        let dashes: Vec<_> = dashes.collect();
        // Both slopes and the edge between them at the top, and not the edges that only got longer.
        let ends = [
            [0.0, 0.0, 0.0],
            [0.0, 40.0, 30.0],
            [20.0, 40.0, 30.0],
            [20.0, 0.0, 0.0],
        ];
        let ends = ends.map(|end| camera.pixel_of(end.into(), VIEWPORT).expect("in view"));
        let ends = ends.map(|end| to_point(end, 1.0));
        let is_along = |dash: &[Pos2; 2], [a, b]: [Pos2; 2]| {
            let off = |at: &Pos2| (*at - a).dot((b - a).normalized().rot90()).abs();
            dash.iter().all(|at| off(at) < 0.1)
        };
        let lines = [[ends[0], ends[1]], [ends[1], ends[2]], [ends[2], ends[3]]];
        for line in lines {
            assert!(dashes.iter().any(|dash| is_along(dash, line)), "{line:?}");
        }
        for dash in &dashes {
            assert!(lines.iter().any(|line| is_along(dash, *line)), "{dash:?}");
        }
    }
}
