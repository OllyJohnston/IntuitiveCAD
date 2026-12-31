//! Drawing an outline corner by corner, until it is closed.

use std::iter;

use glam::DVec2;

use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::traced::{FEWEST, Fault, Traced, fault_to};

/// Ways that differ by less than this are square to one of the axes.
const STRAIGHT: f64 = 1e-12;
/// Between the ways that a side is pulled to, in degrees.
const PULLS_APART: f64 = 45.0;

/// What a place was pulled onto.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pulled {
    /// Where the outline began, which closes it.
    Start,
    /// This much further round than the last side goes, in halves of a square corner. The first side
    /// goes by the way of the face that comes first.
    Turned(u32),
    /// The same way as along the face.
    Along(usize),
    /// Level with the corner with this number.
    InLine(usize),
    Edge,
    Middle,
}

/// Where things are on a side that places can be pulled onto.
#[derive(Clone, Copy, Debug)]
pub struct Ground {
    /// The lowest and the highest corner of the side.
    pub reach: [DVec2; 2],
    /// How near is near enough.
    pub near: f64,
    pub snap: Snap,
    pub unit: LengthUnit,
}

/// A line to be pulled onto that is this far along one way.
#[derive(Clone, Copy, Debug)]
struct Mark {
    way: usize,
    at: f64,
    pulled: Pulled,
}

impl Ground {
    /// The whole number of steps from the lowest corner that is nearest.
    fn stepped(&self, at: DVec2) -> DVec2 {
        let step = |way: usize| {
            let low = self.reach[0][way];
            low + self.snap.round(at[way] - low, self.unit)
        };
        DVec2::new(step(0), step(1))
    }

    /// The lines both ways that are near a place: through each corner, along the edges and through the
    /// middle.
    fn marks_near(&self, corners: impl Iterator<Item = (usize, DVec2)>, at: DVec2) -> Vec<Mark> {
        let [low, high] = self.reach;
        let corners = corners.map(|(number, corner)| (corner, Pulled::InLine(number)));
        let edges = [(low, Pulled::Edge), (high, Pulled::Edge)];
        let places = corners.chain(edges);
        let places = places.chain([(low.midpoint(high), Pulled::Middle)]);
        let marks = places.flat_map(|(place, pulled)| {
            [0, 1].map(|way| Mark {
                way,
                at: place[way],
                pulled,
            })
        });
        let is_near = |mark: &Mark| (mark.at - at[mark.way]).abs() <= self.near;
        marks
            .filter(|mark| self.snap.is_on && is_near(mark))
            .collect()
    }

    /// Where a corner goes that is wanted at a place, given all others, and what it is pulled onto each
    /// way.
    fn pulled(
        &self,
        corners: impl Iterator<Item = (usize, DVec2)>,
        at: DVec2,
    ) -> (DVec2, [Option<Pulled>; 2]) {
        let marks = self.marks_near(corners, at);
        let mut to = self.stepped(at);
        let pulls = [0, 1].map(|way| {
            let mark = nearest(&marks, way, at)?;
            to[way] = mark.at;
            Some(mark.pulled)
        });
        (to, pulls)
    }

    /// The same for only one of its ways.
    pub fn pull_along(
        &self,
        corners: impl Iterator<Item = (usize, DVec2)>,
        way: usize,
        at: f64,
    ) -> (f64, Option<Pulled>) {
        let (to, pulls) = self.pulled(corners, DVec2::splat(at));
        (to[way], pulls[way])
    }

    /// The same, with each thing that it is pulled onto only once.
    pub fn pull(
        &self,
        corners: impl Iterator<Item = (usize, DVec2)>,
        at: DVec2,
    ) -> (DVec2, Vec<Pulled>) {
        let (to, [one, other]) = self.pulled(corners, at);
        let other = other.filter(|_| one != other);
        (to, one.into_iter().chain(other).collect())
    }
}

/// The mark nearest to a place, of those along one way.
fn nearest(marks: &[Mark], way: usize, at: DVec2) -> Option<&Mark> {
    let along = marks.iter().filter(|mark| mark.way == way);
    along.min_by(|a, b| (a.at - at[way]).abs().total_cmp(&(b.at - at[way]).abs()))
}

/// The side that would come next.
#[derive(Clone, Debug, PartialEq)]
pub struct Next {
    pub at: DVec2,
    pub pulls: Vec<Pulled>,
    pub fault: Option<Fault>,
}

