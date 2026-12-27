//! A number to type over, with a button on either side to make it one less or one more.

use egui::{Button, Response, Role, Ui, Vec2, WidgetInfo};

use super::length_box;
use super::move_strip::type_in_next;

pub const BOX: Vec2 = Vec2::new(40.0, 22.0);
const BUTTON: Vec2 = Vec2::splat(20.0);
/// Between the number and the buttons on either side of it.
pub const GAP: f32 = 4.0;
pub const WIDTH: f32 = BOX.x + 2.0 * (BUTTON.x + GAP);

pub struct Counter {
    pub shown: u32,
    /// What the button stops at. A smaller number can still be typed, unless it is live.
    pub fewest: u32,
    pub most: u32,
    pub why_no_fewer: &'static str,
    pub purpose: &'static str,
    /// Whether to start typing it.
    pub is_to_type: bool,
    /// Whether each letter typed takes effect at once, rather than the whole number at the end.
    pub is_live: bool,
}

impl Counter {
    /// Returns the box with the number in it, and what the user changes it to.
    pub fn show(&self, ui: &mut Ui) -> (Response, Option<u32>) {
        let shown = self.shown;
        ui.spacing_mut().item_spacing.x = GAP;
        ui.spacing_mut().interact_size.x = BOX.x;
        // Leaves the buttons as wide as they are high.
        ui.spacing_mut().button_padding.x = GAP / 2.0;
        let fewer = blue_button(ui, "−", "One fewer", shown > self.fewest);
        let fewer = fewer.on_disabled_hover_text(self.why_no_fewer);
        if self.is_to_type {
            type_in_next(ui);
        }
        let (number, typed) = if self.is_live {
            length_box::live_count(ui, shown, (self.fewest, self.most))
        } else {
            length_box::count(ui, shown, self.most)
        };
        let more = blue_button(ui, "+", "One more", shown < self.most);
        let stepped = match (fewer.clicked(), more.clicked()) {
            (true, _) => Some(shown.saturating_sub(1)),
            (_, true) => Some(shown + 1),
            _ => None,
        };
        (number.on_hover_text(self.purpose), stepped.or(typed))
    }
}

/// A button with a sign on it that only its `purpose` explains, in the same blue as what is chosen on
/// the cut list.
fn blue_button(ui: &mut Ui, sign: &str, purpose: &str, is_enabled: bool) -> Response {
    let button = Button::new(sign).min_size(BUTTON).selected(true);
    let button = ui.add_enabled(is_enabled, button).on_hover_text(purpose);
    button.widget_info(|| WidgetInfo::labeled(Role::Button, is_enabled, purpose));
    button
}
