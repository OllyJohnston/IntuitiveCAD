//! Numbers along two edges of the sheet, counting out from the origin like those on a ruler.

use std::sync::Arc;

use egui::{Color32, FontId, Galley, LayerId, Painter, Pos2, Rect, Vec2};
use glam::{DVec2, DVec3};

use super::to_color;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::camera::Camera;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::guides::EDGE_COLOR;
use crate::viewport::sheet::Sheet;
use crate::workspace::Workspace;

const TEXT_SIZE: f32 = 12.0;
/// Between the edge and its numbers.
const GAP: f32 = 5.0;
/// The least space between one number and the next.
const SPACING: f32 = 12.0;
/// How strongly numbers prefer the left of the view when both sides are as near.
const LEFT_BIAS: f64 = 0.25;

/// A number and where it goes, in points.
struct Number {
    text: Arc<Galley>,
    rect: Rect,
}

/// Draws the numbers in view inside `room`, but for those that bodies cover or that would be over
/// something `taken`. `viewport` is in pixels.
pub fn show(
    ctx: &egui::Context,
    camera: &Camera,
    viewport: DVec2,
    sheet: Sheet,
    bodies: &[FloorContact],
    room: Rect,
    taken: &[Rect],
) {
    // Beneath the panels, and out of the way of the pointer.
    let painter = ctx.layer_painter(LayerId::background());
    let [u, v] = sheet.plane.axes();
    let mut taken = taken.to_vec();
    for (along, across) in [(u, v), (v, u)] {
        let edge = Edge::nearest(camera, viewport, sheet, along, across);
        for number in edge.numbers(&painter, &sheet.workspace) {
            let is_clear = !taken.iter().any(|other| other.intersects(number.rect));
            let is_covered = || {
                let rect = number.rect;
                [rect.left_center(), rect.center(), rect.right_center()]
                    .into_iter()
                    .map(|at| (at * ctx.pixels_per_point()).to_vec2())
                    .map(|at| camera.ray(DVec2::new(at.x.into(), at.y.into()), viewport))
                    .any(|ray| bodies.iter().any(|body| ray.passes_through(body.bounds)))
            };
            if is_clear && room.contains_rect(number.rect) && !is_covered() {
                taken.push(number.rect);
                painter.galley(number.rect.min, number.text, Color32::PLACEHOLDER);
            }
        }
    }
}

/// One edge of the sheet as the camera sees it.
struct Edge<'a> {
    camera: &'a Camera,
    viewport: DVec2,
    along: Axis,
    ends: [DVec3; 2],
    outwards: DVec3,
}

impl<'a> Edge<'a> {
    /// The edge running `along` an axis that is nearest the viewer, or lowest in a flat view. An
    /// upright sheet is always numbered along its foot, as its top is often out of view.
    fn nearest(
        camera: &'a Camera,
        viewport: DVec2,
        sheet: Sheet,
        along: Axis,
        across: Axis,
    ) -> Self {
        let direction = across.direction();
        let view = camera.orientation();
        let nearness = -2.0 * view.z_axis - view.y_axis - LEFT_BIAS * view.x_axis;
        let highest = across != Axis::Z && direction.dot(nearness) > 0.0;
        Self {
            camera,
            viewport,
            along,
            ends: sheet.workspace.edge(sheet.plane, across, highest),
            outwards: if highest { direction } else { -direction },
        }
    }

    /// Every number in view, as close together as can be read.
    fn numbers(&self, painter: &Painter, workspace: &Workspace) -> Vec<Number> {
        let Some([start, end]) = self.camera.visible_span(self.ends, self.viewport) else {
            return Vec::new();
        };
        let [from, to] = [start, end].map(|share| self.ends[0].lerp(self.ends[1], share));
        let Some(length) = self
            .pixel(from)
            .zip(self.pixel(to))
            .map(|(from, to)| from.distance(to))
        else {
            return Vec::new();
        };
        let most = f64::from(length / painter.pixels_per_point() / SPACING);
        let [from, to] = [from, to].map(|end| end[self.along as usize]);
        let unit = workspace.unit;
        workspace
            .grid
            .number_steps(unit)
            .into_iter()
            .filter(|step| (to - from) / step <= most)
            .map(|step| {
                // A whisker of slack keeps the number at the very end of the edge.
                let first = (from / step - 1e-9).ceil() as i64;
                let last = (to / step + 1e-9).floor() as i64;
                (first..=last)
                    .filter_map(|count| self.number(painter, unit, count as f64 * step))
                    .collect::<Vec<_>>()
            })
            .find(|numbers| are_readable(numbers))
            .unwrap_or_default()
    }

