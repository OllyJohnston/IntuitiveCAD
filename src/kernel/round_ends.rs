//! Bodies that are round at two opposite ends and straight in between, which they stay when they get
//! another size.

use cadrum::{Face, SurfaceKind};
use glam::{DVec2, DVec3};

use super::shape::{IN_THE_WAY, Outcome, Shape, is_along, is_same};
use super::tessellator::DETAIL;
use crate::viewport::axes::Axis;
use crate::viewport::changes::End;
use crate::viewport::frame::OwnBox;
use crate::viewport::slot::{RoundEnds, Slot};

impl Shape {
    /// Whether any side of it is round, but perhaps not all the way.
    pub fn is_partly_round(&self) -> bool {
        self.solid.iter_face().any(|face| radius_of(face).is_some())
    }

    /// Which ends of a body in this box of its own are round, if two opposite ones are and all of it is
    /// between those.
    pub fn round_ends(&self, own: &OwnBox) -> Option<RoundEnds> {
        let all = Axis::ALL.into_iter();
        let all = all.flat_map(|along| Axis::ALL.map(|across| (along, across)));
        let mut wider = all.filter(|(along, across)| own.size(*along) > own.size(*across));
        let ends = wider.find_map(|(along, across)| {
            let kept = [own.size(across) / 2.0; 2];
            let ends = RoundEnds {
                along,
                across,
                kept,
            };
            self.has(&ends, own).then_some(ends)
        })?;
        let kept = End::ALL.map(|end| self.kept_at_round_end(&ends, own, end));
        Some(RoundEnds { kept, ..ends })
    }

    /// How far in from a round end the body can be made longer, with nothing but straight sides there.
    fn kept_at_round_end(&self, ends: &RoundEnds, own: &OwnBox, end: End) -> f64 {
        let along = own.frame.direction(ends.along);
        let is_outside = |face: &Face| {
            let mut all = End::ALL.into_iter();
            all.any(|end| is_round_end(face, ends, own, end))
        };
        let faces = self.solid.iter_face().filter(|face| !is_outside(face));
        let taken = faces.filter_map(|face| {
            let flat = face.surface().filter(|own| own.kind == SurfaceKind::Plane);
            if flat.is_some_and(|flat| flat.axis_z.dot(along).abs() < 1e-9) {
                return None;
            }
            let points = face.iter_edge();
            let points = points.flat_map(|edge| edge.approximation_segments(DETAIL));
            let depths = points.map(|point| own.depth(point, ends.along, end));
            // Round ones go on a little beyond the lines that stand in for them.
            let beyond = if flat.is_some() {
                0.0
            } else {
                DETAIL.deflection_linear
            };
            let nowhere = [f64::INFINITY, f64::NEG_INFINITY];
            let [least, most] = depths.fold(nowhere, |[least, most], depth| {
                [least.min(depth), most.max(depth)]
            });
            Some([least - beyond, most + beyond])
        });
        let mut taken: Vec<_> = taken.collect();
        taken.sort_by(|[a, _], [b, _]| a.total_cmp(b));
        taken
            .iter()
            .fold(ends.kept_at(end), |kept, &[least, most]| {
                if least <= kept { kept.max(most) } else { kept }
            })
    }

    fn has(&self, ends: &RoundEnds, own: &OwnBox) -> bool {
        let is_round = |end| {
            let mut faces = self.solid.iter_face();
            faces.any(|face| is_round_end(face, ends, own, end))
        };
        let across = |point: DVec3| {
            let point = own.frame.to_own(point) - own.reach[0].midpoint(own.reach[1]);
            DVec2::new(point[ends.along as usize], point[ends.across as usize])
        };
        let slot = Slot::of(DVec2::new(own.size(ends.along), own.size(ends.across)));
        End::ALL.into_iter().all(is_round)
            && self.solid.iter_edge().all(|edge| {
                let points = [edge.start_point(), edge.end_point()];
                points
                    .iter()
                    .all(|at| slot.off(across(*at)) < own.rounding())
            })
    }

    /// Moves one of the straight sides between two round ends, which then are as wide as that makes the
    /// body. It stays as long as it was, and all that is in the middle of it or of either end stays there.
    pub(super) fn with_round_ends_wider(
        &self,
        own: &OwnBox,
        (across, end): (Axis, End),
        width: f64,
    ) -> Outcome<Self> {
        let ends = own.round_ends.ok_or(IN_THE_WAY)?;
        let radius = own.size(across) / 2.0;
        let grown = width / 2.0 - radius;
        let is_straight = |face: &Face| {
            face.surface().is_some_and(|surface| {
                surface.kind == SurfaceKind::Plane
                    && is_along(surface.axis_z, own.frame.direction(across))
                    && End::ALL.into_iter().any(|end| {
                        let looks_out = face.project(face.center()).1;
                        let looks_out = looks_out.dot(own.frame.outwards(across, end)) > 0.0;
                        looks_out && is_same(own.depth(surface.origin, across, end), 0.0)
                    })
            })
        };
        let is_round = |face: &Face| {
            let mut all = End::ALL.into_iter();
            all.any(|end| is_round_end(face, &ends, own, end))
        };
        let faces = self.solid.iter_face();
        let faces: Vec<_> = faces
            .filter(|face| is_straight(face) || is_round(face))
            .collect();
        let gain = faces.iter().map(|face| {
            let wider = if is_round(face) {
                grown / (2.0 * radius)
            } else {
                0.0
            };
            face.area() * grown * (1.0 + wider)
        });
        let wider = self.with_faces_offset(&faces, grown, gain.sum());
        let wider = self.becomes(wider.ok_or(IN_THE_WAY)?);
        let wider = wider.moved_by(own.frame.outwards(across, end) * grown)?;

        // That has made it longer at both ends too.
        let length = own.size(ends.along);
        let mut now = own.with_length(across, end, width);
        for end in End::ALL {
            now = now.with_length(ends.along, end, now.size(ends.along) + grown);
        }
        now.round_ends = Some(RoundEnds {
            kept: ends.kept.map(|kept| kept + grown),
            ..ends
        });
        End::ALL
            .into_iter()
            .zip([length + grown, length])
            .try_fold(wider, |body, (end, length)| {
                let shorter = body.with_end_moved(&now, ends.along, end, length)?;
                now = now.with_length(ends.along, end, length);
                Ok(shorter)
            })
    }
}

fn radius_of(face: &Face) -> Option<f64> {
    match face.surface()?.kind {
        SurfaceKind::Cylinder { radius } => Some(radius),
        _ => None,
    }
}

/// Whether a face goes round one end of a body that is round there.
fn is_round_end(face: &Face, ends: &RoundEnds, own: &OwnBox, end: End) -> bool {
    let RoundEnds { along, across, .. } = *ends;
    let radius = own.size(across) / 2.0;
    let is_as_wide = radius_of(face).is_some_and(|own| is_same(own, radius));
    is_as_wide
        && face.surface().is_some_and(|surface| {
            let axis = surface.axis_z;
            let mut ways = [along, across].into_iter();
            let (near, looks_out) = face.project(own.frame.to_world(own.reach[end as usize]));
            ways.all(|way| axis.dot(own.frame.direction(way)).abs() < 1e-9)
                && is_same(own.depth(surface.origin, along, end), radius)
                && is_same(own.depth(surface.origin, across, end), radius)
                && looks_out.dot(near - surface.origin) > 0.0
        })
}
