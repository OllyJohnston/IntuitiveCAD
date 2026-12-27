//! What the strips above the toolbar have in common: where they sit, and how Tab reaches them.

use egui::{
    Align2, Area, Button, FocusDirection, Frame, Id, Key, Modifiers, Popup, Rect, Response, Ui,
    UiBuilder, Vec2,
};

use super::{BACKDROP, PANEL_GAP, length_box, to_color};
use crate::viewport::guides::OVERHANG_COLOR;

const PADDING: i8 = 8;
/// Between a number and its name, and between one number and the next.
pub const NAME_GAP: f32 = 6.0;
pub const NUMBER_GAP: f32 = 12.0;
const NUMBER_SIZE: Vec2 = Vec2::new(72.0, 22.0);
/// Between what a strip is about, its numbers and its button.
pub const PART_GAP: f32 = 14.0;
pub const BUTTON: Vec2 = Vec2::new(72.0, 26.0);

/// What a strip remembers from one frame to the next.
#[derive(Clone, Copy, Debug, Default)]
struct Focus {
    /// The first number.
    first: Option<Id>,
    /// Whether any of the numbers was being edited.
    is_inside: bool,
}

/// The numbers on a strip, in the order that Tab goes through them.
#[derive(Default)]
pub struct Numbers {
    focus: Focus,
    /// Whether Enter would be for one of them, even if that has just ended the typing in it.
    takes_enter: bool,
}

impl Numbers {
    pub fn is_empty(&self) -> bool {
        self.focus.first.is_none()
    }

    /// Takes note of a number once it has been drawn.
    pub fn push(&mut self, number: &Response) {
        self.focus.first.get_or_insert(number.id);
        self.focus.is_inside |= number.has_focus();
        self.takes_enter |= takes_enter(number);
    }

    /// Whether Enter was pressed, and not for a list, a button or a box somewhere else.
    pub fn are_entered(&self, ui: &Ui) -> bool {
        is_entered(ui, self.takes_enter)
    }
}

fn takes_enter(number: &Response) -> bool {
    number.has_focus() || number.lost_focus()
}

/// Draws a strip above `toolbar` and returns the space it takes up along with whatever `contents`
/// does. `failure` says why the last thing asked for on it could not be done.
pub fn show<R>(
    ctx: &egui::Context,
    id: Id,
    toolbar: Rect,
    failure: Option<&str>,
    contents: impl FnOnce(&mut Ui, &mut Numbers) -> R,
) -> (Rect, R) {
    let rise = ctx.content_rect().bottom() - toolbar.top() + PANEL_GAP;
    let area = Area::new(id).anchor(Align2::CENTER_BOTTOM, Vec2::new(0.0, -rise));
    let shown = area.show(ctx, |ui| {
        let frame = Frame::new().fill(BACKDROP).corner_radius(8);
        let shown = frame.inner_margin(PADDING).show(ui, |ui| {
            if let Some(reason) = failure {
                ui.colored_label(to_color(OVERHANG_COLOR), reason);
            }
            enter_with_tab(ui, id);
            length_box::outline_boxes(ui);
            ui.spacing_mut().interact_size = NUMBER_SIZE;
            ui.spacing_mut().item_spacing.x = NAME_GAP;
            let mut numbers = Numbers::default();
            // With an id of its own, a reason that comes or goes does not end what is being typed.
            let own = UiBuilder::new().scope_id(id.with("contents"));
            let result = ui.scope_builder(own, |ui| contents(ui, &mut numbers)).inner;
            let is_elsewhere =
                !numbers.focus.is_inside && ui.memory(|memory| memory.focused().is_some());
            ui.data_mut(|data| {
                data.insert_temp(id, numbers.focus);
                data.insert_temp(elsewhere_id(), is_elsewhere);
            });
            result
        });
        shown.inner
    });
    (shown.response.rect, shown.inner)
}

/// Draws the button that ends an edit, and returns whether to keep that, for which Enter does as well.
pub fn keep(ui: &mut Ui, is_possible: bool, numbers: &[&Response]) -> bool {
    let button = Button::new("Keep").min_size(BUTTON);
    let hint = "Enter keeps it, and Escape puts it back.";
    finish(ui, button, hint, is_possible, numbers)
}

/// Draws the button that whatever a strip is about ends with, and returns whether to do that, for
/// which Enter does as well.
pub fn finish(
    ui: &mut Ui,
    button: Button<'_>,
    hint: &str,
    is_possible: bool,
    numbers: &[&Response],
) -> bool {
    let button = ui.add_enabled(is_possible, button).on_hover_text(hint);
    let is_here = numbers.iter().any(|number| takes_enter(number));
    button.clicked() || (is_possible && is_entered(ui, is_here))
}

/// Under which it is remembered whether something other than a number on the strip had the keyboard
/// on the last frame.
fn elsewhere_id() -> Id {
    Id::unique("strip keyboard elsewhere")
}

/// Whether Enter was pressed, and either `is_here` or not for anything else.
fn is_entered(ui: &Ui, is_here: bool) -> bool {
    // A box drawn before the strip has let go by now of the Enter that ended the typing in it.
    let was_elsewhere = || ui.data(|data| data.get_temp(elsewhere_id()).unwrap_or(false));
    let is_nowhere = || ui.memory(|memory| memory.focused().is_none());
    let is_free = is_here || (is_nowhere() && !was_elsewhere());
    is_free
        && !Popup::is_any_open(ui.ctx())
        && super::went_down(ui.ctx(), Key::Enter, Modifiers::is_none)
}

/// Makes Tab start with the first number, rather than whichever button comes first in the window,
/// unless it goes on from a number somewhere else.
fn enter_with_tab(ui: &Ui, id: Id) {
    let before: Focus = ui.data(|data| data.get_temp(id).unwrap_or_default());
    let is_tab = ui.input(|input| {
        input.key_pressed(Key::Tab) && input.modifiers.matches_exact(Modifiers::NONE)
    });
    // A button on the strip has the numbers after it still to come.
    let is_on_button = || {
        let focused = ui.memory(|memory| memory.focused());
        let focused = focused.and_then(|focused| ui.ctx().read_response(focused));
        focused.is_some_and(|focused| focused.layer_id == ui.layer_id())
    };
    let is_inside = before.is_inside || ui.ctx().text_edit_focused() || is_on_button();
    if let Some(first) = before.first.filter(|_| is_tab && !is_inside) {
        ui.memory_mut(|memory| {
            memory.move_focus(FocusDirection::None);
            memory.request_focus(first);
        });
    }
}