/// The corners that there are so far, and the next.
#[derive(Clone, Debug, Default)]
pub struct Path {
    placed: Vec<DVec2>,
    /// Where the pointer was on the side last.
    pointer: Option<DVec2>,
    /// How long the next side is to be, and how wide the corner before it, in degrees, if that was typed.
    length: Option<f64>,
    turn: Option<f64>,
    next: Option<Next>,
}

impl Path {
    pub fn placed(&self) -> &[DVec2] {
        &self.placed
    }

    pub fn next(&self) -> Option<&Next> {
        self.next.as_ref()
    }

    /// The side that would come next, from the last corner on.
    pub fn next_side(&self) -> Option<[DVec2; 2]> {
        Some([*self.placed.last()?, self.next.as_ref()?.at])
    }

    /// The typed length and angle.
    pub fn typed(&self) -> [Option<f64>; 2] {
        [self.length, self.turn]
    }

    /// Which way it is back along the last side, or if there is none yet the way of the face that comes
    /// first, in radians.
    fn base(&self) -> f64 {
        match self.placed[..] {
            [.., before, last] => (before - last).to_angle(),
            _ => 0.0,
        }
    }

    fn is_first_side(&self) -> bool {
        self.placed.len() < 2
    }

    /// How wide the corner before the next side is, in degrees: between that and the last one, or else
    /// from the way of the face that comes first.
    pub fn turned(&self) -> Option<f64> {
        let [from, to] = self.next_side()?;
        let turn = ((to - from).to_angle() - self.base()).to_degrees();
        let turn = turn.rem_euclid(360.0);
        // What is worked out can be just less than nothing.
        let turn = if 360.0 - turn < 1e-6 { 0.0 } else { turn };
        Some(if self.is_first_side() {
            turn
        } else {
            turn.min(360.0 - turn)
        })
    }

    /// Follows the pointer.
    pub fn aim(&mut self, pointer: DVec2, ground: &Ground) {
        self.pointer = Some(pointer);
        self.next = self.worked_out(pointer, ground);
    }

    fn aim_again(&mut self, ground: &Ground) {
        if let Some(pointer) = self.pointer {
            self.aim(pointer, ground);
        }
    }

    pub fn set_length(&mut self, length: Option<f64>, ground: &Ground) {
        self.length = length;
        self.aim_again(ground);
    }

    pub fn set_turn(&mut self, turn: Option<f64>, ground: &Ground) {
        self.turn = turn;
        self.aim_again(ground);
    }

    /// Places the next corner, unless something is wrong with it, and returns the outline if that closes
    /// it.
    pub fn place(&mut self) -> Option<Traced> {
        let next = self.next.take_if(|next| next.fault.is_none())?;
        if next.pulls.contains(&Pulled::Start) {
            return self.close();
        }
        self.placed.push(next.at);
        self.forget_typed();
        None
    }

    fn forget_typed(&mut self) {
        (self.length, self.turn, self.next) = (None, None, None);
    }

    pub fn can_close(&self) -> bool {
        self.closing_fault().is_none()
    }

    fn closing_fault(&self) -> Option<Fault> {
        Traced::new(self.placed.as_slice()).fault(SIZE_LIMITS.0)
    }

    /// The outline of all corners so far, if nothing is wrong with that. It takes them along.
    pub fn close(&mut self) -> Option<Traced> {
        if !self.can_close() {
            return None;
        }
        let path = std::mem::take(self);
        Some(Traced::new(path.placed))
    }

    /// Takes the last corner back.
    pub fn go_back(&mut self, ground: &Ground) {
        self.placed.pop();
        self.forget_typed();
        self.aim_again(ground);
    }

    fn worked_out(&self, pointer: DVec2, ground: &Ground) -> Option<Next> {
        let Some(&last) = self.placed.last() else {
            let (at, pulls) = ground.pull(iter::empty(), pointer);
            let fault = None;
            return Some(Next { at, pulls, fault });
        };
        let is_free = self.length.is_none() && self.turn.is_none();
        let start = self.placed[0];
        let is_at_start = is_free && pointer.distance(start) <= ground.near;
        if self.placed.len() >= FEWEST && is_at_start {
            return Some(Next {
                at: start,
                pulls: vec![Pulled::Start],
                fault: self.closing_fault(),
            });
        }
        let (at, pulls) = match (self.length, self.turn) {
            (Some(length), Some(turn)) => (last + self.towards(turn, pointer) * length, Vec::new()),
            (Some(length), None) => {
                let (way, pulled) = self.way_near(pointer, ground);
                (last + way * length, pulled.into_iter().collect())
            }
            (None, Some(turn)) => self.along(self.towards(turn, pointer), pointer, ground),
            (None, None) => self.free(pointer, ground),
        };
        if at.distance(last) < SIZE_LIMITS.0 {
            return None;
        }
        let fault = fault_to(&self.placed, at, SIZE_LIMITS.0);
        Some(Next { at, pulls, fault })
    }

