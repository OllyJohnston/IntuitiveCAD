//! Immediate-mode panels drawn over the viewport.

pub mod angle_marks;
pub mod body_menu;
pub mod clash_marks;
pub mod compass;
mod counter;
pub mod cut_list;
mod cut_marks;
pub mod cut_outline;
pub mod cut_strip;
pub mod drag_label;
pub mod draw_strip;
pub mod edge_marks;
pub mod edge_numbers;
pub mod edge_strip;
pub mod floor_tags;
pub mod history_list;
pub mod hole_strip;
pub mod hollow_marks;
pub mod hollow_strip;
mod icons;
pub mod join_marks;
mod length_box;
pub mod marker;
pub mod material_panel;
pub mod measure_lines;
pub mod merge_strip;
pub mod met;
pub mod mirror_strip;
pub mod mitre_marks;
mod mitre_strip;
pub mod move_arrows;
pub mod move_strip;
mod name_box;
pub mod notices;
pub mod object_list;
mod page;
pub mod painter;
pub mod point_dots;
mod polygon_parts;
pub mod preferences_page;
pub mod project_menu;
mod recent_list;
pub mod repeat_strip;
pub mod shape_strip;
pub mod shortcuts;
pub mod size_handles;
pub mod size_labels;
pub mod stats_readout;
mod strip;
pub mod swatches;
#[cfg(test)]
mod test_support;
mod tool_button;
pub mod toolbar;
pub mod trace_marks;
pub mod turn_rings;
pub mod workspace_panel;

use egui::{Event, Key, Modifiers};
use glam::DVec2;

/// In points. The toolbar needs most of the width.
pub const SMALLEST_WINDOW: egui::Vec2 = egui::vec2(840.0, 400.0);
/// Between the panels and the sides of the window, in points.
const MARGIN: f32 = 12.0;
/// Between one panel and the next.
const PANEL_GAP: f32 = 8.0;
/// Everything in the top right corner is this wide.
const CORNER_WIDTH: f32 = 196.0;
/// For what went well.
const GOOD: egui::Color32 = egui::Color32::from_rgb(126, 200, 130);
const BACKDROP: egui::Color32 = egui::Color32::from_black_alpha(225);
/// Around every panel, which would otherwise be lost against something dark.
const EDGE: egui::Stroke = egui::Stroke {
    width: 1.0,
    color: egui::Color32::from_rgb(98, 104, 122),
};
/// Around every panel, which would otherwise be lost against something pale.
const SHADOW: egui::Shadow = egui::Shadow {
    offset: [0, 2],
    blur: 12,
    spread: 1,
    color: egui::Color32::from_black_alpha(150),
};

/// What every panel is drawn on.
fn panel() -> egui::Frame {
    raised().fill(BACKDROP).corner_radius(8)
}

/// Sets something apart from whatever is behind it. The edge goes around the outside, where it
/// takes up no room.
fn raised() -> egui::Frame {
    let inwards = egui::Margin::same(-1);
    let frame = egui::Frame::new().stroke(EDGE).shadow(SHADOW);
    frame.outer_margin(inwards)
}

/// Draws a button that is on no panel.
fn raised_button(ui: &mut egui::Ui, size: egui::Vec2, button: egui::Button<'_>) -> egui::Response {
    let corners = ui.visuals().widgets.inactive.corner_radius;
    let frame = raised().corner_radius(corners);
    frame.show(ui, |ui| ui.add_sized(size, button)).inner
}

fn to_color([r, g, b]: [u8; 3]) -> egui::Color32 {
    egui::Color32::from_rgb(r, g, b)
}

/// Where a pixel is in points, of which each is `scale` pixels wide.
fn to_point(pixel: DVec2, scale: f32) -> egui::Pos2 {
    let [x, y] = pixel.as_vec2().to_array();
    egui::Pos2::new(x, y) / scale
}

/// The move that brings a label just inside some room.
fn shift_into(room: egui::Rect, label: egui::Rect) -> egui::Vec2 {
    let room = egui::Rect::from_min_max(room.min, room.max - label.size());
    room.clamp(label.min) - label.min
}

