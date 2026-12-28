//! A tag beneath each body saying exactly how it stands on the floor.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, LayerId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::{DVec2, DVec3};

use super::{BACKDROP, shift_into, to_color};
use crate::units::LengthUnit;
use crate::viewport::camera::{Camera, corners_of, millimetres_per_pixel_at_unit_depth};
use crate::viewport::floor_contact::{FloorContact, Standing};
use crate::viewport::guides::OVERHANG_COLOR;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::{body_under, is_in_sight};
use crate::workspace::Workspace;

const TEXT_SIZE: f32 = 13.0;
const PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Between a body's base and its tag, and between tags that would otherwise overlap.
const GAP: f32 = 8.0;
const STACK_GAP: f32 = 2.0;
/// Any further from its body than this, a tag would seem to have nothing to do with it.
const FURTHEST: f32 = 200.0;
/// In how many places along each edge of a base to look for the spot nearest to its tag.
const SAMPLES: usize = 16;
/// How far above the floor, in pixels, that spot is checked, so that a body standing in front with
/// the slightest gap beneath it still covers what is behind.
const LIFT: f64 = 4.0;

/// Where tags may go.
pub struct Space {
    pub room: Rect,
    /// What they must keep clear of.
    pub taken: Vec<Rect>,
}

#[cfg(test)]
impl Space {
    /// Room with nothing in it yet.
    pub fn all_of(room: Rect) -> Self {
        let taken = Vec::new();
        Self { room, taken }
    }
}

/// Draws a tag for every body in view, except those that are `quiet` and where it would seem to
/// belong to another one. `contacts` and `quiet` have one for each of the `bodies`, in the same
/// order, and `viewport` is in pixels.
/// Returns the space taken so far.
pub fn show(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    (contacts, quiet): (&[FloorContact], &[bool]),
    workspace: &Workspace,
    Space { room, mut taken }: Space,
) -> Vec<Rect> {
    // Beneath the panels, and out of the way of the pointer.
    let painter = ctx.layer_painter(LayerId::background());
    let joins: Vec<_> = contacts.iter().map(|_| painter.add(Shape::Noop)).collect();
    for (index, (contact, join)) in contacts.iter().zip(joins).enumerate() {
        if quiet[index] {
            continue;
        }
        let Some(base) = foot(ctx, camera, viewport, contact) else {
            continue;
        };
        let to_pixel = |at: Pos2| {
            let at = at * ctx.pixels_per_point();
            DVec2::new(at.x.into(), at.y.into())
        };
        if is_covered(camera, viewport, bodies, index, contact, to_pixel(base)) {
            continue;
        }
        let color = to_color(contact.standing.color());
        let text = painter.layout_job(wording(contact, workspace, color));
        let size = text.size() + 2.0 * PADDING;
        let wanted = Align2::CENTER_TOP.anchor_size(base + Vec2::new(0.0, GAP), size);
        let nearest = wanted.translate(shift_into(room, wanted));
        let is_on_another = |tag: &Rect| {
            let beneath = body_under(camera.ray(to_pixel(tag.center()), viewport), bodies);
            beneath.is_some_and(|body| body != index)
        };
        let clear = clear_places(&taken, nearest, room).find(|tag| !is_on_another(tag));
        let Some(tag) = clear else {
            continue;
        };
        taken.push(tag);
        if tag != nearest {
            // Beneath every tag, whichever order they come in.
            let line = [base, tag.clamp(base)];
            painter.set(join, Shape::line_segment(line, Stroke::new(1.0, color)));
        }
        painter.rect(
            tag,
            4,
            BACKDROP,
            Stroke::new(1.0, color),
            StrokeKind::Inside,
        );
        painter.galley(tag.min + PADDING, text, color);
    }
    taken
}

/// How the body stands and, on a second line, how far it hangs over the edge.
fn wording(contact: &FloorContact, workspace: &Workspace, color: Color32) -> LayoutJob {
    let font = FontId::proportional(TEXT_SIZE);
    let unit = workspace.unit;
    let standing = description(contact.standing, unit);
    let mut job = LayoutJob::single_section(standing, TextFormat::simple(font.clone(), color));
    if let Some(overhang) = workspace.overhang(contact.bounds) {
        let warning = format!("\n{} over the edge", unit.describe(overhang));
        let format = TextFormat::simple(font, to_color(OVERHANG_COLOR));
        job.append(&warning, 0.0, format);
    }
    job
}

