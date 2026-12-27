//! The strip above the toolbar while a row is being made of a body.

use egui::{Button, Id, Rect, Response, RichText, Sense, Ui, Vec2};

use super::counter::Counter;
use super::join_marks::green;
use super::move_strip::{takes_typing, type_in_next};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use super::{length_box, to_color};
use crate::repeating::{FEWEST, Fit, MOST};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::guides::OVERHANG_COLOR;

const DOT: f32 = 8.0;
/// Between the numbers, which need most of the smallest window.
const NUMBER_PART_GAP: f32 = 8.0;
const AXIS_BUTTON: Vec2 = Vec2::new(26.0, 22.0);

fn strip_id() -> Id {
    Id::unique("repeat strip")
}

/// A length with the least and the most that it can be, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub length: f64,
    pub limits: (f64, f64),
}

/// A row as it is going to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// What the body is called.
    pub body: String,
    /// How many there are in the row, counting that one.
    pub number: u32,
    pub along: Axis,
    pub gap: Value,
    pub overall: Value,
    pub fit: Fit,
    pub objection: Option<&'static str>,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub number: Option<u32>,
    pub along: Option<Axis>,
    pub turns_round: bool,
    pub gap: Option<f64>,
    pub overall: Option<f64>,
    pub is_done: bool,
    pub is_cancelled: bool,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered. `enter`
/// says to start with typing the number.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> (Rect, Entered) {
    strip::show(ctx, strip_id(), toolbar, shown.objection, |ui, numbers| {
        ui.vertical(|ui| {
            ui.horizontal(|ui| tell(ui, shown));
            let row = ui.horizontal(|ui| fill_in(ui, numbers, shown, unit, enter));
            row.inner
        })
        .inner
    })
}

fn tell(ui: &mut Ui, shown: &Shown) {
    ui.strong(format!("Repeat {}", shown.body));
    ui.add_space(PART_GAP);
    ui.label(format!("Makes {} more", shown.number - 1));
    ui.add_space(PART_GAP);
    tell_fit(ui, shown.fit);
    ui.label(RichText::new("Drag the last one").weak());
}

/// Says so if one is up against the next, or in its way.
pub(super) fn tell_fit(ui: &mut Ui, fit: Fit) {
    let fit = match fit {
        Fit::Apart => None,
        Fit::Closed => Some((green(), "No gap")),
        Fit::Overlapping => Some((to_color(OVERHANG_COLOR), "They may overlap")),
    };
    if let Some((color, words)) = fit {
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::hover());
        ui.painter().circle_filled(dot.center(), DOT / 2.0, color);
        ui.colored_label(color, words);
        ui.add_space(PART_GAP);
    }
}

/// Shows a length by its name, and returns what was typed for it. `is_to_type` says to start with that.
pub(super) fn length(
    ui: &mut Ui,
    (name, hint): (&str, &str),
    value: Value,
    unit: LengthUnit,
    is_to_type: bool,
) -> (Response, Option<f64>) {
    let name = ui.label(name).on_hover_text(hint);
    if is_to_type {
        type_in_next(ui);
    }
    let (number, typed) = length_box::live(ui, value.length, value.limits, unit);
    (number.labelled_by(name.id).on_hover_text(hint), typed)
}