/// Whether a press or scroll at `position`, in points, belongs to a panel rather than the viewport.
///
/// egui's own answer describes the last frame it drew, which a quick flick and click can outrun.
pub fn owns_pointer(ctx: &egui::Context, position: egui::Pos2) -> bool {
    is_over_panel(ctx, position) || ctx.egui_is_using_pointer()
}

/// The same as [`owns_pointer`], for a position in pixels.
pub fn owns_cursor(ctx: &egui::Context, cursor: DVec2) -> bool {
    let cursor = cursor.as_vec2() / ctx.pixels_per_point();
    owns_pointer(ctx, egui::pos2(cursor.x, cursor.y))
}

/// Whether the pointer, last seen at `cursor` in pixels, is in the window and clear of the panels.
pub fn is_over_viewport(ctx: &egui::Context, cursor: DVec2) -> bool {
    let is_in_window = ctx.input(|input| input.pointer.has_pointer());
    is_in_window && !owns_cursor(ctx, cursor)
}

fn is_over_panel(ctx: &egui::Context, position: egui::Pos2) -> bool {
    ctx.layer_id_at(position)
        .is_some_and(|layer| layer.order != egui::Order::Background)
}

/// Whether a panel covers the middle or any corner of something drawn over the viewport.
fn is_under_panel(ctx: &egui::Context, rect: egui::Rect) -> bool {
    [
        rect.center(),
        rect.left_top(),
        rect.right_top(),
        rect.left_bottom(),
        rect.right_bottom(),
    ]
    .into_iter()
    .any(|position| is_over_panel(ctx, position))
}

/// Whether key presses belong to a panel rather than the viewport.
///
/// Only typing counts, and whatever has to be answered first: a focused button must not silence the
/// viewport's keys.
pub fn owns_keyboard(ctx: &egui::Context) -> bool {
    ctx.text_edit_focused() || is_behind(ctx)
}

/// Whether there is a question or a page in front of everything else.
fn is_behind(ctx: &egui::Context) -> bool {
    notices::is_open(ctx) || shortcuts::is_open(ctx) || preferences_page::is_open(ctx)
}

/// Ends any typing as if with Enter, and reports whether there was some. What was typed is entered on
/// the next frame.
pub fn finish_typing(ctx: &egui::Context) -> bool {
    let is_typing = ctx.text_edit_focused();
    if is_typing {
        ctx.memory_mut(|memory| {
            if let Some(focused) = memory.focused() {
                memory.surrender_focus(focused);
            }
        });
    }
    is_typing
}

/// Whether a key went down an odd number of times, not counting repeats from holding it, key
/// combinations or typing.
pub fn is_pressed(ctx: &egui::Context, wanted: Key) -> bool {
    went_down(ctx, wanted, Modifiers::is_none) && !owns_keyboard(ctx)
}

/// The same as [`is_pressed`], but together with Ctrl.
pub fn is_pressed_with_ctrl(ctx: &egui::Context, wanted: Key) -> bool {
    went_down(ctx, wanted, Modifiers::command_only) && !owns_keyboard(ctx)
}

/// The same as [`is_pressed`], but while typing as well, and with the modifiers asked for.
fn went_down(ctx: &egui::Context, wanted: Key, are_right: fn(&Modifiers) -> bool) -> bool {
    let is_press = |event: &&Event| {
        matches!(
            event,
            Event::Key { key, pressed: true, repeat: false, modifiers, .. }
                if *key == wanted && are_right(modifiers)
        )
    };
    let presses = ctx.input(|input| input.events.iter().filter(is_press).count());
    presses % 2 == 1
}

/// Takes a press of Escape, so that it does only one thing.
pub fn take_escape(ctx: &egui::Context) -> bool {
    ctx.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Escape))
}

/// A box to tick that is as blue as a button that is chosen while it is ticked.
fn blue_tick(ui: &mut egui::Ui, is_ticked: &mut bool, words: &str) -> egui::Response {
    let tick = |ui: &mut egui::Ui| {
        if *is_ticked {
            let visuals = ui.visuals_mut();
            let blue = visuals.selection.bg_fill;
            let widgets = &mut visuals.widgets;
            for look in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                look.bg_fill = blue;
            }
        }
        ui.checkbox(is_ticked, words)
    };
    ui.scope(tick).inner
}