/// The middle of the lowest part of a body's floor outline on screen, in points, if the body
/// is in view at all.
fn foot(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    contact: &FloorContact,
) -> Option<Pos2> {
    let to_points = |point: DVec3| {
        let pixel = camera.pixel_of(point, viewport)?.as_vec2() / ctx.pixels_per_point();
        Some(Pos2::new(pixel.x, pixel.y))
    };
    let body = Rect::from_points(
        &corners_of(contact.bounds)
            .filter_map(to_points)
            .collect::<Vec<_>>(),
    );
    if !body.intersects(ctx.content_rect()) {
        return None;
    }
    let outline = contact.outline.iter().flatten().map(|end| end.extend(0.0));
    let corners = contact.corners.iter().map(|corner| corner.with_z(0.0));
    let base: Vec<_> = outline.chain(corners).filter_map(to_points).collect();
    // With the whole base behind the camera, the body itself is all there is to go by.
    let base = if base.is_empty() {
        body
    } else {
        Rect::from_points(&base)
    };
    Some(base.center_bottom())
}

/// The point of a body's base that is nearest on screen to `foot`, in pixels.
fn nearest_of_base(
    camera: &Camera,
    viewport: DVec2,
    contact: &FloorContact,
    foot: DVec2,
) -> Option<DVec3> {
    let pixel_of = |point: DVec2| camera.pixel_of(point.extend(0.0), viewport);
    let mut nearest = None;
    let mut least = f64::INFINITY;
    let mut consider = |point: DVec2, least: &mut f64| {
        let distance = pixel_of(point).map_or(f64::INFINITY, |pixel| pixel.distance(foot));
        if distance < *least {
            *least = distance;
            nearest = Some(point.extend(0.0));
        }
    };
    for &[from, to] in &contact.outline {
        // A curve has a great many short sides, most of them not worth a closer look.
        let is_further = match [from, to].map(pixel_of) {
            [Some(start), Some(end)] => distance_to_line(foot, [start, end]) >= least,
            _ => false,
        };
        if !is_further {
            for step in 0..=SAMPLES {
                consider(from.lerp(to, step as f64 / SAMPLES as f64), &mut least);
            }
        }
    }
    for corner in &contact.corners {
        consider(corner.truncate(), &mut least);
    }
    nearest
}

fn distance_to_line(point: DVec2, [from, to]: [DVec2; 2]) -> f64 {
    let along = to - from;
    let share = (point - from).dot(along) / along.length_squared().max(f64::EPSILON);
    point.distance(from + along * share.clamp(0.0, 1.0))
}

/// Whether another body hides the part of a body's base that is nearest to `foot`, in pixels.
fn is_covered(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    index: usize,
    contact: &FloorContact,
    foot: DVec2,
) -> bool {
    let Some(spot) = nearest_of_base(camera, viewport, contact, foot) else {
        return false;
    };
    let distance = camera.sight_to(spot).length();
    let pixel = distance * millimetres_per_pixel_at_unit_depth(viewport);
    let spot = spot + DVec3::Z * LIFT * pixel;
    let Some(at) = camera.pixel_of(spot, viewport) else {
        return false;
    };
    let ray = camera.ray(at, viewport);
    // The body itself does not count: from above, it always hides its own base.
    let (before, after) = (&bodies[..index], &bodies[index + 1..]);
    ![before, after]
        .into_iter()
        .all(|others| is_in_sight(ray, spot, others, pixel))
}

/// The places for a tag, not too far away, that cover none of those `taken`, nearest first.
fn clear_places(taken: &[Rect], tag: Rect, room: Rect) -> impl Iterator<Item = Rect> {
    let beside = |other: &Rect| {
        let left = other.left() - STACK_GAP - tag.right();
        [left, other.right() + STACK_GAP - tag.left()]
    };
    let past = |other: &Rect| {
        let up = other.top() - STACK_GAP - tag.bottom();
        [up, other.bottom() + STACK_GAP - tag.top()]
    };
    let reach = tag.expand(FURTHEST);
    let taken: Vec<_> = taken
        .iter()
        .filter(|other| other.intersects(reach))
        .collect();
    let across: Vec<_> = taken
        .iter()
        .copied()
        .flat_map(beside)
        .chain([0.0])
        .collect();
    let down = taken.iter().copied().flat_map(past).chain([0.0]);
    let is_clear = |by: &Vec2| {
        let place = tag.translate(*by);
        room.contains_rect(place) && !taken.iter().any(|other| other.intersects(place))
    };
    let mut moves: Vec<_> = down
        .flat_map(|down| across.iter().map(move |&across| Vec2::new(across, down)))
        // With a great many tags, few of the places are left to put in order.
        .filter(|by| by.length() <= FURTHEST && is_clear(by))
        .collect();
    // Of two that are as near, the lower one.
    let nearness = |by: &Vec2| (by.length(), -by.y);
    moves.sort_unstable_by(|a, b| {
        let [(a, a_down), (b, b_down)] = [a, b].map(nearness);
        a.total_cmp(&b).then(a_down.total_cmp(&b_down))
    });
    moves.into_iter().map(move |by| tag.translate(by))
}

