//! Turning a body about a point.

use std::sync::Arc;

use glam::{DMat3, DVec3};
use serde::{Deserialize, Serialize};

use super::axes::Axis;
use super::floor_contact::{FloorContact, Standing};
use super::mesh::{Mesh, Sharp};

/// In degrees.
pub const FULL_TURN: f64 = 360.0;

/// How far to turn a body, and about a line along which axis.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Rotation {
    pub axis: Axis,
    /// Anticlockwise, as seen from the end that the axis points towards.
    pub degrees: f64,
    /// The point that stays where it is, as seen from the middle of the body, so that it goes along
    /// with that. Without one it is the middle itself, and a body on the floor stays on it.
    pub pivot: Option<DVec3>,
    /// The point that stays where it is after all, as seen from the middle of the bounds, for a body
    /// whose balance changed since. That comes of the edit that changed it.
    #[serde(skip)]
    pub held: Option<DVec3>,
    /// How far up it goes after the turn, for one that was put back on the floor when it had another
    /// shape. That comes of the edit that gave it this one.
    #[serde(skip)]
    pub lifted: Option<f64>,
}

impl Rotation {
    /// A turn of so many degrees, unless that is no turn at all.
    pub fn new(axis: Axis, degrees: f64, pivot: Option<DVec3>) -> Option<Self> {
        let degrees = degrees % FULL_TURN;
        (degrees != 0.0).then_some(Self {
            axis,
            degrees,
            pivot,
            held: None,
            lifted: None,
        })
    }

    pub fn matrix(self) -> DMat3 {
        DMat3::from_axis_angle(self.axis.direction(), self.degrees.to_radians())
    }

    /// Whether a body then has to be put back on the floor that it stood on. One that turns about an
    /// upright line never leaves it.
    pub fn is_kept_on_floor(self, contact: &FloorContact) -> bool {
        self.pivot.is_none() && self.axis != Axis::Z && contact.standing == Standing::Touching
    }

    /// The point that stays where it is.
    pub fn pivot_on(self, mesh: &Mesh, contact: &FloorContact) -> DVec3 {
        if let Some(held) = self.held {
            return contact.middle() + held;
        }
        mesh.balance_point(contact.bounds) + self.pivot.unwrap_or(DVec3::ZERO)
    }

    /// How far up a body goes after the turn, which left it in `bounds`.
    pub fn lift(self, before: &FloorContact, bounds: [DVec3; 2]) -> f64 {
        if let Some(lifted) = self.lifted {
            lifted
        } else if self.is_kept_on_floor(before) {
            -bounds[0].z
        } else {
            0.0
        }
    }

    /// How a point of a body goes along with it: first it is turned about the origin, and then
    /// shifted.
    pub fn motion(self, mesh: &Mesh, contact: &FloorContact) -> Option<(DMat3, DVec3)> {
        let (turn, pivot) = (self.matrix(), self.pivot_on(mesh, contact));
        let bounds = mesh.turned(turn, pivot).exact_bounds()?;
        let lift = DVec3::Z * self.lift(contact, bounds);
        Some((turn, pivot - turn * pivot + lift))
    }

    /// The same body after the turn, unless nothing is left of it.
    pub fn apply(self, mesh: &Mesh, contact: &FloorContact) -> Option<(Mesh, FloorContact)> {
        let (turn, pivot) = (self.matrix(), self.pivot_on(mesh, contact));
        let turned = mesh.turned(turn, pivot);
        let bounds = turned.exact_bounds()?;
        let lift = self.lift(contact, bounds);
        let mut settled = turned.settled(bounds, lift);
        if let Some(sharp) = &mesh.sharp {
            let sharp = sharp.mesh.turned(turn, pivot);
            let sharp = Sharp::new(sharp.settled(sharp.exact_bounds()?, lift))?;
            settled.sharp = Some(Arc::new(sharp));
        }
        let contact = FloorContact::of(&settled)?;
        Some((settled, contact))
    }
}
