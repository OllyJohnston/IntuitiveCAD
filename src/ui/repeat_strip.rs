//! The strip above the toolbar while a row is being made of a body, a hole or a shape that stands out.

use egui::{Button, Id, Rect, Response, RichText, Sense, Ui, Vec2};

use super::counter::Counter;
use super::join_marks::green;
use super::move_strip::{takes_typing, type_in_next};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use super::{length_box, to_color};
use crate::repeating::{FEWEST, Fit, Repeating};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::guides::OVERHANG_COLOR;

const DOT: f32 = 8.0;
/// Between the numbers, which need most of the smallest window.
const NUMBER_PART_GAP: f32 = 6.0;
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

/// What a row is of.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Of {
    Bodies,
    /// Holes, so many of which are repeated together. Those are measured between their middles.
    Holes(u32),
    /// The same for shapes that stand out.
    Shapes(u32),
}

impl Of {
    fn together(self) -> u32 {
        match self {
            Self::Bodies => 1,
            Self::Holes(together) | Self::Shapes(together) => together,
        }
    }

    /// What one of them is.
    fn one(self) -> &'static str {
        match self {
            Self::Bodies => "object",
            Self::Holes(_) => "hole",
            Self::Shapes(_) => "shape",
        }
    }
}

/// A row as it is going to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub of: Of,
    /// How many belong together, if there is a choice between one and all of them.
    pub all: Option<u32>,
    /// What the body is called, or what the hole is in.
    pub name: String,
    /// What else changes with it, if anything does.
    pub also: Option<String>,
    /// How many there are in the row, counting the one that is there already.
    pub number: u32,
    pub most: u32,
    pub along: Axis,
    /// The ways that it can go.
    pub ways: Vec<Axis>,
    pub gap: Value,
    pub overall: Value,
    pub fit: Fit,
    pub objection: Option<String>,
    /// What it runs into, which does not keep it from being possible.
    pub clash: Option<String>,
    /// Whether it can be kept, as that reason may be about what was asked for before.
    pub can_keep: bool,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub takes_all: Option<bool>,
    pub number: Option<u32>,
    pub along: Option<Axis>,
    pub turns_round: bool,
    pub gap: Option<f64>,
    pub overall: Option<f64>,
    pub is_done: bool,
    pub is_cancelled: bool,
}

impl Entered {
    /// Does all of it to a row, other than having it go another way.
    pub fn lay_out(&self, row: &mut Repeating) {
        if let Some(number) = self.number {
            row.set_number(number);
        }
        if self.turns_round {
            row.turn_round();
        }
        if let Some(gap) = self.gap {
            row.set_gap(gap);
        }
        if let Some(overall) = self.overall {
            row.set_overall(overall);
        }
    }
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
    strip::show(
        ctx,
        strip_id(),
        toolbar,
        shown.objection.as_deref().or(shown.clash.as_deref()),
        |ui, numbers| {
            ui.vertical(|ui| {
                let takes_all = ui.horizontal(|ui| tell(ui, shown)).inner;
                if let Some(also) = &shown.also {
                    ui.label(also);
                }
                let row = ui.horizontal(|ui| fill_in(ui, numbers, shown, unit, enter));
                Entered {
                    takes_all,
                    ..row.inner
                }
            })
            .inner
        },
    )
}

/// Says what is being repeated, and returns whether that is to be all that belong together if that was
/// chosen just now.
fn tell(ui: &mut Ui, shown: &Shown) -> Option<bool> {
    let title = match shown.of {
        Of::Bodies => format!("Repeat {}", shown.name),
        Of::Holes(1) => format!("Repeat hole in {}", shown.name),
        Of::Holes(together) => format!("Repeat {together} holes in {}", shown.name),
        Of::Shapes(1) => format!("Repeat shape on {}", shown.name),
        Of::Shapes(together) => format!("Repeat {together} shapes on {}", shown.name),
    };
    ui.strong(title);
    ui.add_space(PART_GAP);
    let chosen = shown.all.and_then(|all| {
        let chosen = one_or_all(ui, shown.of, all);
        ui.add_space(PART_GAP);
        chosen
    });
    if shown.of.together() > 1 {
        let more = copies(shown.number) * shown.of.together();
        ui.label(format!("Makes {more} more"));
        ui.add_space(PART_GAP);
    }
    tell_fit(ui, shown.fit);
    let hint = match shown.of.together() {
        1 => "Drag the last one",
        _ => "Drag the last ones",
    };
    ui.label(RichText::new(hint).weak());
    chosen
}

/// The choice between the one that was pointed at and all that belong together with it.
fn one_or_all(ui: &mut Ui, of: Of, all: u32) -> Option<bool> {
    let is_all = of.together() > 1;
    let one = of.one();
    let mut chosen = None;
    for (takes_all, name, hint) in [
        (
            false,
            "Just this one".to_owned(),
            format!("Only the {one} that you clicked."),
        ),
        (
            true,
            format!("All {all}"),
            format!("The whole row that this {one} is one of."),
        ),
    ] {
        let button = ui.add(Button::selectable(is_all == takes_all, name));
        if button.on_hover_text(hint).clicked() && is_all != takes_all {
            chosen = Some(takes_all);
        }
    }
    chosen
}

