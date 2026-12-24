//! The numbers and the button on the strip while the end of a timber is being mitred.

use egui::{Button, Key, Modifiers, Popup, Response, Ui, Vec2, vec2};

use super::length_box;
use super::strip::{self, Numbers};

const BUTTON: Vec2 = vec2(72.0, 26.0);
/// Between what the strip is about, the numbers and the button.
const PART_GAP: f32 = 14.0;
/// Two square ends make a straight line.
const STRAIGHT: f64 = 180.0;

/// What was typed, and whether to keep the mitre.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entered {
    /// In degrees, as the saw reads it.
    pub cut: Option<f64>,
    pub is_done: bool,
}

/// Shows what the saw is set to and the corner that two such pieces make, of which either can be
/// typed. `takes_typing` says whether to start with that at once.
pub fn show(
    ui: &mut Ui,
    numbers: &mut Numbers,
    cut: f64,
    takes_typing: impl FnOnce(&Ui) -> bool,
) -> Option<Entered> {
    ui.horizontal(|ui| {
        ui.label("Mitre end");
        ui.add_space(PART_GAP);
        let name = ui.label("Cut");
        if takes_typing(ui) {
            super::move_strip::type_in_next(ui);
        }
        let (saw, typed) = length_box::live_degrees(ui, cut);
        let saw = saw.labelled_by(name.id);
        let saw = saw.on_hover_text("What to set the saw to. 0° is a square end.");
        numbers.push(&saw);
        ui.add_space(strip::NUMBER_GAP - strip::NAME_GAP);
        let name = ui.label("Corner");
        let (corner, joined) = length_box::live_degrees(ui, STRAIGHT - 2.0 * cut);
        let corner = corner.labelled_by(name.id);
        let corner = corner.on_hover_text("The corner that two pieces cut like this make.");
        numbers.push(&corner);
        ui.add_space(PART_GAP);
        let keep = ui.add(Button::new("Keep").min_size(BUTTON));
        let keep = keep.on_hover_text("Enter keeps it, and Escape puts it back.");
        let typed = typed.or(joined.map(|corner| (STRAIGHT - corner) / 2.0));
        let is_done = keep.clicked() || is_entered(ui, &[&saw, &corner]);
        (typed.is_some() || is_done).then_some(Entered {
            cut: typed,
            is_done,
        })
    })
    .inner
}

/// Whether Enter was pressed, and not for a list or a button somewhere else.
fn is_entered(ui: &Ui, numbers: &[&Response]) -> bool {
    let is_here = numbers
        .iter()
        .any(|number| number.has_focus() || number.lost_focus());
    let is_free = is_here || ui.memory(|memory| memory.focused().is_none());
    is_free
        && !Popup::is_any_open(ui.ctx())
        && super::went_down(ui.ctx(), Key::Enter, Modifiers::is_none)
}