    /// The way that makes a corner this wide, on the side of the last one that the pointer is on.
    fn towards(&self, turn: f64, pointer: DVec2) -> DVec2 {
        let last = self.placed[self.placed.len() - 1];
        let base = self.base();
        let is_other = DVec2::from_angle(base).perp_dot(pointer - last) < 0.0;
        let turn = if is_other && !self.is_first_side() {
            -turn
        } else {
            turn
        };
        way_at(base + turn.to_radians())
    }

    /// The ways that a side is pulled to, for which the pointer is near enough, nearest first, with how
    /// far off that is.
    fn ways_near(&self, pointer: DVec2, ground: &Ground) -> Vec<(DVec2, Pulled, f64)> {
        let last = self.placed[self.placed.len() - 1];
        let off = pointer - last;
        let base = self.base();
        let turns =
            (0..(360.0 / PULLS_APART) as u32).filter(|turn| self.is_first_side() || *turn > 0);
        let ways = turns.map(|turn| {
            let way = way_at(base + (f64::from(turn) * PULLS_APART).to_radians());
            let pulled = if self.is_first_side() && turn % 2 == 0 {
                Pulled::Along(turn as usize / 2 % 2)
            } else {
                Pulled::Turned(turn.min(8 - turn))
            };
            (way, pulled, way.perp_dot(off).abs())
        });
        let is_near = |(way, _, far): &(DVec2, Pulled, f64)| {
            ground.snap.is_on && *far <= ground.near && way.dot(off) > 0.0
        };
        let mut ways: Vec<_> = ways.filter(is_near).collect();
        ways.sort_by(|(_, _, a), (_, _, b)| a.total_cmp(b));
        ways
    }

    /// Which way the pointer is, or the way that a side is pulled to if that is near, or else in whole
    /// degrees.
    fn way_near(&self, pointer: DVec2, ground: &Ground) -> (DVec2, Option<Pulled>) {
        if let Some((way, pulled, _)) = self.ways_near(pointer, ground).first() {
            return (*way, Some(*pulled));
        }
        let last = self.placed[self.placed.len() - 1];
        let angle = (pointer - last).to_angle();
        if !ground.snap.is_on {
            return (DVec2::from_angle(angle), None);
        }
        let turn = (angle - self.base()).to_degrees().round();
        (way_at(self.base() + turn.to_radians()), None)
    }

    /// Where the next corner is along one way: level with something if that is near, or in whole steps.
    fn along(&self, way: DVec2, pointer: DVec2, ground: &Ground) -> (DVec2, Vec<Pulled>) {
        let last = self.placed[self.placed.len() - 1];
        let length = (pointer - last).dot(way);
        let crossed = self.crossed(way, pointer, ground).into_iter();
        let nearest = crossed.min_by(|(a, _), (b, _)| {
            let off = |at: &DVec2| at.distance(pointer);
            off(a).total_cmp(&off(b))
        });
        if let Some((at, pulled)) = nearest {
            return (at, vec![pulled]);
        }
        let length = ground.snap.round(length.abs(), ground.unit);
        (last + way * length, Vec::new())
    }

    fn numbered(&self) -> impl Iterator<Item = (usize, DVec2)> {
        self.placed.iter().copied().enumerate()
    }

    /// Where a line one way from the last corner crosses what is near the place on it that the pointer
    /// is at.
    fn crossed(&self, way: DVec2, pointer: DVec2, ground: &Ground) -> Vec<(DVec2, Pulled)> {
        let last = self.placed[self.placed.len() - 1];
        let on = last + way * (pointer - last).dot(way);
        let marks = ground.marks_near(self.numbered(), on).into_iter();
        let places = marks.filter_map(|mark| {
            let along = (mark.at - last[mark.way]) / way[mark.way];
            let mut at = last + way * along;
            at[mark.way] = mark.at;
            let is_there = along.is_finite() && along >= SIZE_LIMITS.0;
            let is_near = at.distance(on) <= ground.near;
            (is_there && is_near).then_some((at, mark.pulled))
        });
        places.collect()
    }

