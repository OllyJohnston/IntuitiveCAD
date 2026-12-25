//! What the user has to answer, or to wait for, before anything else.

use chrono::{DateTime, Datelike, Days, Local, NaiveDateTime};
use egui::{Button, Color32, Context, Frame, Id, LayerId, Modal, Order, RichText, Ui, Vec2};

use super::take_escape;
use crate::kernel::protocol::Found;
use crate::project::{Notice, Reply, name_of};

const WIDTH: f32 = 340.0;
const PADDING: i8 = 18;
const TITLE_SIZE: f32 = 16.0;
const BUTTON_SIZE: Vec2 = Vec2::new(92.0, 30.0);
const BACKGROUND: Color32 = Color32::from_rgb(30, 32, 38);
const MAIN_FILL: Color32 = Color32::from_rgb(46, 90, 180);

fn notice_id() -> Id {
    Id::unique("notice")
}

/// Whether nothing else is to be done yet.
pub fn is_open(ctx: &Context) -> bool {
    let layer = LayerId::new(Order::Foreground, notice_id());
    ctx.memory(|memory| memory.areas().is_visible(&layer))
}

/// Shows a notice in front of everything, which it all waits behind. Gives an answer once there is
/// one, which is always to cancel for what is only there to be read.
pub fn show(ctx: &Context, notice: &Notice) -> Option<Reply> {
    let modal = Modal::new(notice_id());
    let frame = Frame::popup(&ctx.global_style())
        .fill(BACKGROUND)
        .inner_margin(PADDING);
    match notice {
        Notice::Wait => {
            let unseen = modal.frame(Frame::NONE);
            unseen
                .backdrop_color(Color32::TRANSPARENT)
                .show(ctx, |_| ());
            None
        }
        Notice::Unsaved(name) => {
            let title = format!("Save changes to {name}?");
            let modal = modal.frame(frame);
            let shown = modal.show(ctx, |ui| {
                message(ui, &title, "If you don't save them, they are lost.");
                buttons(
                    ui,
                    &[
                        ("Save", Reply::Save),
                        ("Don't save", Reply::Discard),
                        ("Cancel", Reply::Cancel),
                    ],
                )
            });
            shown.inner.or(escaped(ctx))
        }
        Notice::Spare(found) => {
            let shown = modal.frame(frame).show(ctx, |ui| {
                let made = DateTime::<Local>::from(found.made);
                let [title, text] =
                    offer(found, &said(made.naive_local(), Local::now().naive_local()));
                message(ui, &title, &text);
                let answers = [
                    ("Recover", Reply::Recover),
                    ("Delete the copy", Reply::Discard),
                    ("Not now", Reply::Cancel),
                ];
                // With buttons of its own, the next copy never gets the answer to the one before.
                ui.push_id(found.made, |ui| buttons(ui, &answers)).inner
            });
            shown.inner.or(escaped(ctx))
        }
        Notice::Failure { what, why } => {
            let shown = modal.frame(frame).show(ctx, |ui| {
                message(ui, what, why);
                buttons(ui, &[("OK", Reply::Cancel)])
            });
            shown.inner.or(escaped(ctx))
        }
    }
}

/// What to ask about a copy made at a time that is said as in `when`.
fn offer(found: &Found, when: &str) -> [String; 2] {
    let original = found.original.as_deref();
    let name = name_of(original);
    let title = match original {
        Some(_) => format!("Recover {name}?"),
        None => "Recover your unsaved project?".into(),
    };
    let mut text = format!(
        "IntuitiveCAD closed before your last changes were saved. This copy is from {when}."
    );
    if found.is_outdated {
        text += &format!("\n\n{name} was saved again after that, so its own file may be newer.");
    }
    [title, text]
}

/// A time of day, and which day that was on if it is not today.
fn said(then: NaiveDateTime, now: NaiveDateTime) -> String {
    let (day, today) = (then.date(), now.date());
    let day = if day == today {
        "today".into()
    } else if Some(day) == today.checked_sub_days(Days::new(1)) {
        "yesterday".into()
    } else if day.year() == today.year() {
        day.format("%-d %B").to_string()
    } else {
        day.format("%-d %B %Y").to_string()
    };
    format!("{day} at {}", then.format("%H:%M"))
}

fn escaped(ctx: &Context) -> Option<Reply> {
    take_escape(ctx).then_some(Reply::Cancel)
}

