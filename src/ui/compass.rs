//! Corner compass showing which way the axes point, with the plane and view named beneath it.

use egui::{Align2, Color32, FontId, Sense, Stroke, Vec2};
use glam::DMat3;

use crate::viewport::axes::{Axis, UNDERSIDE_COLOR, WorkPlane};
use crate::viewport::camera::{Projection, StandardView};

/// What the compass and its label describe.
#[derive(Clone, Copy, Debug)]
pub struct ViewStatus {
    /// The camera's right, up and forward directions.
    pub orientation: DMat3,
    pub plane: WorkPlane,
    pub view: Option<StandardView>,
    pub projection: Projection,
    pub beneath_floor: bool,
    /// In millimetres.
    pub build_volume: glam::DVec3,
    /// The size of the smallest easily seen grid squares, in millimetres.
    pub grid_spacing: f64,
}

const MARGIN: f32 = 12.0;
const PADDING: i8 = 8;
const WIDTH: f32 = 180.0;
/// From the middle of the compass to the middle of an end facing sideways, in points.
const ARM: f32 = 38.0;
const END_RADIUS: f32 = 10.0;
const BACKDROP: Color32 = Color32::from_black_alpha(150);
const PLANE_NAME_SIZE: f32 = 18.0;

/// One end of an axis as seen from the camera.
#[derive(Clone, Copy, Debug)]
struct End {
    axis: Axis,
    positive: bool,
    /// From the middle of the compass, where 1 is the length of an axis lying across the view.
    offset: Vec2,
    /// Distance away from the viewer, from -1 to 1.
    depth: f64,
}

impl End {
    fn view(self) -> StandardView {
        match (self.axis, self.positive) {
            (Axis::Z, true) => StandardView::Top,
            (Axis::Z, false) => StandardView::Bottom,
            (Axis::Y, false) => StandardView::Front,
            (Axis::Y, true) => StandardView::Back,
            (Axis::X, false) => StandardView::Left,
            (Axis::X, true) => StandardView::Right,
        }
    }
}

/// Every axis end, with the one nearest the viewer last.
fn ends(orientation: DMat3) -> [End; 6] {
    let mut ends = [0, 1, 2, 3, 4, 5].map(|index| {
        let (axis, positive) = (Axis::ALL[index / 2], index % 2 == 0);
        let direction = axis.direction() * if positive { 1.0 } else { -1.0 };
        let seen = orientation.transpose() * direction;
        End {
            axis,
            positive,
            offset: Vec2::new(seen.x as f32, -seen.y as f32),
            depth: seen.z,
        }
    });
    ends.sort_by(|a, b| b.depth.total_cmp(&a.depth));
    ends
}

fn compass_id() -> egui::Id {
    egui::Id::unique("compass")
}

/// Draws the compass and returns the view chosen by clicking one of its ends.
pub fn show(ctx: &egui::Context, status: ViewStatus) -> Option<StandardView> {
    egui::Area::new(compass_id())
        .anchor(Align2::RIGHT_TOP, Vec2::new(-MARGIN, MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(8)
                .inner_margin(PADDING)
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.vertical_centered(|ui| {
                        let chosen = compass(ui, ends(status.orientation));
                        label(ui, status);
                        chosen
                    })
                    .inner
                })
                .inner
        })
        .inner
}

fn compass(ui: &mut egui::Ui, ends: [End; 6]) -> Option<StandardView> {
    let size = Vec2::splat(2.0 * (ARM + END_RADIUS));
    let (response, painter) = ui.allocate_painter(size, Sense::click());
    let center = response.rect.center();
    let position = |end: &End| center + end.offset * ARM;
    let hovered = response.hover_pos().and_then(|pointer| {
        ends.iter()
            .rfind(|end| position(end).distance(pointer) <= END_RADIUS)
            .copied()
    });

    for end in &ends {
        let at = position(end);
        let color = to_color(end.axis.color());
        if end.positive {
            painter.line_segment([center, at], Stroke::new(2.0, color));
            painter.circle_filled(at, END_RADIUS, color);
            painter.text(
                at,
                Align2::CENTER_CENTER,
                end.axis.name(),
                FontId::proportional(13.0),
                Color32::BLACK,
            );
        } else {
            let ring = END_RADIUS - 2.0;
            painter.circle(
                at,
                ring,
                color.gamma_multiply(0.25),
                Stroke::new(1.5, color),
            );
        }
        if hovered.is_some_and(|hovered| hovered.view() == end.view()) {
            painter.circle_stroke(at, END_RADIUS, Stroke::new(2.0, Color32::WHITE));
        }
    }

    let view = hovered?.view();
    response
        .on_hover_text(view.name())
        .clicked()
        .then_some(view)
}

fn label(ui: &mut egui::Ui, status: ViewStatus) {
    let color = if status.plane == WorkPlane::XY && status.beneath_floor {
        UNDERSIDE_COLOR
    } else {
        status.plane.normal().color()
    };
    ui.label(
        egui::RichText::new(status.plane.name())
            .size(PLANE_NAME_SIZE)
            .strong()
            .color(to_color(color)),
    );
    ui.label(description(status));
    ui.label(format!("Grid {} mm", status.grid_spacing));
    let size = status.build_volume;
    ui.weak(format!("Volume {} × {} × {} mm", size.x, size.y, size.z));
}

/// Where the plane is being seen from, such as "Top · Orthographic".
fn description(status: ViewStatus) -> String {
    let from = match status.view {
        Some(view) => view.name(),
        None if status.beneath_floor => "From below",
        None => "From above",
    };
    format!("{from} · {}", status.projection.name())
}

