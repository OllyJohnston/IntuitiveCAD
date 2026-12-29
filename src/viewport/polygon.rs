//! Shapes with several equal sides at equal angles, such as the head of a bolt.

use std::f64::consts::{PI, TAU};
use std::ops::RangeInclusive;

use glam::DVec2;
use serde::{Deserialize, Serialize};

/// How many sides one can have.
pub const SIDES: RangeInclusive<u32> = 3..=12;

/// One about its middle, whose foot is towards its own lower Y. Renaming anything in here would keep
/// files that have it from being read.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Polygon {
    pub sides: u32,
    /// From a flat side straight across to the opposite one, or to the opposite point if it has an odd
    /// number of them.
    pub across: f64,
    /// Whether there is a point at its foot rather than a flat side.
    pub has_point_down: bool,
}

/// The least and the most that the two sizes of a polygon can be.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Limits {
    pub across: (f64, f64),
    pub side: (f64, f64),
}

impl Polygon {
    /// Whether there is a point opposite each flat side, instead of another of those.
    pub fn is_odd(self) -> bool {
        !self.sides.is_multiple_of(2)
    }

    /// What to call how far across it is.
    pub fn across_name(self) -> &'static str {
        if self.is_odd() {
            "Flat to point"
        } else {
            "Flat to flat"
        }
    }

    /// Half the angle that each side takes up as seen from the middle.
    fn half_turn(self) -> f64 {
        PI / f64::from(self.sides)
    }

    /// How many times as far it is across as from the middle to a flat side.
    fn share(self) -> f64 {
        if self.is_odd() {
            1.0 + 1.0 / self.half_turn().cos()
        } else {
            2.0
        }
    }

    /// From the middle to a flat side.
    pub fn to_flat(self) -> f64 {
        self.across / self.share()
    }

    /// From the middle to a point.
    pub fn to_point(self) -> f64 {
        self.to_flat() / self.half_turn().cos()
    }

    /// How long each side is.
    pub fn side(self) -> f64 {
        2.0 * self.to_flat() * self.half_turn().tan()
    }

    /// The same one with sides this long.
    pub fn with_side(self, length: f64) -> Self {
        let to_flat = length / (2.0 * self.half_turn().tan());
        self.with_flats_at(to_flat)
    }

    /// The same one with its flat sides this far from the middle.
    fn with_flats_at(self, to_flat: f64) -> Self {
        Self {
            across: to_flat * self.share(),
            ..self
        }
    }

    /// What it can be across, and what its sides can be, for neither of them to be out of these limits.
    pub fn limits(self, (least, most): (f64, f64)) -> Limits {
        let [low, high] = [least, most].map(|length| self.with_side(length).across);
        let across = (least.max(low), most.min(high));
        let side = |across| Self { across, ..self }.side();
        Limits {
            across,
            side: (side(across.0), side(across.1)),
        }
    }

    #[cfg(test)]
    pub fn area(self) -> f64 {
        f64::from(self.sides) * self.side() * self.to_flat() / 2.0
    }

    /// The same one with its foot the way that it lies itself.
    pub fn upright(self) -> Standing {
        Standing {
            polygon: self,
            foot: DVec2::NEG_Y,
        }
    }
}

/// One about its middle, as it is seen with its foot towards `foot`. A mirror image of it is the same.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Standing {
    pub polygon: Polygon,
    pub foot: DVec2,
}

impl Standing {
    /// Directions at equal angles all round it, starting `halves` of the angle of a side from its foot.
    fn around(self, halves: u32) -> impl Iterator<Item = DVec2> {
        let Polygon { sides, .. } = self.polygon;
        (0..sides).map(move |side| {
            let angle = TAU * f64::from(2 * side + halves) / f64::from(2 * sides);
            DVec2::from_angle(angle).rotate(self.foot)
        })
    }

    /// Which way each of its sides looks.
    pub fn looks(self) -> impl Iterator<Item = DVec2> {
        self.around(u32::from(self.polygon.has_point_down))
    }

    /// Its points, one after another anticlockwise.
    pub fn corners(self) -> impl Iterator<Item = DVec2> {
        let to_point = self.polygon.to_point();
        self.around(u32::from(!self.polygon.has_point_down))
            .map(move |way| way * to_point)
    }

    /// The line that it is as far across as, through its middle: up from its foot if there is one there.
    pub fn across(self) -> [DVec2; 2] {
        let Polygon {
            has_point_down,
            across,
            ..
        } = self.polygon;
        let is_up = self.polygon.is_odd() || !has_point_down;
        let way = if is_up {
            self.foot
        } else {
            let slant = |look: &DVec2| look.dot(self.foot).abs();
            let level = self.looks().min_by(|a, b| slant(a).total_cmp(&slant(b)));
            level.unwrap_or(self.foot)
        };
        let from = self.reach_along(way);
        [way * from, way * (from - across)]
    }

