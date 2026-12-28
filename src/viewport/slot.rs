//! Shapes with two straight sides and two round ends, which a router bit leaves on its way.

use std::f64::consts::PI;

use glam::DVec2;

use super::axes::Axis;
use super::changes::End;

/// Sizes less far apart than this many millimetres are the same, which leaves nothing to be straight.
const SAME: f64 = 0.01;

/// Which of its own axes a body goes along between two round ends, and which it is as wide along as those
/// are.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RoundEnds {
    pub along: Axis,
    pub across: Axis,
    /// How far in from either end goes along with that, for any hole there to stay whole.
    pub kept: [f64; 2],
}

impl RoundEnds {
    pub fn kept_at(&self, end: End) -> f64 {
        self.kept[end as usize]
    }
}

/// How much of the way from one place to another there is before a box, if it goes through that.
pub fn enters_box([min, max]: [DVec2; 2], [from, to]: [DVec2; 2]) -> Option<f64> {
    let along = to - from;
    let [one, other] = [(min - from) / along, (max - from) / along];
    let enter = one.min(other).max_element();
    let leave = one.max(other).min_element();
    (enter <= leave).then_some(enter)
}

/// One seen from straight ahead, about its middle. The longer way is the one that it goes, whichever
/// that is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slot {
    /// From its middle to that of one of its round ends, which is nothing for a circle.
    to_end: DVec2,
    radius: f64,
}

impl Slot {
    /// One that just fits inside a rectangle.
    pub fn of(size: DVec2) -> Self {
        let radius = size.min_element() / 2.0;
        let is_circle = (size.x - size.y).abs() < SAME;
        let to_end = if is_circle {
            DVec2::ZERO
        } else {
            size / 2.0 - radius
        };
        Self { to_end, radius }
    }

    pub fn is_circle(self) -> bool {
        self.to_end == DVec2::ZERO
    }

    pub fn radius(self) -> f64 {
        self.radius
    }

    /// The middles of its round ends.
    pub fn ends(self) -> [DVec2; 2] {
        [-self.to_end, self.to_end]
    }

    /// How far apart those are.
    pub fn between(self) -> f64 {
        2.0 * self.to_end.length()
    }

    /// How far it goes from its middle along a way that it lies across, or slantwise if that is shorter
    /// than of unit length.
    pub fn reach_along(self, way: DVec2) -> f64 {
        way.dot(self.to_end).abs() + way.length() * self.radius
    }

    /// The nearest to a place of all that is halfway across it.
    fn spine(self, at: DVec2) -> DVec2 {
        at.clamp(-self.to_end, self.to_end)
    }

    /// How far a place is outside of it, or less than nothing for one inside.
    pub fn off(self, at: DVec2) -> f64 {
        at.distance(self.spine(at)) - self.radius
    }

    /// How much of the way from one place to another there is before it, if that goes in from outside.
    pub fn enters(self, [from, to]: [DVec2; 2]) -> Option<f64> {
        let along = to - from;
        let round = self.ends().map(|end| {
            let off = from - end;
            let (a, b) = (along.length_squared(), off.dot(along));
            let root = b * b - a * (off.length_squared() - self.radius * self.radius);
            [(-b - root.sqrt()) / a, (-b + root.sqrt()) / a]
        });
        // What is between those has its two straight sides, and its other two are inside of them.
        let half = self.to_end + self.along().perp().abs() * self.radius;
        let straight = enters_box([-half, half], [from, to]);
        let round = round
            .into_iter()
            .filter_map(|[enter, leave]| (enter <= leave).then_some(enter));
        let first = round.chain(straight).reduce(f64::min)?;
        (0.0..=1.0).contains(&first).then_some(first)
    }

    /// How far it goes both ways from a line through its middle along one way, this far `across` that.
    pub fn half_at(self, way: usize, across: f64) -> Option<f64> {
        let across = (across.abs() - self.to_end[1 - way]).max(0.0);
        let half = (self.radius * self.radius - across * across)
            .max(0.0)
            .sqrt();
        (across < self.radius).then_some(self.to_end[way] + half)
    }

    /// Which way it goes.
    fn along(self) -> DVec2 {
        if self.to_end.y > 0.0 {
            DVec2::Y
        } else {
            DVec2::X
        }
    }

    /// The furthest points of its round ends.
    pub fn tips(self) -> [DVec2; 2] {
        let tip = self.to_end + self.along() * self.radius;
        [-tip, tip]
    }

