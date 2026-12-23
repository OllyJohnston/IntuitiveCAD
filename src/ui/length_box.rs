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

/// A number to type or drag, that takes effect as it is typed. Returns a new length in millimetres.
pub fn live(
    ui: &mut Ui,
    shown: f64,
    limits: (f64, f64),
    unit: LengthUnit,
) -> (Response, Option<f64>) {
    let (number, entered) = number(ui, shown, limits.1, unit, true);
    // Typing 0.5 starts with 0, which is no length at all.
    let is_usable = |entered: &Entered| entered.is_new && entered.length >= limits.0;
    (
        number,
        entered.filter(is_usable).map(|entered| entered.length),
    )
}

/// Shows a length, closes the list once it has been edited, and returns whatever was entered in its
/// place. Lengths are in millimetres.
pub fn show(ui: &mut Ui, shown: f64, most: f64, unit: LengthUnit) -> Option<Entered> {
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING.x);
        let name = ui.label("Your own");
        outline_boxes(ui);
        // Until it is finished, 0.5 is still 0.
        let (number, entered) = number(ui, shown, most, unit, false);
        if number.labelled_by(name.id).lost_focus() {
            ui.close();
        }
        entered
    })
    .inner
}

/// Makes numbers look like boxes to fill in, where nothing else has an outline.
pub fn outline_boxes(ui: &mut Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    let outline = Stroke::new(1.0, widgets.inactive.fg_stroke.color.gamma_multiply(0.5));
    widgets.inactive.bg_stroke = outline;
}

fn number(
    ui: &mut Ui,
    shown: f64,
    most: f64,
    unit: LengthUnit,
    is_live: bool,
) -> (Response, Option<Entered>) {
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
    .update_while_editing(is_live);
    let response = ui.add(number);
    (response, entered)
}
