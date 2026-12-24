//! Turning a body about a point.

use glam::{DMat3, DVec3};

use super::axes::Axis;
use super::changes::rounding;
use super::floor_contact::{FloorContact, Standing};
use super::mesh::Mesh;

/// In degrees.
pub const FULL_TURN: f64 = 360.0;

/// How far to turn a body, and about a line along which axis.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Rotation {
    pub axis: Axis,
    /// Anticlockwise, as seen from the end that the axis points towards.
    pub degrees: f64,
    /// The point that stays where it is, as seen from the middle of the body, so that it goes along
    /// with that. Without one it is the middle itself, and a body on the floor stays on it.
    pub pivot: Option<DVec3>,
}

impl Rotation {
    /// A turn of so many degrees, unless that is no turn at all.
    pub fn new(axis: Axis, degrees: f64, pivot: Option<DVec3>) -> Option<Self> {
        let degrees = degrees % FULL_TURN;
        (degrees != 0.0).then_some(Self {
            axis,
            degrees,
            pivot,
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

    /// The same body after the turn, unless nothing is left of it.
    pub fn apply(self, mesh: &Mesh, contact: &FloorContact) -> Option<(Mesh, FloorContact)> {
        let turn = self.matrix();
        let pivot = mesh.balance_point(contact.bounds) + self.pivot.unwrap_or(DVec3::ZERO);
        let turned = mesh.turned(turn, pivot);
        let bounds = turned.exact_bounds()?;
        let height = bounds[0].z;
        let lift = if self.is_kept_on_floor(contact) {
            -height
        } else {
            0.0
        };
        // Level with the lowest point again, which single precision had told apart.
        let slack = rounding(bounds);
        let mut settled = turned.reshaped(|point| {
            let is_lowest = (point.z - height).abs() < slack;
            point.with_z(if is_lowest { height } else { point.z } + lift)
        });
        settled.reach = Some(bounds.map(|corner| corner + DVec3::Z * lift));
        let contact = FloorContact::of(&settled)?;
        Some((settled, contact))
    }
}
