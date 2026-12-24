//! The size of the squares on the sheet.

use std::array;

use serde::{Deserialize, Serialize};

use crate::units::LengthUnit;

/// How small and how large squares of the user's own may be, in millimetres.
pub const SIZE_LIMITS: (f64, f64) = (0.01, 10_000.0);
/// Lines are drawn no further apart than this, in millimetres, but for the brighter ones between
/// very large squares. Graphics cards lose precision when counting in bigger steps.
const COARSEST: f64 = 10_000.0;

#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
pub enum Grid {
    /// Squares of every size in [`LengthUnit::grid_spacings`], each shown when it is easy to see.
    #[default]
    FollowsZoom,
    /// A place in [`LengthUnit::grid_spacings`], so that it stays a tidy size in any unit.
    Preset(usize),
    /// In millimetres.
    Own(f64),
}

impl Grid {
    /// The size of square chosen, in millimetres, unless it is left to the zoom.
    pub fn millimetres(self, unit: LengthUnit) -> Option<f64> {
        match self {
            Self::FollowsZoom => None,
            Self::Preset(index) => Some(unit.grid_spacings()[index]),
            Self::Own(size) => Some(size),
        }
    }

    /// A size as typed, in millimetres, unless it is too small to use as it stands.
    pub fn typed(length: f64) -> Option<Self> {
        let is_usable = length.is_finite() && length >= SIZE_LIMITS.0;
        is_usable.then(|| Self::Own(length.min(SIZE_LIMITS.1)))
    }

    /// Whether it is one that could have been chosen here, for one from a file.
    pub fn is_usable(self) -> bool {
        match self {
            Self::FollowsZoom => true,
            Self::Preset(index) => index < LengthUnit::default().grid_spacings().len(),
            Self::Own(size) => (SIZE_LIMITS.0..=SIZE_LIMITS.1).contains(&size),
        }
    }

    /// Squares of a size, in millimetres, in words.
    pub fn describe(self, size: f64, unit: LengthUnit) -> String {
        match self {
            Self::Own(_) => unit.describe(size),
            Self::FollowsZoom | Self::Preset(_) => unit.describe_spacing(size),
        }
    }

    /// Every size of square to draw, in millimetres, finest first. Each divides the next, and
    /// the last is repeated if there are fewer than eight.
    pub fn spacings(self, unit: LengthUnit) -> [f64; 8] {
        let listed = unit.grid_spacings();
        match self {
            Self::FollowsZoom => listed,
            // Ten of these seldom make a larger measure, so those stand out instead.
            Self::Preset(index) if unit == LengthUnit::Inch => {
                array::from_fn(|place| listed[(index + place).min(listed.len() - 1)])
            }
            Self::Preset(_) | Self::Own(_) => {
                let mut size = self.millimetres(unit).unwrap_or(listed[0]);
                array::from_fn(|place| {
                    let this = size;
                    if place == 0 || 10.0 * size <= COARSEST {
                        size *= 10.0;
                    }
                    this
                })
            }
        }
    }