    /// The ends of the side that looks most nearly this way.
    pub fn side_towards(self, way: DVec2) -> [DVec2; 2] {
        let mut looks = self.looks().collect::<Vec<_>>();
        looks.sort_by(|a, b| b.dot(way).total_cmp(&a.dot(way)));
        let along = looks[0].perp() * self.polygon.side() / 2.0;
        let middle = looks[0] * self.polygon.to_flat();
        [middle - along, middle + along]
    }

    /// How far it goes from its middle one way, which for the opposite way can be another length.
    pub fn reach_along(self, way: DVec2) -> f64 {
        let corners = self.corners().map(|corner| corner.dot(way));
        corners.fold(0.0, f64::max)
    }

    /// Its lowest and its highest corner, as seen from its middle.
    pub fn bounds(self) -> [DVec2; 2] {
        let reach = |way: DVec2| self.reach_along(way);
        [
            -DVec2::new(reach(DVec2::NEG_X), reach(DVec2::NEG_Y)),
            DVec2::new(reach(DVec2::X), reach(DVec2::Y)),
        ]
    }

    /// How far from its middle a flat side would have to be to go through a place.
    fn flat_through(self, at: DVec2) -> f64 {
        self.looks().map(|look| look.dot(at)).fold(0.0, f64::max)
    }

    /// How far a place is beyond the flat side nearest to it, or less than nothing for one inside.
    pub fn off(self, at: DVec2) -> f64 {
        self.flat_through(at) - self.polygon.to_flat()
    }

    /// How far a place on its outline goes when its flat sides are this far from its middle, and any
    /// other place inside of it stays.
    pub fn goes_out(self, at: DVec2, to_flat: f64, rounding: f64) -> DVec2 {
        let before = self.polygon.to_flat();
        let mut on = self.looks().filter(|look| look.dot(at) > before - rounding);
        match (on.next(), on.next()) {
            (None, _) => DVec2::ZERO,
            (Some(look), None) => look * (to_flat - before),
            // Its points go straight out.
            (Some(_), Some(_)) => at * (to_flat / before - 1.0),
        }
    }

    /// The same one, but as large as it takes for its outline to go through a place.
    pub fn through(self, at: DVec2) -> Polygon {
        self.polygon.with_flats_at(self.flat_through(at))
    }

    /// Which shares of the way from one place to another are inside of it, if any are.
    fn inside(self, [from, to]: [DVec2; 2]) -> Option<[f64; 2]> {
        let to_flat = self.polygon.to_flat();
        let along = to - from;
        let all = [f64::NEG_INFINITY, f64::INFINITY];
        let [enter, leave] = self.looks().fold(all, |[enter, leave], look| {
            let (before, speed) = (to_flat - look.dot(from), look.dot(along));
            let at = before / speed;
            if speed < 0.0 {
                [enter.max(at), leave]
            } else if speed > 0.0 {
                [enter, leave.min(at)]
            } else if before < 0.0 {
                [f64::INFINITY, leave]
            } else {
                [enter, leave]
            }
        });
        (enter <= leave).then_some([enter, leave])
    }

    /// How much of the way from one place to another there is before it, if it goes in from outside.
    pub fn enters(self, ends: [DVec2; 2]) -> Option<f64> {
        let [enter, _] = self.inside(ends)?;
        (0.0..=1.0).contains(&enter).then_some(enter)
    }

    /// Where a line along one way begins and ends to be inside of it, this far `across` that.
    pub fn span(self, way: usize, across: f64) -> Option<[f64; 2]> {
        let mut from = DVec2::ZERO;
        from[1 - way] = across;
        let span = self.inside([from, from + DVec2::AXES[way]])?;
        (span[0] < span[1]).then_some(span)
    }
}