fn fill_in(
    ui: &mut Ui,
    numbers: &mut Numbers,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> Entered {
    let mut entered = Entered::default();
    let is_to_type = takes_typing(ui, enter);
    let name = ui.label("Number");
    let counter = Counter {
        shown: shown.number,
        fewest: FEWEST,
        most: MOST,
        why_no_fewer: "It takes two to make a row",
        purpose: "How many there will be in all, with the one that is there already",
        is_to_type,
        is_live: true,
    };
    let (number, changed) = ui.scope(|ui| counter.show(ui)).inner;
    entered.number = changed;
    let number = number.labelled_by(name.id);
    numbers.push(&number);

    ui.add_space(NUMBER_PART_GAP);
    ui.label("Along");
    for axis in Axis::ALL {
        let button = Button::selectable(shown.along == axis, axis.name()).min_size(AXIS_BUTTON);
        let hint = match axis {
            Axis::Z => "Go upwards along Z".to_owned(),
            axis => format!("Go along {}", axis.name()),
        };
        if ui.add(button).on_hover_text(hint).clicked() {
            entered.along = Some(axis);
        }
    }
    let flip = ui.button("Reverse");
    let flip = flip.on_hover_text("Go the opposite way from the object that is there already");
    entered.turns_round = flip.clicked();

    ui.add_space(NUMBER_PART_GAP);
    let hint = "The space between one and the next. The overall size follows from it.";
    let gap;
    (gap, entered.gap) = length(ui, ("Gap", hint), shown.gap, unit, false);
    numbers.push(&gap);
    ui.add_space(NUMBER_PART_GAP);
    let hint = "From the outside of the first to the outside of the last. The gap follows from it.";
    let overall;
    (overall, entered.overall) = length(ui, ("Overall", hint), shown.overall, unit, false);
    numbers.push(&overall);

    ui.add_space(NUMBER_PART_GAP);
    let boxes = [&number, &gap, &overall];
    entered.is_done = strip::keep(ui, shown.objection.is_none(), &boxes);
    let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
    entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
    entered
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};

    use super::*;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;

    fn shown() -> Shown {
        Shown {
            body: "A slat with a long name".into(),
            number: 3,
            along: Axis::X,
            gap: Value {
                length: 1234.56,
                limits: (-50.0, 10_000.0),
            },
            overall: Value {
                length: 12_345.67,
                limits: (60.0, 100_000.0),
            },
            fit: Fit::Overlapping,
            objection: None,
        }
    }

    struct Rig {
        screen: Screen,
        shown: Shown,
        enter: bool,
        space: Rect,
        entered: Vec<Entered>,
    }

    impl Rig {
        fn new() -> Self {
            let mut rig = Self {
                screen: Screen::new(SMALLEST_WINDOW),
                shown: shown(),
                enter: true,
                space: Rect::ZERO,
                entered: Vec::new(),
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            let Self {
                screen,
                shown,
                enter,
                space,
                entered: all,
            } = self;
            act(screen, &mut |ctx| {
                let foot = ctx.content_rect().bottom();
                let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
                let entered;
                (*space, entered) = show(ctx, bar, shown, LengthUnit::Millimetre, enter);
                shown.number = entered.number.unwrap_or(shown.number).max(FEWEST);
                shown.gap.length = entered.gap.unwrap_or(shown.gap.length);
                shown.overall.length = entered.overall.unwrap_or(shown.overall.length);
                if entered != Entered::default() {
                    all.push(entered);
                }
            });
        }

        fn type_in(&mut self, text: &str) {
            let event = Event::Text(text.into());
            self.with(|screen, ui| screen.frame(vec![event], ui));
        }
    }

    #[test]
    fn typing_starts_with_the_number_and_goes_on_to_the_lengths() {
        let mut rig = Rig::new();
        rig.type_in("12");
        assert_eq!(rig.shown.number, 12, "at once");
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        // The buttons are between them, but only for those who want them.
        for _ in 0..12 {
            let typed = rig.shown.gap.length;
            rig.type_in("-5");
            if rig.shown.gap.length != typed {
                break;
            }
            rig.with(|screen, ui| screen.press(Key::Tab, ui));
        }
        assert_eq!(rig.shown.gap.length, -5.0);
        assert_eq!(rig.entered.iter().filter(|it| it.is_done).count(), 0);
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(rig.entered.iter().filter(|it| it.is_done).count(), 1);
    }

    #[test]
    fn it_fits_the_smallest_window_and_every_button_does_its_own() {
        let mut rig = Rig::new();
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in ["Repeat A slat with a long name", "Makes 2 more"] {
            assert!(rig.screen.shows(words), "{:?}", rig.screen.words);
        }
        for (words, expected) in [
            (
                "+",
                Entered {
                    number: Some(4),
                    ..Entered::default()
                },
            ),
            (
                "−",
                Entered {
                    number: Some(3),
                    ..Entered::default()
                },
            ),
            (
                "Y",
                Entered {
                    along: Some(Axis::Y),
                    ..Entered::default()
                },
            ),
            (
                "Reverse",
                Entered {
                    turns_round: true,
                    ..Entered::default()
                },
            ),
            (
                "Keep",
                Entered {
                    is_done: true,
                    ..Entered::default()
                },
            ),
            (
                "Cancel",
                Entered {
                    is_cancelled: true,
                    ..Entered::default()
                },
            ),
        ] {
            rig.entered.clear();
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.entered, [expected], "{words}");
        }
        rig.shown.objection = Some("That row would be too long.");
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert_eq!(rig.entered, []);
    }
}
