//! Draws the rings to turn a selected body by and the pivot, and says what has come of that.

use egui::{Align2, Color32, FontId, LayerId, Mesh, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use glam::{DQuat, DVec2, DVec3};

use super::drag_label::DragLabel;
use super::{to_color, to_point};
use crate::mover::{Carried, Grip, Hinge, TURN_STEP};
use crate::units;
use crate::viewport::camera::Camera;
use crate::viewport::changes::Change;
use crate::viewport::landmarks::Landmark;
use crate::viewport::rings::{Hold, Piece, Ring, Rings};
use crate::viewport::rotation::FULL_TURN;

const WIDTH: f32 = 3.0;
const LIT_WIDTH: f32 = 5.0;
const FAR_WIDTH: f32 = 2.0;
/// How strongly the far side of a ring shows, and one that is not in use while another is.
const FAR: f32 = 0.45;
const IDLE: f32 = 0.35;
const WEDGE: f32 = 0.35;
const LETTER_SIZE: f32 = 15.0;
/// From a ring to the middle of its letter.
const LETTER_GAP: f32 = 14.0;
/// How far apart the middles of two letters are at least.
const LETTER_ROOM: f32 = 24.0;
/// Where the marks for each step start and end, as shares of the radius.
const TICKS: [f64; 2] = [1.03, 1.1];
/// The widest that one of the triangles making up a wedge is, in degrees.
const FAN_STEP: f64 = 5.0;
const PIVOT_RADIUS: f32 = 6.0;
const LIT_PIVOT_RADIUS: f32 = 8.0;
const HELD_RADIUS: f32 = 5.0;
const MARK_RADIUS: f32 = 2.5;
const DARK: Color32 = Color32::from_black_alpha(200);
const HINT: &str = "Pivot: drag it to a point on the object";

/// How the scene is looked at, with the size of the window in pixels.
#[derive(Clone, Copy)]
pub struct Seen<'a> {
    pub camera: &'a Camera,
    pub viewport: DVec2,
}

impl Seen<'_> {
    fn place(self, point: DVec3, scale: f32) -> Option<Pos2> {
        let pixel = self.camera.pixel_of(point, self.viewport)?;
        Some(to_point(pixel, scale))
    }
}

/// Draws the rings with the one that is `lit` standing out, and says what `carried` has come to if
/// that is being turned. Returns the space for labels to keep clear of.
pub fn show(
    ctx: &egui::Context,
    seen: Seen<'_>,
    rings: &Rings,
    lit: Option<Hold>,
    carried: Option<&Carried>,
    is_stepping: bool,
    room: Rect,
) -> Vec<Rect> {
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    let turned = carried.and_then(|carried| match carried.grip {
        Grip::Ring(hinge) => Some((carried, hinge)),
        _ => None,
    });
    let lit_axis = match (turned, lit) {
        (Some((_, hinge)), _) => Some(hinge.axis),
        (None, Some(Hold::Ring(axis, _))) => Some(axis),
        _ => None,
    };
    if let Some((carried, hinge)) = turned {
        show_turn(&painter, seen, rings, carried, hinge, is_stepping, scale);
    }
    let mut taken = Vec::new();
    // The one in use is drawn last, over the others.
    let (lit_rings, others): (Vec<_>, Vec<_>) =
        (rings.rings.iter()).partition(|ring| Some(ring.axis) == lit_axis);
    for ring in others {
        let strength = if lit_axis.is_some() { IDLE } else { 1.0 };
        draw(&painter, ring, strength, WIDTH, scale);
        taken.extend(show_letter(&painter, rings, ring, strength, &taken));
    }
    for ring in lit_rings {
        draw(&painter, ring, 1.0, LIT_WIDTH, scale);
        taken.extend(show_letter(&painter, rings, ring, 1.0, &taken));
    }
    let pivot = to_point(rings.at, scale);
    let is_lit = lit == Some(Hold::Pivot) && turned.is_none();
    show_pivot(&painter, pivot, is_lit);
    taken.push(Rect::from_center_size(
        pivot,
        Vec2::splat(4.0 * PIVOT_RADIUS),
    ));
    if let Some((carried, hinge)) = turned {
        let color = to_color(hinge.axis.color());
        let [_, arm] = carried.arm(hinge);
        if let Some(held) = seen.place(rings.pivot + arm * rings.radius, scale) {
            painter.circle(held, HELD_RADIUS, Color32::WHITE, Stroke::new(3.0, color));
            let side = if held.x < pivot.x {
                Align2::RIGHT_CENTER
            } else {
                Align2::LEFT_CENTER
            };
            let text = wording(degrees_of(carried));
            taken.push(DragLabel::place(ctx, held, side, color, text, room).show(ctx));
        }
    } else if is_lit {
        let white = Color32::WHITE;
        let side = Align2::LEFT_CENTER;
        taken.push(DragLabel::place(ctx, pivot, side, white, HINT.into(), room).show(ctx));
    }
    taken
}

