//! The strip above the toolbar while a mirror image is being made of a body.

use egui::{Button, Id, Rect, RichText, Ui};

use super::blue_tick;
use super::move_strip::takes_typing;
use super::repeat_strip::{Value, length, tell_fit};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use crate::repeating::Fit;
use crate::units::LengthUnit;

fn strip_id() -> Id {
    Id::unique("mirror strip")
}

/// A mirror image as it is going to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// What the body is called.
    pub body: String,
    /// Whether the image is to be a new body, or else what this one turns into.
    pub makes_copy: bool,
    pub between: Value,
    pub overall: Value,
    pub fit: Fit,
    pub objection: Option<&'static str>,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub makes_copy: Option<bool>,
    pub between: Option<f64>,
    pub overall: Option<f64>,
    pub is_done: bool,
    pub is_cancelled: bool,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered. `enter`
/// says to start with typing the space between the two.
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
    ui.strong(format!("Mirror {}", shown.body));
    ui.add_space(PART_GAP);
    if shown.makes_copy {
        ui.label("Makes 1 more");
        ui.add_space(PART_GAP);
        tell_fit(ui, shown.fit);
        ui.label(RichText::new("Drag the mirror or the copy").weak());
    } else {
        ui.label("Flips it over where it is");
    }
}

fn fill_in(
    ui: &mut Ui,
    numbers: &mut Numbers,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> Entered {
    let mut entered = Entered::default();
    let is_to_type = shown.makes_copy && takes_typing(ui, enter);
    let mut makes_copy = shown.makes_copy;
    let tick = blue_tick(ui, &mut makes_copy, "Make a copy");
    let tick = tick.on_hover_text("Without this the object itself is flipped over.");
    entered.makes_copy = tick.changed().then_some(makes_copy);

    ui.add_space(PART_GAP);
    let lengths = ui.add_enabled_ui(shown.makes_copy, |ui| {
        let hint = "The space between the object and its copy. The mirror stands halfway, and the \
                    overall size follows from it.";
        let between;
        (between, entered.between) = length(ui, ("Between", hint), shown.between, unit, is_to_type);
        ui.add_space(PART_GAP);
        let hint = "From the outside of the object to the outside of its copy. The space between \
                    follows from it.";
        let overall;
        (overall, entered.overall) = length(ui, ("Overall", hint), shown.overall, unit, false);
        [between, overall]
    });
    let boxes = lengths.inner;
    // Tab goes to the first of them, which must not be one that nothing can be typed in.
    for number in boxes.iter().filter(|_| shown.makes_copy) {
        numbers.push(number);
    }

    ui.add_space(PART_GAP);
    entered.is_done = strip::keep(ui, shown.objection.is_none(), &boxes.each_ref());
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

    struct Rig {
        screen: Screen,
        shown: Shown,
        enter: bool,
        space: Rect,
        entered: Vec<Entered>,
    }

    impl Rig {
        fn new() -> Self {
            let value = |length| Value {
                length,
                limits: (-18.0, 100_000.0),
            };
            let mut rig = Self {
                screen: Screen::new(SMALLEST_WINDOW),
                shown: Shown {
                    body: "A side panel with a long name".into(),
                    makes_copy: true,
                    between: value(12_345.67),
                    overall: value(12_381.67),
                    fit: Fit::Overlapping,
                    objection: None,
                },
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
                shown.makes_copy = entered.makes_copy.unwrap_or(shown.makes_copy);
                shown.between.length = entered.between.unwrap_or(shown.between.length);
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
    fn typing_starts_with_the_space_between_and_goes_on_to_the_overall_size() {
        let mut rig = Rig::new();
        rig.type_in("564");
        assert_eq!(rig.shown.between.length, 564.0, "at once");
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        rig.type_in("600");
        assert_eq!(rig.shown.overall.length, 600.0);
        assert!(!rig.entered.iter().any(|entered| entered.is_done));
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        let done = rig.entered.iter().filter(|entered| entered.is_done);
        assert_eq!(done.count(), 1);
    }

    #[test]
    fn it_fits_the_smallest_window_and_every_button_does_its_own() {
        let mut rig = Rig::new();
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in ["Mirror A side panel with a long name", "They may overlap"] {
            assert!(rig.screen.shows(words), "{:?}", rig.screen.words);
        }
        let done = Entered {
            is_done: true,
            ..Entered::default()
        };
        let cancelled = Entered {
            is_cancelled: true,
            ..Entered::default()
        };
        for (words, expected) in [("Keep", done), ("Cancel", cancelled)] {
            rig.entered.clear();
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.entered, [expected], "{words}");
        }
        rig.shown.objection = Some("That would be too far away.");
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert_eq!(rig.entered, []);
    }

    #[test]
    fn without_a_copy_there_is_nothing_to_measure_between() {
        let mut rig = Rig::new();
        rig.with(|screen, ui| screen.click("Make a copy", 0, ui));
        assert_eq!(rig.entered.last().and_then(|it| it.makes_copy), Some(false));
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Flips it over where it is"));
        assert!(!rig.screen.shows("Makes 1 more"));
        rig.type_in("564");
        assert_eq!(rig.shown.between.length, 12_345.67);
        rig.entered.clear();
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert!(rig.entered[0].is_done);
        rig.with(|screen, ui| screen.click("Make a copy", 0, ui));
        assert!(rig.shown.makes_copy);
    }
}
