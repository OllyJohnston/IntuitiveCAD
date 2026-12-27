//! A distance to show in the view.

use glam::DVec3;

use super::axes::Axis;

/// How far apart two things are, as a line to draw between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub along: Axis,
    pub ends: [DVec3; 2],
    pub length: f64,
}