    /// How far apart to number an edge, in millimetres, from the closest to the furthest, so that
    /// numbers always fall on lines.
    pub fn number_steps(self, unit: LengthUnit) -> Vec<f64> {
        match self {
            Self::Own(size) => (0..=7)
                .flat_map(|power| [1.0, 2.0, 5.0].map(|times| times * 10_f64.powi(power) * size))
                .collect(),
            Self::FollowsZoom | Self::Preset(_) => {
                let finest = self.millimetres(unit).unwrap_or_default();
                unit.number_steps().filter(|&step| step >= finest).collect()
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::LengthUnit::*;
    use super::*;

    const CHOICES: [Grid; 7] = [
        Grid::Preset(0),
        Grid::Preset(1),
        Grid::Preset(4),
        Grid::Preset(7),
        Grid::Own(0.01),
        Grid::Own(25.0),
        Grid::Own(10_000.0),
    ];

    #[test]
    fn squares_keep_their_size_when_only_the_metric_unit_changes() {
        for unit in [Millimetre, Centimetre, Metre] {
            assert_eq!(Grid::Preset(1).millimetres(unit), Some(5.0));
            assert_eq!(Grid::Own(25.0).millimetres(unit), Some(25.0));
        }
        assert_eq!(Grid::Preset(1).millimetres(Inch), Some(6.35));
        assert_eq!(Grid::Own(25.0).millimetres(Inch), Some(25.0));
        assert_eq!(Grid::FollowsZoom.millimetres(Inch), None);
    }

    #[test]
    fn sizes_are_described_in_the_unit_chosen() {
        for (grid, unit, expected) in [
            (Grid::Preset(1), Millimetre, "5 mm"),
            (Grid::Preset(1), Centimetre, "0.5 cm"),
            (Grid::Preset(1), Metre, "0.005 m"),
            (Grid::Preset(1), Inch, "1/4 in"),
            (Grid::Own(25.0), Centimetre, "2.5 cm"),
            // Not a third of an inch.
            (Grid::Own(7.62), Inch, "0.3 in"),
        ] {
            let size = grid.millimetres(unit).expect("a size");
            assert_eq!(grid.describe(size, unit), expected);
        }
    }

    #[test]
    fn a_typed_size_stays_within_limits() {
        assert_eq!(Grid::typed(25.0), Some(Grid::Own(25.0)));
        assert_eq!(Grid::typed(1e9), Some(Grid::Own(SIZE_LIMITS.1)));
        for unusable in [0.0, -5.0, 0.009, f64::NAN] {
            assert_eq!(Grid::typed(unusable), None);
        }
    }

    #[test]
    fn no_line_is_drawn_between_those_of_the_size_chosen() {
        for (unit, grid) in LengthUnit::ALL
            .into_iter()
            .flat_map(|unit| CHOICES.map(|grid| (unit, grid)))
        {
            let spacings = grid.spacings(unit);
            assert_eq!(Some(spacings[0]), grid.millimetres(unit));
            for pair in spacings.windows(2) {
                let ratio = pair[1] / pair[0];
                let is_whole = (ratio - ratio.round()).abs() < 1e-9;
                assert!(ratio >= 1.0 && is_whole, "{unit:?} {grid:?}: {pair:?}");
            }
            let listed = unit.grid_spacings()[7];
            let coarsest = COARSEST.max(listed).max(10.0 * spacings[0]);
            assert!(spacings[7] <= coarsest, "{unit:?} {grid:?}: {spacings:?}");
        }
    }

    #[test]
    fn every_tenth_line_stands_out_or_in_inches_every_larger_measure() {
        let spacings = |grid: Grid, unit| {
            let inches = |size: f64| size / 25.4;
            let spacings = grid.spacings(unit);
            if unit == Inch {
                spacings.map(inches)
            } else {
                spacings
            }
        };
        assert_eq!(
            spacings(Grid::Own(25.0), Millimetre)[..4],
            [25.0, 250.0, 2500.0, 2500.0]
        );
        assert_eq!(
            spacings(Grid::Preset(1), Metre)[..4],
            [5.0, 50.0, 500.0, 5000.0]
        );
        assert_eq!(spacings(Grid::Preset(7), Metre)[..2], [5000.0, 50_000.0]);
        let inches = spacings(Grid::Preset(1), Inch);
        for (found, expected) in inches.into_iter().zip([0.25, 1.0, 3.0, 12.0, 60.0]) {
            assert!((found - expected).abs() < 1e-9, "{inches:?}");
        }
    }

    #[test]
    fn numbers_fall_on_lines() {
        for (unit, grid) in LengthUnit::ALL
            .into_iter()
            .flat_map(|unit| CHOICES.map(|grid| (unit, grid)))
        {
            let size = grid.millimetres(unit).expect("a size");
            let steps = grid.number_steps(unit);
            assert!((steps[0] - size).abs() < 1e-9, "{unit:?} {grid:?}");
            assert!(steps.is_sorted_by(|a, b| a < b), "{unit:?} {grid:?}");
            for step in &steps {
                let squares = step / size;
                assert!((squares - squares.round()).abs() < 1e-6 * squares);
            }
            // Far enough apart for the largest sheet seen from far away.
            assert!(steps[steps.len() - 1] >= 10_000.0, "{unit:?} {grid:?}");
        }
    }
}
