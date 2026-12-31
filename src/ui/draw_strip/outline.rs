//! What the strip says of an outline that is drawn corner by corner, and what there is to type for it.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Button, Id, Key, Modifiers, Response, RichText, Ui};

use super::{Form, WIDE};
use crate::shape_maker::SIZE_LIMITS;
use crate::sketching::outlining::{Pick, Told, Tracing};
use crate::sketching::tracing::Pulled;
use crate::ui::join_marks::green;
use crate::ui::length_box::{self, Typed};
use crate::ui::move_strip::{takes_typing, type_in_next};
use crate::ui::strip::PART_GAP;
use crate::ui::to_color;
use crate::viewport::guides::OVERHANG_COLOR;
use crate::viewport::traced::{FEWEST, Fault};

/// More letters than there ever are in a box.
const ALL: usize = 64;

impl Form<'_> {
    /// How long the next side is, and how wide the corner before it.
    pub(super) fn next_side(&mut self, ui: &mut Ui, told: &Told, enter: &mut bool) {
        let unit = self.unit;
        let hint = "How long this side is. Point which way it goes, type a length and press Enter.";
        let (length, is_typed) = told.length;
        let is_to_type = told.count > 0 && takes_typing(ui, enter);
        let name = ui.label("Length");
        let (response, length) = self.next_number(ui, told, (is_typed, is_to_type), |ui| {
            length_box::following(ui, length, SIZE_LIMITS, unit)
        });
        let response = response.labelled_by(name.id).on_hover_text(hint);
        self.entered.laid = length.map(Tracing::Length);
        self.note_next(response, told);
        ui.add_space(PART_GAP);

        let (name, hint) = match told.turned_from {
            Some(axis) => (
                format!("From {}", axis.name()),
                "Which way this side goes, round from that way of the face.",
            ),
            None => (
                "Corner".to_owned(),
                "The angle between this side and the last one. 90° is square.",
            ),
        };
        let name = ui.label(name);
        let (turned, is_typed) = told.turned;
        let (response, turned) = self.next_number(ui, told, (is_typed, false), |ui| {
            length_box::following_corner(ui, turned)
        });
        let response = response.labelled_by(name.id).on_hover_text(hint);
        if let Some(turned) = turned {
            self.entered.laid = Some(Tracing::Turn(turned));
        }
        self.note_next(response, told);
        if told.count > 0 && self.numbers.are_entered(ui) {
            self.entered.traced = Some(Tracing::Place);
            // The next side comes right after.
            *enter = true;
        }
        if let Some(Tracing::Length(None) | Tracing::Turn(None)) = self.entered.laid {
            // There is something else to type instead.
            *enter = true;
        }
    }

    /// A number that follows the pointer until something is typed over it, and does so again once that is
    /// erased or Escape is pressed. Returns whether it has another value, and if that was typed, which.
    fn next_number(
        &mut self,
        ui: &mut Ui,
        told: &Told,
        (is_typed, is_to_type): (bool, bool),
        show: impl FnOnce(&mut Ui) -> (Response, Option<Typed>),
    ) -> (Response, Option<Option<f64>>) {
        let number = ui.add_enabled_ui(told.count > 0, |ui| {
            if is_to_type {
                type_in_next(ui);
            }
            let id = ui.next_auto_id();
            if !is_typed && ui.memory(|memory| memory.has_focus(id)) {
                choose_all(ui, id);
                let goes_back =
                    ui.input_mut(|input| input.consume_key(Modifiers::NONE, Key::Backspace));
                if goes_back {
                    self.entered.traced = Some(Tracing::GoBack);
                }
            }
            show(ui)
        });
        let (number, typed) = number.inner;
        let typed = typed.map(|typed| match typed {
            Typed::Number(number) => Some(number),
            Typed::Nothing => None,
        });
        let is_escape = ui.input(|input| input.key_pressed(Key::Escape));
        let is_let_go = is_typed && number.lost_focus() && is_escape;
        (number, if is_let_go { Some(None) } else { typed })
    }

    fn note_next(&mut self, response: Response, told: &Told) {
        if told.count > 0 {
            self.numbers.push(&response);
        }
        self.boxes.push(response);
    }

    /// What can be done to the corners so far.
    pub(super) fn go_on(&mut self, ui: &mut Ui, told: &Told, enter: &mut bool) {
        let mut ask = |name: &str, is_possible: bool, hint: &str, why_not: &str, asked| {
            let button = ui.add_enabled(is_possible, Button::new(name));
            let button = button.on_hover_text(hint).on_disabled_hover_text(why_not);
            if button.clicked() {
                self.entered.traced = Some(asked);
                *enter = true;
            }
        };
        ask(
            "Back one corner",
            told.count > 0,
            "Takes the last corner back. Backspace does too.",
            "There is no corner yet.",
            Tracing::GoBack,
        );
        let why_not = if told.count < FEWEST {
            "It takes at least three corners."
        } else {
            "The last side would cross another one."
        };
        ask(
            "Close outline",
            told.can_close,
            "A last side from here to the first corner. A click on that corner does it too.",
            why_not,
            Tracing::Close,
        );
        if told.count > 0 && crate::ui::is_pressed(ui.ctx(), Key::Backspace) {
            self.entered.traced = Some(Tracing::GoBack);
            *enter = true;
        }
    }

    /// What there is to do with the side or the corner that is chosen.
    pub(super) fn picked(&mut self, ui: &mut Ui, told: &Told) {
        let mut ask = |name: &str, is_possible: bool, hint: &str, asked| {
            let button = ui
                .add_enabled(is_possible, Button::new(name))
                .on_hover_text(hint);
            let button = button.on_disabled_hover_text("An outline takes at least three corners.");
            if button.clicked() {
                self.entered.traced = Some(asked);
            }
        };
        match told.picked {
            Some(Pick::Side(_)) => {
                ask(
                    "Hold other end",
                    true,
                    "A typed length leaves the end marked Held where it is. This holds the other one.",
                    Tracing::HoldOther,
                );
                ask(
                    "Add corner",
                    true,
                    "A corner in the middle of this side, to drag wherever it is to go.",
                    Tracing::AddCorner,
                );
            }
            Some(Pick::Corner(_)) => ask(
                "Remove corner",
                told.count > FEWEST,
                "One side straight from the corner before to the one after.",
                Tracing::RemoveCorner,
            ),
            None => {}
        }
    }
}