    /// Where the straight sides begin and end, in order round it, or four places evenly round a circle.
    pub fn corners(self) -> [DVec2; 4] {
        let along = self.along() * self.radius;
        let across = along.perp();
        if self.is_circle() {
            return [across, -along, -across, along];
        }
        let [back, front] = self.ends();
        [front + across, back + across, back - across, front - across]
    }

    /// Places all round it, one after another, with about so many of them on its round ends.
    pub fn ring(self, count: usize) -> Vec<DVec2> {
        let half = count / 2;
        let steps = half + usize::from(!self.is_circle());
        let [back, front] = self.ends();
        let round = |(middle, facing): (DVec2, DVec2)| {
            (0..steps).map(move |step| {
                let turn = DVec2::from_angle((step as f64 / half as f64 - 0.5) * PI);
                middle + turn.rotate(facing) * self.radius
            })
        };
        let ends = [(front, self.along()), (back, -self.along())];
        ends.into_iter().flat_map(round).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn slot(x: f64, y: f64) -> Slot {
        Slot::of(DVec2::new(x, y))
    }

    #[test]
    fn the_longer_way_is_its_length_and_without_one_it_is_a_circle() {
        for (at, along) in [(slot(120.0, 20.0), DVec2::X), (slot(20.0, 120.0), DVec2::Y)] {
            assert_eq!((at.radius(), at.between()), (10.0, 100.0));
            assert_eq!(at.ends(), [along * -50.0, along * 50.0]);
            assert_eq!(at.tips(), [along * -60.0, along * 60.0]);
            // Out of a corner of the box around it, and over the end of a straight side.
            assert!(at.off(along * 59.0 + along.perp() * 9.0) > 0.0);
            assert!((at.off(along * 50.0 + along.perp() * 9.0) + 1.0).abs() < 1e-9);
            // On a slope of 3 to 4 it reaches as far as its end circle does.
            let slope = along * 0.6 + along.perp() * 0.8;
            assert!((at.reach_along(slope) - (30.0 + 10.0)).abs() < 1e-9);
        }
        for size in [20.0, 20.004] {
            let circle = slot(20.0, size);
            assert!(circle.is_circle() && circle.between() == 0.0);
        }
        assert!(!slot(20.0, 20.02).is_circle());
    }

    #[test]
    fn its_outline_is_all_round_it_with_the_ends_of_its_straight_sides() {
        for at in [slot(120.0, 20.0), slot(20.0, 120.0), slot(20.0, 20.0)] {
            let ring = at.ring(72);
            assert_eq!(ring.len(), if at.is_circle() { 72 } else { 74 });
            assert!(ring.iter().all(|place| at.off(*place).abs() < 1e-9));
            // Always the same way round, and nowhere back.
            let next = ring.iter().cycle().skip(1);
            let turns = ring.iter().zip(next).map(|(from, to)| from.perp_dot(*to));
            assert!(turns.into_iter().all(|turn| turn > 0.0));
            for corner in at.corners() {
                let nearest = ring.iter().map(|place| place.distance(corner));
                assert!(nearest.fold(f64::MAX, f64::min) < 1e-9, "{corner}");
            }
        }
    }

    #[test]
    fn a_line_meets_its_round_ends_and_its_straight_sides() {
        let at = slot(20.0, 120.0);
        let enters = |from: [f64; 2], to: [f64; 2]| at.enters([from, to].map(DVec2::from));
        let is = |share: Option<f64>, expected: f64| {
            assert!((share.expect("met") - expected).abs() < 1e-9, "{share:?}");
        };
        is(enters([-30.0, 40.0], [10.0, 40.0]), 0.5);
        is(enters([0.0, 80.0], [0.0, 40.0]), 0.5);
        // 6 across on a circle of 10 is 8 along.
        is(enters([6.0, 78.0], [6.0, 38.0]), 0.5);
        assert_eq!(enters([9.9, 80.0], [30.0, 58.0]), None, "past its corner");
        assert_eq!(enters([-30.0, 40.0], [-20.0, 40.0]), None, "not as far");
        assert_eq!(at.half_at(0, 0.0), Some(10.0));
        assert_eq!(at.half_at(1, 6.0), Some(58.0));
        assert_eq!(at.half_at(0, 56.0), Some(8.0));
        assert_eq!(at.half_at(1, 10.0), None);
    }
}