fn message(ui: &mut Ui, title: &str, text: &str) {
    ui.set_width(WIDTH);
    ui.label(RichText::new(title).size(TITLE_SIZE).strong());
    ui.add_space(6.0);
    ui.label(text);
    ui.add_space(16.0);
}

/// A row of answers, of which the first is there to be pressed with Enter.
fn buttons(ui: &mut Ui, answers: &[(&str, Reply)]) -> Option<Reply> {
    let mut chosen = None;
    ui.horizontal(|ui| {
        for (index, &(words, reply)) in answers.iter().enumerate() {
            let mut button = Button::new(words).min_size(BUTTON_SIZE);
            if index == 0 {
                button = button.fill(MAIN_FILL);
            }
            let button = ui.add(button);
            if index == 0 && ui.memory(|memory| memory.focused().is_none()) {
                button.request_focus();
            }
            if button.clicked() {
                chosen = Some(reply);
            }
        }
    });
    chosen
}

#[cfg(test)]
mod tests {
    use std::time::SystemTime;

    use chrono::NaiveDate;
    use egui::{Key, vec2};

    use super::*;
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::{is_pressed, owns_keyboard, owns_pointer};

    struct Rig {
        screen: Screen,
        notice: Option<Notice>,
        /// What there is to say straight after that.
        next: Option<Notice>,
        replies: Vec<Reply>,
        /// Presses of a key that would do something to the project.
        others: usize,
    }