/// Selects all that a box says, however much that is by now, for typing to replace it.
fn choose_all(ui: &Ui, id: Id) {
    if let Some(mut state) = TextEditState::load(ui.ctx(), id) {
        let all = CCursorRange::two(CCursor::new(0), CCursor::new(ALL));
        state.cursor.set_char_range(Some(all));
        state.store(ui.ctx(), id);
    }
}

/// How the outline is doing, if there is more to say of it than of any other shape. Returns whether
/// there was.
pub(super) fn tell(ui: &mut Ui, told: &Told) -> bool {
    if let Some(fault) = told.fault {
        ui.colored_label(to_color(OVERHANG_COLOR), wrong(told, fault));
        return true;
    }
    if told.is_closed {
        return tell_pulls(ui, told);
    }
    ui.label(RichText::new(next_step(told)).weak());
    // There is a line with more room for that in a narrow window.
    if ui.ctx().content_rect().width() > WIDE {
        ui.add_space(PART_GAP);
        tell_pulls(ui, told);
    }
    true
}

/// Says what a place was pulled onto, if it was. Returns whether it was.
pub(super) fn tell_pulls(ui: &mut Ui, told: &Told) -> bool {
    let is_pulled = told.fault.is_none() && !told.pulls.is_empty();
    if is_pulled {
        ui.colored_label(green(), pulled_onto(told));
    }
    is_pulled
}

fn next_step(told: &Told) -> &'static str {
    match told.count {
        0 => "Click where the first corner goes",
        1 | 2 => "Click the next corner, or type how long this side is",
        _ => "Click the next corner, or the first one to close it",
    }
}

fn wrong(told: &Told, fault: Fault) -> String {
    let what = match fault {
        Fault::Crosses { .. } => "These two sides would cross",
        Fault::Short(_) => "A side would shrink to nothing",
        Fault::Open => "It takes at least three corners",
    };
    if told.is_refused {
        format!("{what}, so nothing has changed")
    } else if told.is_closed {
        format!("{what}. Let go to put it back.")
    } else {
        what.to_owned()
    }
}

