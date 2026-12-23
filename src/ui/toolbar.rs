//! Toolbar along the bottom, for the tools and switches used while working.

use egui::{
    Align2, Atom, Button, ComboBox, DragValue, Event, Key, Modifiers, PopupCloseBehavior, Rect,
    RichText, Ui, Vec2,
};

use super::{BACKDROP, MARGIN, owns_keyboard, to_color};
use crate::snap::{STEP_LIMITS, Snap, Step};
use crate::units::LengthUnit;
use crate::viewport::axes::WorkPlane;

const LOCK_KEY: Key = Key::L;
const SNAP_KEY: Key = Key::N;
const SIZES_KEY: Key = Key::M;
/// Between one group of tools and the next, in points.
const GROUP_GAP: f32 = 12.0;
/// In windows narrower than this the tools take up two rows.
const ONE_ROW_WIDTH: f32 = 800.0;
const PLANE_LIST_WIDTH: f32 = 112.0;
const STEP_LIST_WIDTH: f32 = 84.0;
/// How much of its own length a step changes by for each point dragged.
const DRAG_RATE: f64 = 0.01;
/// Across the spot that shows a plane's colour.
const DOT_SIZE: f32 = 10.0;

/// Everything that can be chosen on the toolbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tools {
    /// The plane to stay on however the view turns. Without one, the plane follows the view.
    pub locked_plane: Option<WorkPlane>,
    pub snap: Snap,
    pub stay_above_floor: bool,
    pub show_sizes: bool,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            locked_plane: None,
            snap: Snap::default(),
            stay_above_floor: false,
            show_sizes: true,
        }
    }
}

impl Tools {
    fn toggle_lock(&mut self, followed: WorkPlane) {
        self.locked_plane = match self.locked_plane {
            Some(_) => None,
            None => Some(followed),
        };
    }
}

pub fn toolbar_id() -> egui::Id {
    egui::Id::unique("toolbar")
}

/// Draws the toolbar, applies any changes made with it, and returns the space it takes up.
/// `followed` is the plane that suits the view, for when none is locked.
pub fn show(ctx: &egui::Context, tools: &mut Tools, followed: WorkPlane, unit: LengthUnit) -> Rect {
    if is_pressed(ctx, LOCK_KEY) {
        tools.toggle_lock(followed);
    }
    if is_pressed(ctx, SNAP_KEY) {
        tools.snap.is_on = !tools.snap.is_on;
    }
    if is_pressed(ctx, SIZES_KEY) {
        tools.show_sizes = !tools.show_sizes;
    }
    egui::Area::new(toolbar_id())
        .anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -MARGIN))
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(8)
                .inner_margin(10)
                .show(ui, |ui| {
                    if ctx.content_rect().width() < ONE_ROW_WIDTH {
                        ui.vertical(|ui| {
                            ui.horizontal(|ui| placing_tools(ui, tools, followed, unit));
                            ui.horizontal(|ui| view_switches(ui, tools));
                        });
                    } else {
                        ui.horizontal(|ui| {
                            placing_tools(ui, tools, followed, unit);
                            ui.add_space(GROUP_GAP);
                            view_switches(ui, tools);
                        });
                    }
                });
        })
        .response
        .rect
}

/// Which plane to work on, and how positions on it are rounded.
fn placing_tools(ui: &mut Ui, tools: &mut Tools, followed: WorkPlane, unit: LengthUnit) {
    plane_list(ui, &mut tools.locked_plane, followed);
    let mut is_locked = tools.locked_plane.is_some();
    if ui.checkbox(&mut is_locked, "Lock (L)").clicked() {
        tools.toggle_lock(followed);
    }
    ui.add_space(GROUP_GAP);
    ui.checkbox(&mut tools.snap.is_on, "Snap (N)");
    step_list(ui, &mut tools.snap, unit);
}

fn view_switches(ui: &mut Ui, tools: &mut Tools) {
    ui.checkbox(&mut tools.stay_above_floor, "Stay above floor (G)");
    ui.add_space(GROUP_GAP);
    ui.checkbox(&mut tools.show_sizes, "Show sizes (M)");
}