    /// The number for a distance along the edge from the origin, just off the sheet.
    fn number(&self, painter: &Painter, unit: LengthUnit, length: f64) -> Option<Number> {
        let mut point = self.ends[0];
        point[self.along as usize] = length;
        let nudge = self.outwards * self.camera.distance() * 1e-3;
        let at = self.pixel(point)?;
        let away = (self.pixel(point + nudge)? - at).normalized();
        let away = if away == Vec2::ZERO { Vec2::DOWN } else { away };
        let font = FontId::proportional(TEXT_SIZE);
        let text = painter.layout_no_wrap(unit.figure(length), font, to_color(EDGE_COLOR));
        // Far enough that the near side of the text clears the edge, whichever way that faces.
        let reach = GAP + (away.abs() * text.size() / 2.0).length();
        let center = at / painter.pixels_per_point() + away * reach;
        let rect = Rect::from_center_size(center, text.size());
        Some(Number { text, rect })
    }

    fn pixel(&self, point: DVec3) -> Option<Pos2> {
        let at = self.camera.pixel_of(point, self.viewport)?.as_vec2();
        Some(Pos2::new(at.x, at.y))
    }
}

/// Whether there is room between every number and the next.
fn are_readable(numbers: &[Number]) -> bool {
    numbers.windows(2).all(|pair| {
        let [a, b] = [&pair[0], &pair[1]].map(|number| number.rect.expand(SPACING / 2.0));
        !a.intersects(b)
    })
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use egui::{RawInput, Shape, pos2, vec2};
    use glam::Vec3;

    use super::*;
    use crate::grid::Grid;
    use crate::viewport::axes::WorkPlane;
    use crate::viewport::camera::StandardView;
    use crate::viewport::guides::visible_plane;
    use crate::viewport::mesh::Mesh;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn sheet(x: f64, y: f64, unit: LengthUnit) -> Workspace {
        Workspace {
            size: DVec2::new(x, y),
            unit,
            ..Default::default()
        }
    }

    fn view(view: StandardView, distance: f64) -> Camera {
        let mut camera = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -distance, 0.0));
        camera.show(view);
        camera.advance(Duration::from_secs(1));
        camera
    }

    /// Every number shown and the space it takes, in pixels.
    fn numbers(camera: &Camera, workspace: &Workspace, scale: f32) -> Vec<(String, Rect)> {
        numbers_around(camera, workspace, &[], &[], scale)
    }

    fn numbers_around(
        camera: &Camera,
        workspace: &Workspace,
        bodies: &[FloorContact],
        taken: &[Rect],
        scale: f32,
    ) -> Vec<(String, Rect)> {
        let ctx = egui::Context::default();
        ctx.set_pixels_per_point(scale);
        let size = vec2(VIEWPORT.x as f32, VIEWPORT.y as f32) / scale;
        let mut found = Vec::new();
        for _ in 0..2 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, size)),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                let room = ctx.content_rect();
                let sheet = Sheet {
                    workspace: *workspace,
                    plane: visible_plane(camera),
                };
                show(ctx, camera, VIEWPORT, sheet, bodies, room, taken);
            });
            output.textures_delta.clear();
            found = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Text(text) => Some((
                        text.galley.text().to_owned(),
                        text.visual_bounding_rect() * scale,
                    )),
                    _ => None,
                })
                .collect();
        }
        found
    }

    fn pixel(camera: &Camera, point: DVec3) -> Pos2 {
        let at = camera.pixel_of(point, VIEWPORT).expect("in front");
        pos2(at.x as f32, at.y as f32)
    }

    #[test]
    fn a_sheet_seen_from_above_is_numbered_along_the_bottom_and_left() {
        let camera = view(StandardView::Top, 400.0);
        for scale in [1.0, 1.5] {
            let shown = numbers(&camera, &sheet(200.0, 100.0, LengthUnit::Millimetre), scale);
            for (value, below, beside) in [
                ("100", Some(DVec3::new(100.0, -50.0, 0.0)), None),
                ("-100", Some(DVec3::new(-100.0, -50.0, 0.0)), None),
                ("40", None, Some(DVec3::new(-100.0, 40.0, 0.0))),
            ] {
                let fits = |rect: &Rect| {
                    let center = rect.center();
                    let below = below.is_some_and(|point| {
                        let offset = center - pixel(&camera, point);
                        offset.x.abs() < 2.0 && (4.0..24.0).contains(&offset.y)
                    });
                    let beside = beside.is_some_and(|point| {
                        let offset = center - pixel(&camera, point);
                        offset.y.abs() < 3.0 && (-40.0..-4.0).contains(&offset.x)
                    });
                    below || beside
                };
                assert!(
                    shown.iter().any(|(text, rect)| text == value && fits(rect)),
                    "{value} at scale {scale}: {shown:?}"
                );
            }
            let zeros = shown.iter().filter(|(text, _)| text == "0").count();
            assert_eq!(zeros, 2, "each edge counts out from its own zero");
        }
    }

    #[test]
    fn numbers_are_in_the_unit_chosen() {
        let camera = view(StandardView::Top, 9_000.0);
        let shows = |unit, value: &str| {
            numbers(&camera, &sheet(4_000.0, 2_000.0, unit), 1.0)
                .iter()
                .any(|(text, _)| text == value)
        };
        assert!(shows(LengthUnit::Metre, "-2"));
        assert!(shows(LengthUnit::Centimetre, "-200"));
        assert!(shows(LengthUnit::Inch, "-60"));
    }

    #[test]
    fn numbers_count_in_squares_of_the_size_chosen() {
        let camera = view(StandardView::Top, 400.0);
        let workspace = Workspace {
            grid: Grid::Own(35.0),
            ..sheet(200.0, 200.0, LengthUnit::Millimetre)
        };
        let shown = numbers(&camera, &workspace, 1.0);
        assert!(shown.len() >= 6, "{shown:?}");
        for (text, _) in shown {
            assert_eq!(text.parse::<i32>().expect("a number") % 35, 0, "{text}");
        }
    }

    #[test]
    fn numbers_stay_apart_at_every_zoom_and_angle() {
        for size in [250.0, 10_000.0, 100_000.0] {
            for unit in LengthUnit::ALL {
                let workspace = sheet(size, size * 0.8, unit);
                for zoom in [0.3, 1.0, 1.5, 6.0] {
                    let from = |x: f64, y: f64, z: f64| {
                        Camera::looking_at(DVec3::ZERO, DVec3::new(x, y, z) * size * zoom)
                    };
                    for camera in [
                        from(0.6, -0.8, 0.5),
                        from(-0.7, 0.7, 0.2),
                        from(0.5, -0.9, -0.6),
                        view(StandardView::Top, size * zoom),
                        view(StandardView::Front, size * zoom),
                        view(StandardView::Right, size * zoom),
                    ] {
                        let shown = numbers(&camera, &workspace, 1.0);
                        assert!(shown.len() < 200, "{} numbers", shown.len());
                        for (index, (text, rect)) in shown.iter().enumerate() {
                            for (other, taken) in &shown[..index] {
                                assert!(
                                    !rect.intersects(*taken),
                                    "{text} is over {other} at {size} {unit:?}, {}",
                                    camera.eye()
                                );
                            }
                        }
                        if zoom == 1.5 {
                            assert!(shown.len() >= 6, "{size} {unit:?}: only {shown:?}");
                        }
                    }
                }
            }
        }
    }

    #[test]
    fn numbers_thin_out_when_zooming_away() {
        let workspace = sheet(1_000.0, 1_000.0, LengthUnit::Millimetre);
        let count = |distance| {
            let camera = view(StandardView::Top, distance);
            numbers(&camera, &workspace, 1.0).len()
        };
        assert!(count(1_500.0) > count(5_000.0) + 4);
        assert!(count(5_000.0) > 2);
    }

    #[test]
    fn a_body_hanging_over_the_edge_hides_the_numbers_beneath_it() {
        let workspace = sheet(200.0, 200.0, LengthUnit::Millimetre);
        let mut mesh = Mesh::default();
        mesh.push_box(
            [-130.0, 25.0, 0.0].into(),
            [-60.0, 55.0, 9.0].into(),
            Vec3::ONE,
        );
        let bodies = [FloorContact::of(&mesh).unwrap()];
        for scale in [1.0, 1.5] {
            let camera = view(StandardView::Top, 400.0);
            let bare = numbers(&camera, &workspace, scale);
            let shown = numbers_around(&camera, &workspace, &bodies, &[], scale);
            let hidden: Vec<_> = bare
                .iter()
                .filter(|number| !shown.contains(number))
                .map(|(text, _)| text.as_str())
                .collect();
            assert_eq!(hidden, ["40"]);
        }
    }

    #[test]
    fn a_number_makes_way_for_whatever_has_its_place() {
        let workspace = sheet(200.0, 200.0, LengthUnit::Millimetre);
        let camera = view(StandardView::Top, 400.0);
        let bare = numbers(&camera, &workspace, 1.0);
        let (gone, place) = &bare[2];
        let left = numbers_around(&camera, &workspace, &[], &[*place], 1.0);
        assert_eq!(left.len(), bare.len() - 1);
        assert!(left.iter().all(|(_, rect)| rect != place), "{gone}");
    }

    #[test]
    fn numbers_run_along_the_edges_nearest_the_viewer() {
        let floor = Sheet {
            workspace: sheet(250.0, 250.0, LengthUnit::Millimetre),
            plane: WorkPlane::XY,
        };
        for (x, y) in [(1.0, -1.2), (-1.0, -1.2), (1.0, 1.2), (-1.2, 1.0)] {
            let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(x, y, 0.8) * 350.0);
            for (along, across, towards) in [(Axis::X, Axis::Y, y), (Axis::Y, Axis::X, x)] {
                let edge = Edge::nearest(&camera, VIEWPORT, floor, along, across);
                let side = edge.ends[0][across as usize];
                assert_eq!(side.signum(), towards.signum(), "from ({x}, {y})");
            }
        }
    }

    #[test]
    fn an_upright_sheet_is_numbered_along_its_foot() {
        for plane in [WorkPlane::XZ, WorkPlane::YZ] {
            let upright = Sheet {
                workspace: sheet(250.0, 250.0, LengthUnit::Millimetre),
                plane,
            };
            for height in [0.1, 0.8, 3.0, -0.8] {
                let eye = DVec3::new(1.0, -1.2, height) * 350.0;
                let camera = Camera::looking_at(DVec3::ZERO, eye);
                let [along, _] = plane.axes();
                let edge = Edge::nearest(&camera, VIEWPORT, upright, along, Axis::Z);
                assert_eq!(edge.ends.map(|end| end.z), [0.0; 2], "{plane:?}, {height}");
            }
        }
    }

    #[test]
    fn numbers_never_cover_the_sheet() {
        let workspace = sheet(250.0, 250.0, LengthUnit::Millimetre);
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(250.0, -350.0, 260.0));
        let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)]
            .map(|(x, y)| pixel(&camera, DVec3::new(x, y, 0.0) * 125.0));
        let covers = |point: Pos2| {
            (0..4).all(|index| {
                let (a, b) = (corners[index], corners[(index + 1) % 4]);
                (b - a).rot90().dot(point - a) > 0.0
            }) || (0..4).all(|index| {
                let (a, b) = (corners[index], corners[(index + 1) % 4]);
                (b - a).rot90().dot(point - a) < 0.0
            })
        };
        assert!(covers(pixel(&camera, DVec3::ZERO)));
        let shown = numbers(&camera, &workspace, 1.0);
        assert!(shown.len() > 6);
        for (text, rect) in shown {
            let rect = rect.shrink(2.0);
            let points = [
                rect.min,
                rect.max,
                rect.left_bottom(),
                rect.right_top(),
                rect.center(),
            ];
            assert!(!points.into_iter().any(covers), "{text} at {rect}");
        }
    }
}
