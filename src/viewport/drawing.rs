//! Shapes that are drawn on a side of a body, to be pushed into it or pulled out of it.

use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};

use super::polygon::Polygon;
use super::slot::Slot;
use super::traced::Traced;

/// A shape on a flat side. Renaming anything in here would keep files that have it from being read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Drawing {
    /// Which ways its own X, Y and Z go. It lies across the first two, and the last looks out of the
    /// side that it is on.
    pub ways: [DVec3; 3],
    /// Where its middle is on that side.
    pub middle: DVec3,
    pub figure: Figure,
    pub pull: Pull,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum Figure {
    /// How long it is each way.
    Rectangle([f64; 2]),
    Circle {
        radius: f64,
    },
    /// The same as a rectangle, but round at both ends of its longer way.
    Slot([f64; 2]),
    Polygon(Polygon),
    /// By its corners, as seen from the middle of the box around them.
    Outline(Traced),
}

impl Figure {
    pub fn name(&self) -> &'static str {
        match self {
            Self::Rectangle(_) => "rectangle",
            Self::Circle { .. } => "circle",
            Self::Slot(_) => "slot",
            Self::Polygon(_) => "polygon",
            Self::Outline(_) => "outline",
        }
    }

    /// How far it goes from its middle.
    pub fn reach(&self) -> f64 {
        match self {
            Self::Rectangle([one, other]) => one.hypot(*other) / 2.0,
            Self::Circle { radius } => *radius,
            Self::Slot([one, other]) => one.max(*other) / 2.0,
            Self::Polygon(polygon) => polygon.to_point(),
            Self::Outline(outline) => {
                let corners = outline.corners.iter().map(|at| at.length());
                corners.fold(0.0, f64::max)
            }
        }
    }

    /// How far it goes from its middle along a way that is seen from its side like this. That can be
    /// further than the opposite way.
    pub fn reach_along(&self, way: DVec2) -> f64 {
        match self {
            Self::Rectangle(size) => way.abs().dot((*size).into()) / 2.0,
            Self::Circle { radius } => way.length() * radius,
            Self::Slot(size) => Slot::of((*size).into()).reach_along(way),
            Self::Polygon(polygon) => polygon.upright().reach_along(way),
            Self::Outline(outline) => outline.reach_along(way),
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
