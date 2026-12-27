//! How to cut the parts of the model from sheets and from lengths of timber or metal.

pub mod by_hand;
pub mod hatching;
pub mod kind;
pub mod layout;
pub mod pages;
pub mod parts;
mod placing;
pub mod planner;
pub mod stock;
pub mod wording;

/// Lengths this close, in millimetres, were meant to be the same.
const TOLERANCE: f64 = 0.02;

fn is_same(one: f64, other: f64) -> bool {
    (one - other).abs() < TOLERANCE
}
