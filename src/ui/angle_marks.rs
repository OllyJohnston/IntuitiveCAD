//! How wide the corners beside a slope are, inside and out, each with an arc across it.

use egui::emath::Rot2;
use egui::{Color32, LayerId, Painter, Pos2, Rect, Shape, Stroke, Vec2};
use glam::{DVec2, DVec3};

use super::size_handles::dashed;
use super::size_labels::{LINE_WIDTH, OUTLINE_WIDTH, SLOPE_COLOR};
use super::turn_rings::Seen;
use super::{BACKDROP, to_point};
use crate::units;
use crate::viewport::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use crate::viewport::corners::{Corner, all_round};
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
/// How many millimetres apart two ways to work out the same corner may put it.
const SAME_PLACE: f64 = 1e-3;
/// The same in the view, in points.
const SAME_PIXEL: f32 = 0.5;
/// How far an edge is carried on past its corner, as a multiple of how far out the arc is.
const CARRIED_ON: f64 = 1.4;
pub(super) const OUTSIDE_COLOR: Color32 = Color32::from_rgb(255, 165, 80);
/// Of the corner that the angle being typed is of.
pub(super) const LIT_COLOR: Color32 = Color32::WHITE;
/// Enough to stand out from the color of what is selected, with the body still in view beneath it.
const LIT_TINT: u8 = 90;
/// How far from the corner that goes, in points, which is past the square there to drag. The second
/// is for when something is in the way.
const LIT_RADII: [f64; 2] = [52.0, 26.0];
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

#[derive(Clone)]
pub struct AngleMark {
    pub text: String,
    /// Where the arc may go, best first.
    pub arcs: Vec<Arc>,
}

/// What an arc runs across.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Kind {
    /// The body.
    Inside,
    /// The same, for the corner whose angle is being typed.
    Lit,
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

/// The angles outside the corners in sight of the body at index `measured`, and apart from those the
/// ones inside them, each time with the side that is seen best first. `viewport` is in pixels, of
/// which there are `scale` to a point.
pub fn angle_marks(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    measured: usize,
    scale: f32,
) -> [Vec<AngleMark>; 2] {
    let corners = facing_corners(camera, bodies[measured].before_blends());
    let view = View {
        camera,
        viewport,
        bodies,
        scale,
    };
    let mark = |corners: &[Corner], kind: Kind| AngleMark {
        text: units::corner_angle(corners[0].degrees()),
        arcs: corners
            .iter()
            .flat_map(|corner| RADII.into_iter().map(move |radius| (corner, radius)))
            .filter_map(|(corner, radius)| view.arc(corner, kind, radius))
            .collect(),
    };
    // One of those that are the same all round says it for all, wherever there is room for that.
    let corners = all_round(corners);
    let outside = corners.iter().map(|corners| {
        if corners[0].is_inward {
            return mark(corners, Kind::Inward);
        }
        let outside: Vec<_> = corners.iter().flat_map(Corner::outside).collect();
        mark(&outside, Kind::Outside)
    });
    let inside = corners.iter().filter(|corners| !corners[0].is_inward);
    let inside = inside.map(|corners| mark(corners, Kind::Inside));
    [outside.collect(), inside.collect()]
}

/// How the bodies are looked at.
struct View<'a> {
    camera: &'a Camera,
    /// In pixels, of which there are `scale` to a point.
    viewport: DVec2,
    bodies: &'a [Mesh],
    scale: f32,
}

