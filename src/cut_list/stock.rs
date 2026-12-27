//! What there is to cut parts from, as the user typed it.

use std::mem;

use glam::DVec2;
use serde::{Deserialize, Serialize};

use super::by_hand::Arrangement;
use super::kind::Kind;
use super::layout::{self, Size, Stock};

/// How short and how long a side of a sheet may be, in millimetres.
pub const SIDE_LIMITS: (f64, f64) = (1.0, 100_000.0);
pub const THICKEST_BLADE: f64 = 50.0;
pub const MOST_SHEETS: u32 = 9999;
/// In millimetres.
pub const MOST_TRIM: f64 = 1000.0;
/// Lengths are laid out like sheets that are this wide, as each is always cut right through.
pub const LANE: i64 = 1000;
const USUAL_BLADE: f64 = 3.0;

/// Sheets or lengths of one size, whether they are whole or offcuts.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Pile {
    /// In millimetres, along the grain first. A side is zero until it is typed, and the second one of
    /// a length always is.
    pub size: DVec2,
    /// How many are in stock.
    #[serde(rename = "count")]
    pub in_stock: u32,
    /// How many to draw at least, even if it takes fewer.
    #[serde(default = "one")]
    pub number: u32,
    /// How much to cut off every edge first, as those may be rough, or off both ends of a length. In
    /// millimetres.
    #[serde(default)]
    pub trim: f64,
}

fn one() -> u32 {
    1
}

/// What there is of one kind to cut parts from.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Supply {
    #[serde(flatten)]
    pub kind: Kind,
    #[serde(default)]
    pub own: Vec<Pile>,
    /// Whether the grain of every part has to go along with that of what it is cut from, if it has
    /// any.
    #[serde(default = "yes")]
    pub keep_grain: bool,
    /// Where everything was put, once the user moved any part.
    #[serde(default)]
    pub by_hand: Option<Arrangement>,
}

fn yes() -> bool {
    true
}

/// How large a pile of a kind is to lay out, once that is typed.
pub fn size_of(kind: &Kind, pile: &Pile) -> Option<Size> {
    let DVec2 { x, y } = pile.size;
    let size = Size::new(whole(x), if kind.is_length() { LANE } else { whole(y) });
    (size.length > 0 && size.width > 0).then_some(size)
}

impl Supply {
    fn usual(kind: Kind) -> Self {
        Self {
            kind,
            own: Vec::new(),
            keep_grain: true,
            by_hand: None,
        }
    }

    /// Those with a size, and how large they are to lay out.
    pub fn sized(&self) -> impl Iterator<Item = (Size, &Pile)> + Clone {
        let own = self.own.iter();
        own.filter_map(|own| Some((size_of(&self.kind, own)?, own)))
    }

    /// What to lay out: those in stock, and as many as it takes of those to buy. More are bought of a
    /// size that is in stock only if the user wants more of it than there are, or if it is the
    /// largest, as any other may well be an offcut.
    pub fn to_stock(&self, blade: f64) -> Stock {
        let largest = self.sized().map(|(size, _)| size.area()).max();
        let piles = self.sized().flat_map(|(size, own)| {
            let is_largest = Some(size.area()) == largest;
            let is_bought = own.in_stock == 0 || own.number > own.in_stock || is_largest;
            let in_stock = (own.in_stock > 0).then_some(Some(own.in_stock as usize));
            let counts = in_stock.into_iter().chain(is_bought.then_some(None));
            let trim = whole(own.trim);
            let trim = Size::new(trim, if self.kind.is_length() { 0 } else { trim });
            counts.map(move |count| layout::Pile { size, trim, count })
        });
        Stock {
            piles: piles.collect(),
            blade: whole(blade),
        }
    }

    /// Puts another one with the others, with its size still to be typed.
    pub fn add_own(&mut self) {
        self.own.push(Pile {
            size: DVec2::ZERO,
            in_stock: 0,
            number: 1,
            trim: 0.0,
        });
    }

    /// Joins those of the same size, as one count will do for them. Returns where the last ones that
    /// it did that with are now.
    pub fn join_alike(&mut self) -> Option<usize> {
        let mut joined = None;
        for pile in mem::take(&mut self.own) {
            let size = size_of(&self.kind, &pile);
            let mut sizes = self.own.iter().map(|own| size_of(&self.kind, own));
            let Some(index) = sizes.position(|own| own.is_some() && own == size) else {
                self.own.push(pile);
                continue;
            };
            let own = &mut self.own[index];
            own.in_stock = (own.in_stock + pile.in_stock).min(MOST_SHEETS);
            own.number = (own.number + pile.number).min(MOST_SHEETS);
            joined = Some(index);
        }
        joined
    }
}

