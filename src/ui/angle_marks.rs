//! How wide the corners beside a slope are, inside and out, each with an arc across it.

use egui::emath::Rot2;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use glam::DVec2;

use super::size_handles::dashed;
use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH, SLOPE_COLOR};
use super::{BACKDROP, to_point};
use crate::units;
use crate::viewport::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use crate::viewport::corners::Corner;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::is_seen;

/// How far from its corner an arc is, in points, when seen straight on. The first is preferred, and
/// the others are for when something is in the way there.
const RADII: [f64; 5] = [30.0, 45.0, 60.0, 80.0, 22.0];
/// In a narrow corner an arc goes further out until it is this long, in points.
const SHORTEST: f64 = 12.0;
/// The most of the shorter edge that an arc takes up.
const LARGEST_SHARE: f64 = 0.45;
/// An arc nearer its corner than this, in points, is too small to make out.
const LEAST_RADIUS: f32 = 8.0;
/// How much a side must look towards the eye for its corners to be told apart.
const LEAST_FACING: f64 = 0.15;
const PIECES: u32 = 16;
/// How far an edge is carried on past its corner, as a multiple of how far out the arc is.
const CARRIED_ON: f64 = 1.4;
const OUTSIDE_COLOR: Color32 = Color32::from_rgb(255, 165, 80);
/// How wide the space along an arc is, in points.
const ROOM: f32 = 6.0;
/// Between an arc, or its corner, and the label.
const GAP: f32 = 6.0;
/// How much further from there a label may go to find room, in points.
const FURTHER: [f32; 6] = [0.0, 10.0, 20.0, 32.0, 48.0, 64.0];
/// From which pieces of an arc, counted from its middle, a label may go outwards.
const FROM_MIDDLE: [isize; 7] = [0, 2, -2, 4, -4, 6, -6];
/// Which ways from straight behind its corner a label may go, in radians.
const ASIDE: [f32; 5] = [0.0, 0.6, -0.6, 1.2, -1.2];

pub struct AngleMark {
    pub text: String,
    /// What to set a saw to, except for an angle inside a corner that has another outside it.
    pub saw: Option<String>,
    /// Where the arc may go, best first.
    pub arcs: Vec<Arc>,
}

/// What an arc runs across.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The body.
    Inside,
    /// What is left between one edge and the other carried on past the corner.
    Outside,
    /// The empty part of a corner that the body is all around.
    Inward,
}

/// Runs across a corner from one edge to the other, in points.
#[derive(Clone, Debug)]
pub struct Arc {
    kind: Kind,
    corner: Pos2,
    /// How far the line goes that the arc starts on, if that is not an edge.
    carried_on: Option<Pos2>,
    pub points: Vec<Pos2>,
}

/// The angles outside the corners in sight of the body at index `measured`, and then those inside
/// them, each time with the side that is seen best first. `viewport` is in pixels, of which there are
/// `scale` to a point.
pub fn angle_marks(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    measured: usize,
    scale: f32,
) -> Vec<AngleMark> {
    let corners = facing_corners(camera, &bodies[measured]);
    let to_screen = |point| Some(to_point(camera.pixel_of(point, viewport)?, scale));
    let seen = |point| {
        let is_seen = is_seen(camera, viewport, point, bodies);
        is_seen.then(|| to_screen(point)).flatten()
    };
    let arc = |corner: &Corner, kind: Kind, radius: f64| {
        let pixel = camera.sight_to(corner.at).length()
            * millimetres_per_pixel_at_unit_depth(viewport)
            * f64::from(scale);
        let radius = radius.max(SHORTEST / corner.degrees().to_radians()) * pixel;
        let radius = radius.min(corner.reach * LARGEST_SHARE);
        let share = |piece| f64::from(piece) / f64::from(PIECES);
        let points =
            (0..=PIECES).map(|piece| seen(corner.at + corner.towards(share(piece)) * radius));
        let carried_on = match kind {
            Kind::Outside => Some(seen(corner.at + corner.towards(0.0) * radius * CARRIED_ON)?),
            Kind::Inside | Kind::Inward => None,
        };
        let arc = Arc {
            kind,
            corner: to_screen(corner.at)?,
            carried_on,
            points: points.collect::<Option<_>>()?,
        };
        arc.is_large_enough().then_some(arc)
    };
    let mark = |corner: &Corner, kind: Kind| AngleMark {
        text: units::corner_angle(corner.degrees()),
        saw: (kind != Kind::Inside).then(|| {
            let setting = units::corner_angle(corner.saw_setting());
            format!("saw {setting}")
        }),
        arcs: RADII
            .into_iter()
            .filter_map(|radius| arc(corner, kind, radius))
            .collect(),
    };
    let outside = corners.iter().map(|corner| {
        if corner.is_inward {
            return mark(corner, Kind::Inward);
        }
        let [mut best, other] = corner.outside().map(|corner| mark(&corner, Kind::Outside));
        best.arcs.extend(other.arcs);
        best
    });
    let inside = corners.iter().filter(|corner| !corner.is_inward);
    let inside = inside.map(|corner| mark(corner, Kind::Inside));
    outside.chain(inside).collect()
}

