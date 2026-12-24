//! The sheet a project is laid out on, like graph paper, and the unit its lengths are shown in.

use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};

use crate::grid::Grid;
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, WorkPlane};

/// Lying on the floor and centred on the origin.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Workspace {
    /// Along X and Y, in millimetres.
    pub size: DVec2,
    pub unit: LengthUnit,
    pub grid: Grid,
    /// Whether changing one side scales the other to match.
    pub keep_proportions: bool,
}

/// How short and how long a side may be, in millimetres.
pub const SIDE_LIMITS: (f64, f64) = (1.0, 100_000.0);
/// Sticking out by less than this many millimetres is not worth a warning.
const TOLERANCE: f64 = 1e-3;
/// What sides are rounded up to when fitted to bodies in metric units, in millimetres.
const TIDY_STEP: f64 = 10.0;

impl Default for Workspace {
    fn default() -> Self {
        Self {
            size: DVec2::splat(250.0),
            unit: LengthUnit::default(),
            grid: Grid::default(),
            keep_proportions: false,
        }
    }
}

impl Workspace {
    /// Whether it is one that could have been chosen here, for one from a file.
    pub fn is_usable(&self) -> bool {
        let limits = SIDE_LIMITS.0 - TOLERANCE..=SIDE_LIMITS.1 + TOLERANCE;
        self.size
            .to_array()
            .iter()
            .all(|side| limits.contains(side))
            && self.grid.is_usable()
    }

    /// Two opposite corners of the sheet as it is shown in a plane. In an upright plane it stands
    /// on the floor, as tall as it is wide.
    pub fn sheet(&self, plane: WorkPlane) -> [DVec3; 2] {
        let half = (self.size / 2.0).extend(0.0);
        match plane {
            WorkPlane::XY => [-half, half],
            WorkPlane::XZ => [-half.with_y(0.0), half.with_y(0.0).with_z(self.size.x)],
            WorkPlane::YZ => [-half.with_x(0.0), half.with_x(0.0).with_z(self.size.y)],
        }
    }

    /// One edge of [`Self::sheet`], running from low to high: where `across`, an axis in the plane,
    /// is lowest or highest.
    pub fn edge(&self, plane: WorkPlane, across: Axis, highest: bool) -> [DVec3; 2] {
        let sheet = self.sheet(plane);
        let across = across as usize;
        sheet.map(|mut corner| {
            corner[across] = sheet[usize::from(highest)][across];
            corner
        })
    }

    /// Changes the side along X (0) or Y (1) to a length in millimetres, within limits.
    pub fn resized(self, side: usize, length: f64) -> Self {
        let mut size = self.size;
        if self.keep_proportions {
            size = self.scaled(length / size[side]);
        } else {
            size[side] = length.clamp(SIDE_LIMITS.0, SIDE_LIMITS.1);
        }
        Self { size, ..self }
    }

    /// Just big enough for every body, given the corners of the box around each. Sides are
    /// rounded up to a tidy length, or keep their proportions if that was asked for.
    pub fn fitted(self, bodies: impl IntoIterator<Item = [DVec3; 2]>) -> Self {
        let reach = |[min, max]: [DVec3; 2]| min.abs().max(max.abs()).truncate() * 2.0;
        let Some(needed) = bodies.into_iter().map(reach).reduce(DVec2::max) else {
            return self;
        };
        let size = if self.keep_proportions {
            self.scaled((needed / self.size).max_element())
        } else {
            let step = match self.unit {
                LengthUnit::Inch => self.unit.millimetres(),
                _ => TIDY_STEP,
            };
            let tidy = ((needed - TOLERANCE) / step).ceil().max(DVec2::ONE) * step;
            tidy.min(DVec2::splat(SIDE_LIMITS.1))
        };
        Self { size, ..self }
    }

    /// Which of the sheet's edges a body hangs over, given the corners of the box around it:
    /// the edges at the lowest X and Y, then those at the highest.
    pub fn crossed_edges(&self, body: [DVec3; 2]) -> [[bool; 2]; 2] {
        self.beyond(body)
            .map(|beyond| beyond.cmpgt(DVec2::splat(TOLERANCE)).into())
    }

    /// How far a body hangs over the edge of the sheet, given the corners of the box around it.
    pub fn overhang(&self, body: [DVec3; 2]) -> Option<f64> {
        let [low, high] = self.beyond(body);
        let furthest = low.max(high).max_element();
        (furthest > TOLERANCE).then_some(furthest)
    }

    /// How far a body reaches past the edges at the lowest X and Y, and those at the highest.
    fn beyond(&self, [min, max]: [DVec3; 2]) -> [DVec2; 2] {
        let half = self.size / 2.0;
        [-half - min.truncate(), max.truncate() - half]
    }