/// A length in millimetres as whole thousandths.
pub fn whole(length: f64) -> i64 {
    (length * 1000.0).round() as i64
}

/// Whether the user wants everything with a cross-section cut from lengths, rather than from sheets.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
struct Choice {
    #[serde(flatten)]
    section: Kind,
    is_length: bool,
}

/// All that a cut list needs to know besides the model. It is kept with the project.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Cuts {
    /// How much each cut takes away, in millimetres.
    pub blade: f64,
    /// Only those that are not as usual, whether there still is something to cut from them or not.
    #[serde(rename = "sheets")]
    supplies: Vec<Supply>,
    #[serde(default)]
    choices: Vec<Choice>,
}

impl Default for Cuts {
    fn default() -> Self {
        Self {
            blade: USUAL_BLADE,
            supplies: Vec::new(),
            choices: Vec::new(),
        }
    }
}

impl Cuts {
    pub fn supply_of(&self, kind: Kind) -> Supply {
        let mut typed = self.supplies.iter();
        let typed = typed.find(|own| own.kind.is_like(&kind));
        typed.map_or_else(|| Supply::usual(kind), Clone::clone)
    }

    pub fn change(&mut self, supply: Supply) {
        self.supplies.retain(|own| !own.kind.is_like(&supply.kind));
        if supply != Supply::usual(supply.kind) {
            self.supplies.push(supply);
        }
    }

    /// Joins sizes that are listed twice, as those in a file may have been.
    pub fn join_alike(&mut self) {
        for supply in &mut self.supplies {
            supply.join_alike();
        }
    }

    /// Whether parts with this cross-section come from lengths, if the user said so.
    pub fn is_length(&self, section: &Kind) -> Option<bool> {
        let mut choices = self.choices.iter();
        let choice = choices.find(|own| own.section.is_like(section));
        choice.map(|own| own.is_length)
    }

    pub fn cut_from_lengths(&mut self, section: Kind, is_length: bool) {
        self.choices.retain(|own| !own.section.is_like(&section));
        self.choices.push(Choice { section, is_length });
    }

    /// Whether they are ones that could have been typed here, for those from a file.
    pub fn is_usable(&self) -> bool {
        let is_side = |side: f64| side == 0.0 || (SIDE_LIMITS.0..=SIDE_LIMITS.1).contains(&side);
        let is_sound = |supply: &Supply| {
            let is_pile = |own: &Pile| {
                let mut sides = own.size.to_array().into_iter();
                sides.all(is_side)
                    && own.in_stock.max(own.number) <= MOST_SHEETS
                    && (0.0..=MOST_TRIM).contains(&own.trim)
            };
            let mut by_hand = supply.by_hand.iter();
            supply.kind.is_usable()
                && supply.own.iter().all(is_pile)
                && by_hand.all(Arrangement::is_usable)
        };
        (0.0..=THICKEST_BLADE).contains(&self.blade)
            && self.supplies.iter().all(is_sound)
            && self.choices.iter().all(|own| own.section.is_usable())
    }
}

#[cfg(test)]
mod tests {
    use super::super::by_hand::Filled;
    use super::super::kind::Across;
    use super::*;
    use crate::viewport::finish::Material;

    fn sheets(material: Option<Material>, thickness: f64) -> Kind {
        Kind {
            material,
            thickness,
            across: None,
        }
    }

    const BATTEN: Kind = Kind {
        material: Some(Material::Pine),
        thickness: 45.0,
        across: Some(Across::Flat(95.0)),
    };

    /// With one to draw.
    fn pile(length: f64, width: f64, in_stock: u32) -> Pile {
        Pile {
            size: DVec2::new(length, width),
            in_stock,
            number: 1,
            trim: 0.0,
        }
    }

