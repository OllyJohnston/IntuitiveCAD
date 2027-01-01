//! The strip above the toolbar while an object is being hollowed out.

use egui::{Button, Id, Rect, Response, Ui, UiBuilder};

use super::length_box;
use super::move_strip::{takes_typing, type_in_next};
use super::strip::{self, BUTTON, PART_GAP};
use crate::hollowing::Note;
use crate::shape_maker::SIZE_LIMITS;
use crate::units::LengthUnit;
use crate::viewport::hollowing::{Inside, THINNEST};

/// How wide the window has to be for everything about the longest sizes to go on one line.
const WIDE: f32 = 1000.0;
const NO_SIDE: &str = "There is no single side straight across from the open one.";

fn strip_id() -> Id {
    Id::unique("hollow strip")
}

/// An object as it is going to be. Lengths are in millimetres.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    pub walls: f64,
    pub bottom: f64,
    /// What the side across from the first open one is called, such as the bottom.
    pub bottom_name: &'static str,
    pub state: Bottom,
    pub inside: Option<Inside>,
    pub note: Option<Note>,
    pub refused: Option<String>,
}

/// What there is to do about the side across from the first open one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bottom {
    Closed,
    Open,
    /// It is not known yet whether there is any.
    Unsure,
    /// There is none, or more than one.
    Missing,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub walls: Option<f64>,
    pub bottom: Option<f64>,
    pub toggles_bottom: bool,
    pub is_done: bool,
    pub is_cancelled: bool,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered. `enter`
/// says to start with typing how thick the walls are.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> (Rect, Entered) {
    let failure = shown.refused.as_deref();
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let mut entered = Entered::default();
        if let Some(note) = shown.note {
            ui.label(note.words(unit));
        }
        let inside = shown.inside.map(|inside| told(inside, unit));
        let is_wide = ui.ctx().content_rect().width() > WIDE;
        if let Some(inside) = inside.as_ref().filter(|_| !is_wide) {
            ui.label(inside);
        }
        // With an id of its own, nothing that comes or goes ends what is being typed.
        let row = UiBuilder::new().scope_id(strip_id().with("row"));
        ui.scope_builder(row, |ui| {
            ui.horizontal(|ui| {
                ui.strong("Hollow out");
                ui.add_space(PART_GAP);
                let hint = "How thick the walls are. The arrow on the rim does that too.";
                let walls;
                (walls, entered.walls) = thickness(ui, ("Walls", hint), shown.walls, unit, enter);
                numbers.push(&walls);
                ui.add_space(PART_GAP);
                let bottom;
                (bottom, entered.bottom) = across(ui, shown, unit);
                if let Some(bottom) = &bottom {
                    numbers.push(bottom);
                }
                ui.add_space(PART_GAP);
                let own = UiBuilder::new().scope_id(strip_id().with("open"));
                let open = ui.scope_builder(own, |ui| open_across(ui, shown));
                entered.toggles_bottom = open.inner;
                if let Some(inside) = inside.as_ref().filter(|_| is_wide) {
                    ui.add_space(PART_GAP);
                    ui.label(inside);
                }
                ui.add_space(PART_GAP);
                let boxes: Vec<_> = [Some(&walls), bottom.as_ref()]
                    .into_iter()
                    .flatten()
                    .collect();
                let blue = ui.visuals().selection.bg_fill;
                let keep = Button::new("Keep").min_size(BUTTON).fill(blue);
                let hint = "Enter keeps it, and Escape puts it back.";
                entered.is_done = strip::finish(ui, keep, hint, shown.refused.is_none(), &boxes);
                let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
                entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
            });
        });
        entered
    })
}

fn thickness(
    ui: &mut Ui,
    (name, hint): (&str, &str),
    shown: f64,
    unit: LengthUnit,
    enter: &mut bool,
) -> (Response, Option<f64>) {
    let name = ui.label(name).on_hover_text(hint);
    if takes_typing(ui, enter) {
        type_in_next(ui);
    }
    let limits = (THINNEST, SIZE_LIMITS.1);
    let (number, typed) = length_box::live_from(ui, shown, limits, unit);
    (number.labelled_by(name.id).on_hover_text(hint), typed)
}

/// How thick the side across from the first open one is, if it is there.
fn across(ui: &mut Ui, shown: &Shown, unit: LengthUnit) -> (Option<Response>, Option<f64>) {
    let name = shown.bottom_name;
    let words = match shown.state {
        Bottom::Closed | Bottom::Unsure => {
            let hint = "How thick that side is. It goes with the walls until you change it.";
            let (number, typed) = thickness(ui, (name, hint), shown.bottom, unit, &mut false);
            return (Some(number), typed);
        }
        Bottom::Open => "Open",
        Bottom::Missing => "None",
    };
    ui.add_enabled_ui(false, |ui| {
        ui.label(name);
        let gone = ui.add(Button::new(words).min_size(ui.spacing().interact_size));
        if shown.state == Bottom::Missing {
            gone.on_disabled_hover_text(NO_SIDE);
        }
    });
    (None, None)
}