/// How many are new in a row of so many, of which one is there already.
fn copies(number: u32) -> u32 {
    number - 1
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
    let name = ui.label("Copies");
    let one = shown.of.one();
    let counter = Counter {
        shown: copies(shown.number),
        fewest: copies(FEWEST),
        most: copies(shown.most),
        why_no_fewer: "There is at least one copy",
        purpose: match shown.of.together() {
            1 => "How many more to make, besides the one that is there",
            _ => "How many more times to make all of these",
        },
        is_to_type,
        is_live: true,
    };
    let (number, changed) = ui.scope(|ui| counter.show(ui)).inner;
    entered.number = changed.map(|copies| copies + 1);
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
        let button = ui.add_enabled(shown.ways.contains(&axis), button);
        let button = button.on_disabled_hover_text(format!("The {one} goes that way itself"));
        if button.on_hover_text(hint).clicked() {
            entered.along = Some(axis);
        }
    }
    let flip = ui.button("Reverse");
    let flip = flip.on_hover_text("Go the opposite way from what is there already");
    entered.turns_round = flip.clicked();

    ui.add_space(NUMBER_PART_GAP);
    let [between, from_end_to_end] = if shown.of == Of::Bodies {
        [
            (
                "Gap",
                "The space between one and the next. The overall size follows from it.".to_owned(),
            ),
            (
                "Overall",
                "From the outside of the first to the outside of the last. The gap follows from it."
                    .to_owned(),
            ),
        ]
    } else {
        [
            (
                "Spacing",
                format!(
                    "From the middle of one {one} to the middle of the next. The overall length \
                     follows from it."
                ),
            ),
            (
                "Overall",
                format!(
                    "From the middle of the first {one} to the middle of the last. The spacing \
                     follows from it."
                ),
            ),
        ]
    };
    let gap;
    (gap, entered.gap) = length(ui, (between.0, &between.1), shown.gap, unit, false);
    numbers.push(&gap);
    ui.add_space(NUMBER_PART_GAP);
    let overall;
    (overall, entered.overall) = length(
        ui,
        (from_end_to_end.0, &from_end_to_end.1),
        shown.overall,
        unit,
        false,
    );
    numbers.push(&overall);

    ui.add_space(NUMBER_PART_GAP);
    let boxes = [&number, &gap, &overall];
    entered.is_done = strip::keep(ui, shown.can_keep, &boxes);
    let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
    entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
    entered
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};

    use super::*;
    use crate::ui::SMALLEST_WINDOW;

    const CLASH: &str = "Overlaps A slat with a long name, another part of A side with a long name \
        and 12 others. You can still keep it.";
    use crate::ui::test_support::Screen;

    fn shown() -> Shown {
        Shown {
            of: Of::Bodies,
            all: None,
            name: "A slat with a long name".into(),
            also: None,
            number: 3,
            most: 100,
            along: Axis::X,
            ways: Axis::ALL.to_vec(),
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
            clash: None,
            can_keep: true,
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
        assert_eq!(
            rig.shown.number, 13,
            "at once, besides the one that is there"
        );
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
    fn one_copy_is_the_fewest_and_a_nought_changes_nothing_until_it_is_all_there_is() {
        let mut rig = Rig::new();
        rig.type_in("1");
        assert_eq!(rig.shown.number, 2, "the one that is there and one copy");
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.with(|screen, ui| screen.click("−", 0, ui));
        assert_eq!(rig.entered, []);
        let mut rig = Rig::new();
        rig.type_in("0");
        assert_eq!(rig.shown.number, 3, "there may be more to come");
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(rig.shown.number, FEWEST);
    }

    #[test]
    fn it_fits_the_smallest_window_and_every_button_does_its_own() {
        let mut rig = Rig::new();
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in ["Repeat A slat with a long name", "Copies"] {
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
        rig.shown.objection = Some("That row would be too long.".into());
        rig.shown.can_keep = false;
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert_eq!(rig.entered, []);
    }

    #[test]
    fn a_row_of_holes_is_measured_between_middles_and_cannot_go_along_the_hole() {
        let mut rig = Rig::new();
        (rig.shown.of, rig.shown.all) = (Of::Holes(4), Some(4));
        rig.shown.also =
            Some("Changes A side with a long name as well, and A dowel stays in the first".into());
        rig.shown.ways = vec![Axis::X, Axis::Y];
        rig.shown.clash = Some(CLASH.into());
        rig.with(|screen, ui| screen.settle(ui));
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in [
            CLASH,
            "Repeat 4 holes in A slat with a long name",
            "Makes 8 more",
            "Changes A side with a long name as well, and A dowel stays in the first",
            "Spacing",
        ] {
            assert!(rig.screen.shows(words), "{:?}", rig.screen.words);
        }
        assert!(!rig.screen.shows("Gap"));
        rig.with(|screen, ui| screen.click("Z", 0, ui));
        rig.with(|screen, ui| screen.click("All 4", 0, ui));
        assert_eq!(rig.entered, []);
        rig.with(|screen, ui| screen.click("Just this one", 0, ui));
        let one = Entered {
            takes_all: Some(false),
            ..Entered::default()
        };
        assert_eq!(rig.entered, [one]);
        rig.shown.of = Of::Holes(1);
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Repeat hole in A slat with a long name"));
        rig.with(|screen, ui| screen.click("All 4", 0, ui));
        assert_eq!(rig.entered[1].takes_all, Some(true));
    }
}