/// What a place was pulled onto, in words.
fn pulled_onto(told: &Told) -> String {
    let words: Vec<_> = told
        .pulls
        .iter()
        .map(|pulled| in_words(*pulled, told))
        .collect();
    match (&told.pulls[..], &words[..]) {
        ([Pulled::InLine(_), Pulled::InLine(_)], _) => "In line with two corners".into(),
        ([Pulled::InLine(_), Pulled::Middle], [one, _]) => format!("{one} and the middle"),
        ([Pulled::Middle, Pulled::InLine(_)], [_, one]) => format!("{one} and the middle"),
        (_, [one, other]) => {
            let (first, rest) = other.split_at(1);
            format!("{one}, {}{rest}", first.to_lowercase())
        }
        _ => words.concat(),
    }
}

fn in_words(pulled: Pulled, told: &Told) -> String {
    match pulled {
        Pulled::Start => "Closes the outline".into(),
        Pulled::Turned(2) => "Square".into(),
        Pulled::Turned(4) => "Straight on".into(),
        Pulled::Turned(_) => "At 45°".into(),
        Pulled::Along(way) => format!("Along {}", told.ways[way].name()),
        Pulled::InLine(0) => "In line with the first corner".into(),
        Pulled::InLine(number) if !told.is_closed && number + 1 == told.count => {
            "In line with the last corner".into()
        }
        Pulled::InLine(_) => "In line with another corner".into(),
        Pulled::Edge => "On the edge".into(),
        Pulled::Middle => "In line with the middle".into(),
    }
}

/// How many sides it has.
pub(super) fn sides_of(told: &Told) -> String {
    format!("{} sides", told.count)
}

#[cfg(test)]
mod tests {
    use egui::{Context, Rect, pos2, vec2};
    use glam::DVec2;

    use super::super::tests::{CLASH, shown};
    use super::super::{Shown, Value, show};
    use super::*;
    use crate::digging::Number;
    use crate::sketching::changing::{Changing, Height};
    use crate::sketching::tests::{MM, down_at, on_top};
    use crate::sketching::{Behind, Growth, Kind, Sketching};
    use crate::snap::Snap;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::{Screen, key_event};

    /// The strip with an outline on a board of 200 × 100 for it to work.
    struct Rig {
        screen: Screen,
        drawn: Sketching,
        enter: bool,
        space: Rect,
        kept: usize,
    }

    impl Rig {
        fn new(corners: &[[f64; 2]]) -> Self {
            let mut rig = Self {
                screen: Screen::new(SMALLEST_WINDOW),
                drawn: on_top(Kind::Outline, false),
                enter: false,
                space: Rect::ZERO,
                kept: 0,
            };
            rig.drawn.look(2.0, false);
            rig.click_on(corners);
            rig
        }

        /// Clicks on the board, as the window does.
        fn click_on(&mut self, places: &[[f64; 2]]) {
            for at in places {
                self.drawn
                    .grab(down_at(at[0], at[1]), false, Snap::default(), MM);
                self.enter |= self.drawn.click();
                self.drawn.let_go(true);
            }
            self.with(|screen, ui| screen.settle(ui));
        }