/// Marks everywhere that a pivot being dragged goes to of its own accord, and names the one it is on.
/// Returns the space for labels to keep clear of.
pub fn show_landmarks(
    ctx: &egui::Context,
    seen: Seen<'_>,
    marks: &[Landmark],
    pivot: DVec3,
    room: Rect,
) -> Option<Rect> {
    let painter = ctx.layer_painter(LayerId::background());
    let scale = ctx.pixels_per_point();
    for mark in marks {
        if let Some(at) = seen.place(mark.at, scale) {
            painter.circle(at, MARK_RADIUS, Color32::WHITE, Stroke::new(1.5, DARK));
        }
    }
    let at = seen.place(pivot, scale)?;
    show_pivot(&painter, at, true);
    let on = marks.iter().find(|mark| mark.at == pivot)?;
    let (side, text) = (Align2::LEFT_CENTER, on.kind.name().into());
    Some(DragLabel::place(ctx, at, side, Color32::WHITE, text, room).show(ctx))
}

/// How far a body in hand has been turned.
pub fn degrees_of(carried: &Carried) -> f64 {
    match carried.change {
        Some(Change::Rotate(rotation)) => rotation.degrees,
        _ => 0.0,
    }
}

fn wording(degrees: f64) -> String {
    let sign = if degrees > 0.0 { "+" } else { "" };
    format!("{sign}{}°", units::degrees(degrees))
}

fn show_pivot(painter: &Painter, at: Pos2, is_lit: bool) {
    let radius = if is_lit {
        LIT_PIVOT_RADIUS
    } else {
        PIVOT_RADIUS
    };
    painter.circle(at, radius, Color32::WHITE, Stroke::new(1.5, DARK));
    painter.circle_filled(at, radius * 0.45, DARK);
}

fn draw(painter: &Painter, ring: &Ring, strength: f32, width: f32, scale: f32) {
    let color = to_color(ring.axis.color()).gamma_multiply(strength);
    for (line, is_far) in lines(&ring.pieces) {
        let line = line.into_iter().map(|at| to_point(at, scale)).collect();
        let stroke = if is_far {
            Stroke::new(FAR_WIDTH, color.gamma_multiply(FAR))
        } else {
            Stroke::new(width, color)
        };
        painter.add(Shape::line(line, stroke));
    }
}

/// Joins pieces that follow on from each other, so that nothing shows where they meet.
fn lines(pieces: &[Piece]) -> Vec<(Vec<DVec2>, bool)> {
    let mut lines: Vec<(Vec<DVec2>, bool)> = Vec::new();
    for piece in pieces {
        let [from, to] = piece.ends;
        match lines.last_mut() {
            Some((line, is_far)) if *is_far == piece.is_far && line.last() == Some(&from) => {
                line.push(to);
            }
            _ => lines.push((vec![from, to], piece.is_far)),
        }
    }
    lines
}

/// Puts the name of the axis where its ring looks the furthest from the pivot, and so from the body,
/// clear of the letters `taken` already.
fn show_letter(
    painter: &Painter,
    rings: &Rings,
    ring: &Ring,
    strength: f32,
    taken: &[Rect],
) -> Option<Rect> {
    let scale = painter.pixels_per_point();
    let pivot = to_point(rings.at, scale);
    let beside = |piece: &Piece| {
        let at = to_point(piece.ends[0], scale);
        at + (at - pivot).normalized() * LETTER_GAP
    };
    let is_clear = |at: &Pos2| {
        let mut letters = taken.iter();
        letters.all(|letter| letter.center().distance(*at) > LETTER_ROOM)
    };
    let near = ring.pieces.iter().filter(|piece| !piece.is_far);
    let places = near.map(beside).filter(is_clear);
    let distance = |at: &Pos2| at.distance(pivot);
    let at = places.max_by(|a, b| distance(a).total_cmp(&distance(b)))?;
    let font = FontId::proportional(LETTER_SIZE);
    let color = to_color(ring.axis.color()).gamma_multiply(strength);
    Some(painter.text(at, Align2::CENTER_CENTER, ring.axis.name(), font, color))
}