/// Where in the view the corners are that have an angle to show, in points.
pub fn corners_shown(camera: &Camera, viewport: DVec2, body: &Mesh, scale: f32) -> Vec<Pos2> {
    let corners = facing_corners(camera, body).into_iter();
    let places = corners.filter_map(|corner| camera.pixel_of(corner.at, viewport));
    places.map(|at| to_point(at, scale)).collect()
}

/// The corners on the sides that look towards the eye, those on the side seen best first.
fn facing_corners(camera: &Camera, body: &Mesh) -> Vec<Corner> {
    let facing = |corner: &Corner| -camera.sight_to(corner.at).normalize().dot(corner.face);
    let mut corners = Corner::of(body);
    corners.retain(|corner| facing(corner) > LEAST_FACING);
    corners.sort_by(|a, b| facing(b).total_cmp(&facing(a)));
    corners
}

impl Arc {
    pub fn color(&self) -> Color32 {
        match self.kind {
            Kind::Inside => SLOPE_COLOR,
            Kind::Outside | Kind::Inward => OUTSIDE_COLOR,
        }
    }

    fn is_large_enough(&self) -> bool {
        let mut points = self.points.iter();
        points.any(|point| point.distance(self.corner) >= LEAST_RADIUS)
    }

    /// Small squares all along it.
    pub fn space(&self) -> impl Iterator<Item = Rect> {
        self.points.iter().copied().map(square)
    }

    /// Small squares along the line that it starts on, if that is not an edge.
    pub fn line_space(&self) -> impl Iterator<Item = Rect> {
        let corner = self.corner;
        self.carried_on.into_iter().flat_map(move |end| {
            let steps = (end.distance(corner) / ROOM).ceil().max(1.0);
            (1..=steps as usize).map(move |step| square(corner.lerp(end, step as f32 / steps)))
        })
    }

    /// Where a label of the given size could go, best first: past the arc, from its middle outwards.
    /// Only where the body is all around may it go behind the corner, since elsewhere it would seem
    /// to be of the angle there.
    pub fn places(&self, size: Vec2) -> impl Iterator<Item = Rect> {
        let beyond = |from: Pos2, towards: Vec2| {
            let reach = GAP + towards.abs().dot(size) / 2.0;
            FURTHER.map(|further| {
                let center = from + towards * (reach + further);
                Rect::from_center_size(center, size)
            })
        };
        let middle = self.points.len() / 2;
        let past = FROM_MIDDLE.map(|step| {
            let point = self.points[middle.saturating_add_signed(step)];
            beyond(point, (point - self.corner).normalized())
        });
        let backwards = (self.corner - self.points[middle]).normalized();
        let behind = ASIDE.map(|turn| beyond(self.corner, Rot2::from_angle(turn) * backwards));
        let behind = behind.into_iter().filter(|_| self.kind == Kind::Inward);
        past.into_iter().chain(behind).flatten()
    }

    pub fn draw(&self, painter: &Painter) {
        let color = self.color();
        if let Some(end) = self.carried_on {
            dashed(painter, [self.corner, end], color);
        }
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, color)] {
            let stroke = Stroke::new(width, color);
            painter.add(Shape::line(self.points.clone(), stroke));
        }
    }
}

fn square(center: Pos2) -> Rect {
    Rect::from_center_size(center, Vec2::splat(ROOM))
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::*;
    use crate::viewport::box_edges::Edge;
    use crate::viewport::test_scene;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn marks(body: Mesh, middle: DVec3) -> Vec<AngleMark> {
        let camera = Camera::looking_at(middle, middle + DVec3::X * 120.0);
        angle_marks(&camera, VIEWPORT, &[body], 0, 1.0)
    }

    #[test]
    fn what_is_outside_comes_first_so_that_it_is_the_last_to_go_for_want_of_room() {
        let ramp = test_scene::bodies().remove(4);
        let marks = marks(ramp, DVec3::new(-80.0, 45.0, 12.0));
        let saws: Vec<_> = marks.iter().map(|mark| mark.saw.as_deref()).collect();
        assert_eq!(saws.len(), 4);
        assert!(saws[..2].contains(&Some("saw 36.87°")), "{saws:?}");
        assert!(saws[..2].contains(&Some("saw 53.13°")), "{saws:?}");
        assert_eq!(saws[2..], [None; 2]);
    }

    #[test]
    fn a_corner_with_the_body_all_around_it_has_one_angle_and_a_saw_setting() {
        // A slope running down onto the top of a plate that it is flush with.
        let edge = |to: DVec3, beside: DVec3| Edge {
            ends: [DVec3::ZERO, to],
            faces: [DVec3::X, beside],
        };
        let mut body = Mesh::default();
        body.edges = vec![
            edge(DVec3::new(0.0, 40.0, 30.0), DVec3::new(0.0, -0.6, 0.8)),
            edge(-DVec3::Y * 40.0, DVec3::Z),
        ];
        let marks = marks(body, DVec3::ZERO);
        let [mark] = &marks[..] else {
            panic!("{} angles", marks.len());
        };
        assert_eq!(mark.text, "143.13°");
        assert_eq!(mark.saw.as_deref(), Some("saw 53.13°"));
        assert!(!mark.arcs.is_empty());
    }
}
