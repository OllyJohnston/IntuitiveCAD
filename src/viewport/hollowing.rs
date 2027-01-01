//! Hollowing out a body: what is said of that, and the limits to it.

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// The thinnest that a wall or a bottom can be, in millimetres.
pub const THINNEST: f64 = 0.5;
/// How much room there is to be inside at least, in millimetres.
pub const ROOM: f64 = 1.0;

/// How a body is to be hollowed out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Hollowing {
    /// The flat faces that it is open at, by number.
    pub open: Vec<u32>,
    /// How thick what is left is, in millimetres.
    pub walls: f64,
    /// The same for the side opposite the first of the open ones, where that is closed.
    pub bottom: f64,
}

/// How far a body can be hollowed out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    /// The thickest that the walls can be, in millimetres.
    pub walls: f64,
    /// The face straight opposite the first open one, if there is just one such.
    pub opposite: Option<Opposite>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Opposite {
    pub face: u32,
    /// The thickest that it can be, in millimetres.
    pub most: f64,
}

/// Whether a body can be hollowed out.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Hollowable {
    #[default]
    Yes,
    /// It is hollow already.
    Hollow,
    /// Something was joined to it or cut out of it.
    Worked,
}

/// How long, wide and high the inside is, along the axes of the body itself.
pub type Inside = DVec3;
