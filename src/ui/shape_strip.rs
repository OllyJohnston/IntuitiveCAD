//! The strip above the toolbar with the sizes of the shape being added.

use egui::{Align2, Area, Frame, Id, Key, Modifiers, Rect, Ui, Vec2};

use super::{BACKDROP, PANEL_GAP, length_box, to_color};
use crate::shape_maker::{SIZE_LIMITS, ShapeKind, Sizes};
use crate::units::LengthUnit;
use crate::viewport::axes::WorkPlane;
use crate::viewport::guides::OVERHANG_COLOR;

const PADDING: i8 = 8;
/// Between a number and its name, and between one number and the next.
const NAME_GAP: f32 = 6.0;
const NUMBER_GAP: f32 = 12.0;
const NUMBER_SIZE: Vec2 = Vec2::new(72.0, 22.0);

pub fn strip_id() -> Id {
    Id::unique("shape strip")
}

/// What the strip remembers from one frame to the next.
#[derive(Clone, Copy, Debug, Default)]
struct Focus {
    /// The first number.
    first: Option<Id>,
    /// Whether any of the numbers was being edited.
    is_inside: bool,
}

/// Draws the strip above `toolbar`, applies any changes to the sizes, and returns the space it
/// takes up. `failure` says why the last shape could not be made.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    kind: ShapeKind,
    sizes: &mut Sizes,
    plane: WorkPlane,
    unit: LengthUnit,
    failure: Option<&str>,
) -> Rect {
    let rise = ctx.content_rect().bottom() - toolbar.top() + PANEL_GAP;
    let area = Area::new(strip_id()).anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -rise));
    let shown = area.show(ctx, |ui| {
        let frame = Frame::new().fill(BACKDROP).corner_radius(8);
        frame.inner_margin(PADDING).show(ui, |ui| {
            if let Some(reason) = failure {
                ui.colored_label(to_color(OVERHANG_COLOR), reason);
            }
            ui.horizontal(|ui| numbers(ui, kind, sizes, plane, unit));
        });
    });
    shown.response.rect
}

fn numbers(ui: &mut Ui, kind: ShapeKind, sizes: &mut Sizes, plane: WorkPlane, unit: LengthUnit) {
    let memory = strip_id();
    let before: Focus = ui.data(|data| data.get_temp(memory).unwrap_or_default());
    let is_tab = ui.input(|input| {
        input.key_pressed(Key::Tab) && input.modifiers.matches_exact(Modifiers::NONE)
    });
    if let Some(first) = before.first.filter(|_| is_tab && !before.is_inside) {
        // Rather than whichever button comes first in the window.
        ui.memory_mut(|memory| {
            memory.move_focus(egui::FocusDirection::None);
            memory.request_focus(first);
        });
    }

    length_box::outline_boxes(ui);
    ui.spacing_mut().interact_size = NUMBER_SIZE;
    ui.spacing_mut().item_spacing.x = NAME_GAP;
    let mut focus = Focus::default();
    let mut number = |ui: &mut Ui, name: &str, length: &mut f64| {
        if focus.first.is_some() {
            ui.add_space(NUMBER_GAP - NAME_GAP);
        }
        let name = ui.label(name);
        let (number, entered) = length_box::live(ui, *length, SIZE_LIMITS, unit);
        let number = number.labelled_by(name.id);
        *length = entered.unwrap_or(*length);
        focus.first.get_or_insert(number.id);
        focus.is_inside |= number.has_focus();
    };
    match kind {
        ShapeKind::Box => {
            number(ui, "Width", &mut sizes.sides.x);
            number(ui, "Depth", &mut sizes.sides.y);
            number(ui, "Height", &mut sizes.sides.z);
        }
        ShapeKind::Cylinder => {
            number(ui, "Diameter", &mut sizes.diameter);
            // Lying down, it is no longer how high it is.
            let name = if plane == WorkPlane::XY {
                "Height"
            } else {
                "Length"
            };
            number(ui, name, &mut sizes.length);
        }
    }
    ui.data_mut(|data| data.insert_temp(memory, focus));
}

#[cfg(test)]
mod tests {
    use egui::{Event, pos2, vec2};
    use glam::DVec3;

    use super::*;
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::toolbar::{self, Tools};

    struct Rig {
        screen: Screen,
        tools: Tools,
        sizes: Sizes,
        plane: WorkPlane,
        unit: LengthUnit,
        failure: Option<&'static str>,
        /// Where the toolbar and the strip are.
        places: [Rect; 2],
    }

    impl Rig {
        fn new(kind: ShapeKind) -> Self {
            Self::with_window(kind, vec2(1280.0, 800.0))
        }

        fn with_window(kind: ShapeKind, size: Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                tools: Tools {
                    shape: Some(kind),
                    ..Default::default()
                },
                sizes: Sizes {
                    sides: DVec3::new(40.0, 50.0, 30.0),
                    diameter: 24.0,
                    length: 60.0,
                },
                plane: WorkPlane::XY,
                unit: LengthUnit::Millimetre,
                failure: None,
                places: [Rect::ZERO; 2],
            };
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let bar = toolbar::show(ctx, &mut self.tools, self.plane, self.unit);
                let Some(kind) = self.tools.shape else {
                    return;
                };
                let (sizes, plane, unit) = (&mut self.sizes, self.plane, self.unit);
                let strip = show(ctx, bar, kind, sizes, plane, unit, self.failure);
                self.places = [bar, strip];
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        fn type_in(&mut self, text: &str) {
            self.with(|screen, ui| screen.type_in(text, ui));
        }
    }

