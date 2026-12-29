//! What the strips say of a polygon that is not a length: how many sides it has, and how it lies.

use egui::{Response, Ui};

use super::counter::Counter;
use super::strip::PART_GAP;
use crate::digging::Number;
use crate::viewport::polygon::{Polygon, SIDES};

/// Shows a counter and a button, and returns the box in the former and what was asked for, which stays
/// as far across.
pub fn show(ui: &mut Ui, polygon: Polygon) -> (Response, Option<Polygon>) {
    let name = ui.label("Sides");
    let counter = Counter {
        shown: polygon.sides,
        fewest: *SIDES.start(),
        most: *SIDES.end(),
        why_no_fewer: "It takes at least three sides",
        purpose: "How many equal sides it has. How far across it is stays the same.",
        is_to_type: false,
        is_live: true,
    };
    let (number, sides) = ui.scope(|ui| counter.show(ui)).inner;
    let number = number.labelled_by(name.id);
    ui.add_space(PART_GAP);
    let turn = ui.button("Turn");
    let turn = turn.on_hover_text("Have a point where there is a flat side, or back again.");
    let turned = turn.clicked().then_some(Polygon {
        has_point_down: !polygon.has_point_down,
        ..polygon
    });
    let changed = sides.map(|sides| Polygon { sides, ..polygon });
    (number, turned.or(changed))
}

/// What to call one of the two sizes of a polygon, and what there is to know of it.
pub fn size_named(number: Number, polygon: Polygon) -> [&'static str; 2] {
    if number == Number::Side {
        return [
            "Side",
            "How long each side is. The other size follows from it.",
        ];
    }
    let hint = if polygon.is_odd() {
        "Straight across from a flat side to the opposite point. The other size follows from it."
    } else {
        "Straight across from one flat side to the opposite one, which is the spanner size of a nut. The \
         other size follows from it."
    };
    [polygon.across_name(), hint]
}