    #[test]
    fn each_material_and_thickness_has_sheets_of_its_own() {
        let mut cuts = Cuts::default();
        let none = cuts.supply_of(sheets(Some(Material::Oak), 18.0));
        assert!(none.own.is_empty(), "nobody has any to start with");
        let mut some = none.clone();
        some.own.push(pile(1200.0, 600.0, 2));
        cuts.change(some.clone());
        // A shape is never exactly as thick as was meant.
        assert_eq!(cuts.supply_of(sheets(Some(Material::Oak), 18.001)), some);
        for (material, thickness) in [(Some(Material::Oak), 12.0), (None, 18.0)] {
            assert!(cuts.supply_of(sheets(material, thickness)).own.is_empty());
        }
        assert!(cuts.is_usable());
        // Whether the grain matters is known before there are any sheets.
        let mut free = none.clone();
        free.keep_grain = false;
        cuts.change(free.clone());
        assert_eq!(cuts.supply_of(sheets(Some(Material::Oak), 18.0)), free);
        // As it was before, so there is nothing to save.
        cuts.change(none);
        assert_eq!(cuts, Cuts::default());
    }

    #[test]
    fn a_sheet_is_not_cut_from_until_both_of_its_sides_are_typed() {
        let mut supply = Cuts::default().supply_of(sheets(None, 18.0));
        supply.add_own();
        assert_eq!(supply.to_stock(3.0).piles, []);
        supply.own[0].size.x = 1250.0;
        assert_eq!(supply.to_stock(3.0).piles, []);
        supply.own[0].size.y = 620.0;
        let size = Size::new(1_250_000, 620_000);
        for (count, piles) in [(0, &[None][..]), (3, &[Some(3), None])] {
            supply.own[0].in_stock = count;
            let found = supply.to_stock(3.0).piles.into_iter();
            assert!(found.clone().all(|pile| pile.size == size));
            assert_eq!(found.map(|pile| pile.count).collect::<Vec<_>>(), piles);
        }
    }

    #[test]
    fn no_more_offcuts_are_bought() {
        let mut supply = Supply::usual(sheets(None, 18.0));
        let [full, offcut, other] = [(2440.0, 1220.0), (1200.0, 700.0), (1220.0, 610.0)];
        for full_count in [0, 2] {
            supply.own = vec![
                pile(offcut.0, offcut.1, 1),
                pile(full.0, full.1, full_count),
                // Not there, so it can only be one to buy.
                pile(other.0, other.1, 0),
            ];
            let piles = supply.to_stock(3.0).piles.into_iter();
            let bought = piles.filter(|pile| pile.count.is_none());
            let bought: Vec<_> = bought.map(|pile| pile.size.length).collect();
            assert_eq!(bought, [2_440_000, 1_220_000]);
        }
        // Unless the user asks for more than there are.
        supply.own[0].number = 2;
        assert_eq!(supply.to_stock(3.0).piles[1].count, None);
    }

    #[test]
    fn a_size_that_is_listed_twice_is_joined_into_one() {
        for (own, joined, at) in [
            (
                vec![pile(1200.0, 600.0, 2), pile(600.0, 1200.0, 1)],
                vec![pile(1200.0, 600.0, 2), pile(600.0, 1200.0, 1)],
                None,
            ),
            (
                vec![
                    pile(900.0, 600.0, 1),
                    pile(1200.0, 600.0, 2),
                    pile(1200.0, 600.0, 1),
                ],
                vec![pile(900.0, 600.0, 1), pile(1200.0, 600.0, 3)],
                Some(1),
            ),
            (
                vec![pile(1200.0, 600.0, 0), pile(1200.0, 600.0, 0)],
                vec![pile(1200.0, 600.0, 0)],
                Some(0),
            ),
            (
                vec![pile(1200.0, 600.0, MOST_SHEETS), pile(1200.0, 600.0, 1)],
                vec![pile(1200.0, 600.0, MOST_SHEETS)],
                Some(0),
            ),
            // Still being typed.
            (
                vec![pile(1200.0, 0.0, 0), pile(1200.0, 0.0, 0)],
                vec![pile(1200.0, 0.0, 0), pile(1200.0, 0.0, 0)],
                None,
            ),
        ] {
            let mut supply = Supply::usual(sheets(None, 18.0));
            supply.own = own;
            let number = supply.own.len() as u32;
            assert_eq!(supply.join_alike(), at);
            let counts = |own: &[Pile]| {
                own.iter()
                    .map(|own| (own.size, own.in_stock))
                    .collect::<Vec<_>>()
            };
            assert_eq!(counts(&supply.own), counts(&joined));
            let numbers = supply.own.iter().map(|own| own.number);
            assert_eq!(numbers.sum::<u32>(), number, "as many are drawn as before");
        }
    }