    #[test]
    fn tab_goes_from_one_size_to_the_next_and_typing_replaces_each() {
        let mut rig = Rig::new(ShapeKind::Box);
        for size in ["80", "12.5", "7"] {
            rig.press(Key::Tab);
            rig.type_in(size);
        }
        assert_eq!(rig.sizes.sides, DVec3::new(80.0, 12.5, 7.0));

        let mut rig = Rig::new(ShapeKind::Cylinder);
        for size in ["30", "90"] {
            rig.press(Key::Tab);
            rig.type_in(size);
        }
        assert_eq!([rig.sizes.diameter, rig.sizes.length], [30.0, 90.0]);
    }

    #[test]
    fn sizes_take_effect_as_they_are_typed_but_never_become_nothing() {
        let mut rig = Rig::new(ShapeKind::Box);
        rig.press(Key::Tab);
        for (letter, expected) in [("0", 40.0), (".", 40.0), ("5", 0.5), ("5", 0.55)] {
            rig.type_in(letter);
            assert_eq!(rig.sizes.sides.x, expected);
        }
        rig.press(Key::Enter);
        rig.settle();
        assert!(rig.screen.shows("0.55"));
        assert_eq!(rig.sizes.sides, DVec3::new(0.55, 50.0, 30.0));
    }

    #[test]
    fn looking_at_the_sizes_changes_nothing() {
        for unit in LengthUnit::ALL {
            let mut rig = Rig::new(ShapeKind::Box);
            rig.sizes.sides = DVec3::new(1.0 / 3.0, 25.4, 77_777.777_7);
            let before = rig.sizes;
            rig.unit = unit;
            rig.settle();
            for _ in 0..4 {
                rig.press(Key::Tab);
                rig.settle();
            }
            assert_eq!(rig.sizes, before, "{unit:?}");
        }
    }

    #[test]
    fn letters_that_choose_tools_do_nothing_while_typing() {
        let mut rig = Rig::new(ShapeKind::Box);
        rig.press(Key::Tab);
        rig.settle();
        rig.press(Key::C);
        assert_eq!(rig.tools.shape, Some(ShapeKind::Box));
        rig.press(Key::Enter);
        rig.settle();
        rig.press(Key::C);
        assert_eq!(rig.tools.shape, Some(ShapeKind::Cylinder));
    }

    #[test]
    fn sizes_are_named_for_the_shape_and_shown_in_the_unit_chosen() {
        let mut rig = Rig::new(ShapeKind::Box);
        for words in ["Width", "Depth", "Height", "40", "50", "30", " mm"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        rig.unit = LengthUnit::Inch;
        rig.settle();
        assert!(rig.screen.shows("1.5748") && rig.screen.shows(" in"));

        let mut rig = Rig::new(ShapeKind::Cylinder);
        for words in ["Diameter", "Height", "24", "60"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        rig.plane = WorkPlane::XZ;
        rig.settle();
        assert!(rig.screen.shows("Length") && !rig.screen.shows("Height"));
    }

    #[test]
    fn the_strip_sits_just_above_the_toolbar_even_in_the_smallest_window() {
        for size in [vec2(640.0, 400.0), vec2(1280.0, 800.0)] {
            let mut rig = Rig::with_window(ShapeKind::Box, size);
            rig.failure = Some("That is too small to make.");
            rig.settle();
            let [bar, strip] = rig.places;
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            assert!(window.contains_rect(strip) && window.contains_rect(bar));
            assert!((bar.top() - strip.bottom() - PANEL_GAP).abs() < 1.0);
            assert!((strip.center().x - bar.center().x).abs() < 1.0);
            assert!(rig.screen.shows("That is too small to make."));
        }
    }

    #[test]
    fn numbers_are_in_the_middle_of_their_boxes() {
        let rig = Rig::new(ShapeKind::Box);
        for words in ["40", "50", "30"] {
            let (text, around) = rig.screen.box_around(words);
            assert!(around.height() < 30.0, "no box of its own: {around}");
            let shift = (text.center().y - around.center().y).abs();
            assert!(shift < 1.5, "{words} is off by {shift}");
        }
    }

    #[test]
    fn tab_with_shift_or_from_the_last_size_is_left_alone() {
        let mut rig = Rig::new(ShapeKind::Box);
        for _ in 0..4 {
            rig.press(Key::Tab);
        }
        rig.settle();
        rig.type_in("9");
        assert_eq!(rig.sizes.sides, DVec3::new(40.0, 50.0, 30.0));
        let events: Vec<Event> = vec![key_event(Key::Tab, true, Modifiers::SHIFT)];
        rig.with(|screen, ui| screen.frame(events, ui));
    }
}
