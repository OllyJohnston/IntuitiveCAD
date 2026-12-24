//! The three world axes and the planes between them, with one colour each used everywhere.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Marks the floor as seen from below, the side a part is rarely worked on from.
pub const UNDERSIDE_COLOR: [u8; 3] = [255, 150, 60];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Axis {
    X,
    Y,
    Z,
}

impl Axis {
    pub const ALL: [Self; 3] = [Self::X, Self::Y, Self::Z];

    pub fn direction(self) -> DVec3 {
        match self {
            Self::X => DVec3::X,
            Self::Y => DVec3::Y,
            Self::Z => DVec3::Z,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
        }
    }

    /// Red, green or blue as an sRGB colour that reads well on the dark background.
    pub fn color(self) -> [u8; 3] {
        match self {
            Self::X => [235, 80, 80],
            Self::Y => [110, 200, 80],
            Self::Z => [80, 140, 255],
        }
    }
}

/// A plane through the origin that can carry the grid.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum WorkPlane {
    XY,
    XZ,
    YZ,
}

impl WorkPlane {
    pub const ALL: [Self; 3] = [Self::XY, Self::XZ, Self::YZ];

    /// The names of the two axes that lie in the plane.
    pub fn axis_names(self) -> &'static str {
        match self {
            Self::XY => "XY",
            Self::XZ => "XZ",
            Self::YZ => "YZ",
        }
    }

    /// What someone facing the model would call it.
    pub fn title(self) -> &'static str {
        match self {
            Self::XY => "Floor",
            Self::XZ => "Front",
            Self::YZ => "Side",
        }
    }

    /// The two axes that lie in the plane.
    pub fn axes(self) -> [Axis; 2] {
        match self {
            Self::XY => [Axis::X, Axis::Y],
            Self::XZ => [Axis::X, Axis::Z],
            Self::YZ => [Axis::Y, Axis::Z],
        }
    }

    /// The plane that an axis is at right angles to.
    pub fn across(axis: Axis) -> Self {
        match axis {
            Axis::X => Self::YZ,
            Axis::Y => Self::XZ,
            Axis::Z => Self::XY,
        }
    }

    /// The axis the plane faces along, which also gives the plane its colour.
    pub fn normal(self) -> Axis {
        match self {
            Self::XY => Axis::Z,
            Self::XZ => Axis::Y,
            Self::YZ => Axis::X,
        }
    }
}
