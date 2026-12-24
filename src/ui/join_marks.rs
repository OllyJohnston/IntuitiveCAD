//! Marks where bodies touch or nearly do, and whether their sides are in line there. Green is exact,
//! and yellow is nearly. They show through everything, so that no body hides what is behind it.

use std::iter;
use std::sync::Arc;

use egui::{Color32, FontId, Galley, LayerId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::{DVec2, DVec3, DVec4};

use super::floor_tags::Space;
use super::{BACKDROP, is_under_panel, to_color, to_point};
use crate::units::LengthUnit;
use crate::viewport::camera::Camera;
use crate::viewport::floor_contact::Standing;
use crate::viewport::joins::{Join, Side};
use crate::viewport::picking::span_in_front;

/// How strongly the area where bodies touch is filled in.
const FILL_STRENGTH: f32 = 0.3;
const OUTLINE_WIDTH: f32 = 1.5;
/// Neither green nor yellow, as an edge that is far out is not in line, and may be meant.
const OUTLINE: Color32 = Color32::from_rgba_premultiplied(190, 190, 190, 190);
const FLUSH_WIDTH: f32 = 4.0;
/// The lines on either side of a step or a gap, which show it however far away it is.
const GAP_WIDTH: f32 = 2.0;
/// How strongly what is between them is filled in, so that it can still be seen.
const GAP_STRENGTH: f32 = 0.15;
const TEXT_SIZE: f32 = 13.0;
const PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Between a tag and what it is about.
const TAG_GAP: f32 = 8.0;
/// An area smaller than this on screen has no room for words that all is well.
const ROOM_FOR_PRAISE: f32 = 40.0;

/// Where one tag can go, best places first, and what it says.
struct Wish {
    text: String,
    color: Color32,
    /// The points to put it beside, and which way from there.
    beside: Vec<(Pos2, Vec2)>,
}

struct Tag {
    space: Rect,
    text: Arc<Galley>,
    color: Color32,
}

/// Everything there is to draw, with room found for it.
#[derive(Default)]
pub struct JoinMarks {
    shapes: Vec<Shape>,
    tags: Vec<Tag>,
}

/// Where things in space appear on screen.
#[derive(Clone, Copy)]
struct Seen<'a> {
    camera: &'a Camera,
    viewport: DVec2,
    scale: f32,
}

impl Seen<'_> {
    fn clip(self, point: DVec3) -> DVec4 {
        self.camera.clip_from_world(self.viewport) * point.extend(1.0)
    }

    fn place(self, clip: DVec4) -> Pos2 {
        let ndc = clip.truncate() / clip.w;
        let pixel = DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * self.viewport;
        to_point(pixel, self.scale)
    }

    /// The part of a line in front of the camera.
    fn line(self, ends: [DVec3; 2]) -> Option<[Pos2; 2]> {
        let [from, to] = ends.map(|end| self.clip(end));
        let span = span_in_front(from, to)?;
        Some(span.map(|share| self.place(from.lerp(to, share))))
    }

    /// The part of a flat shape without dents in front of the camera.
    fn polygon<const N: usize>(self, corners: [DVec3; N]) -> Vec<Pos2> {
        let corners = corners.map(|corner| self.clip(corner));
        let sides = (0..N).map(|index| (corners[index], corners[(index + 1) % N]));
        let visible = sides.filter_map(|(from, to)| Some((from, to, span_in_front(from, to)?)));
        visible
            .flat_map(|(from, to, [start, end])| {
                let left_at = (end < 1.0).then_some(end);
                let points = [Some(start), left_at].into_iter().flatten();
                points.map(move |share| self.place(from.lerp(to, share)))
            })
            .collect()
    }
}

