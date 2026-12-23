//! A tag beneath each body saying exactly how it stands on the floor.

use egui::text::{LayoutJob, TextFormat};
use egui::{Align2, Color32, FontId, LayerId, Pos2, Rect, Shape, Stroke, StrokeKind, Vec2};
use glam::{DVec2, DVec3};

use super::{BACKDROP, to_color};
use crate::units::LengthUnit;
use crate::viewport::camera::{Camera, corners_of};
use crate::viewport::floor_contact::{FloorContact, Standing};
use crate::viewport::guides::OVERHANG_COLOR;
use crate::workspace::Workspace;

const TEXT_SIZE: f32 = 13.0;
const PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Between a body's base and its tag, and between tags that would otherwise overlap.
const GAP: f32 = 8.0;
const STACK_GAP: f32 = 2.0;

/// Draws a tag for every body in view, inside `room`. `viewport` is in pixels.
pub fn show(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    contacts: &[FloorContact],
    workspace: &Workspace,
    room: Rect,
) {
    // Beneath the panels, and out of the way of the pointer.
    let painter = ctx.layer_painter(LayerId::background());
    let mut taken: Vec<Rect> = Vec::new();
    let joins: Vec<_> = contacts.iter().map(|_| painter.add(Shape::Noop)).collect();
    for (contact, join) in contacts.iter().zip(joins) {
        let Some(base) = foot(ctx, camera, viewport, contact) else {
            continue;
        };
        let color = to_color(contact.standing.color());
        let text = painter.layout_job(wording(contact, workspace, color));
        let size = text.size() + 2.0 * PADDING;
        let wanted = Align2::CENTER_TOP.anchor_size(base + Vec2::new(0.0, GAP), size);
        let nearest = wanted.translate(shift_into(room, wanted));
        let tag = clear_of(&taken, nearest, room);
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

/// The move that brings a tag just inside the screen.
fn shift_into(screen: Rect, tag: Rect) -> Vec2 {
    let room = Rect::from_min_max(screen.min, screen.max - tag.size());
    room.clamp(tag.min) - tag.min
}

/// Moves a tag down past any it would cover, or up if that would leave no room.
fn clear_of(taken: &[Rect], tag: Rect, room: Rect) -> Rect {
    let covered = |tag: Rect| taken.iter().find(|other| other.intersects(tag));
    let mut lower = tag;
    while let Some(other) = covered(lower) {
        lower = lower.translate(Vec2::new(0.0, other.bottom() + STACK_GAP - lower.top()));
    }
    if lower.bottom() <= room.bottom() {
        return lower;
    }
    let mut higher = tag;
    while let Some(other) = covered(higher) {
        higher = higher.translate(Vec2::new(0.0, other.top() - STACK_GAP - higher.bottom()));
    }
    higher
}

/// Says how a body stands, never calling the smallest gap nothing.
fn description(standing: Standing, unit: LengthUnit) -> String {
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
    use crate::viewport::mesh::Mesh;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn block(x: f32, y: f32, bottom: f32) -> FloorContact {
        let mut mesh = Mesh::default();
        let corner = Vec3::new(x, y, bottom);
        mesh.push_box(corner, corner + Vec3::splat(20.0), Vec3::ONE);
        FloorContact::of(&mesh).unwrap()
    }

    /// The words of every tag shown and the space they take, in points.
    fn tags(
        ctx: &egui::Context,
        camera: &Camera,
        contacts: &[FloorContact],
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
                    contacts,
                    &Workspace::default(),
                    room(ctx),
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
                let contacts = [block(-60.0, 0.0, 0.0), block(40.0, 0.0, 6.0)];
                let shown = tags(&egui::Context::default(), &camera, &contacts, scale);
                assert_eq!(shown.len(), 2);
                for ((_, rect), contact) in shown.iter().zip(&contacts) {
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
    fn tags_never_cover_each_other() {
        let contacts = [0.0, 0.02, 1.0, -1.0].map(|bottom| block(0.0, 0.0, bottom));
        let shown = tags(&egui::Context::default(), &above(), &contacts, 1.0);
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
    fn a_body_whose_base_is_out_of_view_keeps_its_tag_on_screen() {
        // Looking closely at the top of the block, with its base far below the window.
        let camera = Camera::looking_at(DVec3::new(10.0, 10.0, 20.0), DVec3::new(10.0, -2.0, 21.0));
        let contacts = [block(0.0, 0.0, 0.0)];
        let base = camera
            .pixel_of(DVec3::new(10.0, 0.0, 0.0), VIEWPORT)
            .unwrap();
        assert!(base.y > VIEWPORT.y);
        let shown = tags(&egui::Context::default(), &camera, &contacts, 1.0);
        let clear_of_the_bar = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 760.0));
        assert!(clear_of_the_bar.contains_rect(shown[0].1), "{shown:?}");
    }

    #[test]
    fn a_tag_moved_away_is_joined_to_its_body() {
        let joined = |contacts: &[FloorContact]| {
            let ctx = egui::Context::default();
            tags(&ctx, &above(), contacts, 1.0);
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                show(
                    ctx,
                    &above(),
                    VIEWPORT,
                    contacts,
                    &Workspace::default(),
                    room(ctx),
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
    fn tags_pile_upwards_where_there_is_no_room_below() {
        let camera =
            Camera::looking_at(DVec3::new(10.0, 10.0, 30.0), DVec3::new(10.0, -20.0, 31.0));
        let contacts = [0.0, 0.02, 1.0].map(|bottom| block(0.0, 0.0, bottom));
        let shown = tags(&egui::Context::default(), &camera, &contacts, 1.0);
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
        let contacts = [block(105.0, 0.0, 0.0), block(117.5, 60.0, 0.0)];
        let shown = tags(&egui::Context::default(), &far, &contacts, 1.0);
        assert_eq!(shown[0].0, "On floor");
        assert_eq!(shown[1].0, "On floor\n12.5 mm over the edge");
    }

    #[test]
    fn a_body_out_of_view_has_no_tag() {
        let contacts = [block(0.0, 0.0, 0.0)];
        for target in [
            DVec3::new(100.0, -400.0, 120.0), // it is behind
            DVec3::new(900.0, -160.0, 120.0), // it is off to one side
        ] {
            let camera = Camera::looking_at(target, DVec3::new(100.0, -160.0, 120.0));
            assert!(tags(&egui::Context::default(), &camera, &contacts, 1.0).is_empty());
        }
    }

    #[test]
    fn a_press_on_a_tag_still_reaches_the_viewport() {
        let ctx = egui::Context::default();
        let shown = tags(&ctx, &above(), &[block(0.0, 0.0, 0.0)], 1.0);
        assert!(!owns_pointer(&ctx, shown[0].1.center()));
    }
}
