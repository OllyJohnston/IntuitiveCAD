//! Repeating a hole evenly spaced, from asking for that until it is kept or given up.

use std::cmp::Ordering;

use glam::DVec3;

use super::{CLOSE, Digging, Outline, Way, asked_of, outside};
use crate::kernel::protocol::{Hole, HoleEdit, HoleRow, KernelCommand};
use crate::repeating::{self, Fit, Repeating};
use crate::shape_maker::tidy;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::End;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::measure::Measure;
use crate::viewport::mesh::{Mesh, bounds_of};
use crate::viewport::picking::Ray;

/// How many holes there can be that belong together for there to be more of them.
pub const MOST: usize = repeating::MOST as usize - 1;

/// More holes like one, or like all that belong together with that if so chosen. The ways are those of
/// what it is in, as numbers from 0 to 2.
#[derive(Clone, Debug)]
pub struct Drilling {
    hole: Digging,
    /// Whether all that belong together are repeated.
    takes_all: bool,
    /// How far the others are from this one, as those sides lie.
    others: Vec<DVec3>,
    /// From the middle of each hole to the middle of the next, as those sides lie.
    row: Repeating,
    /// The middle of the hole.
    middle: DVec3,
    /// How far all that is repeated reaches, and how far the one hole does from its middle.
    pub(super) size: DVec3,
    half: DVec3,
    /// Whether it is of any use to go each way.
    can_go: [bool; 3],
}

impl Drilling {
    pub fn start(hole: Hole, mesh: &Mesh, contact: &FloorContact, unit: LengthUnit) -> Self {
        Self::lay_out(Digging::start(hole, mesh, contact), false, unit)
    }

    fn lay_out(hole: Digging, takes_all: bool, unit: LengthUnit) -> Self {
        let (frame, reach) = hole.around;
        let (middle, half) = if hole.is_slanted() {
            let points = hole.shape_edges().flat_map(|(_, ends)| ends);
            let bounds = bounds_of(points.map(|point| frame.to_own(point)));
            let [min, max] = bounds.unwrap_or_default();
            (min.midpoint(max), (max - min) / 2.0)
        } else {
            let [min, max] = hole.extent();
            (min.midpoint(max), (max - min) / 2.0)
        };
        let row = hole.hole.row.iter();
        let others = row.map(|away| frame.to_own(frame.to_world(DVec3::ZERO) + *away));
        let others: Vec<_> = others.collect();
        let more = others.iter().filter(|_| takes_all);
        let middles = more.map(|away| middle + *away).chain([middle]);
        let all = bounds_of(middles).unwrap_or([middle; 2]);
        let [min, max] = [all[0] - half, all[1] + half];
        let size = max - min;

        let can_go = ways_to_go(&hole);
        let room = |way: usize, end| outside(reach, end, way) - outside([min, max], end, way);
        // Whether one after it can be anywhere that way without being where there is one already.
        let is_free = |way: usize, end| {
            let is_ahead = |away: &DVec3| match end {
                End::Min => away[way] < -CLOSE,
                End::Max => away[way] > CLOSE,
            };
            let is_beside = |away: &DVec3| {
                is_beside(*away, {
                    let mut size = size;
                    size[way] = f64::INFINITY;
                    size
                })
            };
            let is_taken = |away: &DVec3| is_ahead(away) && !is_beside(away);
            takes_all
                || others.is_empty()
                || room(way, end) >= size[way] && !others.iter().any(is_taken)
        };
        let ways = (0..3).filter(|way| can_go[*way]);
        let ways = ways.flat_map(|way| [(way, End::Max), (way, End::Min)]);
        // The first of those that are as good.
        let best = ways.reduce(|best, next| {
            let is_better = match is_free(next.0, next.1).cmp(&is_free(best.0, best.1)) {
                Ordering::Equal => room(next.0, next.1) > room(best.0, best.1) + CLOSE,
                other => other.is_gt(),
            };
            if is_better { next } else { best }
        });
        let (along, towards) = best.unwrap_or((0, End::Max));
        let most = room(along, towards);
        let there = u32::try_from(others.len()).unwrap_or(repeating::MOST);
        let mut row = Repeating::of_points(
            hole.body(),
            middle,
            (Axis::ALL[along], towards == End::Min),
            if takes_all {
                repeating::MOST / (1 + there)
            } else {
                repeating::MOST.saturating_sub(there)
            },
        );
        // As wide a space as there is hole, unless there is no room for that.
        let step = tidy(2.0 * size[along], unit);
        if size[along] * f64::from(row.number() - 1) > most {
            // Then not even side by side, so one is as many as there may be room for.
            row.set_number(repeating::FEWEST);
        }
        let further = f64::from(row.number() - 1);
        if step * further > most {
            // As much between them as there is beyond the last one.
            let left = most - size[along] * further;
            let between = left / (further + 1.0);
            let between = if between > CLOSE {
                tidy(between, unit)
            } else {
                0.0
            };
            row.set_gap(size[along] + between);
        } else {
            row.set_gap(step);
        }
        Self {
            hole,
            takes_all,
            others,
            row,
            middle,
            size,
            half,
            can_go,
        }
    }