fn plane_list(ui: &mut Ui, locked: &mut Option<WorkPlane>, followed: WorkPlane) {
    let plane = locked.unwrap_or(followed);
    let list = ComboBox::from_id_salt("plane")
        .width(PLANE_LIST_WIDTH)
        .selected_text((dot_space(), format!("{} plane", plane.title())))
        .show_ui(ui, |ui| {
            let follow = Button::selectable(locked.is_none(), "Follow the view");
            if ui.add(follow).clicked() {
                *locked = None;
            }
            for plane in WorkPlane::ALL {
                let row = Button::selectable(*locked == Some(plane), (dot_space(), plane.title()))
                    .right_text(RichText::new(plane.axis_names()).weak());
                let row = ui.add(row);
                paint_dot(ui, row.rect, plane);
                if row.clicked() {
                    *locked = Some(plane);
                }
            }
        });
    paint_dot(ui, list.response.rect, plane);
}

/// Room at the start of a button for [`paint_dot`]. The font has no symbol as big.
fn dot_space() -> Atom<'static> {
    Atom::custom(egui::IdSalt::new("dot"), Vec2::splat(DOT_SIZE))
}

/// Paints a spot in the colour the plane's sheet is drawn in.
fn paint_dot(ui: &Ui, button: Rect, plane: WorkPlane) {
    let radius = DOT_SIZE / 2.0;
    let inset = ui.spacing().button_padding.x + radius;
    let center = button.left_center() + Vec2::new(inset, 0.0);
    let color = to_color(plane.normal().color());
    ui.painter().circle_filled(center, radius, color);
}

fn step_list(ui: &mut Ui, snap: &mut Snap, unit: LengthUnit) {
    ComboBox::from_id_salt("snap step")
        .width(STEP_LIST_WIDTH)
        .selected_text(snap.step.describe(unit))
        // The list has a number to type in, which takes more than one click.
        .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
        .show_ui(ui, |ui| {
            let before = snap.step;
            for index in 0..unit.snap_steps().len() {
                let step = Step::Preset(index);
                let row = Button::selectable(snap.step == step, step.describe(unit));
                if ui.add(row).clicked() {
                    snap.step = step;
                    snap.is_on = true;
                    ui.close();
                }
            }
            ui.horizontal(|ui| {
                let name = ui.label("Your own");
                let number = own_step(ui, &mut snap.step, unit).labelled_by(name.id);
                if number.lost_focus() {
                    ui.close();
                }
            });
            if snap.step != before {
                snap.is_on = true;
            }
        });
}

/// A number to type or drag for a step that is not in the list.
fn own_step(ui: &mut Ui, step: &mut Step, unit: LengthUnit) -> egui::Response {
    let scale = unit.millimetres();
    let shown = step.millimetres(unit);
    let number = DragValue::from_get_set(|entered| {
        if let Some(entered) = entered {
            // The number shown is rounded, so seeing it again does not mean a new step.
            let is_new = unit.figure(entered * scale) != unit.figure(shown);
            *step = Step::typed(entered * scale)
                .filter(|_| is_new)
                .unwrap_or(*step);
        }
        step.millimetres(unit) / scale
    })
    .speed(shown / scale * DRAG_RATE)
    .range(0.0..=STEP_LIMITS.1 / scale)
    .custom_formatter(|value, _| unit.figure(value * scale))
    .suffix(format!(" {}", unit.symbol()))
    // Until it is finished, 0.5 is still 0.
    .update_while_editing(false);
    ui.add(number)
}

/// Whether a key went down an odd number of times, not counting repeats from holding it, key
/// combinations or typing.
fn is_pressed(ctx: &egui::Context, wanted: Key) -> bool {
    let is_press = |event: &&Event| {
        matches!(
            event,
            Event::Key { key, pressed: true, repeat: false, modifiers: Modifiers::NONE, .. }
                if *key == wanted
        )
    };
    let presses = ctx.input(|input| input.events.iter().filter(is_press).count());
    presses % 2 == 1 && !owns_keyboard(ctx)
}

#[cfg(test)]
mod tests {
    use egui::vec2;

    use super::*;
    use crate::ui::owns_pointer;
    use crate::ui::test_support::{Screen, key_event};

    /// A toolbar on a screen of its own, in a view that suits the front plane.
    struct Rig {
        screen: Screen,
        tools: Tools,
        unit: LengthUnit,
    }

    impl Rig {
        fn new() -> Self {
            Self::in_unit(LengthUnit::Millimetre)
        }