/// Several things one after another, the way that they would be said.
pub fn listed(names: &[String]) -> String {
    match names {
        [names @ .., last] if !names.is_empty() => format!("{} and {last}", names.join(", ")),
        _ => names.concat(),
    }
}

#[cfg(test)]
mod tests {
    use egui::{PointerButton, Pos2, RawInput, Rect, Vec2};

    use glam::DVec3;

    use super::test_support::Screen;
    use super::tool_button::Tool;
    use super::toolbar::Tools;
    use super::*;
    use crate::grid::Grid;
    use crate::kernel::protocol::Past;
    use crate::snap::Snap;
    use crate::units::LengthUnit;
    use crate::viewport::axes::WorkPlane;
    use crate::viewport::camera::Camera;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::guides::visible_squares;
    use crate::viewport::mesh::Mesh;
    use crate::viewport::sheet::{Pointing, Sheet};
    use crate::workspace::Workspace;

    const SCREEN: Vec2 = Vec2::new(800.0, 600.0);
    const ON_VIEWPORT: Pos2 = Pos2::new(600.0, 400.0);

    fn input(events: Vec<Event>) -> RawInput {
        RawInput {
            screen_rect: Some(Rect::from_min_size(Pos2::ZERO, SCREEN)),
            events,
            ..Default::default()
        }
    }

    fn show_tools(ctx: &egui::Context, tools: &mut Tools) {
        let past = Past::default();
        toolbar::show(ctx, tools, &past, WorkPlane::XY, LengthUnit::Millimetre);
    }

    /// On the toolbar's button for staying above the floor.
    fn on_panel() -> Pos2 {
        let mut screen = Screen::new(SCREEN);
        screen.settle(&mut show_panel);
        screen.widget(Tool::StayAboveFloor.id()).center()
    }

    fn show_panel(ctx: &egui::Context) {
        show_tools(ctx, &mut Tools::default());
    }

    /// A context whose last drawn frame saw the pointer at `seen`, perhaps with a button down.
    fn context(seen: Pos2, pressed: bool) -> egui::Context {
        let ctx = egui::Context::default();
        let button = Event::PointerButton {
            pos: seen,
            button: PointerButton::Secondary,
            pressed: true,
            modifiers: Modifiers::NONE,
        };
        // A new window only becomes interactive once it has been laid out.
        for events in [vec![], vec![Event::PointerMoved(seen)]] {
            let events = events
                .into_iter()
                .chain(pressed.then(|| button.clone()))
                .collect();
            ctx.run_pass(input(events), show_panel)
                .textures_delta
                .clear();
        }
        ctx
    }

    #[test]
    fn panel_owns_the_pointer_only_while_it_is_over_the_panel() {
        assert!(owns_pointer(&context(on_panel(), false), on_panel()));
        assert!(!owns_pointer(&context(ON_VIEWPORT, false), ON_VIEWPORT));
    }

    #[test]
    fn a_pointer_that_moved_since_the_last_frame_is_judged_where_it_is_now() {
        assert!(owns_pointer(&context(ON_VIEWPORT, false), on_panel()));
        assert!(!owns_pointer(&context(on_panel(), false), ON_VIEWPORT));
    }

    #[test]
    fn a_point_is_marked_only_while_the_pointer_is_over_the_viewport() {
        let camera = Camera::close_up();
        let viewport = DVec2::new(f64::from(SCREEN.x), f64::from(SCREEN.y));
        let sheet = Sheet {
            workspace: Workspace::default(),
            plane: WorkPlane::XY,
        };
        let ctx = egui::Context::default();
        let pointing_after = |events: Vec<Event>, at: Pos2| {
            let mut pointing = Pointing::Elsewhere;
            run(&ctx, events, |ctx| {
                show_panel(ctx);
                let cursor = DVec2::new(at.x.into(), at.y.into());
                let cursor = Some(cursor).filter(|&cursor| is_over_viewport(ctx, cursor));
                pointing = sheet.pointed_at(&camera, viewport, cursor, &[], Snap::default());
            });
            pointing
        };
        let on_sheet = Pos2::new(400.0, 330.0);
        let moved = |at| vec![Event::PointerMoved(at)];
        let before = pointing_after(vec![], on_sheet);
        assert_eq!(before, Pointing::Elsewhere, "before it first arrives");
        assert!(pointing_after(moved(on_sheet), on_sheet).point().is_some());
        let over_panel = pointing_after(moved(on_panel()), on_panel());
        assert_eq!(over_panel, Pointing::Elsewhere);
        assert!(pointing_after(moved(on_sheet), on_sheet).point().is_some());
        let left = pointing_after(vec![Event::PointerGone], on_sheet);
        assert_eq!(left, Pointing::Elsewhere, "after it leaves the window");
    }

