//! What there is to cut parts from, as the user typed it.

use glam::DVec2;
use serde::{Deserialize, Serialize};

use super::layout::{self, Size, Stock};
use crate::viewport::finish::Material;

/// How short and how long a side of a sheet may be, in millimetres.
pub const SIDE_LIMITS: (f64, f64) = (1.0, 100_000.0);
pub const THICKEST_BLADE: f64 = 50.0;
pub const MOST_SHEETS: u32 = 9999;
/// Lengths this close, in millimetres, were meant to be the same.
pub const TOLERANCE: f64 = 0.02;
const USUAL_BLADE: f64 = 3.0;

/// Sheets of one size, whether they are whole or offcuts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pile {
    /// In millimetres, along the grain first. A side is zero until it is typed.
    pub size: DVec2,
    /// How many there are, unless they are still to be bought.
    pub count: u32,
    /// Whether to buy as many as it takes.
    #[serde(default)]
    pub to_buy: bool,
}

impl Pile {
    pub fn to_size(self) -> Size {
        Size::new(whole(self.size.x), whole(self.size.y))
    }

    fn is_typed(&self) -> bool {
        self.size.min_element() > 0.0
    }
}

/// The sheets to cut parts of one material and thickness from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Sheets {
    /// `None` for parts that are of several.
    pub material: Option<Material>,
    /// In millimetres.
    pub thickness: f64,
    #[serde(default)]
    pub own: Vec<Pile>,
    /// Whether the grain of every part has to go along the sheet, if it has any.
    #[serde(default = "yes")]
    pub keep_grain: bool,
}

fn yes() -> bool {
    true
}

impl Sheets {
    fn usual(material: Option<Material>, thickness: f64) -> Self {
        Self {
            material,
            thickness,
            own: Vec::new(),
            keep_grain: true,
        }
    }

    fn is_for(&self, material: Option<Material>, thickness: f64) -> bool {
        self.material == material && (self.thickness - thickness).abs() < TOLERANCE
    }

    pub fn to_stock(&self, blade: f64) -> Stock {
        let typed = self.own.iter().filter(|own| own.is_typed());
        let piles = typed.map(|own| layout::Pile {
            size: own.to_size(),
            count: (!own.to_buy).then_some(own.count as usize),
        });
        Stock {
            piles: piles.collect(),
            blade: whole(blade),
        }
    }

    /// Puts another one with the others, to buy unless the user has it, and with its size still to be
    /// typed.
    pub fn add_own(&mut self) {
        self.own.push(Pile {
            size: DVec2::ZERO,
            count: 1,
            to_buy: true,
        });
    }
}

/// A length in millimetres as whole thousandths.
pub fn whole(length: f64) -> i64 {
    (length * 1000.0).round() as i64
}

/// All that a cut list needs to know besides the model. It is kept with the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cuts {
    /// How much each cut takes away, in millimetres.
    pub blade: f64,
    /// Only those that are not as usual, whether there still is something to cut from them or not.
    sheets: Vec<Sheets>,
}

impl Default for Cuts {
    fn default() -> Self {
        Self {
            blade: USUAL_BLADE,
            sheets: Vec::new(),
        }
    }
}

impl Cuts {
    pub fn sheets_for(&self, material: Option<Material>, thickness: f64) -> Sheets {
        let mut typed = self.sheets.iter();
        let typed = typed.find(|own| own.is_for(material, thickness));
        typed.map_or_else(|| Sheets::usual(material, thickness), Clone::clone)
    }

    pub fn change(&mut self, sheets: Sheets) {
        let (material, thickness) = (sheets.material, sheets.thickness);
        self.sheets.retain(|own| !own.is_for(material, thickness));
        if sheets != Sheets::usual(material, thickness) {
            self.sheets.push(sheets);
        }
    }

    /// Whether they are ones that could have been typed here, for those from a file.
    pub fn is_usable(&self) -> bool {
        let is_side = |side: f64| side == 0.0 || (SIDE_LIMITS.0..=SIDE_LIMITS.1).contains(&side);
        let is_sound = |sheets: &Sheets| {
            let is_pile = |own: &Pile| {
                let mut sides = own.size.to_array().into_iter();
                sides.all(is_side) && (1..=MOST_SHEETS).contains(&own.count)
            };
            sheets.thickness.is_finite() && sheets.own.iter().all(is_pile)
        };
        (0.0..=THICKEST_BLADE).contains(&self.blade) && self.sheets.iter().all(is_sound)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pile(length: f64, width: f64, count: u32) -> Pile {
        Pile {
            size: DVec2::new(length, width),
            count,
            to_buy: false,
        }
    }

    #[test]
    fn each_material_and_thickness_has_sheets_of_its_own() {
        let mut cuts = Cuts::default();
        let none = cuts.sheets_for(Some(Material::Oak), 18.0);
        assert!(none.own.is_empty(), "nobody has any to start with");
        let mut some = none.clone();
        some.own.push(pile(1200.0, 600.0, 2));
        cuts.change(some.clone());
        // A shape is never exactly as thick as was meant.
        assert_eq!(cuts.sheets_for(Some(Material::Oak), 18.001), some);
        for (material, thickness) in [(Some(Material::Oak), 12.0), (None, 18.0)] {
            assert!(cuts.sheets_for(material, thickness).own.is_empty());
        }
        assert!(cuts.is_usable());
        // Whether the grain matters is known before there are any sheets.
        let mut free = none.clone();
        free.keep_grain = false;
        cuts.change(free.clone());
        assert_eq!(cuts.sheets_for(Some(Material::Oak), 18.0), free);
        // As it was before, so there is nothing to save.
        cuts.change(none);
        assert_eq!(cuts, Cuts::default());
    }

    #[test]
    fn a_sheet_is_not_cut_from_until_both_of_its_sides_are_typed() {
        let mut sheets = Cuts::default().sheets_for(None, 18.0);
        sheets.add_own();
        assert_eq!(sheets.to_stock(3.0).piles, []);
        sheets.own[0].size.x = 1250.0;
        assert_eq!(sheets.to_stock(3.0).piles, []);
        sheets.own[0].size.y = 620.0;
        let size = Size::new(1_250_000, 620_000);
        for (to_buy, count) in [(true, None), (false, Some(1))] {
            sheets.own[0].to_buy = to_buy;
            assert_eq!(sheets.to_stock(3.0).piles, [layout::Pile { size, count }]);
        }
    }

    #[test]
    fn what_nobody_could_have_typed_is_not_usable() {
        for (own, is_usable) in [
            (pile(500.0, 400.0, 2), true),
            (pile(500.0, 0.0, 1), true), // still being typed
            (pile(-1.0, 400.0, 1), false),
            (pile(500.0, 1e9, 1), false),
            (pile(500.0, 400.0, 0), false),
            (pile(500.0, 400.0, MOST_SHEETS + 1), false),
        ] {
            let mut cuts = Cuts::default();
            let mut sheets = cuts.sheets_for(None, 18.0);
            sheets.own.push(own);
            cuts.change(sheets);
            assert_eq!(cuts.is_usable(), is_usable, "{own:?}");
        }
        for blade in [-1.0, 1e3, f64::NAN] {
            let sheets = Vec::new();
            assert!(!Cuts { blade, sheets }.is_usable());
        }
    }
}