impl View<'_> {
    fn to_screen(&self, point: DVec3) -> Option<Pos2> {
        Some(to_point(
            self.camera.pixel_of(point, self.viewport)?,
            self.scale,
        ))
    }

    /// Where a point is, if nothing is in front of it.
    fn seen(&self, point: DVec3) -> Option<Pos2> {
        let is_seen = is_seen(self.camera, self.viewport, point, self.bodies);
        is_seen.then(|| self.to_screen(point)).flatten()
    }

    /// The arc this far from a corner, in points, if all of it is in sight.
    fn arc(&self, corner: &Corner, kind: Kind, radius: f64) -> Option<Arc> {
        let pixel = self.camera.sight_to(corner.at).length()
            * millimetres_per_pixel_at_unit_depth(self.viewport)
            * f64::from(self.scale);
        let radius = radius.max(SHORTEST / corner.degrees().to_radians()) * pixel;
        let radius = radius.min(corner.reach * LARGEST_SHARE);
        let share = |piece| f64::from(piece) / f64::from(PIECES);
        let points =
            (0..=PIECES).map(|piece| self.seen(corner.at + corner.towards(share(piece)) * radius));
        let past = || corner.at + corner.towards(0.0) * radius * CARRIED_ON;
        let carried_on = match kind {
            Kind::Outside => Some(self.seen(past())?),
            Kind::Inside | Kind::Lit | Kind::Inward => None,
        };
        let arc = Arc {
            kind,
            corner: self.to_screen(corner.at)?,
            carried_on,
            points: points.collect::<Option<_>>()?,
        };
        arc.is_large_enough().then_some(arc)
    }

    /// The one to light up out of those at the ends of an edge.
    fn lit_arc(&self, measured: usize, edge: [DVec3; 2]) -> Option<Arc> {
        let mut corners = facing_corners(self.camera, self.bodies[measured].before_blends());
        corners.retain(|corner| {
            let is_at = |end: &DVec3| end.abs_diff_eq(corner.at, SAME_PLACE);
            !corner.is_inward && edge.iter().any(is_at)
        });
        let arcs = LIT_RADII.into_iter().flat_map(|radius| {
            let arc = move |corner| self.arc(corner, Kind::Lit, radius);
            corners.iter().filter_map(arc)
        });
        arcs.into_iter().next()
    }
}

/// Lights up the corner at either end of `edge` on the body at index `measured`, on the side that is
/// seen best, if one is in sight. If one of the arcs `shown` is there already, that one lights up.
pub fn light_corner<'a>(
    ctx: &egui::Context,
    Seen { camera, viewport }: Seen<'_>,
    bodies: &[Mesh],
    measured: usize,
    edge: [DVec3; 2],
    shown: impl Iterator<Item = &'a Arc>,
) {
    let view = View {
        camera,
        viewport,
        bodies,
        scale: ctx.pixels_per_point(),
    };
    let Some(arc) = view.lit_arc(measured, edge) else {
        return;
    };
    let arc = arc.in_place_of(shown);
    let painter = ctx.layer_painter(LayerId::background());
    let tint = Color32::from_white_alpha(LIT_TINT);
    let within = [vec![arc.corner], arc.points.clone()].concat();
    painter.add(Shape::convex_polygon(within, tint, Stroke::NONE));
    arc.draw(&painter);
}