impl JoinMarks {
    /// Finds room for the marks of every join in the space that is left. `viewport` is in pixels.
    pub fn place(
        ctx: &egui::Context,
        camera: &Camera,
        viewport: DVec2,
        joins: &[Join],
        unit: LengthUnit,
        space: &Space,
    ) -> Self {
        let seen = Seen {
            camera,
            viewport,
            scale: ctx.pixels_per_point(),
        };
        let mut marks = Self::default();
        let [mut warnings, mut praise] = [Vec::new(), Vec::new()];
        for join in joins {
            let lines: Vec<_> = join
                .outline
                .iter()
                .filter_map(|&ends| seen.line(ends))
                .collect();
            let Some(around) = bounds_of(&lines) else {
                continue;
            };
            let top = above(&lines);
            if join.is_touching() {
                let color = green().gamma_multiply(FILL_STRENGTH);
                marks
                    .shapes
                    .push(tint(seen, join.area.iter().copied(), color));
                marks.shapes.extend(
                    lines.iter().map(|&line| {
                        Shape::line_segment(line, Stroke::new(OUTLINE_WIDTH, OUTLINE))
                    }),
                );
                let sides = marks.show_sides(seen, join);
                warnings.extend(steps(&sides, around.center(), unit));
                if around.size().max_elem() >= ROOM_FOR_PRAISE {
                    praise.push(Wish {
                        text: "Touching".into(),
                        color: green(),
                        beside: top,
                    });
                    if join.is_flush() {
                        praise.extend(flush_ends(&sides, around.center()));
                    }
                }
            } else {
                let across = join.towards * join.apart;
                marks.shapes.extend(distance(seen, &join.outline, across));
                warnings.push(Wish {
                    text: describe_apart(join.apart, unit),
                    color: yellow(),
                    beside: top,
                });
            }
        }
        for wish in warnings.into_iter().chain(praise) {
            marks.tags.extend(marks.fit(ctx, wish, space));
        }
        marks
    }

    /// Marks sides that are in line with those of a body further away, given the lines around them.
    pub fn show_in_line(
        &mut self,
        ctx: &egui::Context,
        camera: &Camera,
        viewport: DVec2,
        outlines: &[[DVec3; 2]],
    ) {
        let seen = Seen {
            camera,
            viewport,
            scale: ctx.pixels_per_point(),
        };
        let lines = outlines.iter().filter_map(|&ends| seen.line(ends));
        let stroke = Stroke::new(FLUSH_WIDTH, green());
        self.shapes
            .extend(lines.map(|line| Shape::line_segment(line, stroke)));
    }

    /// Draws every side that is in line or nearly, and returns those that are in view with where
    /// they are.
    fn show_sides<'a>(&mut self, seen: Seen<'_>, join: &'a Join) -> Vec<(&'a Side, [Pos2; 2])> {
        let sides = join.sides.iter();
        let sides: Vec<_> = sides
            .filter_map(|side| Some((side, seen.line(side.ends)?)))
            .collect();
        for (side, line) in &sides {
            if side.out > 0.0 {
                let step = side.outwards * side.out;
                self.shapes.extend(distance(seen, &[side.ends], step));
            } else {
                let stroke = Stroke::new(FLUSH_WIDTH, green());
                self.shapes.push(Shape::line_segment(*line, stroke));
            }
        }
        sides
    }

    /// Lays a tag out in the first place that is free, if there is one.
    fn fit(&self, ctx: &egui::Context, wish: Wish, space: &Space) -> Option<Tag> {
        let Wish {
            text,
            color,
            beside,
        } = wish;
        let painter = ctx.layer_painter(LayerId::background());
        let text = painter.layout_no_wrap(text, FontId::proportional(TEXT_SIZE), color);
        let size = text.size() + 2.0 * PADDING;
        let is_free = |tag: &Rect| {
            let tags = self.tags.iter().map(|tag| &tag.space);
            space.room.contains_rect(*tag)
                && !tags.chain(&space.taken).any(|other| other.intersects(*tag))
                && !is_under_panel(ctx, *tag)
        };
        let places = beside.into_iter().map(|(point, away)| {
            // Just far enough for all of the tag to be on that side of the point.
            let half = size / 2.0;
            let reach = (half.x * away.x).abs() + (half.y * away.y).abs();
            Rect::from_center_size(point + away * (reach + TAG_GAP), size)
        });
        let space = places.into_iter().find(is_free)?;
        Some(Tag { space, text, color })
    }

    /// The space that the tags take up, for other labels to keep clear of.
    pub fn taken(&self) -> impl Iterator<Item = Rect> {
        self.tags.iter().map(|tag| tag.space)
    }

    pub fn draw(self, ctx: &egui::Context) {
        // Beneath the panels, and out of the way of the pointer.
        let painter = ctx.layer_painter(LayerId::background());
        painter.extend(self.shapes);
        for Tag { space, text, color } in self.tags {
            let border = Stroke::new(1.0, color);
            painter.rect(space, 4, BACKDROP, border, StrokeKind::Inside);
            painter.galley(space.min + PADDING, text, color);
        }
    }
}

