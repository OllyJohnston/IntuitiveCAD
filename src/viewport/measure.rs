//! A distance to show in the view.

use glam::DVec3;

use super::axes::Axis;

/// How far apart two things are, as a line to draw between them.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Measure {
    pub along: Axis,
    pub ends: [DVec3; 2],
    pub length: f64,
    /// From what it is about to the outermost line beside that. Its label goes further out than this, or
    /// else right beside the line itself.
    pub out: Option<[DVec3; 2]>,
    /// What it is called, if that is not plain to see.
    pub name: Option<&'static str>,
}