/// Where in the view the corners are that have an angle to show, in points.
pub fn corners_shown(camera: &Camera, viewport: DVec2, body: &Mesh, scale: f32) -> Vec<Pos2> {
    let corners = facing_corners(camera, body.before_blends()).into_iter();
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
            Kind::Lit => LIT_COLOR,
            Kind::Outside | Kind::Inward => OUTSIDE_COLOR,
        }
    }

    /// The same, but along whichever of these goes across the inside of its corner.
    fn in_place_of<'a>(self, mut shown: impl Iterator<Item = &'a Self>) -> Self {
        let is_same = |other: &&Self| {
            other.kind == Kind::Inside && other.corner.distance(self.corner) < SAME_PIXEL
        };
        match shown.find(is_same) {
            Some(other) => Self {
                points: other.points.clone(),
                ..self
            },
            None => self,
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
    use super::*;
    use crate::viewport::box_edges::Edge;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::sizes::Sizes;
    use crate::viewport::test_scene;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn marks(body: Mesh, middle: DVec3) -> [Vec<AngleMark>; 2] {
        let camera = Camera::looking_at(middle, middle + DVec3::X * 120.0);
        angle_marks(&camera, VIEWPORT, &[body], 0, 1.0)
    }

    #[test]
    fn what_is_outside_is_apart_from_what_is_inside() {
        let ramp = test_scene::bodies().remove(4);
        let marks = marks(ramp, DVec3::new(-80.0, 45.0, 12.0));
        let words = marks.map(|marks| {
            let mut words: Vec<_> = marks.into_iter().map(|mark| mark.text).collect();
            words.sort_unstable();
            words
        });
        assert_eq!(words, [["126.87°", "143.13°"], ["36.87°", "53.13°"]]);
    }

    #[test]
    fn the_corner_at_the_foot_of_a_slope_lights_up_from_wherever_a_side_of_it_is_seen() {
        let ramp = test_scene::bodies().remove(4);
        let contact = FloorContact::of(&ramp).expect("not empty");
        let wedge = Sizes::of(&ramp, &contact).wedge.expect("a triangle");
        let middle = DVec3::new(-80.0, 45.0, 12.0);
        let arc_from = |towards: DVec3, bodies: &[Mesh]| {
            let camera = Camera::looking_at(middle, middle + towards * 120.0);
            let view = View {
                camera: &camera,
                viewport: VIEWPORT,
                bodies,
                scale: 1.0,
            };
            let arc = view.lit_arc(0, wedge.foot())?;
            let foot = wedge.foot().map(|at| camera.pixel_of(at, VIEWPORT));
            Some((arc, foot.map(|at| to_point(at.expect("in view"), 1.0))))
        };
        let only = std::slice::from_ref(&ramp);
        for (towards, end) in [
            (DVec3::X, 1),
            (-DVec3::X, 0),
            (DVec3::new(1.0, 0.5, 0.5), 1),
        ] {
            let (arc, foot) = arc_from(towards, only).expect("in sight");
            assert_eq!(arc.color(), LIT_COLOR);
            assert!(arc.corner.distance(foot[end]) < 0.1, "{towards}");
            let reach = arc.points[0].distance(arc.corner);
            assert!((30.0..60.0).contains(&reach), "{reach} from {towards}");
        }
        let camera = Camera::looking_at(middle, middle + DVec3::X * 120.0);
        let shown = angle_marks(&camera, VIEWPORT, only, 0, 1.0).concat();
        let shown = || shown.iter().map(|mark| &mark.arcs[0]);
        let (arc, _) = arc_from(DVec3::X, only).expect("in sight");
        let inside = shown()
            .find(|other| other.kind == Kind::Inside && other.corner.distance(arc.corner) < 0.1);
        let inside = inside.expect("the angle there").points.clone();
        assert_ne!(arc.points, inside);
        let in_place = arc.in_place_of(shown());
        assert_eq!((in_place.kind, in_place.points), (Kind::Lit, inside));
        assert!(arc_from(-DVec3::Y, only).is_none(), "seen edge on");
        let wall = test_scene::block([[-60.0, 0.0, 0.0], [5.0, 100.0, 60.0]]);
        let hidden = [ramp.clone(), wall];
        assert!(arc_from(DVec3::X, &hidden).is_none(), "behind a wall");
    }

    #[test]
    fn a_shape_with_equal_sides_has_its_angle_only_once() {
        let polygon = |sides: u32, longest: f64| {
            let polygon = Polygon {
                sides,
                across: 40.0,
                has_point_down: false,
            };
            let corners: Vec<_> = polygon.upright().corners().collect();
            // Stretched, it still has the same angle at four corners, but no longer all round.
            let place = |at: DVec2| DVec3::new(0.0, at.x * longest, at.y);
            let ends = corners.iter().zip(corners.iter().cycle().skip(1));
            let mut body = Mesh::default();
            let edges = ends.map(|(from, to)| {
                let ends = [place(*from), place(*to)];
                let along = ends[1] - ends[0];
                Edge {
                    ends,
                    faces: [DVec3::X, along.cross(DVec3::X).normalize()],
                }
            });
            body.edges = edges.collect();
            marks(body, DVec3::ZERO)
        };
        for (sides, angle) in [(3, "60°"), (6, "120°"), (12, "150°")] {
            let [outside, inside] = polygon(sides, 1.0);
            assert_eq!((outside.len(), inside.len()), (1, 1), "{sides}");
            assert_eq!(inside[0].text, angle);
            // It goes at any of them, wherever there is room.
            assert!(inside[0].arcs.len() >= sides as usize, "{sides}");
        }
        assert_eq!(polygon(6, 1.5)[1].len(), 6);
    }

    #[test]
    fn a_corner_with_the_body_all_around_it_has_one_angle() {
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
        let [outside, inside] = marks(body, DVec3::ZERO);
        assert!(inside.is_empty());
        let [mark] = &outside[..] else {
            panic!("{} angles", outside.len());
        };
        assert_eq!(mark.text, "143.13°");
        assert!(!mark.arcs.is_empty());
    }
}