/// Says how a body stands, never calling the smallest gap nothing.
pub fn description(standing: Standing, unit: LengthUnit) -> String {
    match standing {
        Standing::Touching => "On floor".to_owned(),
        Standing::Above(gap) => format!("{} above floor", unit.describe(gap)),
        Standing::Below(depth) => format!("{} below floor", unit.describe(depth)),
    }
}

#[cfg(test)]
mod tests {
    use egui::{RawInput, vec2};
    use glam::Vec3;

    use super::*;
    use crate::ui::owns_pointer;
    use crate::ui::size_labels::{Measured, SizeLabels};
    use crate::viewport::camera::StandardView;
    use crate::viewport::test_scene;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn block(x: f32, y: f32, bottom: f32) -> Mesh {
        let mut mesh = Mesh::default();
        let corner = Vec3::new(x, y, bottom);
        mesh.push_box(corner, corner + Vec3::splat(20.0), Vec3::ONE);
        mesh
    }

    fn contacts_of(bodies: &[Mesh]) -> Vec<FloorContact> {
        let contacts = bodies.iter().map(FloorContact::of);
        contacts.collect::<Option<_>>().unwrap()
    }

    /// The words of every tag shown and the space they take, in points.
    fn tags(
        ctx: &egui::Context,
        camera: &Camera,
        bodies: &[Mesh],
        pixels_per_point: f32,
    ) -> Vec<(String, Rect)> {
        ctx.set_pixels_per_point(pixels_per_point);
        let size = VIEWPORT.as_vec2() / pixels_per_point;
        let mut found = Vec::new();
        for _ in 0..2 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(size.x, size.y))),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                show(
                    ctx,
                    camera,
                    VIEWPORT,
                    bodies,
                    (&contacts_of(bodies), &vec![false; bodies.len()]),
                    &Workspace::default(),
                    space(ctx),
                );
            });
            output.textures_delta.clear();
            found = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
        }
        found
    }

    /// Leaves space for a bar along the bottom.
    fn room(ctx: &egui::Context) -> Rect {
        let screen = ctx.content_rect();
        screen.with_max_y(screen.bottom() - 40.0)
    }

    fn space(ctx: &egui::Context) -> Space {
        Space {
            room: room(ctx),
            taken: Vec::new(),
        }
    }

    fn above() -> Camera {
        Camera::looking_at(DVec3::ZERO, DVec3::new(100.0, -160.0, 120.0))
    }

    #[test]
    fn wording_never_hides_a_gap() {
        for (standing, expected) in [
            (Standing::Touching, "On floor"),
            (Standing::Above(f64::from(0.02_f32)), "0.02 mm above floor"),
            (Standing::Above(15.0), "15 mm above floor"),
            (Standing::Above(1.23456), "1.235 mm above floor"),
            (Standing::Below(0.5), "0.5 mm below floor"),
            (Standing::Above(0.0004), "Under 0.001 mm above floor"),
            (Standing::Below(0.00002), "Under 0.001 mm below floor"),
        ] {
            assert_eq!(description(standing, LengthUnit::Millimetre), expected);
        }
    }

    #[test]
    fn each_tag_sits_just_beneath_its_own_body() {
        for camera in [
            above(),
            Camera::looking_at(DVec3::ZERO, DVec3::new(100.0, -160.0, -120.0)),
        ] {
            for scale in [1.0, 1.5] {
                let bodies = [block(-60.0, 0.0, 0.0), block(40.0, 0.0, 6.0)];
                let shown = tags(&egui::Context::default(), &camera, &bodies, scale);
                assert_eq!(shown.len(), 2);
                for ((_, rect), contact) in shown.iter().zip(contacts_of(&bodies)) {
                    let middle = (contact.bounds[0] + contact.bounds[1]) / 2.0;
                    let at = camera.pixel_of(middle.with_z(0.0), VIEWPORT).unwrap();
                    let offset = rect.center().to_vec2() * scale - vec2(at.x as f32, at.y as f32);
                    assert!(offset.x.abs() < 30.0, "{offset}");
                    assert!((5.0..120.0).contains(&offset.y), "{offset}");
                }
            }
        }
    }

    #[test]
    fn a_body_that_overlaps_another_still_says_how_far_up_it_is() {
        let part = |min: [f32; 3], max: [f32; 3]| {
            let mut mesh = Mesh::default();
            mesh.push_box(min.into(), max.into(), Vec3::ONE);
            mesh
        };
        let bodies = [
            part([-25.0, -25.0, 0.0], [25.0, 25.0, 30.0]),
            part([-10.0, -40.0, 10.0], [10.0, 40.0, 50.0]),
        ];
        for eye in [
            [60.0, -110.0, 40.0],
            [-60.0, -110.0, 40.0],
            [60.0, 110.0, 80.0],
        ] {
            let camera = Camera::looking_at(DVec3::new(0.0, 0.0, 25.0), eye.into());
            let shown = tags(&egui::Context::default(), &camera, &bodies, 1.0);
            let words: Vec<_> = shown.iter().map(|(text, _)| text.as_str()).collect();
            assert!(words.contains(&"10 mm above floor"), "{eye:?}: {words:?}");
        }
    }

    #[test]
    fn tags_never_cover_each_other() {
        let bodies = [0.0, 0.02, 1.0, -1.0].map(|bottom| block(0.0, 0.0, bottom));
        let shown = tags(&egui::Context::default(), &above(), &bodies, 1.0);
        assert_eq!(shown.len(), 4);
        for (index, (_, rect)) in shown.iter().enumerate() {
            assert!(
                shown[..index]
                    .iter()
                    .all(|(_, other)| !rect.intersects(*other))
            );
        }
    }

    #[test]
    fn tags_keep_clear_of_sizes() {
        for (x, y) in [(1.0, -1.6), (-1.0, -1.2), (1.4, 0.3), (0.0, 1.5)] {
            let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(x, y, 0.8) * 60.0);
            let bodies = [block(-10.0, -10.0, 0.0), block(-10.0, -10.0, 1.0)];
            let contacts = contacts_of(&bodies);
            let ctx = egui::Context::default();
            let mut taken = Vec::new();
            let mut tags = Vec::new();
            for _ in 0..2 {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                    ..Default::default()
                };
                let mut output = ctx.run_pass(input, |ctx| {
                    let (unit, room) = (LengthUnit::Millimetre, room(ctx));
                    taken = SizeLabels::place(
                        ctx,
                        &camera,
                        VIEWPORT,
                        &bodies,
                        Measured::all_of(0),
                        unit,
                        &Space::all_of(room),
                    )
                    .taken;
                    let sheet = Workspace::default();
                    let taken = taken.clone();
                    let space = Space { room, taken };
                    show(
                        ctx,
                        &camera,
                        VIEWPORT,
                        &bodies,
                        (&contacts, &[false; 9][..contacts.len()]),
                        &sheet,
                        space,
                    );
                });
                output.textures_delta.clear();
                tags = output
                    .shapes
                    .into_iter()
                    .filter_map(|clipped| match clipped.shape {
                        Shape::Text(text) if text.galley.text().contains("floor") => {
                            Some(text.visual_bounding_rect())
                        }
                        _ => None,
                    })
                    .collect();
            }
            assert!(tags.len() == 2 && taken.len() > 3);
            for tag in tags {
                assert!(
                    !taken.iter().any(|size| size.intersects(tag)),
                    "from {x}, {y}"
                );
            }
        }
    }

    #[test]
    fn a_body_whose_base_is_out_of_view_keeps_its_tag_on_screen() {
        // Looking closely at the top of the block, with its base far below the window.
        let camera = Camera::looking_at(DVec3::new(10.0, 10.0, 20.0), DVec3::new(10.0, -2.0, 21.0));
        let bodies = [block(0.0, 0.0, 0.0)];
        let base = camera
            .pixel_of(DVec3::new(10.0, 0.0, 0.0), VIEWPORT)
            .unwrap();
        assert!(base.y > VIEWPORT.y);
        let shown = tags(&egui::Context::default(), &camera, &bodies, 1.0);
        let clear_of_the_bar = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 760.0));
        assert!(clear_of_the_bar.contains_rect(shown[0].1), "{shown:?}");
    }

    #[test]
    fn a_tag_moved_away_is_joined_to_its_body() {
        let joined = |bodies: &[Mesh]| {
            let ctx = egui::Context::default();
            tags(&ctx, &above(), bodies, 1.0);
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                show(
                    ctx,
                    &above(),
                    VIEWPORT,
                    bodies,
                    (&contacts_of(bodies), &vec![false; bodies.len()]),
                    &Workspace::default(),
                    space(ctx),
                );
            });
            output.textures_delta.clear();
            let is_line = |shape: &Shape| matches!(shape, Shape::LineSegment { .. });
            output
                .shapes
                .iter()
                .filter(|clipped| is_line(&clipped.shape))
                .count()
        };
        assert_eq!(joined(&[block(-60.0, 0.0, 0.0), block(40.0, 0.0, 6.0)]), 0);
        assert_eq!(joined(&[block(0.0, 0.0, 0.0), block(1.0, 0.0, 0.0)]), 1);
    }

    #[test]
    fn a_tag_with_no_room_below_goes_beside_what_is_in_its_way() {
        let room = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 760.0));
        let label = |x: f32, y: f32| Rect::from_center_size(Pos2::new(x, y), vec2(70.0, 22.0));
        // Along the whole height of a side, as its size is.
        let line = Rect::from_x_y_ranges(358.0..=362.0, 80.0..=755.0);
        let taken = [line, label(360.0, 400.0), label(415.0, 700.0)];
        let wanted = Rect::from_center_size(Pos2::new(360.0, 745.0), vec2(120.0, 22.0));
        let tag = clear_places(&taken, wanted, room).next().unwrap();
        assert!(!taken.iter().any(|other| other.intersects(tag)), "{tag}");
        assert!(
            room.contains_rect(tag) && tag.center().distance(wanted.center()) < 80.0,
            "{tag}"
        );
    }

    #[test]
    fn tags_pile_upwards_where_there_is_no_room_below() {
        let camera =
            Camera::looking_at(DVec3::new(10.0, 10.0, 30.0), DVec3::new(10.0, -20.0, 31.0));
        let bodies = [0.0, 0.02, 1.0].map(|bottom| block(0.0, 0.0, bottom));
        let shown = tags(&egui::Context::default(), &camera, &bodies, 1.0);
        for (index, (_, rect)) in shown.iter().enumerate() {
            assert!(rect.bottom() <= 760.0, "{shown:?}");
            assert!(
                shown[..index]
                    .iter()
                    .all(|(_, other)| !rect.intersects(*other))
            );
        }
    }

    #[test]
    fn a_body_over_the_edge_says_by_how_much() {
        let far = Camera::looking_at(DVec3::ZERO, DVec3::new(300.0, -500.0, 300.0));
        // The sheet reaches 125 mm from the middle.
        let bodies = [block(105.0, 0.0, 0.0), block(117.5, 60.0, 0.0)];
        let shown = tags(&egui::Context::default(), &far, &bodies, 1.0);
        assert_eq!(shown[0].0, "On floor");
        assert_eq!(shown[1].0, "On floor\n12.5 mm over the edge");
    }

    #[test]
    fn a_body_out_of_view_has_no_tag() {
        let bodies = [block(0.0, 0.0, 0.0)];
        for target in [
            DVec3::new(100.0, -400.0, 120.0), // it is behind
            DVec3::new(900.0, -160.0, 120.0), // it is off to one side
        ] {
            let camera = Camera::looking_at(target, DVec3::new(100.0, -160.0, 120.0));
            assert!(tags(&egui::Context::default(), &camera, &bodies, 1.0).is_empty());
        }
    }

    fn words(camera: &Camera, bodies: &[Mesh]) -> Vec<String> {
        let shown = tags(&egui::Context::default(), camera, bodies, 1.0);
        shown.into_iter().map(|(text, _)| text).collect()
    }

    #[test]
    fn a_body_covered_by_another_has_no_tag() {
        let bodies = [block(0.0, -30.0, 0.02), block(0.0, 30.0, 0.0)];
        let level = Camera::looking_at(DVec3::ZERO, DVec3::new(10.0, -160.0, 20.0));
        assert_eq!(words(&level, &bodies), ["0.02 mm above floor"]);
        let other_side = Camera::looking_at(DVec3::ZERO, DVec3::new(10.0, 160.0, 20.0));
        assert_eq!(words(&other_side, &bodies), ["On floor"]);
        // High enough to see both bases.
        let high = Camera::looking_at(DVec3::ZERO, DVec3::new(10.0, -60.0, 160.0));
        assert_eq!(words(&high, &bodies).len(), 2);
    }

    #[test]
    fn a_flat_view_tags_only_the_nearest_of_bodies_in_line() {
        let bodies = test_scene::bodies();
        let flat = |view| {
            let mut camera = Camera::looking_at(DVec3::ZERO, DVec3::new(100.0, -160.0, 120.0));
            camera.show(view);
            camera.advance(std::time::Duration::from_secs(1));
            words(&camera, &bodies)
        };
        let front = ["On floor", "0.02 mm above floor", "0.5 mm below floor"];
        assert_eq!(flat(StandardView::Front), front);
        assert_eq!(flat(StandardView::Top).len(), bodies.len());
    }

    #[test]
    fn a_tag_never_lies_on_another_body() {
        let bodies = test_scene::bodies();
        let contacts = contacts_of(&bodies);
        for height in [8, 20, 35, 60] {
            for bearing in (0..360).step_by(10) {
                let (turn, tilt) = (
                    f64::from(bearing).to_radians(),
                    f64::from(height).to_radians(),
                );
                let eye = DVec3::new(turn.cos() * tilt.cos(), turn.sin() * tilt.cos(), tilt.sin());
                let camera = Camera::looking_at(DVec3::ZERO, eye * 250.0);
                let shown = tags(&egui::Context::default(), &camera, &bodies, 1.0);
                assert!(!shown.is_empty(), "from {bearing}°, {height}° up");
                for (text, rect) in shown {
                    let at = rect.center();
                    let ray = camera.ray(DVec2::new(at.x.into(), at.y.into()), VIEWPORT);
                    if let Some(body) = body_under(ray, &bodies) {
                        let own = description(contacts[body].standing, LengthUnit::Millimetre);
                        assert_eq!(text, own, "from {bearing}°, {height}° up");
                    }
                }
            }
        }
    }

    #[test]
    fn the_nearest_of_the_base_is_what_checking_all_of_it_would_find() {
        // A ring of many short sides and a square of four long ones, partly behind the camera
        // in the last view.
        let ring = (0..200).map(|step| {
            [step, step + 1].map(|step| {
                let angle = f64::from(step) * std::f64::consts::TAU / 200.0;
                DVec2::from_angle(angle) * 15.0
            })
        });
        let corners = [[-40.0, -40.0], [40.0, -40.0], [40.0, 40.0], [-40.0, 40.0]];
        let square = (0..4).map(|side| [corners[side], corners[(side + 1) % 4]].map(DVec2::from));
        let contact = FloorContact {
            standing: Standing::Touching,
            outline: ring.chain(square).collect(),
            corners: Vec::new(),
            bounds: [DVec3::new(-40.0, -40.0, 0.0), DVec3::new(40.0, 40.0, 10.0)],
        };
        for eye in [
            [200.0, -300.0, 200.0],
            [90.0, 10.0, 15.0],
            [0.0, -35.0, 8.0],
        ] {
            let camera = Camera::looking_at(DVec3::new(0.0, 10.0, 0.0), eye.into());
            for step in 0..60 {
                let foot = VIEWPORT * DVec2::new(f64::from(step % 8), f64::from(step % 7)) / 7.0;
                let points = contact.outline.iter().flat_map(|[from, to]| {
                    (0..=SAMPLES).map(|step| from.lerp(*to, step as f64 / SAMPLES as f64))
                });
                let distance = |point: DVec3| {
                    let pixel = camera.pixel_of(point, VIEWPORT);
                    pixel.map_or(f64::INFINITY, |pixel| pixel.distance(foot))
                };
                let expected = points
                    .map(|point| distance(point.extend(0.0)))
                    .fold(f64::INFINITY, f64::min);
                let found = nearest_of_base(&camera, VIEWPORT, &contact, foot);
                assert_eq!(found.map(distance), Some(expected), "{foot} from {eye:?}");
            }
        }
    }

    #[test]
    fn a_press_on_a_tag_still_reaches_the_viewport() {
        let ctx = egui::Context::default();
        let shown = tags(&ctx, &above(), &[block(0.0, 0.0, 0.0)], 1.0);
        assert!(!owns_pointer(&ctx, shown[0].1.center()));
    }
}
