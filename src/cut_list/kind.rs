//! What parts are cut from, as it is sold.

use serde::{Deserialize, Serialize};

use super::is_same;
use crate::viewport::finish::Material;

/// Sheets of a material and thickness, or lengths of one with a certain cross-section.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Kind {
    /// `None` for parts that are of several.
    pub material: Option<Material>,
    /// Of whatever is round, how wide that is. In millimetres.
    pub thickness: f64,
    /// Only for lengths.
    #[serde(default)]
    pub across: Option<Across>,
}

/// How wide a length is besides its thickness.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub enum Across {
    /// In millimetres.
    Flat(f64),
    Round,
}

impl Kind {
    pub fn is_length(&self) -> bool {
        self.across.is_some()
    }

    /// The sheets that the same thing could be cut from.
    pub fn as_sheet(self) -> Self {
        Self {
            across: None,
            ..self
        }
    }

    /// Whether they were meant to be the same, as shapes are only known so well.
    pub fn is_like(&self, other: &Self) -> bool {
        let is_as_wide = match (self.across, other.across) {
            (Some(Across::Flat(own)), Some(Across::Flat(other))) => is_same(own, other),
            (own, other) => own == other,
        };
        self.material == other.material && is_same(self.thickness, other.thickness) && is_as_wide
    }

    /// Whether anything can be like it, for one from a file.
    pub fn is_usable(&self) -> bool {
        let is_width = |width: f64| width.is_finite() && width > 0.0;
        let is_sound = match self.across {
            Some(Across::Flat(width)) => is_width(width),
            Some(Across::Round) | None => true,
        };
        is_width(self.thickness) && is_sound
    }
}
