//! The menu that opens where a body is right-clicked.

use egui::{Button, Id, LayerId, Popup, PopupCloseBehavior, PopupKind, Pos2, RichText, Ui};

use super::length_box::pad_rows;

const WIDTH: f32 = 170.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    SelectWhole,
    Move,
    Delete,
}

#[derive(Debug, Default)]
pub struct BodyMenu {
    at: Pos2,
}

impl BodyMenu {
    fn id() -> Id {
        Id::unique("body menu")
    }

    /// Opens the menu at a position in points, or moves it there.
    pub fn open(&mut self, ctx: &egui::Context, at: Pos2) {
        self.at = at;
        Popup::open_id(ctx, Self::id());
    }

    pub fn close(&self, ctx: &egui::Context) {
        if Popup::is_id_open(ctx, Self::id()) {
            Popup::close_id(ctx, Self::id());
        }
    }

    /// Draws the menu if it is open, and returns what was chosen from it. `is_whole` says whether
    /// the whole body is selected already.
    pub fn show(&self, ctx: &egui::Context, is_whole: bool) -> Option<Choice> {
        let shown = Popup::new(Self::id(), ctx.clone(), self.at, LayerId::background())
            .kind(PopupKind::Menu)
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClick)
            .width(WIDTH)
            .show(|ui| rows(ui, is_whole));
        shown.and_then(|shown| shown.inner)
    }
}

fn rows(ui: &mut Ui, is_whole: bool) -> Option<Choice> {
    pad_rows(ui);
    let mut chosen = None;
    let mut row = |choice: Choice, name: &str, key: &str| {
        let row = Button::selectable(false, name).right_text(RichText::new(key).weak());
        if ui.add(row).clicked() {
            chosen = Some(choice);
            // The menu closes by itself for the mouse, but not for the keyboard.
            ui.close();
        }
    };
    if !is_whole {
        row(Choice::SelectWhole, "Select whole object", "");
    }
    row(Choice::Move, "Move", "");
    row(Choice::Delete, "Delete object", "Del");
    chosen
}

#[cfg(test)]
mod tests {
    use egui::{Key, pos2, vec2};

    use super::*;
    use crate::ui::test_support::Screen;

    const AT: Pos2 = pos2(300.0, 200.0);

    struct Rig {
        screen: Screen,
        menu: BodyMenu,
        is_whole: bool,
        chosen: Vec<Choice>,
    }

    impl Rig {
        fn opened_at(at: Pos2) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(640.0, 400.0)),
                menu: BodyMenu::default(),
                is_whole: false,
                chosen: Vec::new(),
            };
            rig.settle();
            rig.menu.open(&rig.screen.ctx, at);
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                self.chosen.extend(self.menu.show(ctx, self.is_whole));
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }
    }

    #[test]
    fn choosing_a_row_says_so_once_and_closes_the_menu() {
        for (words, choice) in [
            ("Select whole object", Choice::SelectWhole),
            ("Move", Choice::Move),
            ("Delete object", Choice::Delete),
        ] {
            let mut rig = Rig::opened_at(AT);
            assert!(Popup::is_any_open(&rig.screen.ctx));
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.chosen, [choice]);
            assert!(!rig.screen.shows("Move"), "it stays open");
        }
    }

    #[test]
    fn choosing_with_the_keyboard_closes_the_menu_too() {
        let mut rig = Rig::opened_at(AT);
        for key in [Key::ArrowDown, Key::Enter] {
            rig.with(|screen, ui| screen.press(key, ui));
        }
        rig.settle();
        assert_eq!(rig.chosen, [Choice::SelectWhole]);
        assert!(!rig.screen.shows("Move"), "it stays open");
    }

    #[test]
    fn the_menu_opens_at_the_pointer_but_never_off_the_screen() {
        let rig = Rig::opened_at(AT);
        let area = rig.screen.area(BodyMenu::id());
        assert!(area.min.distance(AT) < 4.0, "{area}");
        for at in [pos2(638.0, 398.0), pos2(638.0, 2.0), pos2(1.0, 398.0)] {
            let rig = Rig::opened_at(at);
            let area = rig.screen.area(BodyMenu::id());
            let screen = egui::Rect::from_min_size(Pos2::ZERO, rig.screen.size);
            assert!(screen.contains_rect(area), "{area} from {at}");
        }
    }

    #[test]
    fn escape_or_a_click_elsewhere_closes_the_menu_and_chooses_nothing() {
        let mut rig = Rig::opened_at(AT);
        rig.with(|screen, ui| screen.press(Key::Escape, ui));
        assert!(!rig.screen.shows("Move"));
        let mut rig = Rig::opened_at(AT);
        rig.with(|screen, ui| screen.click_at(pos2(20.0, 20.0), ui));
        assert!(!rig.screen.shows("Move"));
        assert_eq!(rig.chosen, []);
    }

    #[test]
    fn a_body_that_is_selected_whole_is_not_offered_that_again() {
        let mut rig = Rig::opened_at(AT);
        assert!(rig.screen.shows("Select whole object"));
        rig.is_whole = true;
        rig.settle();
        assert!(!rig.screen.shows("Select whole object") && rig.screen.shows("Move"));
    }

    #[test]
    fn the_menu_moves_when_it_is_opened_again_somewhere_else() {
        let mut rig = Rig::opened_at(AT);
        rig.menu.open(&rig.screen.ctx, pos2(100.0, 100.0));
        rig.settle();
        let area = rig.screen.area(BodyMenu::id());
        assert!(area.min.distance(pos2(100.0, 100.0)) < 4.0, "{area}");
        rig.menu.close(&rig.screen.ctx);
        rig.settle();
        assert!(!rig.screen.shows("Move"));
    }
}
