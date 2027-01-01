//! A box to type a new name over an old one.

use egui::text::{CCursor, CCursorRange};
use egui::text_edit::TextEditState;
use egui::{Align2, FontId, Id, Key, Modifiers, Rect, TextEdit, Ui};

use super::length_box;

/// A name that is being typed.
#[derive(Clone, Debug)]
pub struct NameBox {
    typed: String,
    /// The last pass that it was shown in, once it has been.
    shown_in: Option<u64>,
}

/// What has become of it.
#[derive(Clone, Debug)]
pub enum Typing {
    GoesOn(NameBox),
    /// It stays as it was.
    Left,
    Done(String),
}

impl NameBox {
    pub fn new(old: String) -> Self {
        Self {
            typed: old,
            shown_in: None,
        }
    }

    pub fn is_new(&self) -> bool {
        self.shown_in.is_none()
    }

    /// Shows it in all of `space`. Enter or going on to something else is the end of it, and so is
    /// Escape, which leaves the name as it was.
    pub fn show(&self, ui: &mut Ui, space: Rect, id: Id, (size, longest): (f32, usize)) -> Typing {
        let mut typed = self.typed.clone();
        let edit = TextEdit::singleline(&mut typed)
            .id(id)
            .font(FontId::proportional(size))
            .char_limit(longest)
            .align(Align2::LEFT_CENTER);
        let shown = ui.scope(|ui| {
            length_box::outline_boxes(ui);
            ui.put(space, edit)
        });
        let edit = shown.inner;
        let pass = ui.ctx().cumulative_pass_nr();
        if self.is_new() {
            // All of the old name is selected, to be typed over.
            let end = CCursor::new(typed.chars().count());
            let mut state = TextEditState::load(ui.ctx(), edit.id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), end);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), edit.id);
            edit.request_focus();
        }
        if self.is_new() || edit.has_focus() {
            return Typing::GoesOn(Self {
                typed,
                shown_in: Some(pass),
            });
        }
        // Neither key is for anything else that is drawn after this.
        let [is_left, _] = [Key::Escape, Key::Enter]
            .map(|key| ui.input_mut(|input| input.consume_key(Modifiers::NONE, key)));
        // Something clicked further down takes the focus once this has been drawn, which would never
        // be told as losing it. What was typed before this was out of sight is not wanted any more.
        let was_typed_in = self.shown_in.is_some_and(|last| last + 1 == pass);
        if !was_typed_in || is_left {
            return Typing::Left;
        }
        Typing::Done(typed.trim().to_owned())
    }
}
