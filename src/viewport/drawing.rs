//! Shapes that are drawn on a side of a body, to be pushed into it or pulled out of it.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// A shape on a flat side. Renaming anything in here would keep files that have it from being read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    /// Which ways its own X, Y and Z go. It lies across the first two, and the last looks out of the
    /// side that it is on.
    pub ways: [DVec3; 3],
    /// Where its middle is on that side.
    pub middle: DVec3,
    pub figure: Figure,
    pub pull: Pull,
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Figure {
    /// How long it is each way.
    Rectangle([f64; 2]),
    Circle {
        radius: f64,
    },
}

impl Figure {
    pub fn name(self) -> &'static str {
        match self {
            Self::Rectangle(_) => "rectangle",
            Self::Circle { .. } => "circle",
        }
    }

    /// How far it goes from its middle.
    pub fn reach(self) -> f64 {
        match self {
            Self::Rectangle([one, other]) => one.hypot(other) / 2.0,
            Self::Circle { radius } => radius,
        }
    }
}

/// How far a shape goes from the side that it is drawn on.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Pull {
    /// In millimetres, which is more than nothing out of the body and less into it.
    By(f64),
    /// Into the body and out at the other side, however thick that is.
    Through,
}