    #[test]
    fn changing_the_unit_converts_every_length_on_screen() {
        let camera = Camera::looking_at(DVec3::Z * 40.0, DVec3::new(110.0, -150.0, 130.0));
        let viewport = DVec2::new(1280.0, 800.0);
        let mut mesh = Mesh::default();
        mesh.push_box(
            [-25.4, -12.7, 12.7].into(),
            [25.4, 12.7, 88.9].into(),
            glam::Vec3::ONE,
        );
        let contacts = [FloorContact::of(&mesh).expect("not empty")];
        let bodies = [mesh];
        let rod = [Mesh::rod(
            [DVec3::ZERO, DVec3::Z * 76.2],
            25.4,
            glam::Vec3::ONE,
        )];
        let mut workspace = Workspace::default();
        let mut tools = Tools::default();
        let mut screen = Screen::new(Vec2::new(1280.0, 800.0));
        for (unit, lengths, others) in [
            (
                LengthUnit::Millimetre,
                ["50.8 mm", "25.4 mm", "76.2 mm", "12.7 mm above floor"],
                ["X 25.4   Y -12.7 mm", "Grid 10 mm", "1 mm"],
            ),
            (
                LengthUnit::Centimetre,
                ["5.08 cm", "2.54 cm", "7.62 cm", "1.27 cm above floor"],
                ["X 2.54   Y -1.27 cm", "Grid 1 cm", "0.1 cm"],
            ),
            (
                LengthUnit::Metre,
                ["0.0508 m", "0.0254 m", "0.0762 m", "0.0127 m above floor"],
                ["X 0.0254   Y -0.0127 m", "Grid 0.01 m", "0.001 m"],
            ),
            (
                LengthUnit::Inch,
                ["2 in", "1 in", "3 in", "0.5 in above floor"],
                ["X 1   Y -0.5 in", "Grid 1 in", "1/16 in"],
            ),
        ] {
            workspace.unit = unit;
            workspace.grid = Grid::Preset(2);
            screen.settle(&mut |ctx| {
                toolbar::show(ctx, &mut tools, &Past::default(), WorkPlane::XY, unit);
                let sheet = Sheet {
                    workspace,
                    plane: WorkPlane::XY,
                };
                let status = compass::ViewStatus {
                    orientation: camera.orientation(),
                    plane: sheet.plane,
                    is_locked: false,
                    view: None,
                    projection: camera.projection(),
                    beneath_floor: false,
                    squares: visible_squares(&camera, viewport, sheet),
                    pointing: Pointing::At(DVec3::new(25.4, -12.7, 0.0)),
                    unit,
                };
                compass::show(ctx, status, &mut workspace.grid);
                let room = ctx.content_rect();
                let sizes = size_labels::SizeLabels::place(
                    ctx,
                    &camera,
                    viewport,
                    &bodies,
                    size_labels::Measured::all_of(0),
                    unit,
                    &floor_tags::Space::all_of(room),
                );
                let taken = sizes.taken.clone();
                edge_numbers::show(ctx, &camera, viewport, sheet, &contacts, room, &taken);
                let space = floor_tags::Space { room, taken };
                floor_tags::show(
                    ctx,
                    &camera,
                    viewport,
                    &bodies,
                    (&contacts, &vec![false; bodies.len()]),
                    &workspace,
                    space,
                );
                let space = floor_tags::Space::all_of(room);
                let of_rod = size_labels::SizeLabels::place(
                    ctx,
                    &camera,
                    viewport,
                    &rod,
                    size_labels::Measured::all_of(0),
                    unit,
                    &space,
                );
                for sizes in [sizes, of_rod] {
                    sizes.draw_lines(ctx);
                    sizes.draw_labels(ctx);
                }
            });
            let across = format!("Ø {}", lengths[0]);
            for expected in lengths.into_iter().chain(others).chain([&*across]) {
                assert!(screen.shows(expected), "{expected}: {:?}", screen.words);
            }
            let symbols = LengthUnit::ALL.map(LengthUnit::symbol);
            for (words, _) in &screen.words {
                let mut units = words
                    .split_whitespace()
                    .filter(|word| symbols.contains(word));
                assert!(
                    units.all(|shown| shown == unit.symbol()),
                    "{unit:?}: {words}"
                );
            }
        }
    }