        fn aim(&mut self, x: f64, y: f64) {
            self.drawn.aim(down_at(x, y), Snap::default(), MM);
            self.with(|screen, ui| screen.settle(ui));
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&Context))) {
            act(&mut self.screen, &mut |ctx| {
                let drawn = &mut self.drawn;
                let values = drawn.numbers().into_iter().map(|number| Value {
                    number,
                    length: drawn.length(number),
                    limits: drawn.limits(number),
                });
                let shown = Shown {
                    manner: drawn.manner(),
                    has_shape: drawn.has_shape(),
                    outline: drawn.told(),
                    behind: drawn.behind(),
                    is_out: drawn.is_out(),
                    values: values.collect(),
                    depth: drawn.depth(),
                    depth_limits: drawn.depth_limits(),
                    can_keep: drawn.command().is_some(),
                    also: None,
                    ..shown()
                };
                let (space, entered) = show(ctx, bar(ctx), &shown, MM, &mut self.enter);
                self.space = space;
                self.kept += usize::from(entered.draw(drawn));
            });
        }

        fn type_in(&mut self, text: &str) {
            self.with(|screen, ui| screen.type_in(text, ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| {
                screen.press(key, ui);
                screen.settle(ui);
            });
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn told(&self) -> Told {
            self.drawn.told().expect("an outline")
        }

        fn is_typing(&self) -> bool {
            self.screen.ctx.egui_wants_keyboard_input()
        }
    }

    fn bar(ctx: &Context) -> Rect {
        let foot = ctx.content_rect().bottom();
        Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot))
    }

    #[test]
    fn sides_can_be_typed_one_after_the_other() {
        let mut rig = Rig::new(&[]);
        assert!(rig.screen.shows("Click where the first corner goes"));
        assert!(!rig.is_typing(), "nothing to type yet");
        rig.click_on(&[[20.0, 20.0]]);
        assert!(rig.is_typing() && rig.screen.shows("From X"));
        rig.aim(80.0, 21.0);
        assert!(rig.screen.shows("60") && rig.screen.shows("Along X"));
        rig.type_in("120");
        assert_eq!(rig.told().length, (120.0, true));
        rig.press(Key::Enter);
        assert_eq!(rig.told().count, 2);
        assert!(!rig.told().length.1, "the next one is free");
        // It says how long that would be as the pointer goes, and typing replaces it.
        rig.aim(141.0, 60.0);
        assert!(rig.screen.shows("40") && rig.screen.shows("90"));
        rig.aim(141.0, 65.0);
        rig.type_in("5");
        rig.press(Key::Backspace);
        assert_eq!(rig.told().count, 2, "that took back a digit");
        rig.type_in("50");
        rig.press(Key::Tab);
        rig.type_in("135");
        assert_eq!(
            (rig.told().length, rig.told().turned),
            ((50.0, true), (135.0, true))
        );
        rig.press(Key::Enter);
        assert_eq!(rig.told().count, 3);
        assert!(rig.is_typing());
        // Escape lets the pointer say again how long it is.
        rig.aim(100.0, 90.0);
        rig.type_in("7");
        rig.press(Key::Escape);
        assert!(!rig.told().length.1 && rig.told().count == 3);
        // So does erasing all of it, and it can be typed even if it is what the pointer says.
        rig.type_in("7");
        rig.press(Key::Backspace);
        assert!(!rig.told().length.1 && rig.told().count == 3);
        rig.aim(175.36, 60.36);
        let shown = rig.told().length.0.round();
        assert_eq!(shown, 5.0, "{:?}", rig.told());
        rig.type_in("50");
        assert_eq!(rig.told().length, (50.0, true));
        rig.press(Key::Escape);
        rig.type_in("0.5");
        assert_eq!(rig.told().length, (0.5, true));
        rig.press(Key::Escape);
        // With nothing typed, Backspace takes back a corner, whether or not a box has the keys.
        rig.press(Key::Backspace);
        assert_eq!(rig.told().count, 2);
        assert!(rig.is_typing());
        rig.press(Key::Backspace);
        assert_eq!(rig.told().count, 1);
        rig.click("Back one corner");
        assert_eq!(rig.told().count, 0);
        assert_eq!(rig.kept, 0);
    }

    #[test]
    fn typing_goes_on_with_what_was_chosen_and_nothing_wrong_is_kept() {
        let notch = [
            [20., 20.],
            [150., 20.],
            [150., 50.],
            [60., 50.],
            [60., 90.],
            [20., 90.],
        ];
        let mut rig = Rig::new(&notch);
        assert!(
            rig.screen
                .shows("Click the next corner, or the first one to close it")
        );
        rig.click("Close outline");
        assert!(rig.drawn.has_shape() && rig.is_typing(), "how deep it goes");
        rig.type_in("6");
        assert_eq!(rig.drawn.depth(), 6.0);
        assert!(rig.screen.shows("6 sides") && !rig.screen.shows("This side"));
        for is_out in [true, false] {
            rig.click(if is_out { "Out" } else { "In" });
            assert_eq!((rig.drawn.is_out(), rig.drawn.depth()), (is_out, 6.0));
            assert_eq!(rig.screen.shows("Separate piece"), is_out);
        }

        rig.click_on(&[[100.0, 50.0]]);
        assert!(rig.screen.shows("This side") && rig.screen.shows("Add corner"));
        assert!(!rig.screen.shows("Remove corner"));
        // As long as that it would go past the other end of the notch.
        rig.type_in("140");
        let refused = "These two sides would cross, so nothing has changed";
        assert!(rig.told().is_refused);
        rig.press(Key::Enter);
        assert_eq!(rig.kept, 0, "it is not kept as if nothing had been typed");
        assert!(rig.screen.shows(refused) || rig.told().is_refused);
        // Neither with all of that at once.
        rig.click_on(&[[100.0, 50.0]]);
        let all = vec![
            egui::Event::Text("140".into()),
            key_event(Key::Enter, true, Modifiers::NONE),
        ];
        rig.with(|screen, ui| screen.frame(all, ui));
        let let_go = vec![key_event(Key::Enter, false, Modifiers::NONE)];
        rig.with(|screen, ui| screen.frame(let_go, ui));
        assert!(rig.told().is_refused && rig.kept == 0);
        rig.press(Key::Tab);
        rig.click_on(&[[100.0, 50.0]]);
        rig.type_in("80");
        assert_eq!(rig.drawn.length(Number::Side), 80.0);

        rig.click_on(&[[20.0, 90.0]]);
        assert!(rig.screen.shows("Edge to corner") && rig.screen.shows("Remove corner"));
        rig.type_in("30");
        let corner = rig.drawn.marks().chosen[0][0];
        assert_eq!(corner.truncate(), DVec2::new(30.0, 90.0));
        rig.click("Remove corner");
        assert_eq!(rig.told().count, 5);
        rig.press(Key::Enter);
        assert_eq!(rig.kept, 1);

        // While it is held where it cannot be, it says so.
        rig.drawn
            .grab(down_at(150.0, 20.0), false, Snap::default(), MM);
        rig.drawn.drag(down_at(30.0, 80.0), Snap::default(), MM);
        rig.with(|screen, ui| screen.settle(ui));
        assert!(
            rig.screen
                .shows("These two sides would cross. Let go to put it back.")
        );
        rig.press(Key::Enter);
        assert_eq!(rig.kept, 1);
    }

    #[test]
    fn it_fits_the_smallest_window_however_far_it_has_come() {
        let mut rig = Rig::new(&[[20.0, 20.0]]);
        let drawing = rig.told();
        rig.click_on(&[[150.0, 20.0], [150.0, 60.0], [20.0, 20.0]]);
        let closed = rig.told();
        let crosses = Fault::Crosses {
            sides: [0, 2],
            at: DVec2::ZERO,
        };
        let long = [(1234.56, true); 2];
        let two = vec![Pulled::InLine(0), Pulled::Middle];
        let mut all = Vec::new();
        for fault in [None, Some(crosses)] {
            all.push(Told {
                count: 12,
                can_close: true,
                turned_from: None,
                length: long[0],
                turned: (123.45, true),
                pulls: two.clone(),
                fault,
                ..drawing.clone()
            });
            for picked in [None, Some(Pick::Side(1)), Some(Pick::Corner(1))] {
                all.push(Told {
                    count: 12,
                    picked,
                    pulls: two.clone(),
                    fault,
                    is_refused: true,
                    ..closed.clone()
                });
            }
        }
        let height = Height {
            above_floor: 1234.56,
            can_change: true,
        };
        let changing = [
            (true, Some(Changing::Shape(height))),
            (false, Some(Changing::Hole)),
        ];
        let ways = [(false, None), (true, None)].into_iter().chain(changing);
        for outline in all {
            for (is_out, changing) in ways.clone() {
                let mut values = shown().values;
                values.drain(..2);
                if let Some(Pick::Side(_)) = outline.picked {
                    values.insert(
                        0,
                        Value {
                            number: Number::Side,
                            length: 1234.56,
                            limits: (0.001, 5000.0),
                        },
                    );
                }
                let mut manner = shown().manner;
                manner.kind = Kind::Outline;
                let shown = Shown {
                    manner,
                    has_shape: outline.is_closed,
                    values: if outline.is_closed {
                        values
                    } else {
                        Vec::new()
                    },
                    changing,
                    also: changing.map(|_| "Changes all 10 shapes".into()),
                    is_out,
                    behind: if is_out {
                        Behind::Untouched
                    } else {
                        shown().behind
                    },
                    growth: (is_out && changing.is_none()).then_some(Growth::Sizes([1234.56; 3])),
                    centred: Vec::new(),
                    outline: Some(outline.clone()),
                    clash: is_out.then(|| CLASH.into()),
                    ..shown()
                };
                for size in [SMALLEST_WINDOW, vec2(WIDE + 1.0, SMALLEST_WINDOW.y)] {
                    let mut space = Rect::ZERO;
                    let mut screen = Screen::new(size);
                    screen.settle(&mut |ctx| {
                        (space, _) = show(ctx, bar(ctx), &shown, MM, &mut false);
                    });
                    let window = Rect::from_min_size(pos2(0.0, 0.0), size);
                    assert!(window.contains_rect(space), "{space} {outline:?}, {is_out}");
                }
            }
        }
    }
}