/// Shades how far a body has been turned, with a mark for each step that it can come to rest on.
fn show_turn(
    painter: &Painter,
    seen: Seen<'_>,
    rings: &Rings,
    carried: &Carried,
    hinge: Hinge,
    is_stepping: bool,
    scale: f32,
) {
    let color = to_color(hinge.axis.color());
    let [from, _] = carried.arm(hinge);
    let arm = |degrees: f64| {
        DQuat::from_axis_angle(hinge.axis.direction(), degrees.to_radians()) * from * rings.radius
    };
    let wedge = wedge(
        degrees_of(carried),
        |degrees| seen.place(rings.pivot + arm(degrees), scale),
        to_point(rings.at, scale),
        color.gamma_multiply(WEDGE),
    );
    painter.add(Shape::mesh(wedge));
    if !is_stepping {
        return;
    }
    for step in 0..(FULL_TURN / TURN_STEP) as u32 {
        let arm = arm(f64::from(step) * TURN_STEP);
        let ends = TICKS.map(|share| seen.place(rings.pivot + arm * share, scale));
        if let [Some(from), Some(to)] = ends {
            painter.line_segment([from, to], Stroke::new(1.5, color));
        }
    }
}

fn wedge(degrees: f64, place: impl Fn(f64) -> Option<Pos2>, pivot: Pos2, color: Color32) -> Mesh {
    let mut wedge = Mesh::default();
    wedge.colored_vertex(pivot, color);
    let steps = (degrees.abs() / FAN_STEP).ceil().max(1.0) as u32;
    let rim = (0..=steps).map(|step| place(degrees * f64::from(step) / f64::from(steps)));
    let Some(rim) = rim.collect::<Option<Vec<_>>>() else {
        return Mesh::default();
    };
    for at in rim {
        wedge.colored_vertex(at, color);
    }
    for step in 1..=steps {
        wedge.add_triangle(0, step, step + 1);
    }
    wedge
}

#[cfg(test)]
mod tests {
    use egui::{pos2, vec2};
    use glam::Vec3;

    use super::*;
    use crate::kernel::protocol::BodyId;
    use crate::mover::{Aids, Mover};
    use crate::snap::Snap;
    use crate::ui::test_support::Screen;
    use crate::units::LengthUnit;
    use crate::viewport::axes::Axis;
    use crate::viewport::landmarks::Kind;
    use crate::viewport::rings::reach_of;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::sizes::Sizes;

    const VIEWPORT: DVec2 = DVec2::new(640.0, 400.0);
    const ROOM: Rect = Rect::from_min_max(pos2(0.0, 0.0), pos2(640.0, 400.0));
    const MIDDLE: DVec3 = DVec3::new(15.0, 10.0, 5.0);