    #[test]
    fn lengths_have_a_supply_of_their_own_and_only_one_size_to_type() {
        let mut cuts = Cuts::default();
        let mut supply = cuts.supply_of(BATTEN);
        supply.add_own();
        assert_eq!(supply.to_stock(3.0).piles, []);
        supply.own[0].size.x = 2400.0;
        let size = Size::new(2_400_000, LANE);
        assert_eq!(
            supply.to_stock(3.0).piles,
            [layout::Pile {
                size,
                trim: Size::default(),
                count: None
            }]
        );
        cuts.change(supply.clone());
        let about = |across| Kind { across, ..BATTEN };
        assert_eq!(cuts.supply_of(about(Some(Across::Flat(95.01)))), supply);
        for other in [None, Some(Across::Flat(70.0)), Some(Across::Round)] {
            assert!(cuts.supply_of(about(other)).own.is_empty(), "{other:?}");
        }
        assert!(cuts.is_usable());
    }

    #[test]
    fn the_user_may_choose_between_sheets_and_lengths() {
        let mut cuts = Cuts::default();
        assert_eq!(cuts.is_length(&BATTEN), None);
        for is_length in [false, true] {
            cuts.cut_from_lengths(BATTEN, is_length);
            assert_eq!(cuts.is_length(&BATTEN), Some(is_length));
        }
        assert_eq!(cuts.choices.len(), 1);
        let across = Some(Across::Round);
        assert_eq!(cuts.is_length(&Kind { across, ..BATTEN }), None);
    }

    #[test]
    fn what_nobody_could_have_typed_is_not_usable() {
        for (own, is_usable) in [
            (pile(500.0, 400.0, 2), true),
            (pile(500.0, 0.0, 1), true), // still being typed
            (pile(-1.0, 400.0, 1), false),
            (pile(500.0, 1e9, 1), false),
            (pile(500.0, 400.0, 0), true), // to be bought
            (pile(500.0, 400.0, MOST_SHEETS + 1), false),
        ] {
            let mut cuts = Cuts::default();
            let mut supply = cuts.supply_of(sheets(None, 18.0));
            supply.own.push(own);
            cuts.change(supply);
            assert_eq!(cuts.is_usable(), is_usable, "{own:?}");
        }
        for (length, is_usable) in [(500_000, true), (0, false), (i64::MAX, false)] {
            let mut cuts = Cuts::default();
            let mut supply = cuts.supply_of(sheets(None, 18.0));
            let size = Size::new(length, 1000);
            let parts = Vec::new();
            supply.by_hand = Some(Arrangement {
                sheets: vec![Filled { size, parts }],
            });
            cuts.change(supply);
            assert_eq!(cuts.is_usable(), is_usable, "{length}");
        }
        for blade in [-1.0, 1e3, f64::NAN] {
            let cuts = Cuts {
                blade,
                ..Cuts::default()
            };
            assert!(!cuts.is_usable());
        }
        for width in [0.0, -95.0, f64::INFINITY] {
            let across = Some(Across::Flat(width));
            let mut cuts = Cuts::default();
            cuts.cut_from_lengths(Kind { across, ..BATTEN }, true);
            assert!(!cuts.is_usable(), "{width}");
        }
    }

    #[test]
    fn sheets_are_trimmed_all_round_and_lengths_at_both_ends() {
        for (kind, trim) in [
            (sheets(None, 18.0), Size::new(10_500, 10_500)),
            (BATTEN, Size::new(10_500, 0)),
        ] {
            let mut supply = Supply::usual(kind);
            let trimmed = Pile {
                trim: 10.5,
                ..pile(2400.0, 1200.0, 1)
            };
            supply.own = vec![trimmed];
            let stock = supply.to_stock(3.0);
            assert!(stock.piles.iter().all(|own| own.trim == trim), "{kind:?}");
            assert_eq!(stock.piles.len(), 2, "one that there is, and any to buy");
        }
        for (trim, is_usable) in [(0.0, true), (MOST_TRIM, true), (-1.0, false), (1e6, false)] {
            let mut supply = Supply::usual(BATTEN);
            supply.own = vec![Pile {
                trim,
                ..pile(2400.0, 0.0, 1)
            }];
            let mut cuts = Cuts::default();
            cuts.change(supply);
            assert_eq!(cuts.is_usable(), is_usable, "{trim}");
        }
    }
}