/// Draws the button that opens that side or closes it, and returns whether to do so.
fn open_across(ui: &mut Ui, shown: &Shown) -> bool {
    let name = format!("Open {}", shown.bottom_name.to_lowercase());
    let is_open = shown.state == Bottom::Open;
    let is_possible = matches!(shown.state, Bottom::Open | Bottom::Closed);
    let button = Button::selectable(is_open, name).frame_when_inactive(true);
    let button = ui.add_enabled(is_possible, button.min_size(BUTTON));
    let button = button.on_hover_text("Open at both ends, like a sleeve. Click again to close it.");
    let button = match shown.state {
        Bottom::Missing => button.on_disabled_hover_text(NO_SIDE),
        _ => button,
    };
    button.clicked()
}

fn told(inside: Inside, unit: LengthUnit) -> String {
    let mut sizes = inside.to_array();
    sizes.sort_by(|a, b| b.total_cmp(a));
    let sizes = sizes.map(|size| unit.figure(size)).join(" × ");
    format!("Inside {sizes} {}", unit.symbol())
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};
    use glam::DVec3;

    use super::*;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;

    const UNIT: LengthUnit = LengthUnit::Millimetre;

    fn shown() -> Shown {
        Shown {
            walls: 12.0,
            bottom: 6.0,
            bottom_name: "Bottom",
            state: Bottom::Closed,
            inside: Some(DVec3::new(276.0, 376.0, 144.0)),
            note: None,
            refused: None,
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
        fn new(shown: Shown) -> Self {
            let mut rig = Self {
                screen: Screen::new(SMALLEST_WINDOW),
                shown,
                enter: true,
                space: Rect::ZERO,
                entered: Vec::new(),
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let foot = ctx.content_rect().bottom();
                let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
                let entered;
                (self.space, entered) = show(ctx, bar, &self.shown, UNIT, &mut self.enter);
                if entered != Entered::default() {
                    self.entered.push(entered);
                }
            });
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn type_in(&mut self, words: &str) {
            self.with(|screen, ui| screen.frame(vec![Event::Text(words.into())], ui));
        }
    }

    #[test]
    fn it_fits_the_smallest_window_and_starts_with_the_walls() {
        let long = Shown {
            walls: 1234.56,
            bottom: 1234.56,
            inside: Some(DVec3::splat(1234.56)),
            note: Some(Note::Thickest(1234.56)),
            ..shown()
        };
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        let space = Rig::new(long).space;
        assert!(window.contains_rect(space), "{space}");
        let mut rig = Rig::new(shown());
        for words in ["Hollow out", "Walls", "Bottom", "Open bottom"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        assert!(rig.screen.shows("Inside 376 × 276 × 144 mm"));
        rig.type_in("9");
        assert_eq!(rig.entered.last().and_then(|last| last.walls), Some(9.0));
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert!(rig.entered.iter().any(|entered| entered.is_done));
    }

    #[test]
    fn nothing_at_all_is_only_taken_for_a_thickness_once_it_is_finished() {
        let mut rig = Rig::new(shown());
        rig.type_in("0");
        assert_eq!(rig.entered, [], "there may be more to come");
        rig.type_in(".8");
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(rig.entered[0].walls, Some(0.8));
        assert!(rig.entered.iter().all(|entered| entered.walls != Some(0.0)));
        let mut rig = Rig::new(shown());
        rig.type_in("0");
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        // It has to come along with that, or else what was there before would be kept.
        assert_eq!(rig.entered[0].walls, Some(0.0));
    }

    #[test]
    fn a_side_that_is_open_has_no_thickness() {
        let mut rig = Rig::new(shown());
        rig.click("Open bottom");
        assert!(rig.entered.iter().any(|entered| entered.toggles_bottom));
        rig.shown.state = Bottom::Open;
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Open") && !rig.screen.shows("6 mm"));
        rig.entered.clear();
        rig.click("Open bottom");
        assert!(rig.entered.iter().any(|entered| entered.toggles_bottom));
        rig.shown.state = Bottom::Missing;
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.click("Open bottom");
        assert_eq!(rig.entered, []);
    }

    #[test]
    fn whatever_has_the_keyboard_keeps_it_when_the_rest_changes() {
        let mut rig = Rig::new(shown());
        rig.type_in("50");
        rig.shown.note = Some(Note::Thickest(149.5));
        rig.with(|screen, ui| screen.settle(ui));
        rig.entered.clear();
        rig.type_in("9");
        assert_eq!(rig.entered.last().and_then(|last| last.walls), Some(509.0));
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        for state in [Bottom::Open, Bottom::Closed] {
            rig.entered.clear();
            rig.with(|screen, ui| screen.press(Key::Space, ui));
            assert!(rig.entered.iter().any(|entered| entered.toggles_bottom));
            rig.shown.state = state;
            rig.shown.note = None;
            rig.with(|screen, ui| screen.settle(ui));
        }
    }

    #[test]
    fn what_is_not_possible_says_why_and_cannot_be_kept() {
        let mut rig = Rig::new(Shown {
            refused: Some("There is no room.".into()),
            bottom_name: "Back",
            ..shown()
        });
        assert!(rig.screen.shows("There is no room.") && rig.screen.shows("Open back"));
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        rig.click("Keep");
        assert!(rig.entered.iter().all(|entered| !entered.is_done));
        rig.click("Cancel");
        assert!(rig.entered.last().is_some_and(|last| last.is_cancelled));
    }
}