        fn in_unit(unit: LengthUnit) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                tools: Tools::default(),
                unit,
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                show(ctx, &mut self.tools, WorkPlane::XZ, self.unit);
            });
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        fn type_in(&mut self, text: &str) {
            self.with(|screen, ui| screen.type_in(text, ui));
        }
    }

    #[test]
    fn choosing_a_plane_locks_it_even_when_it_already_suits_the_view() {
        for (words, plane) in [
            ("Floor", WorkPlane::XY),
            ("Front", WorkPlane::XZ),
            ("Side", WorkPlane::YZ),
        ] {
            let mut rig = Rig::new();
            assert_eq!(rig.tools.locked_plane, None);
            rig.click("Front plane");
            assert!(rig.screen.shows("XY") && rig.screen.shows("YZ"));
            rig.click(words);
            assert_eq!(rig.tools.locked_plane, Some(plane));
            assert!(rig.screen.shows(&format!("{words} plane")));
            assert!(!rig.screen.shows("Follow the view"), "the list stays open");
        }
    }

    #[test]
    fn following_the_view_again_unlocks_the_plane() {
        let mut rig = Rig::new();
        rig.tools.locked_plane = Some(WorkPlane::YZ);
        rig.with(|screen, ui| screen.settle(ui));
        rig.click("Side plane");
        rig.click("Follow the view");
        assert_eq!(rig.tools.locked_plane, None);
        assert!(rig.screen.shows("Front plane"));
    }

    #[test]
    fn the_lock_holds_the_plane_that_suits_the_view() {
        for use_key in [false, true] {
            let mut rig = Rig::new();
            let switch = |rig: &mut Rig| {
                if use_key {
                    rig.press(LOCK_KEY);
                } else {
                    rig.click("Lock (L)");
                }
            };
            switch(&mut rig);
            assert_eq!(rig.tools.locked_plane, Some(WorkPlane::XZ));
            switch(&mut rig);
            assert_eq!(rig.tools.locked_plane, None);
        }
    }

    #[test]
    fn snapping_is_switched_by_its_box_or_its_key() {
        let mut rig = Rig::new();
        assert!(rig.tools.snap.is_on);
        rig.click("Snap (N)");
        assert!(!rig.tools.snap.is_on);
        rig.press(SNAP_KEY);
        assert!(rig.tools.snap.is_on);
    }

    #[test]
    fn a_step_is_chosen_from_the_list() {
        let mut rig = Rig::new();
        rig.click("1 mm");
        rig.click("5 mm");
        assert_eq!(rig.tools.snap.step, Step::Preset(2));
        assert!(rig.screen.shows("5 mm") && !rig.screen.shows("10 mm"));
        let mut inches = Rig::in_unit(LengthUnit::Inch);
        inches.click("1/16 in");
        inches.click("1/4 in");
        assert_eq!(inches.tools.snap.step, Step::Preset(2));
    }

    #[test]
    fn choosing_a_step_turns_snapping_back_on() {
        let mut rig = Rig::new();
        rig.press(SNAP_KEY);
        rig.click("1 mm");
        rig.click("10 mm");
        assert!(rig.tools.snap.is_on);
    }

    #[test]
    fn a_step_can_be_typed() {
        for (unit, preset, typed, expected) in [
            (LengthUnit::Millimetre, "1 mm", "0.5", 0.5),
            (LengthUnit::Inch, "1/16 in", "0.3", 7.62),
        ] {
            let mut rig = Rig::in_unit(unit);
            rig.click(preset);
            let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
            rig.with(|screen, ui| screen.click_at(own, ui));
            assert!(owns_keyboard(&rig.screen.ctx), "1 must not mean the top");
            rig.type_in(typed);
            assert_eq!(rig.tools.snap.step, Step::Preset(1), "not finished yet");
            rig.press(Key::Enter);
            rig.with(|screen, ui| screen.settle(ui));
            let step = rig.tools.snap.step.millimetres(unit);
            assert!((step - expected).abs() < 1e-9, "{step}");
            assert!(!rig.screen.shows("Your own"), "the list stays open");
            assert!(
                !owns_keyboard(&rig.screen.ctx),
                "keys move the camera again"
            );
            let shown = format!("{typed} {}", unit.symbol());
            assert!(rig.screen.shows(&shown), "{:?}", rig.screen.words);
        }
    }

    #[test]
    fn escape_or_an_unusable_number_keeps_the_step() {
        for (typed, finish) in [("7", Key::Escape), ("0", Key::Enter), ("x", Key::Enter)] {
            let mut rig = Rig::new();
            rig.click("1 mm");
            let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
            rig.with(|screen, ui| screen.click_at(own, ui));
            rig.type_in(typed);
            rig.press(finish);
            rig.with(|screen, ui| screen.settle(ui));
            assert_eq!(rig.tools.snap.step, Step::Preset(1), "after {typed}");
            assert!(!rig.screen.shows("Your own"), "the list stays open");
            assert!(
                !owns_keyboard(&rig.screen.ctx),
                "keys move the camera again"
            );
        }
    }

    #[test]
    fn clicking_away_keeps_what_was_typed() {
        let mut rig = Rig::new();
        rig.click("1 mm");
        let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
        rig.with(|screen, ui| screen.click_at(own, ui));
        rig.type_in("7");
        rig.with(|screen, ui| screen.click_at(egui::pos2(300.0, 200.0), ui));
        assert_eq!(rig.tools.snap.step, Step::Own(7.0));
        assert!(!rig.screen.shows("Your own"));
        assert!(
            !owns_keyboard(&rig.screen.ctx),
            "keys move the camera again"
        );
    }

    #[test]
    fn an_open_list_keeps_the_pointer_from_the_viewport() {
        let mut rig = Rig::new();
        rig.click("Front plane");
        let row = rig.screen.find("Side", 0);
        assert!(owns_pointer(&rig.screen.ctx, row));
    }

    #[test]
    fn planes_are_marked_with_the_colours_of_their_sheets() {
        let mut rig = Rig::new();
        rig.click("Front plane");
        // New panels and lists fade in.
        for _ in 0..5 {
            rig.with(|screen, ui| screen.settle(ui));
        }
        for (words, plane) in [
            ("Front plane", WorkPlane::XZ),
            ("Floor", WorkPlane::XY),
            ("Front", WorkPlane::XZ),
            ("Side", WorkPlane::YZ),
        ] {
            let (_, text) = rig
                .screen
                .words
                .iter()
                .find(|(shown, _)| shown == words)
                .unwrap();
            let beside = rig.screen.circles.iter().find(|dot| {
                let gap = text.left() - dot.center.x - dot.radius;
                (1.0..12.0).contains(&gap) && (dot.center.y - text.center().y).abs() < 3.0
            });
            let color = beside.map(|dot| dot.fill);
            assert_eq!(color, Some(to_color(plane.normal().color())), "{words}");
        }
    }

    #[test]
    fn the_toolbar_fits_every_window() {
        for width in [640.0, ONE_ROW_WIDTH - 1.0, ONE_ROW_WIDTH, 1280.0] {
            let mut rig = Rig::in_unit(LengthUnit::Metre);
            rig.tools.snap.step = Step::Own(1234.567);
            rig.screen.size = vec2(width, 400.0);
            rig.with(|screen, ui| screen.settle(ui));
            let area = rig.screen.area(toolbar_id());
            assert!(area.left() >= MARGIN, "{width}: {area:?}");
            assert!((area.center().x - width / 2.0).abs() < 1.0);
            let is_one_row = area.height() < 50.0;
            assert_eq!(is_one_row, width >= ONE_ROW_WIDTH, "{width}: {area:?}");
        }
    }

    /// Whether sizes are shown after some key presses, starting from when they are.
    fn shown_after(events: Vec<Event>, while_typing: bool) -> bool {
        let mut screen = Screen::new(vec2(1280.0, 800.0));
        let (mut tools, mut text) = (Tools::default(), String::new());
        for events in [vec![], vec![], events] {
            screen.frame(events, &mut |ctx| {
                show(ctx, &mut tools, WorkPlane::XY, LengthUnit::Millimetre);
                if while_typing {
                    egui::Window::new("Rename").show(ctx, |ui| {
                        ui.text_edit_singleline(&mut text).request_focus();
                    });
                }
            });
        }
        tools.show_sizes
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        key_event(key, true, modifiers)
    }

    #[test]
    fn m_switches_sizes_once_for_each_press() {
        let press = press(Key::M, Modifiers::NONE);
        let release = key_event(Key::M, false, Modifiers::NONE);
        let held = vec![press.clone(), press.clone(), press.clone()];
        let twice = vec![press.clone(), release, press.clone()];
        assert!(!shown_after(vec![press], false));
        assert!(!shown_after(held, false));
        assert!(shown_after(twice, false));
    }

    #[test]
    fn other_uses_of_the_keyboard_leave_sizes_alone() {
        assert!(shown_after(vec![], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::CTRL)], false));
        assert!(shown_after(vec![press(Key::G, Modifiers::NONE)], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::NONE)], true));
    }
}
