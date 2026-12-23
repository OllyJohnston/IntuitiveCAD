//! The step that positions on a plane are rounded to.

use glam::DVec3;

use crate::units::LengthUnit;

/// How short and how long a step of the user's own may be, in millimetres.
pub const STEP_LIMITS: (f64, f64) = (0.001, 10_000.0);
/// How far past the end of the sheet the last step may be, as a share of a step.
const SLACK: f64 = 1e-9;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Step {
    /// A place in [`LengthUnit::snap_steps`], so that it stays a sensible size in any unit.
    Preset(usize),
    /// In millimetres.
    Own(f64),
}

impl Step {
    pub fn millimetres(self, unit: LengthUnit) -> f64 {
        match self {
            Self::Preset(index) => unit.snap_steps()[index],
            Self::Own(length) => length,
        }
    }

    pub fn describe(self, unit: LengthUnit) -> String {
        match self {
            Self::Preset(_) => unit.describe_spacing(self.millimetres(unit)),
            Self::Own(length) => unit.describe(length),
        }
    }

    /// A step as typed, in millimetres, unless it is too short to use as it stands.
    pub fn typed(length: f64) -> Option<Self> {
        let is_usable = length.is_finite() && length >= STEP_LIMITS.0;
        is_usable.then(|| Self::Own(length.min(STEP_LIMITS.1)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Snap {
    pub is_on: bool,
    pub step: Step,
}

impl Default for Snap {
    fn default() -> Self {
        Self {
            is_on: true,
            step: Step::Preset(1),
        }
    }
}

impl Snap {
    /// The whole number of steps nearest a point, counting from the origin and staying within the
    /// two opposite `corners` of a sheet.
    pub fn apply(self, point: DVec3, [min, max]: [DVec3; 2], unit: LengthUnit) -> DVec3 {
        if !self.is_on {
            return point;
        }
        let step = self.step.millimetres(unit);
        let first = (min / step - SLACK).ceil();
        let last = (max / step + SLACK).floor();
        (point / step).round().max(first).min(last) * step
    }

    /// The whole number of steps nearest a length.
    pub fn round(self, length: f64, unit: LengthUnit) -> f64 {
        if !self.is_on {
            return length;
        }
        let step = self.step.millimetres(unit);
        (length / step).round() * step
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: [DVec3; 2] = [DVec3::new(-127.5, 0.0, 0.0), DVec3::new(127.5, 0.0, 255.0)];

    fn snapped(step: Step, point: [f64; 3]) -> [f64; 3] {
        let snap = Snap { is_on: true, step };
        snap.apply(point.into(), SHEET, LengthUnit::Millimetre)
            .to_array()
    }

    #[test]
    fn points_go_to_the_nearest_whole_step() {
        assert_eq!(
            snapped(Step::Preset(1), [-40.4, 0.0, 59.6]),
            [-40.0, 0.0, 60.0]
        );
        assert_eq!(
            snapped(Step::Preset(2), [-43.0, 0.0, 59.6]),
            [-45.0, 0.0, 60.0]
        );
        assert_eq!(snapped(Step::Own(7.0), [10.0, 0.0, 11.0]), [7.0, 0.0, 14.0]);
    }

    #[test]
    fn a_step_never_lands_off_the_sheet() {
        let step = Step::Preset(3);
        assert_eq!(snapped(step, [126.0, 0.0, 254.9]), [120.0, 0.0, 250.0]);
        assert_eq!(snapped(step, [-127.0, 0.0, 1.0]), [-120.0, 0.0, 0.0]);
        assert_eq!(
            snapped(Step::Own(500.0), [126.0, 0.0, 200.0]),
            [0.0, 0.0, 0.0]
        );
    }

    #[test]
    fn a_step_may_land_exactly_on_the_edge() {
        let edge = snapped(Step::Own(0.1), [127.49, 0.0, 9.0]);
        assert!((edge[0] - 127.5).abs() < 1e-9);
    }

    #[test]
    fn a_point_is_left_alone_while_snapping_is_off() {
        let snap = Snap {
            is_on: false,
            ..Default::default()
        };
        let point = DVec3::new(-40.4, 0.0, 59.6);
        assert_eq!(snap.apply(point, SHEET, LengthUnit::Inch), point);
    }

    #[test]
    fn a_preset_is_a_tidy_length_in_every_unit() {
        use LengthUnit::*;
        for (unit, expected) in [
            (Millimetre, ["0.1 mm", "1 mm", "5 mm", "10 mm"]),
            (Centimetre, ["0.01 cm", "0.1 cm", "0.5 cm", "1 cm"]),
            (Metre, ["0.0001 m", "0.001 m", "0.005 m", "0.01 m"]),
            (Inch, ["1/32 in", "1/16 in", "1/4 in", "1 in"]),
        ] {
            let shown = [0, 1, 2, 3].map(|index| Step::Preset(index).describe(unit));
            assert_eq!(shown, expected);
        }
    }

    #[test]
    fn a_step_of_ones_own_is_described_as_it_was_typed() {
        assert_eq!(Step::Own(0.3 * 25.4).describe(LengthUnit::Inch), "0.3 in");
        assert_eq!(Step::Own(2.5).describe(LengthUnit::Millimetre), "2.5 mm");
    }

    #[test]
    fn a_typed_step_must_be_usable() {
        // Typing 0.5 passes through 0.
        for unusable in [0.0, -1.0, f64::NAN, f64::INFINITY] {
            assert_eq!(Step::typed(unusable), None, "{unusable}");
        }
        assert_eq!(Step::typed(0.5), Some(Step::Own(0.5)));
        assert_eq!(Step::typed(1e9), Some(Step::Own(STEP_LIMITS.1)));
    }
}