/// What there is within a box of a shape that is nowhere hollow, by the places round either of them.
pub fn within([low, high]: [DVec2; 2], ring: Vec<DVec2>) -> Vec<DVec2> {
    let sides = [
        (DVec2::NEG_X, -low.x),
        (DVec2::NEG_Y, -low.y),
        (DVec2::X, high.x),
        (DVec2::Y, high.y),
    ];
    sides.into_iter().fold(ring, |ring, (look, level)| {
        let beyond = |at: DVec2| at.dot(look) - level;
        let next = ring.iter().cycle().skip(1);
        let lines = ring.iter().zip(next);
        let cut = lines.flat_map(|(&from, &to)| {
            let [before, after] = [beyond(from), beyond(to)];
            let crosses = (before > 0.0) != (after > 0.0);
            let crossing = crosses.then(|| from.lerp(to, before / (before - after)));
            let stays = (before <= 0.0).then_some(from);
            stays.into_iter().chain(crossing)
        });
        cut.collect()
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    fn polygon(sides: u32, across: f64, has_point_down: bool) -> Polygon {
        Polygon {
            sides,
            across,
            has_point_down,
        }
    }

    fn assert_close(length: f64, expected: f64) {
        assert!((length - expected).abs() < 1e-9, "{length} for {expected}");
    }

    fn every() -> impl Iterator<Item = Polygon> {
        SIDES.flat_map(|sides| [false, true].map(|down| polygon(sides, 40.0, down)))
    }

    #[test]
    fn it_is_as_wide_as_it_says_with_a_flat_or_a_point_at_its_foot() {
        for own in every() {
            let [min, max] = own.upright().bounds();
            // Straight up from its foot is all across it, if that is how it lies.
            let up = max.y - min.y;
            let expected = if own.is_odd() || !own.has_point_down {
                own.across
            } else {
                2.0 * own.to_point()
            };
            assert_close(up, expected);
            assert_close(-min.x, max.x);
            let foot = if own.has_point_down {
                own.to_point()
            } else {
                own.to_flat()
            };
            assert_close(-min.y, foot);
            let corners: Vec<_> = own.upright().corners().collect();
            let lowest = corners.iter().filter(|at| (at.y - min.y).abs() < 1e-9);
            assert_eq!(lowest.count(), if own.has_point_down { 1 } else { 2 });
        }
    }

    #[test]
    fn a_spanner_size_gives_the_length_of_a_side_and_the_other_way_round() {
        let nut = polygon(6, 40.0, false);
        assert_close(nut.side(), 40.0 / 3.0_f64.sqrt());
        // An equilateral triangle is as high as this.
        assert_close(polygon(3, 30.0 * 0.75_f64.sqrt(), false).side(), 30.0);
        assert_close(polygon(4, 25.0, true).side(), 25.0);
        for own in every() {
            let corners: Vec<_> = own.upright().corners().collect();
            for (at, corner) in corners.iter().enumerate() {
                let next = corners[(at + 1) % corners.len()];
                assert_close(corner.distance(next), own.side());
                assert!(corner.perp_dot(next) > 0.0, "always the same way round");
            }
            assert_close(own.with_side(own.side()).across, own.across);
            let area = corners.iter().zip(corners.iter().cycle().skip(1));
            let area: f64 = area.map(|(from, to)| from.perp_dot(*to)).sum();
            assert_close(own.area(), area / 2.0);
        }
    }

    #[test]
    fn it_is_measured_from_side_to_side_and_along_one_of_them() {
        for own in every() {
            let seen = own.upright();
            let [from, to] = seen.across();
            assert_close(from.distance(to), own.across);
            assert_close(from.perp_dot(to), 0.0);
            assert!([from, to].iter().all(|end| seen.off(*end).abs() < 1e-9));
            let side = seen.side_towards(DVec2::new(1.0, 0.7));
            assert_close(side[0].distance(side[1]), own.side());
            assert!(side.iter().all(|end| seen.off(*end).abs() < 1e-9));
            assert!(side[0].midpoint(side[1]).dot(DVec2::new(1.0, 0.7)) > 0.0);

            let limits = own.limits((1.0, 500.0));
            let sized = |across| Polygon { across, ..own };
            for (across, side) in [
                (limits.across.0, limits.side.0),
                (limits.across.1, limits.side.1),
            ] {
                assert_close(sized(across).side(), side);
                let is_in = |length: f64| (1.0 - 1e-9..=500.0 + 1e-9).contains(&length);
                assert!(is_in(across) && is_in(side));
                assert!(
                    [1.0, 500.0]
                        .iter()
                        .any(|end| { (across - end).abs() < 1e-9 || (side - end).abs() < 1e-9 })
                );
            }
        }
    }

    #[test]
    fn it_can_be_seen_from_any_side() {
        // On its side, with its foot to the left.
        let seen = Standing {
            polygon: polygon(3, 30.0, false),
            foot: DVec2::NEG_X,
        };
        let [min, max] = seen.bounds();
        assert_close(min.x, -10.0);
        assert_close(max.x, 20.0);
        assert_close(max.y, seen.polygon.side() / 2.0);
        assert_close(seen.reach_along(DVec2::new(-0.6, 0.0)), 6.0);
    }

    #[test]
    fn a_line_meets_its_flat_sides_and_its_outline_goes_through_a_place() {
        let house = polygon(3, 30.0, false).upright();
        let enters = |from: [f64; 2], to: [f64; 2]| house.enters([from, to].map(DVec2::from));
        assert_close(enters([0.0, 30.0], [0.0, 10.0]).expect("met"), 0.5);
        assert_close(enters([0.0, -30.0], [0.0, 10.0]).expect("met"), 0.5);
        assert_eq!(enters([-30.0, 19.0], [30.0, 40.0]), None, "past its point");
        assert_eq!(enters([0.0, 60.0], [0.0, 30.0]), None, "not as far");
        // Only its lower end is as near as that to its middle.
        let [from, to] = house.span(1, 0.0).expect("a line up its middle");
        assert_close(from, -10.0);
        assert_close(to, 20.0);
        let [from, to] = house.span(0, 5.0).expect("a line across it");
        assert_close(to - from, house.polygon.side() / 2.0);
        assert_eq!(house.span(0, 20.0), None);

        for own in every() {
            for at in [DVec2::new(3.0, -20.0), DVec2::new(-31.0, 7.0)] {
                let through = own.upright().through(at);
                assert_eq!(through.sides, own.sides);
                assert_close(through.upright().off(at), 0.0);
                assert!(through.upright().off(at * 0.9) < 0.0);
            }
        }
    }
}
