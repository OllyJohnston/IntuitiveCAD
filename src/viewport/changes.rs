//! The ways to change a body that is in place, and what each makes of a mesh. The kernel works the
//! same changes out exactly, a moment later.

use std::sync::Arc;

use glam::{DVec2, DVec3};
use serde::{Deserialize, Serialize};

use super::axes::Axis;
use super::finish::Coat;
use super::floor_contact::FloorContact;
use super::frame::OwnBox;
use super::mesh::Mesh;
use super::polygon::Polygon;
use super::rotation::Rotation;
use super::round::Round;
use super::sizes::position_of;
use super::slot::RoundEnds;
use super::stretch::{Remake, Stretch};
use super::timber::{Mitre, Reseat, Timber};
use super::wedge::Slope;
use crate::units::LengthUnit;

/// Exact lengths that are closer than this many millimetres are the same.
const TOLERANCE: f64 = 1e-5;

/// One of the two sides of a body along one of its own axes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum End {
    Min,
    Max,
}

impl End {
    pub const ALL: [Self; 2] = [Self::Min, Self::Max];

    pub fn opposite(self) -> Self {
        match self {
            Self::Min => Self::Max,
            Self::Max => Self::Min,
        }
    }
}

/// One size of a body, along its own axes. Turning the body takes those along with it, so this is
/// still the same size however it stands.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Size {
    /// How far it reaches along an axis. The side at that end moves to change it, and the opposite
    /// one stays where it is.
    Along(Axis, End),
    /// The same, for a side that cannot move by itself, as something slopes away from it. All of the
    /// body stretches along with it instead, which leaves every flat side flat.
    Stretched(Axis, End),
    /// How wide a body is that is round about an axis. It stays centred, but one that does not stand
    /// upright keeps its lowest point where it is.
    Diameter(Axis),
    /// How far a body with equal sides about its own Z reaches along one of the axes across that. All of
    /// them move alike, in the same way as those of a round body.
    Across(Axis),
}

impl Size {
    /// What to call it when it goes most nearly along the axis `called`.
    pub fn name(self, called: Axis) -> &'static str {
        match (self, called) {
            (Self::Diameter(_), _) => "Diameter",
            (_, Axis::X) => "Width",
            (_, Axis::Y) => "Depth",
            (_, Axis::Z) => "Height",
        }
    }

    /// How much of it is only what stands out of the body at either end, which stays as long as it is.
    pub fn standing_out(self, own: &OwnBox) -> [f64; 2] {
        match self {
            Self::Along(axis, _) => own.standing_out_along(axis),
            Self::Stretched(..) | Self::Diameter(_) | Self::Across(_) => [0.0; 2],
        }
    }

    /// What there is to keep to for it to be another length.
    pub fn kept(self, own: &OwnBox) -> Kept {
        let Self::Along(axis, _) = self else {
            return Kept::default();
        };
        let round = own.round_ends;
        let round_along = round.filter(|round| round.along == axis);
        Kept {
            ends: round_along.map_or(self.standing_out(own), |round| {
                [own.size(round.across) / 2.0; 2]
            }),
            are_round: round_along.is_some(),
            below: round
                .filter(|round| round.across == axis)
                .map(|round| own.size(round.along)),
        }
    }

    /// How big it is, for a body that just fits inside this box of its own.
    pub fn within(self, own: &OwnBox) -> f64 {
        let [min, max] = own.reach;
        let axis = match self {
            Self::Along(axis, _) | Self::Stretched(axis, _) | Self::Across(axis) => axis,
            Self::Diameter(Axis::X) => Axis::Y,
            Self::Diameter(Axis::Y | Axis::Z) => Axis::X,
        };
        (max - min)[axis as usize]
    }

    /// What becomes of that box for the size to be another length.
    pub fn fitted(self, own: &OwnBox, length: f64) -> OwnBox {
        match self {
            Self::Along(axis, end) | Self::Stretched(axis, end) => {
                own.with_length(axis, end, length)
            }
            Self::Diameter(axis) => {
                let grown = (length - self.within(own)) / 2.0;
                let across = (DVec3::ONE - axis.direction()) * grown;
                OwnBox {
                    frame: own.frame.moved(rise(own.frame.direction(axis), grown)),
                    reach: [own.reach[0] - across, own.reach[1] + across],
                    ..*own
                }
            }
            Self::Across(_) => own.polygon.map_or(*own, |polygon| {
                let factor = length / self.within(own);
                let across = polygon.across * factor;
                own.with_polygon(polygon, Polygon { across, ..polygon })
            }),
        }
    }

    /// How far a body with equal sides reaches further one of the ways across it for each millimetre that
    /// this size grows.
    pub fn goes_out(self, own: &OwnBox, outwards: DVec3) -> f64 {
        let [x, y, _] = own.frame.directions();
        let way = DVec2::new(x.dot(outwards), y.dot(outwards));
        let reach = own
            .polygon
            .map_or(0.0, |polygon| polygon.upright().reach_along(way));
        let length = self.within(own);
        (reach + self.lift(own, 2.0 * length).dot(outwards)) / length
    }

    /// How far up the middle of the body goes for that.
    pub fn lift(self, own: &OwnBox, length: f64) -> DVec3 {
        let [before, after] = [*own, self.fitted(own, length)];
        after.frame.to_world(DVec3::ZERO) - before.frame.to_world(DVec3::ZERO)
    }
}