/// How far bodies are apart that nearly touch, or how far one reaches into the other.
pub fn describe_apart(apart: f64, unit: LengthUnit) -> String {
    let name = if apart < 0.0 { "Overlap" } else { "Gap" };
    format!("{name} {}", unit.describe(apart.abs()).to_lowercase())
}

/// The same colours that show whether a body touches the floor.
pub fn green() -> Color32 {
    to_color(Standing::Touching.color())
}

pub fn yellow() -> Color32 {
    to_color(Standing::Above(0.0).color())
}

/// A tint over all of these areas as one shape, as separate ones would show seams.
fn tint<const N: usize>(
    seen: Seen<'_>,
    areas: impl IntoIterator<Item = [DVec3; N]>,
    color: Color32,
) -> Shape {
    let mut mesh = egui::Mesh::default();
    for corners in areas {
        let first = mesh.vertices.len() as u32;
        let corners = seen.polygon(corners);
        for next in 2..corners.len() as u32 {
            mesh.add_triangle(first, first + next - 1, first + next);
        }
        for corner in corners {
            mesh.colored_vertex(corner, color);
        }
    }
    Shape::mesh(mesh)
}

/// Shows how far it is from these lines to where they would be `across` from there. Only the lines
/// on either side are solid, so that what is between them can be seen.
fn distance(seen: Seen<'_>, lines: &[[DVec3; 2]], across: DVec3) -> Vec<Shape> {
    let between = lines.iter().map(|&[a, b]| [a, b, b + across, a + across]);
    let tint = tint(seen, between, yellow().gamma_multiply(GAP_STRENGTH));
    let further = lines.iter().map(|line| line.map(|end| end + across));
    let sides = lines.iter().copied().chain(further);
    let sides = sides.filter_map(|line| seen.line(line));
    let stroke = Stroke::new(GAP_WIDTH, yellow());
    iter::once(tint)
        .chain(sides.map(|line| Shape::line_segment(line, stroke)))
        .collect()
}

fn bounds_of(lines: &[[Pos2; 2]]) -> Option<Rect> {
    let points = lines.iter().flatten().copied();
    (!lines.is_empty()).then(|| Rect::from_points(&points.collect::<Vec<_>>()))
}

fn middle_of([from, to]: [Pos2; 2]) -> Pos2 {
    from + (to - from) / 2.0
}

/// Places above and then below a shape, given the lines around it.
fn above(lines: &[[Pos2; 2]]) -> Vec<(Pos2, Vec2)> {
    let middles = || lines.iter().map(|&line| middle_of(line));
    let highest = middles().min_by(|a, b| a.y.total_cmp(&b.y));
    let lowest = middles().max_by(|a, b| a.y.total_cmp(&b.y));
    let above = highest.map(|point| (point, Vec2::UP));
    above
        .into_iter()
        .chain(lowest.map(|point| (point, Vec2::DOWN)))
        .collect()
}

/// Places beside a line, on the far side from `center` and then towards it.
fn beside(line: [Pos2; 2], center: Pos2) -> Vec<(Pos2, Vec2)> {
    let along = (line[1] - line[0]).normalized();
    let away = along.rot90();
    let away = if away.dot(middle_of(line) - center) < 0.0 {
        -away
    } else {
        away
    };
    let places = [0.5, 0.25, 0.75].map(|share| line[0] + (line[1] - line[0]) * share);
    let outside = places.map(|place| (place, away));
    outside
        .into_iter()
        .chain(places.map(|place| (place, -away)))
        .collect()
}

/// Says how far out each side is, once for all that are on the same side of the bodies.
fn steps(sides: &[(&Side, [Pos2; 2])], center: Pos2, unit: LengthUnit) -> Vec<Wish> {
    let mut told: Vec<(DVec3, String)> = Vec::new();
    let mut wishes = Vec::new();
    for (side, line) in sides.iter().filter(|(side, _)| side.out > 0.0) {
        let text = format!("{} out", unit.describe(side.out));
        let is_told = |(way, before): &(DVec3, String)| {
            way.abs_diff_eq(side.outwards, 1e-6) && *before == text
        };
        if !told.iter().any(is_told) {
            told.push((side.outwards, text.clone()));
            wishes.push(Wish {
                text,
                color: yellow(),
                beside: beside(*line, center),
            });
        }
    }
    wishes
}

