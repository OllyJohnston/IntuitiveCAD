//! What the user has to answer, or to wait for, before anything else.

use egui::{Button, Color32, Context, Frame, Id, LayerId, Modal, Order, RichText, Ui, Vec2};

use super::take_escape;
use crate::project::{Notice, Reply};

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
        Notice::Failure { what, why } => {
            let shown = modal.frame(frame).show(ctx, |ui| {
                message(ui, what, why);
                buttons(ui, &[("OK", Reply::Cancel)])
            });
            shown.inner.or(escaped(ctx))
        }
    }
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
    use egui::{Key, vec2};

    use super::*;
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::{is_pressed, owns_keyboard, owns_pointer};

    struct Rig {
        screen: Screen,
        notice: Option<Notice>,
        replies: Vec<Reply>,
        /// Presses of a key that would do something to the project.
        others: usize,
    }

    impl Rig {
        fn new(notice: Option<Notice>) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                notice,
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
                    self.notice = None;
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
