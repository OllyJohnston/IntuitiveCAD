//! How wide the corners beside a slope are, each with an arc across it.

use egui::emath::Rot2;
use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use glam::DVec2;

use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH};
use super::{BACKDROP, to_point};
use crate::units;
use crate::viewport::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use crate::viewport::corners::Corner;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::is_seen;

/// How far from its corner an arc is, in points, when seen straight on. The first is preferred, and
/// the others are for when something is in the way there.
const RADII: [f64; 4] = [30.0, 45.0, 60.0, 22.0];
/// In a narrow corner an arc goes further out until it is this long, in points.
const SHORTEST: f64 = 12.0;
/// The most of the shorter edge that an arc takes up.
const LARGEST_SHARE: f64 = 0.45;
/// An arc nearer its corner than this, in points, is too small to make out.
const LEAST_RADIUS: f32 = 8.0;
/// How much a side must look towards the eye for its corners to be told apart.
const LEAST_FACING: f64 = 0.15;
const PIECES: usize = 16;
/// How wide the space along an arc is, in points.
const ROOM: f32 = 6.0;
/// Between an arc, or its corner, and the label.
const GAP: f32 = 6.0;
/// How much further from there a label may go to find room, in points.
const FURTHER: [f32; 4] = [0.0, 10.0, 20.0, 32.0];
/// Which ways from straight behind its corner a label may go, in radians.
const ASIDE: [f32; 5] = [0.0, 0.6, -0.6, 1.2, -1.2];

pub struct AngleMark {
    pub text: String,
    /// Where the arc may go, best first.
    pub arcs: Vec<Arc>,
}

/// Runs across a corner from one edge to the other, in points.
#[derive(Clone, Debug)]
pub struct Arc {
    corner: Pos2,
    pub points: Vec<Pos2>,
}

/// One for each corner in sight of the body at index `measured`, those on the side that is seen best
/// first. `viewport` is in pixels, of which there are `scale` to a point.
pub fn angle_marks(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    measured: usize,
    scale: f32,
) -> Vec<AngleMark> {
    let body = &bodies[measured];
    let edges: Vec<_> = body.edges.iter().chain(&body.hollows).collect();
    let facing = |corner: &Corner| -camera.sight_to(corner.at).normalize().dot(corner.face);
    let mut corners = Corner::among(&edges);
    corners.retain(|corner| facing(corner) > LEAST_FACING);
    corners.sort_by(|a, b| facing(b).total_cmp(&facing(a)));
    let arc = |corner: &Corner, radius: f64| {
        let pixel = camera.sight_to(corner.at).length()
            * millimetres_per_pixel_at_unit_depth(viewport)
            * f64::from(scale);
        let radius = radius.max(SHORTEST / corner.degrees().to_radians()) * pixel;
        let radius = radius.min(corner.reach * LARGEST_SHARE);
        let to_screen = |point| Some(to_point(camera.pixel_of(point, viewport)?, scale));
        let points = (0..=PIECES).map(|piece| {
            let share = piece as f64 / PIECES as f64;
            let point = corner.at + corner.towards(share) * radius;
            let is_seen = is_seen(camera, viewport, point, bodies);
            is_seen.then(|| to_screen(point)).flatten()
        });
        let arc = Arc {
            corner: to_screen(corner.at)?,
            points: points.collect::<Option<_>>()?,
        };
        arc.is_large_enough().then_some(arc)
    };
    let marks = corners.iter().map(|corner| AngleMark {
        text: units::corner_angle(corner.degrees()),
        arcs: RADII
            .into_iter()
            .filter_map(|radius| arc(corner, radius))
            .collect(),
    });
    marks.collect()
}

impl Arc {
    fn is_large_enough(&self) -> bool {
        let mut points = self.points.iter();
        points.any(|point| point.distance(self.corner) >= LEAST_RADIUS)
    }

    /// Small squares all along it.
    pub fn space(&self) -> impl Iterator<Item = Rect> {
        let around = |point: &Pos2| Rect::from_center_size(*point, Vec2::splat(ROOM));
        self.points.iter().map(around)
    }

    /// Where a label of the given size could go, best first: past the arc, from its middle outwards,
    /// or behind the corner.
    pub fn places(&self, size: Vec2) -> impl Iterator<Item = Rect> {
        let beyond = |from: Pos2, towards: Vec2| {
            let reach = GAP + towards.abs().dot(size) / 2.0;
            FURTHER.map(|further| {
                let center = from + towards * (reach + further);
                Rect::from_center_size(center, size)
            })
        };
        let middle = PIECES / 2;
        let past = [middle, middle / 2, PIECES - middle / 2].map(|piece| self.points[piece]);
        let past = past.map(|point| beyond(point, (point - self.corner).normalized()));
        let backwards = (self.corner - self.points[middle]).normalized();
        let behind = ASIDE.map(|turn| beyond(self.corner, Rot2::from_angle(turn) * backwards));
        past.into_iter().chain(behind).flatten()
    }

    pub fn draw(&self, painter: &Painter, color: Color32) {
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, color)] {
            let stroke = Stroke::new(width, color);
            painter.add(Shape::line(self.points.clone(), stroke));
        }
    }
}