    /// Both sides scaled alike, by as near to `factor` as the limits allow.
    fn scaled(self, factor: f64) -> DVec2 {
        let smallest = SIDE_LIMITS.0 / self.size.min_element();
        let largest = SIDE_LIMITS.1 / self.size.max_element();
        self.size * factor.min(largest).max(smallest)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sized(x: f64, y: f64) -> Workspace {
        Workspace {
            size: DVec2::new(x, y),
            ..Default::default()
        }
    }

    fn locked(x: f64, y: f64) -> Workspace {
        Workspace {
            keep_proportions: true,
            ..sized(x, y)
        }
    }

    #[test]
    fn the_sheet_lies_on_the_floor_or_stands_on_it() {
        let workspace = sized(300.0, 200.0);
        for (plane, min, max) in [
            (WorkPlane::XY, [-150.0, -100.0, 0.0], [150.0, 100.0, 0.0]),
            (WorkPlane::XZ, [-150.0, 0.0, 0.0], [150.0, 0.0, 300.0]),
            (WorkPlane::YZ, [0.0, -100.0, 0.0], [0.0, 100.0, 200.0]),
        ] {
            assert_eq!(workspace.sheet(plane), [min.into(), max.into()]);
        }
    }

    #[test]
    fn edges_run_from_low_to_high_along_the_sheet() {
        let workspace = sized(300.0, 200.0);
        for (plane, across, highest, from, to) in [
            (
                WorkPlane::XY,
                Axis::Y,
                false,
                [-150.0, -100.0, 0.0],
                [150.0, -100.0, 0.0],
            ),
            (
                WorkPlane::XY,
                Axis::X,
                true,
                [150.0, -100.0, 0.0],
                [150.0, 100.0, 0.0],
            ),
            (
                WorkPlane::YZ,
                Axis::Z,
                true,
                [0.0, -100.0, 200.0],
                [0.0, 100.0, 200.0],
            ),
        ] {
            let edge = workspace.edge(plane, across, highest);
            assert_eq!(edge, [from.into(), to.into()]);
        }
    }

    #[test]
    fn a_side_changes_alone_unless_proportions_are_kept() {
        assert_eq!(
            sized(300.0, 200.0).resized(1, 50.0).size,
            DVec2::new(300.0, 50.0)
        );
        assert_eq!(
            locked(300.0, 200.0).resized(1, 50.0).size,
            DVec2::new(75.0, 50.0)
        );
    }

    #[test]
    fn sides_stay_within_limits_without_losing_their_proportions() {
        let (shortest, longest) = SIDE_LIMITS;
        assert_eq!(sized(9.0, 9.0).resized(0, 0.0).size.x, shortest);
        assert_eq!(sized(9.0, 9.0).resized(1, 1e9).size.y, longest);
        for length in [-5.0, 0.0, 1e9] {
            let size = locked(300.0, 100.0).resized(0, length).size;
            assert!((size.x / size.y - 3.0).abs() < 1e-9, "{size}");
            assert!(size.min_element() >= shortest - 1e-9 && size.max_element() <= longest + 1e-9);
        }
    }

    const BODIES: [[DVec3; 2]; 2] = [
        [
            DVec3::new(-90.0, -70.0, -0.5),
            DVec3::new(-60.0, -40.0, 19.5),
        ],
        [DVec3::new(0.0, 0.0, 0.0), DVec3::new(15.0, 15.0, 510.0)],
    ];

    #[test]
    fn fitting_reaches_every_body_and_rounds_up_to_a_tidy_size() {
        let fitted = Workspace::default().fitted(BODIES);
        assert_eq!(fitted.size, DVec2::new(180.0, 140.0));
        let inches = Workspace {
            unit: LengthUnit::Inch,
            ..Default::default()
        };
        assert!((inches.fitted(BODIES).size / 25.4).abs_diff_eq(DVec2::new(8.0, 6.0), 1e-9));
        assert_eq!(Workspace::default().fitted([]), Workspace::default());
    }

    #[test]
    fn fitting_can_keep_proportions() {
        let after = locked(300.0, 600.0).fitted(BODIES);
        assert!(after.size.abs_diff_eq(DVec2::new(180.0, 360.0), 1e-9));
        assert!(BODIES.iter().all(|body| after.overhang(*body).is_none()));
    }

    #[test]
    fn overhang_is_the_furthest_a_body_reaches_past_an_edge() {
        let workspace = sized(100.0, 100.0);
        let none = [[false; 2]; 2];
        for (min, max, overhang, edges) in [
            // Neither tall nor sunken bodies hang over an edge.
            ([-50.0, -50.0, -9.0], [50.0, 50.0, 900.0], None, none),
            ([0.0; 3], [50.0001, 1.0, 1.0], None, none),
            (
                [0.0; 3],
                [62.0, 10.0, 10.0],
                Some(12.0),
                [[false; 2], [true, false]],
            ),
            (
                [0.0, -53.0, 0.0],
                [51.0, 0.0, 10.0],
                Some(3.0),
                [[false, true], [true, false]],
            ),
        ] {
            let body = [min.into(), max.into()];
            assert_eq!(workspace.overhang(body), overhang);
            assert_eq!(workspace.crossed_edges(body), edges);
        }
    }
}
