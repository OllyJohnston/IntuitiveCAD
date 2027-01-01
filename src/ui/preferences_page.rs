//! A page with what the user would rather have, in front of everything else.

use std::path::Path;

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Align2, Button, Color32, Context, Id, Key, Modifiers, RichText, TextEdit, Ui, vec2};

use super::page::Page;
use super::{length_box, notices, shortcuts, went_down};
use crate::preferences::Remark;

const PAGE: Page = Page {
    title: "Preferences",
    width: 560.0,
};
const BOX_HEIGHT: f32 = 24.0;
const CHOOSE_WIDTH: f32 = 84.0;
const CLEAR_WIDTH: f32 = 60.0;
const MISSING: Color32 = Color32::from_rgb(240, 192, 48);
const BAD: Color32 = Color32::from_rgb(255, 120, 110);

/// What the page has to say.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    pub projects_folder: Option<&'a Path>,
    pub remark: Option<&'a Remark>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    /// The page is there from now on, so the folder is worth looking for.
    Look,
    Choose,
    Typed(String),
    Clear,
}

fn box_id() -> Id {
    Id::unique("projects folder")
}

/// Under which it is remembered that the page has yet to be drawn.
fn fresh_id() -> Id {
    Id::unique("fresh preferences")
}

pub fn is_open(ctx: &Context) -> bool {
    PAGE.is_open(ctx)
}

pub fn open(ctx: &Context) {
    PAGE.set_open(ctx, true);
    ctx.data_mut(|data| data.insert_temp(fresh_id(), true));
}

/// Brings the page back for the sake of a remark that came after it was closed.
pub fn reopen(ctx: &Context) {
    PAGE.set_open(ctx, true);
}

/// Shows the page while it is open, and opens it with the keys for that.
pub fn show(ctx: &Context, shown: Shown<'_>) -> Option<Ask> {
    if notices::is_open(ctx) {
        return None;
    }
    let is_free = !is_open(ctx) && !shortcuts::is_open(ctx);
    if is_free && went_down(ctx, Key::Comma, Modifiers::command_only) {
        open(ctx);
    }
    let asked = PAGE.show(ctx, |ui| {
        let is_fresh = ui.data_mut(|data| data.remove_temp::<bool>(fresh_id()).is_some());
        let asked = projects_folder(ui, shown);
        asked.or(is_fresh.then_some(Ask::Look))
    });
    asked.flatten()
}

fn projects_folder(ui: &mut Ui, shown: Shown<'_>) -> Option<Ask> {
    let heading = ui.label(RichText::new("Projects folder").strong());
    ui.add_space(4.0);
    let folder = shown.projects_folder.map(Path::to_string_lossy);
    let row = ui.horizontal(|ui| {
        let typed = ui.scope(|ui| {
            length_box::outline_boxes(ui);
            if shown.remark == Some(&Remark::Missing) {
                ui.visuals_mut().widgets.inactive.bg_stroke.color = MISSING;
            }
            folder_box(ui, folder.as_deref().unwrap_or_default(), heading.id)
        });
        let choose = Button::new("Choose…").selected(true);
        let choose = ui.add_sized([CHOOSE_WIDTH, BOX_HEIGHT], choose).clicked();
        let clear = Button::new("Clear").min_size(vec2(CLEAR_WIDTH, BOX_HEIGHT));
        let clear = ui.add_enabled(folder.is_some(), clear).clicked();
        if choose {
            Some(Ask::Choose)
        } else if clear {
            Some(Ask::Clear)
        } else {
            typed.inner.map(Ask::Typed)
        }
    });
    ui.add_space(4.0);
    ui.label("Open and the first save of a project start here.");
    if let Some(remark) = shown.remark {
        let (words, color) = said(remark);
        ui.label(RichText::new(words).color(color));
    }
    row.inner
}

