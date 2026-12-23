//! The end of a list of lengths, where one that is not listed can be typed or dragged.

use egui::{DragValue, Response, Stroke, Ui, Vec2};

use crate::units::LengthUnit;

/// How much of its own length a number changes by for each point dragged.
const DRAG_RATE: f64 = 0.01;
/// Around the words of each row.
const ROW_PADDING: Vec2 = Vec2::new(8.0, 3.0);

/// What was entered in the box.
#[derive(Clone, Copy, Debug)]
pub struct Entered {
    /// In millimetres.
    pub length: f64,
    /// The number shown is rounded, so seeing it again does not mean a new length.
    pub is_new: bool,
}

/// Gives every row of a list room around its words.
pub fn pad_rows(ui: &mut Ui) {
    ui.spacing_mut().button_padding = ROW_PADDING;
}

/// Shows a length, closes the list once it has been edited, and returns whatever was entered in its
/// place. Lengths are in millimetres.
pub fn show(ui: &mut Ui, shown: f64, most: f64, unit: LengthUnit) -> Option<Entered> {
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING.x);
        let name = ui.label("Your own");
        // Buttons in a list have no outline of their own, but this must look like a box to fill in.
        let widgets = &mut ui.visuals_mut().widgets;
        let outline = Stroke::new(1.0, widgets.inactive.fg_stroke.color.gamma_multiply(0.5));
        widgets.inactive.bg_stroke = outline;
        let (number, entered) = number(ui, shown, most, unit);
        if number.labelled_by(name.id).lost_focus() {
            ui.close();
        }
        entered
    })
    .inner
}

fn number(ui: &mut Ui, shown: f64, most: f64, unit: LengthUnit) -> (Response, Option<Entered>) {
    let scale = unit.millimetres();
    let mut entered = None;
    let number = DragValue::from_get_set(|number| {
        if let Some(length) = number.map(|number| number * scale) {
            let is_new = unit.figure(length) != unit.figure(shown);
            entered = Some(Entered { length, is_new });
        }
        shown / scale
    })
    .speed(shown / scale * DRAG_RATE)
    .range(0.0..=most / scale)
    .clamp_existing_to_range(false)
    .custom_formatter(|value, _| unit.figure(value * scale))
    .suffix(format!(" {}", unit.symbol()))
    // Until it is finished, 0.5 is still 0.
    .update_while_editing(false);
    let response = ui.add(number);
    (response, entered)
}