    /// Where the next corner is with nothing typed. Two things to be pulled onto at once come before one.
    fn free(&self, pointer: DVec2, ground: &Ground) -> (DVec2, Vec<Pulled>) {
        let last = self.placed[self.placed.len() - 1];
        let off = |at: DVec2| at.distance(pointer);
        let ways = self.ways_near(pointer, ground);
        let crossed = ways.iter().flat_map(|(way, turned, _)| {
            let crossed = self.crossed(*way, pointer, ground).into_iter();
            crossed.map(|(at, pulled)| (at, vec![*turned, pulled]))
        });
        let level = ground.pull(self.numbered(), pointer);
        let is_corner = ground
            .pulled(self.numbered(), pointer)
            .1
            .iter()
            .all(Option::is_some);
        let is_there = level.0.distance(last) >= SIZE_LIMITS.0;
        let both = (is_corner && is_there).then(|| level.clone());
        let two = crossed.chain(both);
        if let Some(best) = two.min_by(|(a, _), (b, _)| off(*a).total_cmp(&off(*b))) {
            return best;
        }
        let marks = ground.marks_near(self.numbered(), pointer);
        let nearest = marks.iter().map(|mark| (mark.at - pointer[mark.way]).abs());
        let nearest = nearest.min_by(f64::total_cmp);
        match ways.first() {
            Some((way, turned, far)) if nearest.is_none_or(|nearest| *far <= nearest) => {
                let length = ground.snap.round((pointer - last).dot(*way), ground.unit);
                (last + *way * length, vec![*turned])
            }
            _ => level,
        }
    }
}