fn said(remark: &Remark) -> (String, Color32) {
    match remark {
        Remark::Missing => (
            "This folder cannot be found at the moment. It is used again once it is back.".into(),
            MISSING,
        ),
        Remark::NoFolder(typed) if Path::new(typed).is_absolute() => (
            format!("There is no folder {typed}, so nothing has changed."),
            BAD,
        ),
        Remark::NoFolder(_) => (
            r"Type all of it, starting with the drive, such as D:\Projects.".into(),
            BAD,
        ),
        Remark::NotKept => (
            "This could not be saved, so it only lasts until the app is closed.".into(),
            BAD,
        ),
    }
}

/// A box with the folder to type over. Returns another one once Enter is pressed or something else is
/// gone on to. Escape leaves it as it was.
fn folder_box(ui: &mut Ui, folder: &str, heading: Id) -> Option<String> {
    let before = ui.data(|data| data.get_temp::<String>(box_id()));
    let was_typing = before.is_some();
    let mut typed = before.unwrap_or_else(|| folder.to_owned());
    let buttons = CHOOSE_WIDTH + CLEAR_WIDTH + 2.0 * ui.spacing().item_spacing.x;
    let size = vec2(ui.available_width() - buttons, BOX_HEIGHT);
    let edit = TextEdit::singleline(&mut typed)
        .id(box_id())
        .hint_text("None, so Windows picks one")
        .align(Align2::LEFT_CENTER);
    let edit = ui.add_sized(size, edit).labelled_by(heading);
    if edit.has_focus() {
        if !was_typing {
            // All of it is selected, to be typed or pasted over.
            let all = CCursorRange::two(CCursor::new(0), CCursor::new(typed.chars().count()));
            let mut state = TextEditState::load(ui.ctx(), edit.id).unwrap_or_default();
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), edit.id);
        }
        ui.data_mut(|data| data.insert_temp(box_id(), typed));
        return None;
    }
    if !was_typing {
        return None;
    }
    ui.data_mut(|data| data.remove::<String>(box_id()));
    // Neither key is for the page as well.
    let [is_left, _] = [Key::Escape, Key::Enter]
        .map(|key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)));
    (!is_left && typed.trim() != folder).then_some(typed)
}

#[cfg(test)]
mod tests {
    use egui::{Pos2, Rect};

    use super::*;
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::{SMALLEST_WINDOW, owns_keyboard};

    const FOLDER: &str = r"D:\Workshop\Projects";

    /// The page on a screen of its own.
    struct Rig {
        screen: Screen,
        folder: Option<&'static str>,
        remark: Option<Remark>,
        asked: Vec<Ask>,
    }

    impl Rig {
        fn new(folder: Option<&'static str>) -> Self {
            Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                folder,
                remark: None,
                asked: Vec::new(),
            }
        }