    impl Rig {
        fn new(notice: Option<Notice>) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                notice,
                next: None,
                replies: Vec::new(),
                others: 0,
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn unsaved() -> Self {
            Self::new(Some(Notice::Unsaved("Garden bench".into())))
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&Context))) {
            act(&mut self.screen, &mut |ctx| {
                self.others += usize::from(is_pressed(ctx, Key::B));
                let reply = self.notice.as_ref().and_then(|notice| show(ctx, notice));
                if let Some(reply) = reply {
                    self.replies.push(reply);
                    self.notice = self.next.take();
                }
            });
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }
    }

    #[test]
    fn each_button_gives_its_answer_and_closes_the_question() {
        for (words, reply) in [
            ("Save", Reply::Save),
            ("Don't save", Reply::Discard),
            ("Cancel", Reply::Cancel),
        ] {
            let mut rig = Rig::unsaved();
            assert!(rig.screen.shows("Save changes to Garden bench?"));
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.replies, [reply]);
            assert!(!rig.screen.shows(words) && !is_open(&rig.screen.ctx));
        }
    }

    #[test]
    fn enter_saves_and_escape_cancels() {
        for (keys, reply) in [
            (vec![Key::Enter], Reply::Save),
            (vec![Key::Escape], Reply::Cancel),
            (vec![Key::Tab, Key::Enter], Reply::Discard),
        ] {
            let mut rig = Rig::unsaved();
            keys.into_iter().for_each(|key| rig.press(key));
            assert_eq!(rig.replies, [reply]);
        }
    }

    fn spare() -> Found {
        Found {
            original: Some("C:/Work/Garden bench.icad".into()),
            made: SystemTime::now(),
            is_outdated: false,
        }
    }

    #[test]
    fn a_copy_that_a_crash_left_is_deleted_only_by_the_button_for_it() {
        let words = |words| (Some(words), Key::A);
        for ((words, key), reply) in [
            (words("Recover"), Reply::Recover),
            (words("Delete the copy"), Reply::Discard),
            (words("Not now"), Reply::Cancel),
            ((None, Key::Enter), Reply::Recover),
            ((None, Key::Escape), Reply::Cancel),
        ] {
            let mut rig = Rig::new(Some(Notice::Spare(spare())));
            assert!(rig.screen.shows("Recover Garden bench?"));
            match words {
                Some(words) => rig.with(|screen, ui| screen.click(words, 0, ui)),
                None => rig.press(key),
            }
            assert_eq!(rig.replies, [reply]);
        }
    }

    #[test]
    fn enter_never_does_to_the_next_copy_what_was_done_to_the_one_before() {
        let mut older = spare();
        older.made -= std::time::Duration::from_secs(1);
        let mut rig = Rig::new(Some(Notice::Spare(spare())));
        rig.next = Some(Notice::Spare(older));
        rig.press(Key::Tab);
        rig.press(Key::Enter);
        rig.with(|screen, ui| screen.settle(ui));
        rig.press(Key::Enter);
        assert_eq!(rig.replies, [Reply::Discard, Reply::Recover]);
    }

    #[test]
    fn the_offer_says_what_it_is_of_and_whether_there_is_anything_newer() {
        let [title, text] = offer(&spare(), "today at 14:32");
        assert_eq!(title, "Recover Garden bench?");
        assert!(text.ends_with("This copy is from today at 14:32."));
        let outdated = Found {
            is_outdated: true,
            ..spare()
        };
        let [_, text] = offer(&outdated, "today at 14:32");
        assert!(text.contains("Garden bench was saved again after that"));
        let unnamed = Found {
            original: None,
            ..spare()
        };
        let [title, _] = offer(&unnamed, "today at 14:32");
        assert_eq!(title, "Recover your unsaved project?");
    }

    #[test]
    fn a_time_is_said_the_way_that_people_do() {
        let at = |year, month, day, hour, minute| {
            let day = NaiveDate::from_ymd_opt(year, month, day).expect("a day");
            day.and_hms_opt(hour, minute, 59).expect("a time")
        };
        let now = at(2027, 1, 1, 0, 5);
        for (then, expected) in [
            (at(2027, 1, 1, 0, 1), "today at 00:01"),
            (at(2026, 12, 31, 23, 58), "yesterday at 23:58"),
            (at(2026, 12, 30, 14, 32), "30 December 2026 at 14:32"),
            // The clock may have been put back since.
            (at(2027, 1, 2, 9, 0), "2 January at 09:00"),
        ] {
            assert_eq!(said(then, now), expected);
        }
    }

    #[test]
    fn enter_answers_the_question_whatever_had_the_keyboard_before() {
        let mut rig = Rig::new(None);
        let mut both = |events| {
            rig.screen.frame(events, &mut |ctx| {
                egui::Area::new(Id::unique("bar")).show(ctx, |ui| {
                    let button = ui.button("Open");
                    if rig.notice.is_none() {
                        button.request_focus();
                    }
                });
                if let Some(notice) = &rig.notice {
                    rig.replies.extend(show(ctx, notice));
                }
            });
            rig.notice = Some(Notice::Unsaved("Chair".into()));
        };
        (0..4).for_each(|_| both(vec![]));
        both(vec![key_event(Key::Enter, true, egui::Modifiers::NONE)]);
        assert_eq!(rig.replies, [Reply::Save]);
    }

    #[test]
    fn everything_behind_a_notice_waits_for_the_answer() {
        let failure = Notice::Failure {
            what: "Chair could not be saved".into(),
            why: "The disk is full.".into(),
        };
        for notice in [Notice::Unsaved("Chair".into()), failure, Notice::Wait] {
            let mut rig = Rig::new(Some(notice));
            let corner = egui::pos2(3.0, 797.0);
            assert!(is_open(&rig.screen.ctx) && owns_keyboard(&rig.screen.ctx));
            assert!(owns_pointer(&rig.screen.ctx, corner));
            rig.press(Key::B);
            rig.with(|screen, ui| screen.click_at(corner, ui));
            assert_eq!((rig.others, rig.replies.len()), (0, 0));
        }
        let mut rig = Rig::new(None);
        rig.press(Key::B);
        assert_eq!(rig.others, 1);
    }

    #[test]
    fn a_failure_says_what_and_why_and_is_put_away_with_a_button_or_a_key() {
        for key in [None, Some(Key::Enter), Some(Key::Escape)] {
            let mut rig = Rig::new(Some(Notice::Failure {
                what: "Chair could not be saved".into(),
                why: "The disk is full.".into(),
            }));
            assert!(rig.screen.shows("Chair could not be saved"));
            assert!(rig.screen.shows("The disk is full."));
            match key {
                Some(key) => rig.press(key),
                None => rig.with(|screen, ui| screen.click("OK", 0, ui)),
            }
            assert_eq!(rig.replies, [Reply::Cancel]);
        }
    }

    #[test]
    fn waiting_has_nothing_to_answer() {
        let mut rig = Rig::new(Some(Notice::Wait));
        rig.press(Key::Escape);
        rig.press(Key::Enter);
        assert_eq!(rig.replies, []);
        assert!(rig.screen.words.is_empty(), "it is most often over at once");
    }
}