/// What a size of a body has to leave as it is.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Kept {
    /// How much of it at either end stays as long as that is.
    pub ends: [f64; 2],
    /// Whether that is because the body is round there, rather than for what stands out of it.
    pub are_round: bool,
    /// What it has to be less than for the ends of the body to stay round, if they are.
    pub below: Option<f64>,
}

impl Kept {
    /// How much it takes up.
    pub fn taken(self) -> f64 {
        self.ends.iter().sum()
    }

    /// Why a body cannot be made this long, in words for the user, if there has to be this much left
    /// beside what is kept.
    pub fn objection(self, length: f64, least: f64, unit: LengthUnit) -> Option<String> {
        let taken = self.taken();
        let is_too_long = |below: &f64| length > below - least;
        if let Some(below) = self.below.filter(is_too_long) {
            return Some(format!(
                "It has to be narrower than its length of {} for its ends to stay round.",
                unit.describe(below)
            ));
        }
        let is_too_short = taken > 0.0 && length < taken + least;
        is_too_short.then(|| {
            if self.are_round {
                let taken = unit.describe(taken);
                format!("It has to be longer than its width of {taken} for its ends to stay round.")
            } else {
                taken_up(self.ends, unit)
            }
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Change {
    Move(DVec3),
    /// Gives a body one new size, in millimetres.
    Resize {
        size: Size,
        /// The axis that it went most nearly along, which it is called after.
        called: Axis,
        length: f64,
    },
    /// Makes all of a body this many times as big, keeping the point it is placed by.
    Scale(f64),
    Rotate(Rotation),
    /// Slopes one end of a timber, whatever it was like before.
    Mitre(Mitre),
    /// Gives the slope of a wedge a new angle.
    Slope(Slope),
    /// Makes a body look like something else, and leaves its shape alone.
    Coat(Coat),
}

impl Change {
    /// What becomes of the box of its own that a body placed by its `position` is in, unless it is
    /// turned.
    pub fn own_box(self, own: OwnBox, position: DVec3) -> OwnBox {
        let OwnBox { frame, reach, .. } = own;
        match self {
            Self::Rotate(_) | Self::Coat(_) => own,
            Self::Mitre(mitre) => own.mitred(mitre).unwrap_or(own),
            Self::Slope(slope) => slope.as_resize(&own).own_box(own, position),
            Self::Move(by) => OwnBox {
                frame: frame.moved(by),
                ..own
            },
            Self::Scale(factor) => OwnBox {
                round_ends: own.round_ends.map(|round| RoundEnds {
                    kept: round.kept.map(|kept| kept * factor),
                    ..round
                }),
                frame: frame.scaled(position, factor),
                reach: reach.map(|corner| corner * factor),
                standing_out: own.standing_out.map(|depth| depth * factor),
                polygon: own.polygon.map(|polygon| Polygon {
                    across: polygon.across * factor,
                    ..polygon
                }),
                ..own
            },
            Self::Resize { size, length, .. } => size.fitted(&own, length),
        }
    }

    /// Whether some sides move and others do not, so that rounded and bevelled edges between them have
    /// to be made again. That takes the kernel.
    pub fn is_uneven(self) -> bool {
        match self {
            Self::Resize { .. } | Self::Mitre(_) | Self::Slope(_) => true,
            Self::Move(_) | Self::Scale(_) | Self::Rotate(_) | Self::Coat(_) => false,
        }
    }

    /// Whether only the kernel can tell what becomes of a body.
    pub fn takes_kernel(self, mesh: &Mesh) -> bool {
        // Both of its round ends get wider as well.
        let is_across = |round: RoundEnds| matches!(self, Self::Resize { size: Size::Along(axis, _), .. } if axis == round.across);
        mesh.sharp.is_some() && self.is_uneven() || mesh.round_ends.is_some_and(is_across)
    }

    /// The same body after the change, unless nothing is left of it or only the kernel can tell.
    pub fn apply(self, mesh: &Mesh, contact: &FloorContact) -> Option<(Mesh, FloorContact)> {
        if let Self::Rotate(rotation) = self {
            return rotation.apply(mesh, contact);
        }
        if self.takes_kernel(mesh) {
            return None;
        }
        let position = position_of(mesh, contact);
        let Some(sharp) = &mesh.sharp else {
            return self.apply_about(position, mesh, contact);
        };
        let (mut changed, contact) = self.apply_about(position, mesh, contact)?;
        let sharp = self.apply_about(position, &sharp.mesh, &sharp.contact)?;
        changed.sharp = Some(Arc::new(sharp.into()));
        Some((changed, contact))
    }

    /// The same for a body placed by its `position`, unless it is turned.
    fn apply_about(
        self,
        position: DVec3,
        mesh: &Mesh,
        contact: &FloorContact,
    ) -> Option<(Mesh, FloorContact)> {
        let own = OwnBox::of(mesh, contact);
        if let Self::Slope(slope) = self {
            slope.applied(mesh, &own)?;
            return slope.as_resize(&own).apply_about(position, mesh, contact);
        }
        let goes_to = |point| self.goes_to(point, &own, position);
        let after = self.own_box(own, position);
        if let Some(mitres) = after.mitres
            && Timber::new(&after, mitres.along).shortest() <= 0.0
        {
            return None;
        }
        let mut changed = match self {
            Self::Rotate(_) | Self::Slope(_) => return None,
            Self::Coat(coat) => return Some((mesh.coated(coat, &own), contact.clone())),
            Self::Move(by) => mesh.moved(by),
            Self::Scale(_) => mesh.reshaped(goes_to),
            Self::Resize { .. } => mesh.with_points(goes_to),
            Self::Mitre(mitre) => {
                mitre.applied(mesh, &own)?;
                mesh.with_points(goes_to)
            }
        };
        for round in &mut changed.rounds {
            round.radius = self.radius(round, &own);
        }
        match self {
            Self::Scale(factor) => {
                changed.carry_finishes(|finish| finish.scaled(position, factor));
                for blended in &mut changed.blends {
                    blended.blending.size *= factor;
                }
            }
            Self::Resize {
                size: size @ (Size::Diameter(_) | Size::Across(_)),
                length,
                ..
            } => {
                let up = size.lift(&own, length);
                changed.carry_finishes(|finish| finish.moved(up));
            }
            _ => {}
        }
        if let Self::Resize { size, length, .. } = self
            && let Size::Stretched(axis, end) = size
        {
            let stretch = Stretch::new(&own, axis, end, length);
            changed.turn_sides(|normal| stretch.normal(normal));
        }
        if let Self::Mitre(_) = self
            && let Some(reseat) = Reseat::new(&own, &after)
        {
            changed.turn_sides(|normal| reseat.normal(normal));
        }
        if let Self::Resize { .. } | Self::Mitre(_) = self {
            // It takes the kernel to work that out.
            changed.middle = None;
            let bounds = if own.frame.is_square() {
                after.bounds()
            } else {
                changed.exact_bounds()?
            };
            changed = changed.settled(bounds, 0.0);
        }
        changed.put_in(after);
        let contact = FloorContact::of(&changed)?;
        Some((changed, contact))
    }

    /// What becomes of a point of a body, unless that is turned.
    pub fn goes_to(self, point: DVec3, own: &OwnBox, position: DVec3) -> DVec3 {
        let is_along = matches!(self, Self::Resize { size, .. } if matches!(size, Size::Along(..)));
        if is_along || matches!(self, Self::Mitre(_)) {
            let after = self.own_box(*own, position);
            if let Some(reseat) = Reseat::new(own, &after) {
                return reseat.point(point);
            }
        }
        match self {
            Self::Move(by) => point + by,
            // Where a turn takes a point depends on more than these.
            Self::Rotate(_) | Self::Mitre(_) | Self::Coat(_) => point,
            Self::Slope(slope) => slope.as_resize(own).goes_to(point, own, position),
            Self::Scale(factor) => position + (point - position) * factor,
            Self::Resize { size, length, .. } => {
                let grown = length - size.within(own);
                match size {
                    Size::Stretched(axis, end) => Stretch::new(own, axis, end, length).point(point),
                    Size::Along(axis, end) => {
                        let moving = own.kept_at(axis, end) + own.rounding();
                        let is_moving = own.depth(point, axis, end) < moving;
                        let outwards = own.frame.outwards(axis, end);
                        point + outwards * if is_moving { grown } else { 0.0 }
                    }
                    Size::Diameter(axis) => {
                        let grown = grown / 2.0;
                        let along = own.frame.direction(axis);
                        let across = (point - own.middle()).reject_from_normalized(along);
                        let radius = size.within(own) / 2.0;
                        let is_outside = across.length() > radius - own.rounding();
                        let outwards = if is_outside {
                            across.normalize_or_zero()
                        } else {
                            DVec3::ZERO
                        };
                        point + outwards * grown + rise(along, grown)
                    }
                    Size::Across(_) => {
                        let after = size.fitted(own, length);
                        let (Some(before), Some(sized)) = (own.polygon, after.polygon) else {
                            return point;
                        };
                        let [x, y, _] = own.frame.directions();
                        let off = own.frame.to_own(point).truncate() - own.middle_of(before);
                        let by = before
                            .upright()
                            .goes_out(off, sized.to_flat(), own.rounding());
                        point + x * by.x + y * by.y + size.lift(own, length)
                    }
                }
            }
        }
    }

    /// The new radius of a round side of a body.
    fn radius(self, round: &Round, own: &OwnBox) -> f64 {
        match self {
            Self::Scale(factor) => round.radius * factor,
            Self::Resize {
                size: size @ Size::Diameter(_),
                length,
                ..
            } if (round.radius - size.within(own) / 2.0).abs() < TOLERANCE => length / 2.0,
            Self::Move(_)
            | Self::Resize { .. }
            | Self::Rotate(_)
            | Self::Mitre(_)
            | Self::Slope(_)
            | Self::Coat(_) => round.radius,
        }
    }
}

/// Why a body cannot be made that small, in words for the user, given how much of it stands out at
/// either end.
pub fn taken_up(standing_out: [f64; 2], unit: LengthUnit) -> String {
    let all = unit.describe(standing_out.iter().sum());
    if standing_out.iter().all(|&standing| standing > 0.0) {
        format!("The parts standing out take {all} of that.")
    } else {
        format!("The part standing out takes {all} of that.")
    }
}

/// How far a body that is round about this direction goes up as its radius grows, so that its lowest
/// point stays where it is. One that stands upright does not.
pub fn rise(along: DVec3, grown: f64) -> DVec3 {
    DVec3::Z * grown * slope(along)
}

/// How far the lowest point of a round body that goes this way is below its middle there, for each
/// millimetre of its radius.
pub fn slope(along: DVec3) -> f64 {
    DVec3::Z.reject_from_normalized(along).length()
}

/// How far off the points of a mesh may be, as they are in single precision.
pub fn rounding([min, max]: [DVec3; 2]) -> f64 {
    let furthest = min.abs().max(max.abs()).max_element();
    TOLERANCE.max(2.0 * furthest * f64::from(f32::EPSILON))
}