/// A direction from its angle, in radians, and exactly along an axis if it is meant to be.
fn way_at(angle: f64) -> DVec2 {
    let way = DVec2::from_angle(angle);
    match way.abs().cmplt(DVec2::splat(STRAIGHT)) {
        nothing if nothing.x => DVec2::new(0.0, way.y.signum()),
        nothing if nothing.y => DVec2::new(way.x.signum(), 0.0),
        _ => way,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A side of 400 × 300, with everything near that is less than 3 away.
    const GROUND: Ground = Ground {
        reach: [DVec2::ZERO, DVec2::new(400.0, 300.0)],
        near: 3.0,
        snap: Snap {
            is_on: true,
            step: crate::snap::Step::Own(1.0),
        },
        unit: LengthUnit::Millimetre,
    };

    fn path(corners: &[[f64; 2]]) -> Path {
        Path {
            placed: corners.iter().map(|at| DVec2::from(*at)).collect(),
            ..Path::default()
        }
    }

    fn aimed(path: &mut Path, at: [f64; 2]) -> (DVec2, Vec<Pulled>) {
        path.aim(at.into(), &GROUND);
        let next = path.next().expect("somewhere");
        (next.at, next.pulls.clone())
    }

    #[test]
    fn a_corner_is_pulled_square_and_level_with_what_is_near() {
        let mut path = path(&[]);
        assert_eq!(
            aimed(&mut path, [2.0, 60.4]),
            (DVec2::new(0.0, 60.0), vec![Pulled::Edge])
        );
        path.place();
        // The first side goes along the face, or half way between.
        let along = aimed(&mut path, [81.3, 61.5]);
        assert_eq!(along, (DVec2::new(81.0, 60.0), vec![Pulled::Along(0)]));
        assert_eq!(path.turned(), Some(0.0));
        let (_, pulls) = aimed(&mut path, [70.0, 131.0]);
        assert_eq!(pulls, [Pulled::Turned(1)]);
        aimed(&mut path, [81.3, 61.5]);
        path.place();

        // Straight on, square, and in between.
        for (at, to, turn, pulled) in [
            ([121.0, 61.0], [121.0, 60.0], 180.0, 4),
            ([82.0, 100.0], [81.0, 100.0], 90.0, 2),
            ([79.5, 20.2], [81.0, 20.0], 90.0, 2),
        ] {
            assert_eq!(
                aimed(&mut path, at),
                (to.into(), vec![Pulled::Turned(pulled)])
            );
            let turned = path.turned().expect("a corner");
            assert!((turned - turn).abs() < 1e-9, "{turned}");
        }
        let (at, pulls) = aimed(&mut path, [111.0, 91.5]);
        assert_eq!(pulls, [Pulled::Turned(3)]);
        assert!((at - DVec2::new(81.0, 60.0)).x > 30.0);
        assert!(
            path.turned()
                .is_some_and(|turn| (turn - 135.0).abs() < 1e-9)
        );

        aimed(&mut path, [82.0, 100.0]);
        path.place();
        // Square and above the first corner at once.
        let (at, pulls) = aimed(&mut path, [1.2, 101.0]);
        assert_eq!(at, DVec2::new(0.0, 100.0));
        assert_eq!(pulls[0], Pulled::Turned(2));
        assert_eq!(pulls[1], Pulled::InLine(0));
        // Nothing is near here, but for whole steps.
        assert_eq!(aimed(&mut path, [41.4, 139.0]).1, [Pulled::Turned(3)]);
        assert_eq!(
            aimed(&mut path, [33.4, 118.6]),
            (DVec2::new(33.0, 119.0), vec![])
        );
    }

    #[test]
    fn what_is_typed_holds_while_the_pointer_says_which_way() {
        let mut path = path(&[[50.0, 50.0], [90.0, 50.0]]);
        aimed(&mut path, [91.0, 80.0]);
        path.set_length(Some(120.0), &GROUND);
        assert_eq!(path.next_side().expect("one")[1], DVec2::new(90.0, 170.0));
        // The same length, another way.
        assert_eq!(aimed(&mut path, [91.0, 20.0]).0, DVec2::new(90.0, -70.0));
        path.set_turn(Some(120.0), &GROUND);
        for (at, y) in [([95.0, 20.0], -1.0), ([95.0, 80.0], 1.0)] {
            let (at, _) = aimed(&mut path, at);
            let expected = DVec2::new(150.0, 50.0 + y * 120.0 * 0.75_f64.sqrt());
            assert!(at.abs_diff_eq(expected, 1e-9), "{at}");
            assert!((path.turned().expect("typed") - 120.0).abs() < 1e-9);
        }
        // With only the angle, it is as long as the pointer is far, or level with something.
        path.set_length(None, &GROUND);
        path.set_turn(Some(90.0), &GROUND);
        assert_eq!(aimed(&mut path, [120.0, 81.2]).0, DVec2::new(90.0, 81.0));
        let level = aimed(&mut path, [120.0, 148.5]);
        assert_eq!(level, (DVec2::new(90.0, 150.0), vec![Pulled::Middle]));
        // The first side is turned from the way of the face, all the way round.
        let mut first = self::path(&[[50.0, 50.0]]);
        aimed(&mut first, [80.0, 90.0]);
        first.set_turn(Some(270.0), &GROUND);
        first.set_length(Some(10.0), &GROUND);
        assert_eq!(first.next_side().expect("one")[1], DVec2::new(50.0, 40.0));
        assert_eq!(first.turned(), Some(270.0));
    }

    #[test]
    fn it_is_closed_at_its_start_and_never_crosses_itself() {
        let mut path = path(&[[50.0, 50.0], [150.0, 50.0]]);
        // Straight back.
        path.aim(DVec2::new(100.0, 50.0), &GROUND);
        assert!(path.next().is_some_and(|next| next.fault.is_some()));
        assert_eq!(path.place(), None);
        assert_eq!(path.placed().len(), 2);
        assert!(!path.can_close());
        path.aim(DVec2::new(150.0, 120.0), &GROUND);
        path.place();
        // Across the first side, for which it has to go round.
        path.aim(DVec2::new(100.0, 20.0), &GROUND);
        let fault = path.next().and_then(|next| next.fault);
        assert!(matches!(fault, Some(Fault::Crosses { sides: [0, 2], .. })));
        path.place();
        assert_eq!(path.placed().len(), 3);

        path.aim(DVec2::new(60.0, 120.0), &GROUND);
        path.place();
        path.go_back(&GROUND);
        assert_eq!(path.placed().len(), 3);
        assert_eq!(aimed(&mut path, [51.0, 48.5]).1, [Pulled::Start]);
        let closed = path.place().expect("closed");
        assert_eq!(closed.count(), 3);
        assert_eq!(closed.area(), 3500.0);
        assert!(path.placed().is_empty());
    }
}