fn to_color([r, g, b]: [u8; 3]) -> Color32 {
    Color32::from_rgb(r, g, b)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};
    use glam::DVec3;

    use super::*;
    use crate::ui::owns_pointer;
    use crate::viewport::camera::Camera;

    const SCREEN: Vec2 = vec2(640.0, 400.0);

    /// The middle of the compass, given where it is anchored.
    fn center(screen: Vec2) -> Pos2 {
        let padding = f32::from(PADDING);
        pos2(
            screen.x - MARGIN - padding - WIDTH / 2.0,
            MARGIN + padding + ARM + END_RADIUS,
        )
    }

    fn status(camera: &Camera) -> ViewStatus {
        ViewStatus {
            orientation: camera.orientation(),
            plane: WorkPlane::XY,
            view: camera.standard_view(),
            projection: camera.projection(),
            beneath_floor: camera.is_beneath_floor(),
            build_volume: DVec3::splat(250.0),
            grid_spacing: 5000.0,
        }
    }

    fn showing(view: StandardView) -> Camera {
        let mut camera = Camera::close_up();
        camera.show(view);
        camera.advance(Duration::from_secs(1));
        camera
    }

    fn end(camera: &Camera, axis: Axis, positive: bool) -> End {
        ends(camera.orientation())
            .into_iter()
            .find(|end| end.axis == axis && end.positive == positive)
            .expect("every end is present")
    }

    /// Clicks a point over a few frames and returns what the compass reported.
    fn click(ctx: &egui::Context, status: ViewStatus, position: Pos2) -> Option<StandardView> {
        let button = |pressed| Event::PointerButton {
            pos: position,
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        };
        let frames = [
            vec![],
            vec![Event::PointerMoved(position)],
            vec![button(true)],
            vec![button(false)],
        ];
        let mut chosen = None;
        for events in frames {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                events,
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| chosen = chosen.or(show(ctx, status)))
                .textures_delta
                .clear();
        }
        chosen
    }

    #[test]
    fn ends_point_the_way_the_axes_do_on_screen() {
        let top = showing(StandardView::Top);
        assert!(end(&top, Axis::X, true).offset.x > 0.9);
        assert!(end(&top, Axis::Y, true).offset.y < -0.9, "screen y is down");
        assert!(end(&top, Axis::Y, false).offset.y > 0.9);
        assert!(end(&top, Axis::Z, true).offset.length() < 1e-6);
        let front = showing(StandardView::Front);
        assert!(end(&front, Axis::Z, true).offset.y < -0.9);
    }

    #[test]
    fn the_end_nearest_the_viewer_is_drawn_last() {
        for (view, axis, positive) in [
            (StandardView::Top, Axis::Z, true),
            (StandardView::Bottom, Axis::Z, false),
            (StandardView::Front, Axis::Y, false),
            (StandardView::Right, Axis::X, true),
        ] {
            let last = ends(showing(view).orientation())[5];
            assert_eq!((last.axis, last.positive), (axis, positive), "{view:?}");
        }
    }

    #[test]
    fn clicking_an_end_chooses_the_view_that_looks_at_it() {
        let camera = Camera::close_up();
        let center = center(SCREEN);
        for (axis, positive, expected) in [
            (Axis::Z, true, StandardView::Top),
            (Axis::Z, false, StandardView::Bottom),
            (Axis::Y, false, StandardView::Front),
            (Axis::Y, true, StandardView::Back),
            (Axis::X, false, StandardView::Left),
            (Axis::X, true, StandardView::Right),
        ] {
            let at = center + end(&camera, axis, positive).offset * ARM;
            let chosen = click(&egui::Context::default(), status(&camera), at);
            assert_eq!(chosen, Some(expected), "{axis:?} {positive}");

            // And that view does end up with the axis pointing straight at the viewer.
            let towards_viewer = -showing(expected).orientation().z_axis;
            let sign = if positive { 1.0 } else { -1.0 };
            assert!(towards_viewer.abs_diff_eq(axis.direction() * sign, 1e-9));
        }
    }

    #[test]
    fn clicking_between_the_ends_chooses_nothing_but_stays_off_the_viewport() {
        let ctx = egui::Context::default();
        let camera = showing(StandardView::Top);
        let between = center(SCREEN) + vec2(0.7, 0.7) * ARM * 0.6;
        assert_eq!(click(&ctx, status(&camera), between), None);
        assert!(owns_pointer(&ctx, between));
        assert!(!owns_pointer(&ctx, pos2(320.0, 300.0)));
    }

    #[test]
    fn label_names_the_plane_and_the_view() {
        let mut free = Camera::close_up();
        assert_eq!(description(status(&free)), "From above · Perspective");
        free.orbit(
            DVec3::ZERO,
            glam::dvec2(0.0, -300.0),
            glam::dvec2(1280.0, 800.0),
        );
        assert_eq!(description(status(&free)), "From below · Perspective");
        let top = showing(StandardView::Top);
        assert_eq!(description(status(&top)), "Top · Orthographic");
    }

    #[test]
    fn everything_fits_beside_the_view_panel_in_the_smallest_window() {
        use crate::ui::view_panel::{FloorView, ViewPanel, view_panel_id};
        let ctx = egui::Context::default();
        let status = status(&Camera::close_up());
        for _ in 0..3 {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
                ..Default::default()
            };
            ctx.run_pass(input, |ctx| {
                show(ctx, status);
                ViewPanel::default().show(ctx, None, FloorView::default());
            })
            .textures_delta
            .clear();
        }
        let areas = [compass_id(), view_panel_id()]
            .map(|id| ctx.memory(|memory| memory.area_rect(id)).expect("shown"));
        assert!(!areas[0].intersects(areas[1]), "{areas:?}");
        for area in areas {
            assert!(Rect::from_min_size(Pos2::ZERO, SCREEN).contains_rect(area));
        }
    }
}