    pub fn digging(&self) -> &Digging {
        &self.hole
    }

    /// How many belong together, if there is a choice between one and all of them.
    pub fn all(&self) -> Option<u32> {
        let all = u32::try_from(1 + self.others.len()).ok()?;
        (2..=repeating::MOST / repeating::FEWEST)
            .contains(&all)
            .then_some(all)
    }

    pub fn takes_all(&self) -> bool {
        self.takes_all
    }

    /// Repeats all that belong together, or only the one that was chosen. That starts afresh, as they
    /// take up another amount of room.
    pub fn set_takes_all(&mut self, takes_all: bool, unit: LengthUnit) {
        if takes_all != self.takes_all {
            *self = Self::lay_out(self.hole.clone(), takes_all, unit);
        }
    }

    /// From one middle to the next, and from the first to the last.
    pub fn row(&self) -> &Repeating {
        &self.row
    }

    /// The numbers can be changed there, but the way that it goes only here.
    pub fn row_mut(&mut self) -> &mut Repeating {
        &mut self.row
    }

    /// What the ways are called that it can go.
    pub fn ways(&self) -> Vec<Axis> {
        let called = self.hole.around.0.called();
        let mut ways: Vec<_> = (0..3)
            .filter(|way| self.can_go[*way])
            .map(|way| called[way])
            .collect();
        ways.sort_by_key(|axis| *axis as usize);
        ways
    }

    /// What the way that it goes is called.
    pub fn along(&self) -> Axis {
        self.hole.around.0.called()[self.row.along() as usize]
    }

    pub fn set_along(&mut self, axis: Axis) {
        let called = self.hole.around.0.called();
        let way = (0..3).find(|way| called[*way] == axis && self.can_go[*way]);
        if let Some(way) = way {
            self.row.set_along(Axis::ALL[way]);
        }
    }

    /// How much there is between one and the next.
    pub fn fit(&self) -> Fit {
        let is_where_one_is = |place: DVec3| {
            let mut others = self.others.iter();
            others.any(|away| !is_beside(place - *away, self.size))
        };
        if !self.takes_all && self.row.places().into_iter().any(is_where_one_is) {
            return Fit::Overlapping;
        }
        Fit::of(self.row.gap() - self.size[self.row.along() as usize])
    }

    /// What to ask of the kernel to have them.
    pub fn command(&self) -> KernelCommand {
        let next = self.row.places().first().copied().unwrap_or_default();
        let row = HoleRow {
            more: self.row.number() - 1,
            // They were cut before that was turned.
            by: self.hole.hole.turn.transpose() * self.in_world(next),
            only: (!self.takes_all && !self.others.is_empty()).then_some(self.hole.hole.place),
        };
        asked_of(&self.hole.hole, HoleEdit::Repeat(row))
    }

    /// How far something is that is this far as the sides lie.
    fn in_world(&self, away: DVec3) -> DVec3 {
        let (frame, _) = self.hole.around;
        frame.to_world(away) - frame.to_world(DVec3::ZERO)
    }

    /// The edges of all the holes that are going to be new.
    pub fn outline(&self, eye: DVec3) -> Outline {
        let places = self.row.places().into_iter();
        let places = places.map(|place| self.in_world(place));
        let repeated = if self.takes_all {
            self.hole.outline(eye)
        } else {
            self.hole.shape_outline(eye)
        };
        repeated.at_each(places)
    }

    /// The middle of the hole on the side that it opens at towards a viewer, and the way that is.
    fn opening(&self, eye: DVec3) -> Option<(DVec3, usize)> {
        let (way, end) = self.hole.opening(eye)?;
        let mut on = self.middle;
        on[way] = self.hole.around.1[end as usize][way];
        Some((on, way))
    }

