//! The units lengths are shown in. Everything is stored in millimetres whatever is chosen here.

use std::ops::Range;

use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum LengthUnit {
    #[default]
    Millimetre,
    Centimetre,
    Metre,
    Inch,
}

impl LengthUnit {
    pub const ALL: [Self; 4] = [Self::Millimetre, Self::Centimetre, Self::Metre, Self::Inch];

    pub fn symbol(self) -> &'static str {
        match self {
            Self::Millimetre => "mm",
            Self::Centimetre => "cm",
            Self::Metre => "m",
            Self::Inch => "in",
        }
    }

    pub fn millimetres(self) -> f64 {
        match self {
            Self::Millimetre => 1.0,
            Self::Centimetre => 10.0,
            Self::Metre => 1000.0,
            Self::Inch => MILLIMETRES_PER_INCH,
        }
    }

    /// The sizes of grid square to choose from, in millimetres. Each divides the next.
    pub fn grid_spacings(self) -> [f64; 8] {
        match self {
            Self::Millimetre | Self::Centimetre | Self::Metre => {
                [1.0, 5.0, 10.0, 50.0, 100.0, 500.0, 1000.0, 5000.0]
            }
            Self::Inch => [0.0625, 0.25, 1.0, 3.0, 12.0, 60.0, 120.0, 600.0]
                .map(|inches| inches * MILLIMETRES_PER_INCH),
        }
    }

    /// Which of [`Self::grid_spacings`] suit things that are measured in this unit.
    pub fn grid_choices(self) -> Range<usize> {
        match self {
            Self::Millimetre | Self::Inch => 0..5,
            Self::Centimetre => 1..6,
            Self::Metre => 3..8,
        }
    }

    /// The steps offered for snapping, in millimetres, finest first.
    pub fn snap_steps(self) -> [f64; 4] {
        match self {
            Self::Millimetre | Self::Centimetre | Self::Metre => [0.1, 1.0, 5.0, 10.0],
            Self::Inch => [0.03125, 0.0625, 0.25, 1.0].map(|inches| inches * MILLIMETRES_PER_INCH),
        }
    }

    /// How far apart to number an edge, in millimetres, from the closest to the furthest. Each is
    /// a size of grid square or a multiple of one, so that numbers fall on lines.
    pub fn number_steps(self) -> impl Iterator<Item = f64> {
        let spacings = self.grid_spacings();
        let coarsest = spacings[spacings.len() - 1];
        spacings
            .into_iter()
            .flat_map(move |spacing| {
                let double = 2.0 * spacing;
                std::iter::once(spacing).chain((!spacings.contains(&double)).then_some(double))
            })
            .chain([4.0, 10.0, 20.0].map(|times| times * coarsest))
    }

    /// Decimal places enough for about a thousandth of a millimetre.
    fn decimals(self) -> i32 {
        match self {
            Self::Millimetre => 3,
            Self::Centimetre | Self::Inch => 4,
            Self::Metre => 6,
        }
    }

    /// A length in millimetres as a bare number in this unit.
    pub fn figure(self, length: f64) -> String {
        let scale = 10_f64.powi(self.decimals());
        // Adding nothing turns a negative zero into a plain one.
        let rounded = (length / self.millimetres() * scale).round() / scale + 0.0;
        format!("{rounded}")
    }

    /// A positive length in millimetres in words, never calling the smallest nothing.
    pub fn describe(self, length: f64) -> String {
        let finest = 10_f64.powi(-self.decimals());
        if length / self.millimetres() < finest * (1.0 - 1e-6) {
            format!(
                "Under {} {}",
                self.figure(finest * self.millimetres()),
                self.symbol()
            )
        } else {
            format!("{} {}", self.figure(length), self.symbol())
        }
    }

    /// How much a length in millimetres has changed by, in words.
    pub fn describe_change(self, change: f64) -> String {
        let figure = self.figure(change);
        let sign = if figure == "0" || change < 0.0 {
            ""
        } else {
            "+"
        };
        format!("{sign}{figure} {}", self.symbol())
    }

    /// One of [`Self::grid_spacings`] in words, with parts of an inch as fractions.
    pub fn describe_spacing(self, spacing: f64) -> String {
        if self == Self::Inch && spacing < MILLIMETRES_PER_INCH {
            format!("1/{:.0} in", MILLIMETRES_PER_INCH / spacing)
        } else {
            self.describe(spacing)
        }
    }
}