        fn open(folder: Option<&'static str>) -> Self {
            let mut rig = Self::new(folder);
            open(&rig.screen.ctx);
            rig.settle();
            assert_eq!(rig.take(), [Ask::Look], "once");
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&Context))) {
            act(&mut self.screen, &mut |ctx| {
                shortcuts::show(ctx);
                let shown = Shown {
                    projects_folder: self.folder.map(Path::new),
                    remark: self.remark.as_ref(),
                };
                self.asked.extend(show(ctx, shown));
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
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

        fn press_keys_to_open(&mut self) {
            let events = [true, false]
                .map(|is_down| vec![key_event(Key::Comma, is_down, Modifiers::COMMAND)]);
            for event in events {
                self.with(|screen, ui| screen.frame(event, ui));
            }
            self.settle();
        }

        fn take(&mut self) -> Vec<Ask> {
            std::mem::take(&mut self.asked)
        }

        fn is_open(&self) -> bool {
            is_open(&self.screen.ctx)
        }
    }

    #[test]
    fn keys_open_it_and_escape_closes_it() {
        let mut rig = Rig::new(None);
        rig.press_keys_to_open();
        assert!(rig.screen.shows("Preferences") && owns_keyboard(&rig.screen.ctx));
        rig.press(Key::F1);
        assert!(!shortcuts::is_open(&rig.screen.ctx), "one page at a time");
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.is_open() && !rig.screen.shows("Preferences"));
        assert!(!owns_keyboard(&rig.screen.ctx));
        rig.press(Key::F1);
        rig.press_keys_to_open();
        assert!(!rig.is_open(), "one page at a time");
    }

    #[test]
    fn a_folder_is_chosen_or_cleared_with_a_button() {
        let mut rig = Rig::open(Some(FOLDER));
        assert!(rig.screen.shows(FOLDER));
        rig.click("Choose…");
        rig.click("Clear");
        assert_eq!(rig.take(), [Ask::Choose, Ask::Clear]);
        assert!(rig.is_open());
        rig.folder = None;
        rig.settle();
        rig.click("Clear");
        assert_eq!(rig.take(), [], "there is nothing to clear");
        rig.click("Close");
        assert!(!rig.is_open());
    }

    #[test]
    fn what_is_typed_replaces_the_folder_once_that_is_done() {
        let asked = [Ask::Typed(r"E:\Jobs".into())];
        for is_done in [
            |rig: &mut Rig| rig.press(Key::Enter),
            |rig: &mut Rig| {
                rig.click("Projects folder");
            },
        ] {
            let mut rig = Rig::open(Some(FOLDER));
            rig.click(FOLDER);
            rig.type_in(r"E:\Jobs");
            assert_eq!(rig.take(), [], "not before");
            is_done(&mut rig);
            rig.settle();
            assert_eq!(rig.take(), asked);
            assert!(rig.is_open());
        }
        // The same again is nothing new.
        let mut rig = Rig::open(Some(FOLDER));
        rig.click(FOLDER);
        rig.press(Key::Enter);
        rig.settle();
        assert_eq!(rig.take(), []);
    }

    #[test]
    fn the_box_has_another_edge_while_the_folder_is_missing() {
        let mut rig = Rig::open(Some(FOLDER));
        for (remark, is_marked) in [(None, false), (Some(Remark::Missing), true)] {
            rig.remark = remark;
            // The page takes a while to appear.
            for _ in 0..10 {
                rig.settle();
            }
            let edges = rig.screen.shapes.iter().filter(
                |shape| matches!(shape, egui::Shape::Rect(shape) if shape.stroke.color == MISSING),
            );
            assert_eq!(edges.count(), usize::from(is_marked));
        }
    }

    #[test]
    fn escape_ends_typing_before_it_closes_the_page() {
        let mut rig = Rig::open(Some(FOLDER));
        rig.click(FOLDER);
        rig.type_in(r"E:\Jobs");
        rig.press(Key::Escape);
        rig.settle();
        assert!(rig.is_open() && rig.screen.shows(FOLDER));
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.is_open());
        assert_eq!(rig.take(), []);
    }

    #[test]
    fn closing_the_page_counts_what_was_typed_and_only_then() {
        let mut rig = Rig::open(Some(FOLDER));
        rig.click(FOLDER);
        rig.type_in(r"E:\Jobs");
        rig.click("Close");
        assert!(!rig.is_open());
        assert_eq!(rig.take(), [Ask::Typed(r"E:\Jobs".into())]);
        open(&rig.screen.ctx);
        rig.settle();
        assert_eq!(rig.take(), [Ask::Look]);
    }

    #[test]
    fn all_of_it_fits_whatever_it_has_to_say() {
        let long = Remark::NoFolder(format!(r"D:\{}", "Workshop and timber ".repeat(12)));
        let remarks = [
            None,
            Some(Remark::Missing),
            Some(Remark::NoFolder("Projects".into())),
            Some(Remark::NotKept),
            Some(long),
        ];
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            for remark in &remarks {
                let mut rig = Rig::open(Some(FOLDER));
                rig.screen.size = size;
                rig.remark.clone_from(remark);
                rig.settle();
                let window = Rect::from_min_size(Pos2::ZERO, size);
                for (words, space) in &rig.screen.words {
                    assert!(window.contains_rect(*space), "{words}: {space:?}");
                }
                if let Some(remark) = remark {
                    assert!(rig.screen.shows(&said(remark).0));
                }
                // The buttons end where the one to close the page does.
                let apart = rig.screen.box_around("Clear").1.right()
                    - rig.screen.box_around("Close").1.right();
                assert!(apart.abs() < 1.5, "{apart}");
            }
        }
    }
}