    /// The edge of the last hole furthest along, on the side that it opens at towards a viewer, and
    /// which way it goes from there.
    pub fn tip(&self, eye: DVec3) -> Option<(DVec3, DVec3)> {
        let along = self.row.along() as usize;
        let towards = self.row.last().normalize_or_zero();
        let on = self.opening(eye)?.0 + self.row.last() + towards * self.half[along];
        Some((self.hole.around.0.to_world(on), self.in_world(towards)))
    }

    /// How far along the ray the last one can be taken hold of, if it can be there.
    pub fn grip_under(&self, ray: Ray) -> Option<f64> {
        let origin = ray.origin - self.in_world(self.row.last());
        self.hole.grip_under(Ray { origin, ..ray })
    }

    fn seen_from_sides(&self, ray: Ray) -> Ray {
        let (frame, _) = self.hole.around;
        let origin = frame.to_own(ray.origin);
        Ray {
            origin,
            direction: frame.to_own(ray.origin + ray.direction) - origin,
        }
    }

    /// Takes hold of the last one, or of the arrow beside it.
    pub fn grab(&mut self, ray: Ray) {
        if let Some((on, _)) = self.opening(ray.origin) {
            let near = on + self.row.last();
            let ray = self.seen_from_sides(ray);
            self.row.grab(repeating::Hold::Last, near, ray);
        }
    }

    /// Follows the pointer with the last one. From the first to there comes out as whole steps.
    pub fn drag(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        if let Some((last, _)) = self.row.aimed_at(self.seen_from_sides(ray)) {
            let last = self.row.in_steps(last, snap, unit);
            self.row.put_last(last);
        }
    }

    /// From one middle to the next, and from the first to the last, on the side that they open at towards
    /// a viewer. The lines are this far beside the holes and beside each other, to leave those in view.
    pub fn measures(&self, eye: DVec3, beside: f64) -> Vec<Measure> {
        let Some((on, open)) = self.opening(eye) else {
            return Vec::new();
        };
        let (frame, reach) = self.hole.around;
        let way = self.row.along() as usize;
        let mut away = DVec3::ZERO;
        if let Some(across) = (0..3).find(|other| *other != way && *other != open) {
            let inwards = reach[0].midpoint(reach[1])[across] - on[across];
            away[across] = 1_f64.copysign(inwards);
        }
        let half = self.half.dot(away.abs());
        let is_pair = self.row.number() == repeating::FEWEST;
        let outermost = if is_pair { 1.0 } else { 2.0 };
        let measure = |lines: f64, to: DVec3, length| {
            let line = |lines: f64| on + away * (half + lines * beside);
            let ends = [line(lines), line(lines) + to];
            // Away from the arrow, which is at the end.
            let near = to * 0.4;
            Measure {
                along: self.along(),
                ends: ends.map(|end| frame.to_world(end)),
                length,
                out: Some([on + near, line(outermost) + near].map(|at| frame.to_world(at))),
                name: None,
            }
        };
        let next = self.row.places().first().copied().unwrap_or_default();
        let step = measure(1.0, next, self.row.gap());
        if is_pair {
            return vec![step];
        }
        vec![step, measure(2.0, self.row.last(), self.row.overall())]
    }
}

/// Whether two boxes of this size that are so far apart have none of their room in common.
fn is_beside(away: DVec3, size: DVec3) -> bool {
    away.abs().cmpgt(size - CLOSE).any()
}

/// The ways that take a hole somewhere else in what it is in, rather than further into that or on
/// along itself.
fn ways_to_go(hole: &Digging) -> [bool; 3] {
    let is_between = if hole.is_slanted() {
        let open = (0..3).filter(|way| hole.ways[*way] != Way::Between);
        let open: Vec<_> = open
            .map(|way| hole.frame.direction(Axis::ALL[way]))
            .collect();
        Axis::ALL.map(|way| {
            let way = hole.around.0.direction(way);
            open.iter()
                .all(|open| open.dot(way).abs() < super::SAME_WAY)
        })
    } else {
        hole.ways.map(|way| way == Way::Between)
    };
    if is_between.contains(&true) {
        return is_between;
    }
    // One in a corner has nothing on either side of it any way.
    let is_through = hole.ways.map(|way| way == Way::Through);
    if hole.is_slanted() || is_through == [true; 3] {
        [true; 3]
    } else {
        is_through.map(|is_through| !is_through)
    }
}