/// Says beside the sides furthest to the left and right on screen that they are in line.
fn flush_ends(sides: &[(&Side, [Pos2; 2])], center: Pos2) -> Vec<Wish> {
    let x = |line: [Pos2; 2]| middle_of(line).x;
    let compare = |a: &&(&Side, [Pos2; 2]), b: &&(&Side, [Pos2; 2])| x(a.1).total_cmp(&x(b.1));
    let ends = [sides.iter().min_by(compare), sides.iter().max_by(compare)];
    ends.into_iter()
        .flatten()
        .map(|(_, line)| Wish {
            text: "Lined up".into(),
            color: green(),
            beside: beside(*line, center),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;
    use crate::shape_maker::Placed;
    use crate::ui::test_support::Screen;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::joins;
    use crate::viewport::mesh::Mesh;

    const SIZE: Vec2 = vec2(1280.0, 800.0);

    fn block(min: DVec3) -> Mesh {
        let size = DVec3::new(30.0, 30.0, 20.0);
        Placed::Box { min, size }.preview()
    }

    fn joins(meshes: [&Mesh; 2]) -> Vec<Join> {
        let [one, other] = meshes.map(|mesh| (mesh, FloorContact::of(mesh).expect("not empty")));
        joins::between((one.0, &one.1), (other.0, &other.1))
    }

    /// Marks a block and another one that starts here, and returns what is on the screen and the
    /// space the tags take up.
    fn marked(at: DVec3, camera: &Camera, taken: Vec<Rect>) -> (Screen, Vec<Rect>) {
        let joins = joins([&block(DVec3::ZERO), &block(at)]);
        let mut screen = Screen::new(SIZE);
        let mut tags = Vec::new();
        screen.settle(&mut |ctx| {
            let space = Space {
                room: ctx.content_rect(),
                taken: taken.clone(),
            };
            let viewport = DVec2::new(SIZE.x.into(), SIZE.y.into());
            let unit = LengthUnit::Millimetre;
            let marks = JoinMarks::place(ctx, camera, viewport, &joins, unit, &space);
            tags = marks.taken().collect();
            marks.draw(ctx);
        });
        (screen, tags)
    }

    fn count(screen: &Screen, words: &str) -> usize {
        screen
            .words
            .iter()
            .filter(|(shown, _)| shown == words)
            .count()
    }

    /// From in front to the right, and from behind to the left.
    fn views() -> [Camera; 2] {
        let middle = DVec3::new(15.0, 30.0, 10.0);
        [DVec3::new(70.0, -80.0, 70.0), DVec3::new(-70.0, 80.0, 70.0)]
            .map(|away| Camera::looking_at(middle, middle + away))
    }

    #[test]
    fn a_step_is_told_on_both_sides_from_wherever_it_is_seen() {
        for camera in views() {
            let (screen, tags) = marked(DVec3::new(1.0, 30.0, 0.0), &camera, vec![]);
            assert_eq!(count(&screen, "1 mm out"), 2, "{:?}", screen.words);
            assert_eq!(count(&screen, "Touching"), 1);
            assert_eq!(count(&screen, "Lined up"), 0);
            for (index, tag) in tags.iter().enumerate() {
                assert!(tags[..index].iter().all(|other| !other.intersects(*tag)));
            }
        }
    }

    #[test]
    fn sides_in_line_and_gaps_are_told() {
        for camera in views() {
            let (screen, _) = marked(DVec3::Y * 30.0, &camera, vec![]);
            assert_eq!(count(&screen, "Lined up"), 2);
            assert_eq!(count(&screen, "Touching"), 1);
            for (at, words) in [(31.0, "Gap 1 mm"), (29.0, "Overlap 1 mm")] {
                let (screen, _) = marked(DVec3::Y * at, &camera, vec![]);
                let words_shown: Vec<_> = screen.words.iter().map(|(words, _)| words).collect();
                assert_eq!(words_shown, [words]);
            }
            let (screen, _) = marked(DVec3::Y * 50.0, &camera, vec![]);
            assert!(screen.words.is_empty() && screen.shapes.is_empty());
        }
    }

    #[test]
    fn a_gap_or_a_step_can_be_seen_through_with_a_line_on_either_side() {
        // Close up, where covering it would hide most of what there is to see.
        let middle = DVec3::new(15.0, 31.0, 10.0);
        let camera = Camera::looking_at(middle, middle + DVec3::new(30.0, -25.0, 25.0));
        for (at, lines) in [([0.0, 32.5, 0.0], 16), ([1.5, 30.0, 0.0], 4)] {
            let (screen, _) = marked(DVec3::from_array(at), &camera, vec![]);
            let yellows = screen.shapes.iter().filter(|shape| match shape {
                Shape::LineSegment { stroke, .. } => {
                    let is_yellow = stroke.color == yellow();
                    assert!(!is_yellow || stroke.width <= 2.5, "{at:?}");
                    is_yellow
                }
                Shape::Mesh(mesh) => {
                    let mut colors = mesh.vertices.iter().map(|vertex| vertex.color);
                    assert!(colors.all(|color| color.a() < 100), "{at:?}");
                    false
                }
                Shape::Path(path) => panic!("{at:?}: covered by {:?}", path.fill),
                _ => false,
            });
            // The edges that both blocks have in the same place come from each of them.
            assert_eq!(yellows.count(), lines, "{at:?}");
        }
    }

    #[test]
    fn lined_up_is_only_said_of_all_sides_together() {
        for camera in views() {
            for at in [DVec3::new(5.0, 30.0, 0.0), DVec3::new(0.0, 30.0, 7.0)] {
                let (screen, _) = marked(at, &camera, vec![]);
                let shown: Vec<_> = screen.words.iter().map(|(words, _)| words).collect();
                assert_eq!(shown, ["Touching"], "{at}");
            }
        }
    }

    #[test]
    fn only_edges_in_line_are_green() {
        for camera in views() {
            for (at, flush) in [
                ([12.0, 30.0, 9.0], 0),
                ([5.0, 30.0, 0.0], 2),
                ([0.0, 30.0, 0.0], 4),
            ] {
                let (screen, _) = marked(DVec3::from_array(at), &camera, vec![]);
                let is_green = |shape: &&Shape| matches!(shape, Shape::LineSegment { stroke, .. } if stroke.color == green());
                let count = screen.shapes.iter().filter(is_green).count();
                assert_eq!(count, flush, "{at:?}");
            }
        }
    }

    #[test]
    fn tags_keep_clear_of_what_is_there_already() {
        let [camera, _] = views();
        let at = DVec3::new(1.0, 30.0, 0.0);
        let (_, before) = marked(at, &camera, vec![]);
        let (screen, after) = marked(at, &camera, before.clone());
        let is_clear = |tag: &Rect| before.iter().all(|other| !other.intersects(*tag));
        assert!(after.iter().all(is_clear));
        assert_eq!(count(&screen, "1 mm out"), 2, "elsewhere, but not left out");
    }

    #[test]
    fn from_far_away_only_what_is_wrong_is_put_into_words() {
        let middle = DVec3::new(15.0, 30.0, 10.0);
        let camera = Camera::looking_at(middle, middle + DVec3::new(900.0, -900.0, 900.0));
        let (screen, _) = marked(DVec3::new(1.0, 30.0, 0.0), &camera, vec![]);
        assert!(count(&screen, "1 mm out") > 0 && count(&screen, "Touching") == 0);
    }

    #[test]
    fn marks_stay_when_part_of_them_is_behind_the_camera() {
        // Over the front block, looking along the line where the two meet.
        let eye = DVec3::new(15.0, 28.0, 24.0);
        let camera = Camera::looking_at(eye + DVec3::new(10.0, 2.0, -3.0), eye);
        let (screen, _) = marked(DVec3::Y * 30.0, &camera, vec![]);
        let is_filled = |shape: &Shape| matches!(shape, Shape::Mesh(mesh) if !mesh.is_empty());
        assert!(screen.shapes.iter().any(is_filled));
        let points = screen.shapes.iter().map(Shape::visual_bounding_rect);
        assert!(points.into_iter().all(|space| space.is_finite()));
    }
}