const MILLIMETRES_PER_INCH: f64 = 25.4;

/// How many times as big something is, as a percentage with no more decimals than it needs.
pub fn percentage(factor: f64) -> String {
    format!("{}", (factor * 10_000.0).round() / 100.0)
}

/// An angle in degrees, with no more decimals than it needs.
pub fn degrees(angle: f64) -> String {
    // Adding nothing turns a negative zero into a plain one.
    format!("{}", (angle * 1000.0).round() / 1000.0 + 0.0)
}

/// How wide a corner is, in words. It is read off a body, so it is rounded further than an angle
/// that somebody typed.
pub fn corner_angle(degrees: f64) -> String {
    format!("{}°", corner_figure(degrees))
}

/// The same without its sign.
pub fn corner_figure(degrees: f64) -> String {
    format!("{}", (degrees * 100.0).round() / 100.0)
}

#[cfg(test)]
mod tests {
    use super::LengthUnit::*;
    use super::*;

    #[test]
    fn lengths_are_described_in_the_unit_chosen() {
        for (unit, length, expected) in [
            (Millimetre, 250.0, "250 mm"),
            (Millimetre, f64::from(0.02_f32), "0.02 mm"),
            (Centimetre, 250.0, "25 cm"),
            (Metre, 250.0, "0.25 m"),
            (Metre, 0.02, "0.00002 m"),
            (Metre, 20_000.0, "20 m"),
            (Inch, 25.4, "1 in"),
            (Inch, 250.0, "9.8425 in"),
        ] {
            assert_eq!(unit.describe(length), expected);
        }
    }

    #[test]
    fn corners_are_given_to_two_decimals_at_most() {
        for (degrees, expected) in [
            (41.987_212, "41.99°"),
            (45.000_000_1, "45°"),
            (30.5, "30.5°"),
        ] {
            assert_eq!(corner_angle(degrees), expected);
        }
    }

    #[test]
    fn nothing_is_never_negative() {
        assert_eq!(Millimetre.figure(-0.0), "0");
        assert_eq!(Millimetre.figure(-0.0001), "0");
        assert_eq!(Millimetre.figure(-0.5), "-0.5");
    }

    #[test]
    fn a_length_is_never_described_as_nothing() {
        for unit in LengthUnit::ALL {
            for length in [1e-9, 1e-5, 4e-4, 1e-3, 2.4e-3] {
                let shown = unit.describe(length);
                assert!(
                    shown.contains(|c| ('1'..='9').contains(&c)),
                    "{length}: {shown}"
                );
            }
        }
        assert_eq!(Millimetre.describe(0.0004), "Under 0.001 mm");
        assert_eq!(Metre.describe(0.0004), "Under 0.000001 m");
    }

    #[test]
    fn grid_squares_nest_inside_one_another() {
        for unit in LengthUnit::ALL {
            for pair in unit.grid_spacings().windows(2) {
                let ratio = pair[1] / pair[0];
                assert!(
                    ratio > 1.5 && (ratio - ratio.round()).abs() < 1e-9,
                    "{unit:?} {pair:?}"
                );
            }
        }
    }

    #[test]
    fn edges_are_numbered_in_growing_steps() {
        for unit in LengthUnit::ALL {
            assert!(unit.number_steps().is_sorted_by(|a, b| a < b), "{unit:?}");
        }
    }

    #[test]
    fn grid_squares_are_whole_numbers_or_simple_fractions() {
        let shown = |unit: LengthUnit| unit.grid_spacings().map(|s| unit.describe_spacing(s));
        assert_eq!(shown(Millimetre)[..3], ["1 mm", "5 mm", "10 mm"]);
        assert_eq!(shown(Centimetre)[..3], ["0.1 cm", "0.5 cm", "1 cm"]);
        assert_eq!(
            shown(Inch),
            [
                "1/16 in", "1/4 in", "1 in", "3 in", "12 in", "60 in", "120 in", "600 in"
            ]
        );
    }
}