    #[test]
    fn a_second_button_on_the_panel_still_belongs_to_it() {
        assert!(owns_pointer(&context(on_panel(), true), on_panel()));
    }

    fn run(ctx: &egui::Context, events: Vec<Event>, mut ui: impl FnMut(&egui::Context)) {
        ctx.run_pass(input(events), |ctx| ui(ctx))
            .textures_delta
            .clear();
    }

    fn click(pressed: bool) -> Event {
        Event::PointerButton {
            pos: on_panel(),
            button: PointerButton::Primary,
            pressed,
            modifiers: Modifiers::NONE,
        }
    }

    #[test]
    fn a_key_with_ctrl_counts_once_and_not_while_typing() {
        let press = |modifiers, repeat| Event::Key {
            key: Key::D,
            physical_key: None,
            pressed: true,
            repeat,
            modifiers,
        };
        // Both are set for Ctrl on Windows.
        let ctrl = Modifiers::CTRL | Modifiers::COMMAND;
        let ctx = egui::Context::default();
        for (event, expected) in [
            (press(ctrl, false), true),
            (press(ctrl, true), false),
            (press(Modifiers::NONE, false), false),
            (press(ctrl | Modifiers::SHIFT, false), false),
            (press(ctrl | Modifiers::ALT, false), false),
        ] {
            let mut is_pressed = [false; 2];
            run(&ctx, vec![event.clone()], |ctx| {
                is_pressed = [Key::D, Key::E].map(|key| is_pressed_with_ctrl(ctx, key));
            });
            assert_eq!(is_pressed, [expected, false], "{event:?}");
        }
        let mut text = String::new();
        for events in [vec![], vec![press(ctrl, false)]] {
            run(&ctx, events, |ctx| {
                egui::Window::new("Rename").show(ctx, |ui| {
                    ui.text_edit_singleline(&mut text).request_focus();
                });
                assert!(!is_pressed_with_ctrl(ctx, Key::D));
            });
        }
    }

    #[test]
    fn using_a_switch_leaves_view_keys_with_the_viewport() {
        let ctx = egui::Context::default();
        let mut tools = Tools::default();
        for events in [
            vec![],
            vec![Event::PointerMoved(on_panel())],
            vec![click(true)],
            vec![click(false)],
            vec![],
        ] {
            run(&ctx, events, |ctx| {
                show_tools(ctx, &mut tools);
            });
        }
        assert!(tools.stay_above_floor, "the click missed the button");
        assert!(!owns_keyboard(&ctx));
    }

    #[test]
    fn tabbing_to_a_tool_leaves_view_keys_with_the_viewport() {
        let ctx = egui::Context::default();
        let tab = Event::Key {
            key: egui::Key::Tab,
            physical_key: None,
            pressed: true,
            repeat: false,
            modifiers: Modifiers::NONE,
        };
        for events in [vec![], vec![tab], vec![]] {
            run(&ctx, events, show_panel);
        }
        assert!(ctx.memory(|memory| memory.focused()).is_some());
        assert!(!owns_keyboard(&ctx));
    }

    #[test]
    fn typing_in_a_text_field_keeps_keys_from_the_viewport() {
        let ctx = egui::Context::default();
        let mut text = String::new();
        for _ in 0..2 {
            run(&ctx, vec![], |ctx| {
                egui::Window::new("Rename").show(ctx, |ui| {
                    ui.text_edit_singleline(&mut text).request_focus();
                });
            });
        }
        assert!(owns_keyboard(&ctx));
    }
}
