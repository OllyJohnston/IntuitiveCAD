//! Corner compass showing which way the axes point, with the plane and view named beneath it.

use egui::{
    Align2, Atom, Button, Color32, FontId, IdSalt, Key, Popup, PopupCloseBehavior, RectAlign,
    RichText, Sense, Stroke, Vec2,
};
use glam::{DMat3, DVec3};

use super::tool_button::{ARROW_ROOM, arrow};
use super::workspace_panel::BUTTON_HEIGHT;
use super::{CORNER_WIDTH, MARGIN, PANEL_GAP, length_box, panel, to_color};
use crate::grid::{Grid, SIZE_LIMITS};
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, UNDERSIDE_COLOR, WorkPlane};
use crate::viewport::camera::{Projection, StandardView};
use crate::viewport::guides::{MARKER_COLOR, Squares};
use crate::viewport::sheet::Pointing;

/// What the compass and its label describe.
#[derive(Clone, Copy, Debug)]
pub struct ViewStatus {
    /// The camera's right, up and forward directions.
    pub orientation: DMat3,
    pub plane: WorkPlane,
    /// Whether the plane stays the same as the view turns.
    pub is_locked: bool,
    pub view: Option<StandardView>,
    pub projection: Projection,
    pub beneath_floor: bool,
    pub squares: Squares,
    pub pointing: Pointing,
    pub unit: LengthUnit,
}

const PADDING: i8 = 8;
const WIDTH: f32 = CORNER_WIDTH - 2.0 * PADDING as f32;
/// Beneath the workspace button.
const TOP: f32 = MARGIN + BUTTON_HEIGHT + PANEL_GAP;
/// From the middle of the compass to the middle of an end facing sideways, in points.
const ARM: f32 = 38.0;
const END_RADIUS: f32 = 10.0;
const BACKDROP: Color32 = Color32::from_black_alpha(150);
const PLANE_NAME_SIZE: f32 = 18.0;
/// Small enough for the longest position to fit on one line.
const POSITION_SIZE: f32 = 12.0;
const GRID_BUTTON_HEIGHT: f32 = 24.0;
const GRID_LIST_WIDTH: f32 = 150.0;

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

pub fn compass_id() -> egui::Id {
    egui::Id::unique("compass")
}

