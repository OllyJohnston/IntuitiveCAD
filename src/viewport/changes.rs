//! The ways to change a body that is in place, and what each makes of a mesh. The kernel works the
//! same changes out exactly, a moment later.

use glam::DVec3;

use super::axes::Axis;
use super::floor_contact::FloorContact;
use super::mesh::Mesh;
use super::rotation::Rotation;
use super::round::Round;
use super::sizes::position_of;

/// Exact lengths that are closer than this many millimetres are the same.
const TOLERANCE: f64 = 1e-5;

/// One of the two sides of a body along an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum End {
    Min,
    Max,
}

impl End {
    pub const ALL: [Self; 2] = [Self::Min, Self::Max];

    /// Which way that side looks.
    pub fn outwards(self, axis: Axis) -> DVec3 {
        match self {
            Self::Min => -axis.direction(),
            Self::Max => axis.direction(),
        }
    }
}

/// One size of a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Size {
    /// How far it reaches along an axis. The side at that end moves to change it, and the opposite
    /// one stays where it is.
    Along(Axis, End),
    /// How wide a body is that is round about an axis. It stays centred, but one that lies on its
    /// side keeps its lowest point where it is.
    Diameter(Axis),
}

impl Size {
    pub fn name(self) -> &'static str {
        match self {
            Self::Along(Axis::X, _) => "Width",
            Self::Along(Axis::Y, _) => "Depth",
            Self::Along(Axis::Z, _) => "Height",
            Self::Diameter(_) => "Diameter",
        }
    }

    /// How big it is, for a body that just fits inside these bounds.
    pub fn within(self, [min, max]: [DVec3; 2]) -> f64 {
        let axis = match self {
            Self::Along(axis, _) => axis,
            Self::Diameter(Axis::X) => Axis::Y,
            Self::Diameter(Axis::Y | Axis::Z) => Axis::X,
        };
        (max - min)[axis as usize]
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Move(DVec3),
    /// Gives a body one new size, in millimetres.
    Resize {
        size: Size,
        length: f64,
    },
    /// Makes all of a body this many times as big, keeping the point it is placed by.
    Scale(f64),
    Rotate(Rotation),
}

impl Change {
    /// What becomes of the box around a body that is placed by its `position`, unless it is turned.
    pub fn bounds(self, bounds: [DVec3; 2], position: DVec3) -> [DVec3; 2] {
        let mut to = bounds.map(|corner| self.goes_to(corner, bounds, position));
        if let Self::Resize {
            size: size @ Size::Diameter(axis),
            length,
        } = self
        {
            // The corners of the box are outside a round body, and do not go straight outwards.
            let grown = (length - size.within(bounds)) / 2.0;
            let across = DVec3::ONE - axis.direction();
            let rise = rise(axis, grown);
            to = [
                bounds[0] + rise - across * grown,
                bounds[1] + rise + across * grown,
            ];
        }
        to
    }

    /// The same body after the change, unless nothing is left of it.
    pub fn apply(self, mesh: &Mesh, contact: &FloorContact) -> Option<(Mesh, FloorContact)> {
        let (bounds, position) = (contact.bounds, position_of(mesh, contact));
        let mut mesh = match self {
            Self::Rotate(rotation) => return rotation.apply(mesh, contact),
            Self::Move(by) => mesh.moved(by),
            _ => mesh.reshaped(|point| self.goes_to(point, bounds, position)),
        };
        if let Self::Resize { .. } = self {
            // It takes the kernel to work that out.
            mesh.middle = None;
        }
        mesh.reach = mesh.reach.map(|_| self.bounds(bounds, position));
        for round in &mut mesh.rounds {
            round.radius = self.radius(round, bounds);
        }
        let contact = FloorContact::of(&mesh)?;
        Some((mesh, contact))
    }

    /// What becomes of a point of a body, unless that is turned.
    pub fn goes_to(self, point: DVec3, bounds: [DVec3; 2], position: DVec3) -> DVec3 {
        match self {
            Self::Move(by) => point + by,
            // Where a turn takes a point depends on more than these.
            Self::Rotate(_) => point,
            Self::Scale(factor) => position + (point - position) * factor,
            Self::Resize { size, length } => {
                let grown = length - size.within(bounds);
                match size {
                    Size::Along(axis, end) => {
                        let outwards = end.outwards(axis);
                        let depth = (bounds[end as usize] - point).dot(outwards);
                        let is_on_side = depth < rounding(bounds);
                        point + outwards * if is_on_side { grown } else { 0.0 }
                    }
                    Size::Diameter(axis) => {
                        let grown = grown / 2.0;
                        let middle = bounds[0].midpoint(bounds[1]);
                        let across = (point - middle).reject_from_normalized(axis.direction());
                        let radius = size.within(bounds) / 2.0;
                        let is_outside = across.length() > radius - rounding(bounds);
                        let outwards = if is_outside {
                            across.normalize_or_zero()
                        } else {
                            DVec3::ZERO
                        };
                        point + outwards * grown + rise(axis, grown)
                    }
                }
            }
        }
    }

    /// The new radius of a round side of a body.
    fn radius(self, round: &Round, bounds: [DVec3; 2]) -> f64 {
        match self {
            Self::Scale(factor) => round.radius * factor,
            Self::Resize {
                size: size @ Size::Diameter(_),
                length,
            } if (round.radius - size.within(bounds) / 2.0).abs() < TOLERANCE => length / 2.0,
            Self::Move(_) | Self::Resize { .. } | Self::Rotate(_) => round.radius,
        }
    }
}

/// How far a round body that lies on its side goes up as its radius grows.
fn rise(axis: Axis, grown: f64) -> DVec3 {
    if axis == Axis::Z {
        DVec3::ZERO
    } else {
        DVec3::Z * grown
    }
}

/// How far off the points of a mesh may be, as they are in single precision.
pub fn rounding([min, max]: [DVec3; 2]) -> f64 {
    let furthest = min.abs().max(max.abs()).max_element();
    TOLERANCE.max(2.0 * furthest * f64::from(f32::EPSILON))
}
