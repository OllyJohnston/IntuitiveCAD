//! What is on the strip while edges are being rounded or bevelled.

use egui::{Button, Ui, Vec2};

use super::length_box;
use super::strip::{self, Numbers, PART_GAP};
use crate::shape_maker::SIZE_LIMITS;
use crate::units::LengthUnit;
use crate::viewport::blends::Blend;

const CHOICE: Vec2 = Vec2::new(60.0, 26.0);

/// The edges chosen, and what is about to be done to them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Blends {
    pub blend: Blend,
    /// In millimetres.
    pub size: f64,
    pub count: usize,
    /// The largest size that fits.
    pub most: f64,
}

/// What was clicked or typed, and whether to keep that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Entered {
    pub blend: Option<Blend>,
    pub size: Option<f64>,
    pub is_done: bool,
}

/// `takes_typing` says whether to start with typing the size at once.
pub fn show(
    ui: &mut Ui,
    numbers: &mut Numbers,
    blends: Blends,
    unit: LengthUnit,
    takes_typing: impl FnOnce(&Ui) -> bool,
) -> Option<Entered> {
    ui.horizontal(|ui| {
        let mut chosen = None;
        for blend in Blend::ALL {
            let is_on = blend == blends.blend;
            let choice = Button::selectable(is_on, blend.name()).min_size(CHOICE);
            if ui.add(choice).clicked() && !is_on {
                chosen = Some(blend);
            }
        }
        ui.add_space(PART_GAP);
        let name = ui.label("Size");
        if takes_typing(ui) {
            super::move_strip::type_in_next(ui);
        }
        let (number, typed) = length_box::live(ui, blends.size, SIZE_LIMITS, unit);
        let number = number.labelled_by(name.id);
        let number = number.on_hover_text(match blends.blend {
            Blend::Round => "The radius of the rounding.",
            Blend::Bevel => "How much the bevel takes off each of the sides beside it.",
        });
        numbers.push(&number);
        ui.add_space(PART_GAP);
        let is_done = strip::keep(ui, blends.count > 0, &[&number]);
        ui.add_space(PART_GAP);
        if blends.count == 0 {
            // There is nothing else to do before that.
            ui.strong("Click an edge of the object");
        } else {
            ui.label(described(blends, unit));
        }
        let is_new = chosen.is_some() || typed.is_some() || is_done;
        is_new.then_some(Entered {
            blend: chosen,
            size: typed,
            is_done,
        })
    })
    .inner
}

fn described(blends: Blends, unit: LengthUnit) -> String {
    let edges = match blends.count {
        1 => "1 edge".to_owned(),
        count => format!("{count} edges"),
    };
    format!("{edges}, up to {}", unit.describe(blends.most))
}