/// Draws the compass, applies any change made to the grid, and returns the view chosen by clicking
/// one of the compass's ends.
pub fn show(ctx: &egui::Context, status: ViewStatus, grid: &mut Grid) -> Option<StandardView> {
    egui::Area::new(compass_id())
        .anchor(Align2::RIGHT_TOP, Vec2::new(-MARGIN, TOP))
        .show(ctx, |ui| {
            // A shadow would show through, as more can be seen behind it than behind the others.
            panel()
                .fill(BACKDROP)
                .shadow(egui::Shadow::NONE)
                .inner_margin(PADDING)
                .show(ui, |ui| {
                    ui.set_width(WIDTH);
                    ui.vertical_centered(|ui| {
                        let chosen = compass(ui, ends(status.orientation));
                        label(ui, status, grid);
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

fn label(ui: &mut egui::Ui, status: ViewStatus, grid: &mut Grid) {
    let color = if status.plane == WorkPlane::XY && status.beneath_floor {
        UNDERSIDE_COLOR
    } else {
        status.plane.normal().color()
    };
    let plane = status.plane;
    let name = format!("{} plane · {}", plane.axis_names(), plane.title());
    ui.label(
        RichText::new(name)
            .size(PLANE_NAME_SIZE)
            .strong()
            .color(to_color(color)),
    );
    ui.label(description(status));
    let warning = to_color(MARKER_COLOR);
    if status.is_locked {
        ui.colored_label(warning, "Locked");
    } else {
        ui.weak("Follows the view");
    }
    grid_size(ui, status, grid);
    // Always there as well, for the same reason as the position beneath it.
    let hint = if status.squares.are_hidden {
        "Zoom in to see squares"
    } else {
        ""
    };
    ui.label(RichText::new(hint).size(POSITION_SIZE).color(warning));
    // Always there, so that the panel stays the same size as the pointer moves.
    let position = match status.pointing {
        Pointing::Elsewhere => RichText::new("–").weak(),
        Pointing::EdgeOn => RichText::new("Edge-on: turn the view").color(warning),
        Pointing::At(point) => RichText::new(position(status, point)).strong(),
    };
    ui.label(position.size(POSITION_SIZE));
}

/// Shows the size of the squares, on a button that opens a list of others to choose from.
fn grid_size(ui: &mut egui::Ui, status: ViewStatus, grid: &mut Grid) {
    let before = *grid;
    let ViewStatus { unit, squares, .. } = status;
    let name = format!("Grid {}", grid.describe(squares.size, unit));
    let room_for_arrow = Atom::custom(IdSalt::new("arrow"), Vec2::new(ARROW_ROOM - 4.0, 0.0));
    let button = Button::new((name, room_for_arrow)).min_size(Vec2::new(0.0, GRID_BUTTON_HEIGHT));
    let button = ui.add(button);
    arrow(ui.painter(), button.rect);
    let button = button.on_hover_text("Sets the size of the squares.");
    // The list has a number to type in, which takes more than one click.
    Popup::menu(&button)
        .align(RectAlign::BOTTOM)
        .width(GRID_LIST_WIDTH)
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show(|ui| grid_rows(ui, status, grid));
    if *grid != before {
        // The button was drawn before the change.
        ui.ctx().request_repaint();
    }
}

fn grid_rows(ui: &mut egui::Ui, status: ViewStatus, grid: &mut Grid) {
    let ViewStatus { unit, squares, .. } = status;
    let chosen = *grid;
    length_box::pad_rows(ui);
    let mut row = |ui: &mut egui::Ui, choice: Grid, name: &str| {
        let is_chosen = choice.millimetres(unit) == chosen.millimetres(unit);
        if ui.add(Button::selectable(is_chosen, name)).clicked() {
            *grid = choice;
            ui.close();
        }
    };
    row(ui, Grid::FollowsZoom, "Follows zoom");
    for index in unit.grid_choices() {
        let name = unit.describe_spacing(unit.grid_spacings()[index]);
        row(ui, Grid::Preset(index), &name);
    }
    let entered = length_box::show(ui, squares.size, SIZE_LIMITS.1, unit);
    // Entering the size that the zoom happens to give means keeping it.
    let is_kept = chosen == Grid::FollowsZoom && ui.input(|input| input.key_pressed(Key::Enter));
    let entered = entered.filter(|entered| entered.is_new || is_kept);
    if let Some(own) = entered.and_then(|entered| Grid::typed(entered.length)) {
        *grid = own;
    }
}

/// How far along each axis of the plane a point is, such as "X -40   Z 60 mm".
fn position(status: ViewStatus, point: DVec3) -> String {
    let [first, second] = status.plane.axes().map(|axis| {
        format!(
            "{} {}",
            axis.name(),
            status.unit.figure(point[axis as usize])
        )
    });
    format!("{first}   {second} {}", status.unit.symbol())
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

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, pos2, vec2};

    use super::*;
    use crate::ui::test_support::{Screen, button};
    use crate::ui::{owns_keyboard, owns_pointer};
    use crate::viewport::camera::Camera;

    const SCREEN: Vec2 = vec2(640.0, 400.0);

    /// The middle of the compass, given where it is anchored.
    fn center(screen: Vec2) -> Pos2 {
        let padding = f32::from(PADDING);
        pos2(
            screen.x - MARGIN - padding - WIDTH / 2.0,
            TOP + padding + ARM + END_RADIUS,
        )
    }

    fn status(camera: &Camera) -> ViewStatus {
        ViewStatus {
            orientation: camera.orientation(),
            plane: WorkPlane::XY,
            is_locked: false,
            view: camera.standard_view(),
            projection: camera.projection(),
            beneath_floor: camera.is_beneath_floor(),
            squares: Squares {
                size: 5000.0,
                are_hidden: false,
            },
            pointing: Pointing::Elsewhere,
            unit: LengthUnit::Millimetre,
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
            ctx.run_pass(input, |ctx| {
                chosen = chosen.or(show(ctx, status, &mut Grid::default()))
            })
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

    fn shown(status: ViewStatus) -> Screen {
        let mut screen = Screen::new(SCREEN);
        screen.settle(&mut |ctx| {
            show(ctx, status, &mut Grid::default());
        });
        screen
    }

    #[test]
    fn the_plane_is_named_with_whether_it_is_locked() {
        let free = status(&Camera::close_up());
        let screen = shown(free);
        assert!(screen.shows("XY plane · Floor") && screen.shows("Follows the view"));
        let screen = shown(ViewStatus {
            plane: WorkPlane::YZ,
            is_locked: true,
            ..free
        });
        assert!(screen.shows("YZ plane · Side") && screen.shows("Locked"));
    }

    #[test]
    fn the_point_is_given_along_the_two_axes_of_the_plane() {
        let free = status(&Camera::close_up());
        let point = DVec3::new(-40.0, 25.4, 60.0);
        for (plane, unit, expected) in [
            (WorkPlane::XY, LengthUnit::Millimetre, "X -40   Y 25.4 mm"),
            (WorkPlane::XZ, LengthUnit::Centimetre, "X -4   Z 6 cm"),
            (WorkPlane::YZ, LengthUnit::Inch, "Y 1   Z 2.3622 in"),
        ] {
            let screen = shown(ViewStatus {
                plane,
                unit,
                pointing: Pointing::At(point),
                ..free
            });
            assert!(screen.shows(expected), "{:?}", screen.words);
        }
        let screen = shown(ViewStatus {
            pointing: Pointing::EdgeOn,
            ..free
        });
        assert!(screen.shows("Edge-on: turn the view"));
    }

    #[test]
    fn the_panel_keeps_its_size_wherever_the_pointer_is() {
        let far = DVec3::new(-49_999.123, 0.0, 99_999.123);
        let free = ViewStatus {
            plane: WorkPlane::XZ,
            ..status(&Camera::close_up())
        };
        for unit in LengthUnit::ALL {
            let sizes = [
                (Pointing::Elsewhere, false),
                (Pointing::EdgeOn, true),
                (Pointing::At(far), false),
            ]
            .map(|(pointing, are_hidden)| {
                let status = ViewStatus {
                    pointing,
                    unit,
                    squares: Squares {
                        size: 1234.567,
                        are_hidden,
                    },
                    ..free
                };
                shown(status).area(compass_id()).size()
            });
            assert_eq!(sizes, [sizes[0]; 3], "{unit:?}");
            assert!((sizes[0].x - CORNER_WIDTH).abs() < 0.5);
        }
    }

    /// The panel on a screen of its own, with five-millimetre squares unless a size is chosen.
    struct Rig {
        screen: Screen,
        grid: Grid,
        unit: LengthUnit,
    }

    impl Rig {
        fn new(unit: LengthUnit) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(640.0, 800.0)),
                grid: Grid::FollowsZoom,
                unit,
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            let free = status(&Camera::close_up());
            act(&mut self.screen, &mut |ctx| {
                let size = self.grid.millimetres(self.unit);
                let status = ViewStatus {
                    unit: self.unit,
                    squares: Squares {
                        size: size.unwrap_or(self.unit.grid_spacings()[1]),
                        are_hidden: false,
                    },
                    ..free
                };
                show(ctx, status, &mut self.grid);
            });
        }

        fn open(&mut self) {
            let is_button = |(words, _): &&(String, Rect)| words.starts_with("Grid ");
            let button = self.screen.words.iter().find(is_button).expect("a button");
            let button = button.1.center();
            self.with(|screen, ui| screen.click_at(button, ui));
            assert!(self.is_open(), "{:?}", self.screen.words);
        }

        fn is_open(&self) -> bool {
            self.screen.shows("Your own")
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn type_own(&mut self, typed: &str, finish: Key) {
            self.open();
            let own = self.screen.find("Your own", 0) + vec2(70.0, 0.0);
            self.with(|screen, ui| screen.click_at(own, ui));
            assert!(owns_keyboard(&self.screen.ctx), "3 must not mean the front");
            self.with(|screen, ui| {
                screen.type_in(typed, ui);
                screen.press(finish, ui);
                screen.settle(ui);
            });
        }
    }

    #[test]
    fn a_size_of_square_is_chosen_from_a_list_in_the_unit_in_use() {
        for (unit, sizes) in [
            (
                LengthUnit::Millimetre,
                ["1 mm", "5 mm", "10 mm", "50 mm", "100 mm"],
            ),
            (
                LengthUnit::Centimetre,
                ["0.5 cm", "1 cm", "5 cm", "10 cm", "50 cm"],
            ),
            (
                LengthUnit::Metre,
                ["0.05 m", "0.1 m", "0.5 m", "1 m", "5 m"],
            ),
            (
                LengthUnit::Inch,
                ["1/16 in", "1/4 in", "1 in", "3 in", "12 in"],
            ),
        ] {
            for (index, size) in unit.grid_choices().zip(sizes) {
                let mut rig = Rig::new(unit);
                rig.open();
                assert!(sizes.iter().all(|size| rig.screen.shows(size)));
                rig.click(size);
                assert_eq!(rig.grid, Grid::Preset(index), "{size}");
                assert!(!rig.is_open(), "the list stays open");
                assert!(rig.screen.shows(&format!("Grid {size}")));
            }
        }
    }

    #[test]
    fn the_size_chosen_is_restated_when_the_unit_changes() {
        let mut rig = Rig::new(LengthUnit::Millimetre);
        for (grid, expected) in [
            (Grid::Preset(2), ["10 mm", "1 cm", "0.01 m", "1 in"]),
            (Grid::Own(25.0), ["25 mm", "2.5 cm", "0.025 m", "0.9843 in"]),
        ] {
            rig.grid = grid;
            for (unit, expected) in LengthUnit::ALL.into_iter().zip(expected) {
                rig.unit = unit;
                rig.with(|screen, ui| screen.settle(ui));
                let shown = format!("Grid {expected}");
                assert!(rig.screen.shows(&shown), "{:?}", rig.screen.words);
            }
        }
    }

    #[test]
    fn squares_can_follow_the_zoom_again() {
        let mut rig = Rig::new(LengthUnit::Millimetre);
        rig.grid = Grid::Own(25.0);
        rig.open();
        rig.click("Follows zoom");
        assert_eq!(rig.grid, Grid::FollowsZoom);
        assert!(!rig.is_open());
    }

    #[test]
    fn a_size_can_be_typed() {
        for (unit, typed, expected) in [
            (LengthUnit::Millimetre, "25", 25.0),
            (LengthUnit::Inch, "0.3", 7.62),
            // The size to be seen just now, which is then kept.
            (LengthUnit::Millimetre, "5", 5.0),
        ] {
            let mut rig = Rig::new(unit);
            rig.type_own(typed, Key::Enter);
            let size = rig.grid.millimetres(unit).expect("a size");
            assert!((size - expected).abs() < 1e-9, "{size}");
            assert!(!rig.is_open(), "the list stays open");
            assert!(!owns_keyboard(&rig.screen.ctx), "keys move the camera");
            assert!(rig.screen.shows(&format!("Grid {typed} {}", unit.symbol())));
        }
    }

    #[test]
    fn escape_or_an_unusable_size_changes_nothing() {
        for (typed, finish) in [
            ("7", Key::Escape),
            ("0", Key::Enter),
            ("x", Key::Enter),
            ("", Key::Tab),
        ] {
            let mut rig = Rig::new(LengthUnit::Millimetre);
            rig.type_own(typed, finish);
            assert_eq!(rig.grid, Grid::FollowsZoom, "after {typed}");
            assert!(!rig.is_open(), "the list stays open");
        }
    }

    #[test]
    fn a_change_is_drawn_without_waiting_for_the_pointer_to_move() {
        let mut rig = Rig::new(LengthUnit::Millimetre);
        rig.open();
        let row = rig.screen.find("50 mm", 0);
        rig.with(|screen, ui| {
            screen.frame(vec![Event::PointerMoved(row)], ui);
            for pressed in [true, false] {
                screen.frame(vec![button(row, pressed)], ui);
            }
        });
        assert_eq!(rig.grid, Grid::Preset(3));
        assert!(rig.screen.ctx.has_requested_repaint());
    }

    #[test]
    fn the_whole_list_fits_in_the_smallest_window() {
        for unit in LengthUnit::ALL {
            let mut rig = Rig::new(unit);
            rig.screen.size = SCREEN;
            rig.with(|screen, ui| screen.settle(ui));
            rig.open();
            let screen = Rect::from_min_size(Pos2::ZERO, SCREEN);
            let written = |(words, _): &&(String, Rect)| !words.is_empty();
            for (words, at) in rig.screen.words.iter().filter(written) {
                assert!(screen.contains_rect(*at), "{unit:?}: {words} at {at}");
            }
        }
    }

    #[test]
    fn looking_at_the_list_changes_nothing() {
        for unit in LengthUnit::ALL {
            for grid in [0, 4, 7].map(Grid::Preset) {
                let mut rig = Rig::new(unit);
                rig.grid = grid;
                rig.with(|screen, ui| screen.settle(ui));
                rig.open();
                rig.with(|screen, ui| {
                    screen.press(Key::Escape, ui);
                    screen.settle(ui);
                });
                assert!(!rig.is_open());
                assert_eq!(rig.grid, grid, "{unit:?}");
            }
        }
    }

    #[test]
    fn hidden_squares_are_explained() {
        let free = status(&Camera::close_up());
        let hint = "Zoom in to see squares";
        assert!(!shown(free).shows(hint));
        let squares = Squares {
            size: 1.0,
            are_hidden: true,
        };
        assert!(shown(ViewStatus { squares, ..free }).shows(hint));
    }

    #[test]
    fn words_sit_in_the_middle_of_their_boxes() {
        let mut rig = Rig::new(LengthUnit::Millimetre);
        rig.open();
        let mut boxes = vec![("Grid 5 mm", rig.screen.box_around("Grid 5 mm"))];
        boxes.push(("5 mm", rig.screen.box_around_last("5 mm")));
        for size in ["Follows zoom", "1 mm", "10 mm", "100 mm"] {
            // Only the row pointed at has a box to be seen.
            let row = rig.screen.find(size, 0);
            rig.with(|screen, ui| {
                screen.frame(vec![Event::PointerMoved(row)], ui);
                screen.settle(ui);
            });
            boxes.push((size, rig.screen.box_around(size)));
        }
        for (words, (text, around)) in boxes {
            let (above, below) = (text.top() - around.top(), around.bottom() - text.bottom());
            assert!(above >= 2.0 && below >= 2.0, "{words}: {text} in {around}");
            assert!((above - below).abs() <= 2.0, "{words}: {above} and {below}");
        }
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
}