    fn rings(camera: &Camera) -> Rings {
        let mut mesh = crate::viewport::mesh::Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0), Vec3::ONE);
        let reach = reach_of(&mesh, MIDDLE);
        Rings::new(camera, VIEWPORT, MIDDLE, reach, &[mesh], 1.0).expect("in front")
    }

    /// A body in hand by a ring, turned so far.
    fn carried(camera: &Camera, axis: Axis, degrees: f64) -> Carried {
        let hinge = Hinge {
            axis,
            at: MIDDLE,
            pivot: None,
        };
        let sizes = Sizes::of_box([DVec3::ZERO, 2.0 * MIDDLE]);
        let near = MIDDLE + axis.direction().any_orthonormal_vector() * 20.0;
        let ray = camera.ray(VIEWPORT / 2.0, VIEWPORT);
        let mut mover = Mover::default();
        mover.grab(BodyId(1), Grip::Ring(hinge), &sizes, near, ray);
        mover.carry(ray, Aids::steps(Snap::default(), LengthUnit::Millimetre));
        let mut carried = *mover.carried().expect("in hand");
        carried.change = Rotation::new(axis, degrees, None).map(Change::Rotate);
        carried
    }

    fn drawn(lit: Option<Hold>, carried: Option<&Carried>, is_stepping: bool) -> Screen {
        let camera = Camera::close_up();
        let seen = Seen {
            camera: &camera,
            viewport: VIEWPORT,
        };
        let rings = rings(&camera);
        let mut screen = Screen::new(vec2(640.0, 400.0));
        screen.settle(&mut |ctx| {
            show(ctx, seen, &rings, lit, carried, is_stepping, ROOM);
        });
        screen
    }

    #[test]
    fn every_ring_has_the_letter_of_its_axis_beside_it() {
        let screen = drawn(None, None, true);
        let camera = Camera::close_up();
        let rings = rings(&camera);
        let letter = |axis: Axis| screen.find(axis.name(), 0);
        for (axis, other) in [(Axis::X, Axis::Y), (Axis::Y, Axis::Z), (Axis::Z, Axis::X)] {
            assert!(letter(axis).distance(letter(other)) > LETTER_ROOM);
        }
        for ring in &rings.rings {
            let letter = letter(ring.axis);
            let from_pivot = letter.distance(to_point(rings.at, 1.0));
            assert!(from_pivot > 60.0, "{from_pivot} is on the body");
            let away = ring.pieces.iter();
            let away = away.map(|piece| to_point(piece.ends[0], 1.0).distance(letter));
            let nearest = away.fold(f32::INFINITY, f32::min);
            assert!((4.0..=LETTER_GAP + 1.0).contains(&nearest), "{nearest}");
        }
    }

    #[test]
    fn a_turn_says_how_far_and_which_way() {
        let camera = Camera::close_up();
        for (degrees, expected) in [
            (30.0, "+30°"),
            (-22.5, "-22.5°"),
            (195.0, "+195°"),
            (0.0, "0°"),
        ] {
            for axis in Axis::ALL {
                let carried = carried(&camera, axis, degrees);
                assert!(drawn(None, Some(&carried), true).shows(expected));
            }
        }
        assert!(
            !drawn(None, None, true)
                .words
                .iter()
                .any(|(words, _)| words.contains('°'))
        );
    }

    #[test]
    fn marks_for_each_step_only_show_while_turning_in_steps() {
        let camera = Camera::close_up();
        let carried = carried(&camera, Axis::Z, 30.0);
        let ticks = |screen: Screen| {
            let shapes = screen.shapes.iter();
            shapes
                .filter(|shape| matches!(shape, Shape::LineSegment { .. }))
                .count()
        };
        assert_eq!(ticks(drawn(None, Some(&carried), true)), 24);
        assert_eq!(ticks(drawn(None, Some(&carried), false)), 0);
        assert_eq!(ticks(drawn(None, None, true)), 0);
    }

    #[test]
    fn a_wedge_reaches_from_where_it_was_held_to_where_it_is_now() {
        for degrees in [30.0, -195.0, 2.0] {
            let place = |degrees: f64| Some(pos2(degrees as f32, 7.0));
            let wedge = wedge(degrees, place, Pos2::ZERO, Color32::WHITE);
            let rim = &wedge.vertices[1..];
            assert_eq!(rim[0].pos.x, 0.0);
            assert_eq!(rim[rim.len() - 1].pos.x, degrees as f32);
            assert_eq!(wedge.indices.len(), 3 * (rim.len() - 1));
        }
        assert!(wedge(30.0, |_| None, Pos2::ZERO, Color32::WHITE).is_empty());
    }

    #[test]
    fn the_pivot_says_what_it_is_for_and_where_it_is() {
        assert!(drawn(Some(Hold::Pivot), None, true).shows(HINT));
        assert!(!drawn(None, None, true).shows(HINT));
        let camera = Camera::close_up();
        let seen = Seen {
            camera: &camera,
            viewport: VIEWPORT,
        };
        let corner = 2.0 * MIDDLE;
        let marks = [(Kind::Corner, corner), (Kind::BodyMiddle, MIDDLE)];
        let marks = marks.map(|(kind, at)| Landmark { kind, at });
        for (pivot, expected) in [
            (corner, Some("Corner")),
            (MIDDLE, Some("Centre")),
            (DVec3::X, None),
        ] {
            let mut screen = Screen::new(vec2(640.0, 400.0));
            screen.settle(&mut |ctx| {
                show_landmarks(ctx, seen, &marks, pivot, ROOM);
            });
            let words = screen.words.first().map(|(words, _)| words.as_str());
            assert_eq!(words, expected);
        }
    }
}
