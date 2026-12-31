//! Closed outlines of straight sides that are drawn one corner after another.

use glam::DVec2;
use serde::{Deserialize, Serialize};

/// The fewest corners that go round anything.
pub const FEWEST: usize = 3;
/// Sides nearer to each other than this many millimetres touch.
const TOUCHING: f64 = 1e-3;
/// The sine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1e-7;

/// An outline by its corners, in the order that they were drawn. Its first side goes from the first of
/// them to the second, and its last back to the first. Renaming anything in here would keep files that
/// have it from being read.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Traced {
    pub corners: Vec<DVec2>,
}

/// Which end of a side stays where it is.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Holds {
    /// The one that was drawn first.
    #[default]
    First,
    Second,
}

impl Holds {
    pub fn other(self) -> Self {
        match self {
            Self::First => Self::Second,
            Self::Second => Self::First,
        }
    }
}

/// Why nothing can be made of an outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fault {
    /// These sides meet where neither of them ends, or both do but not each other's.
    Crosses { sides: [usize; 2], at: DVec2 },
    /// This side is next to nothing.
    Short(usize),
    /// There are not enough corners.
    Open,
}

impl Traced {
    pub fn new(corners: impl Into<Vec<DVec2>>) -> Self {
        Self {
            corners: corners.into(),
        }
    }

    /// The one that these lines go round, however they are ordered, if they do.
    pub fn round(lines: impl IntoIterator<Item = [DVec2; 2]>) -> Option<Self> {
        let is_at = |one: DVec2, other: DVec2| one.distance(other) <= TOUCHING;
        let mut left: Vec<_> = lines.into_iter().collect();
        let [first, mut at] = left.pop()?;
        let mut corners = vec![first];
        while !is_at(at, first) {
            corners.push(at);
            let next = left
                .iter()
                .position(|ends| ends.iter().any(|end| is_at(*end, at)))?;
            let [from, to] = left.swap_remove(next);
            at = if is_at(from, at) { to } else { from };
        }
        let is_all = left.is_empty() && corners.len() >= FEWEST;
        is_all.then(|| Self { corners }.plain())
    }

    pub fn count(&self) -> usize {
        self.corners.len()
    }

    /// The corner with this number, going on from the start again after the last.
    pub fn corner(&self, number: usize) -> DVec2 {
        self.corners[number % self.count()]
    }

    fn before(&self, number: usize) -> usize {
        (number + self.count() - 1) % self.count()
    }

    /// The ends of a side.
    pub fn side(&self, number: usize) -> [DVec2; 2] {
        [self.corner(number), self.corner(number + 1)]
    }

    pub fn sides(&self) -> impl Iterator<Item = [DVec2; 2]> + Clone {
        (0..self.count()).map(|number| self.side(number))
    }

    /// Which way a side goes.
    fn way(&self, number: usize) -> DVec2 {
        let [from, to] = self.side(number);
        (to - from).normalize_or_zero()
    }

    /// Its lowest and its highest corner.
    pub fn bounds(&self) -> [DVec2; 2] {
        let nowhere = [DVec2::INFINITY, DVec2::NEG_INFINITY];
        let corners = self.corners.iter();
        corners.fold(nowhere, |[min, max], at| [min.min(*at), max.max(*at)])
    }

    /// How far it goes one way from where it is measured from.
    pub fn reach_along(&self, way: DVec2) -> f64 {
        let corners = self.corners.iter().map(|at| at.dot(way));
        corners.fold(f64::NEG_INFINITY, f64::max)
    }

    pub fn moved_by(&self, by: DVec2) -> Self {
        let corners = self.corners.iter().map(|at| *at + by);
        Self {
            corners: corners.collect(),
        }
    }

    /// Whether the outline goes straight on at a corner.
    fn is_straight_on(&self, corner: usize) -> bool {
        let [before, after] = [self.way(self.before(corner)), self.way(corner)];
        before.perp_dot(after).abs() < SAME_WAY && before.dot(after) > 0.0
    }

    /// The numbers of those corners where it turns.
    pub fn turns(&self) -> impl Iterator<Item = usize> {
        (0..self.count()).filter(|corner| !self.is_straight_on(*corner))
    }

    /// The same one with only those.
    pub fn plain(&self) -> Self {
        Self {
            corners: self.turns().map(|corner| self.corners[corner]).collect(),
        }
    }

    /// More than nothing if it goes round anticlockwise, and less if the other way.
    pub fn area(&self) -> f64 {
        let twice: f64 = self.sides().map(|[from, to]| from.perp_dot(to)).sum();
        twice / 2.0
    }

    /// The same one going round anticlockwise.
    pub fn anticlockwise(mut self) -> Self {
        if self.area() < 0.0 {
            self.corners.reverse();
        }
        self
    }

    /// What is wrong with it, if anything is. None of its sides may be shorter than `least`.
    pub fn fault(&self, least: f64) -> Option<Fault> {
        let count = self.count();
        if count < FEWEST {
            return Some(Fault::Open);
        }
        let short = self.sides().position(|side| !is_long(side, least));
        if let Some(short) = short {
            return Some(Fault::Short(short));
        }
        let pairs = (0..count).flat_map(|one| (one + 1..count).map(move |other| [one, other]));
        pairs.into_iter().find_map(|sides| {
            Some(Fault::Crosses {
                sides,
                at: self.clash(sides)?,
            })
        })
    }

    /// The same after a change to what it was `before`, by which no side may have been shrunk to nothing
    /// and on from there.
    pub fn fault_since(&self, before: &Self, least: f64) -> Option<Fault> {
        let is_same = self.count() == before.count();
        let turned = |side: &usize| self.way(*side).dot(before.way(*side)) < 0.0;
        let is_parallel = |side: &usize| {
            let [one, other] = [self, before].map(|outline| outline.way(*side));
            one.perp_dot(other).abs() < SAME_WAY
        };
        let mut sides = (0..self.count()).filter(|_| is_same);
        let shrunk = sides.find(|side| turned(side) && is_parallel(side));
        shrunk.map(Fault::Short).or_else(|| self.fault(least))
    }

    /// Where two sides meet that must not.
    fn clash(&self, [one, other]: [usize; 2]) -> Option<DVec2> {
        let is_next = |a: usize, b: usize| (a + 1) % self.count() == b;
        for (first, second) in [(one, other), (other, one)] {
            if is_next(first, second) {
                let goes_back = goes_back(self.side(first), self.side(second));
                return goes_back.then(|| self.corner(second));
            }
        }
        meeting(self.side(one), self.side(other))
    }

    /// Whether a place is inside.
    pub fn has(&self, at: DVec2) -> bool {
        let right = self.crossings(0, at.y).filter(|x| *x > at.x);
        right.count() % 2 == 1
    }

    /// Where it crosses a line along one way, this far `across` that.
    fn crossings(&self, way: usize, across: f64) -> impl Iterator<Item = f64> {
        self.sides().filter_map(move |[from, to]| {
            let [a, b] = [from, to].map(|end| end[1 - way]);
            let crosses = (a <= across) != (b <= across);
            crosses.then(|| from[way] + (to - from)[way] * (across - a) / (b - a))
        })
    }

    /// Where a line along one way begins and ends to be inside, each time that it does.
    pub fn spans(&self, way: usize, across: f64) -> Vec<[f64; 2]> {
        let mut crossings: Vec<_> = self.crossings(way, across).collect();
        crossings.sort_by(f64::total_cmp);
        let spans = crossings.as_chunks::<2>().0.iter().copied();
        spans.filter(|[from, to]| from < to).collect()
    }

    /// The lines round what there is of it in a box: its own, and the edges of the box within it.
    pub fn round_within(&self, room: [DVec2; 2]) -> Vec<[DVec2; 2]> {
        let [low, high] = room;
        let is_along_edge = |ends: &[DVec2; 2]| {
            (0..2).any(|way| {
                let is_on = |edge: f64| ends.iter().all(|at| (at[way] - edge).abs() <= TOUCHING);
                is_on(low[way]) || is_on(high[way])
            })
        };
        let sides = self.sides().filter_map(|side| part_within(side, room));
        let sides = sides.filter(|ends| !is_along_edge(ends));
        let edges = [0, 1].into_iter().flat_map(|along| {
            let across = 1 - along;
            let edges = [(low[across], TOUCHING), (high[across], -TOUCHING)];
            edges.into_iter().flat_map(move |(edge, inwards)| {
                let spans = self.spans(along, edge + inwards).into_iter();
                let spans =
                    spans.map(move |[from, to]| [from.max(low[along]), to.min(high[along])]);
                let spans = spans.filter(|[from, to]| to - from > TOUCHING);
                spans.map(move |ends| {
                    ends.map(|end| {
                        let mut at = DVec2::splat(edge);
                        at[along] = end;
                        at
                    })
                })
            })
        });
        sides.chain(edges).collect()
    }

    /// How much of the way from one place to another there is before the outline, if that is met.
    pub fn enters(&self, [from, to]: [DVec2; 2]) -> Option<f64> {
        if self.has(from) {
            return Some(0.0);
        }
        let crossings = self.sides().filter_map(|side| crossing([from, to], side));
        crossings.map(|[along, _]| along).min_by(f64::total_cmp)
    }

    /// The side that is nearest to a place, and how far away that is.
    pub fn nearest_side(&self, at: DVec2) -> Option<(usize, f64)> {
        let sides = self.sides().map(|side| nearest_on(side, at).distance(at));
        sides.enumerate().min_by(|(_, a), (_, b)| a.total_cmp(b))
    }

    pub fn nearest_corner(&self, at: DVec2) -> Option<(usize, f64)> {
        let corners = self.corners.iter().map(|corner| corner.distance(at));
        corners.enumerate().min_by(|(_, a), (_, b)| a.total_cmp(b))
    }

    /// Which way a side looks, square to itself.
    pub fn look(&self, side: usize) -> DVec2 {
        self.way(side).perp()
    }

    /// Slides a side this far the way that it looks. No side turns: those next to it get longer or
    /// shorter, and what goes straight on from it goes along.
    pub fn slid(&self, side: usize, by: f64) -> Self {
        let (mut first, mut last) = (side, side);
        for _ in 1..self.count() {
            if self.is_straight_on(first) {
                first = self.before(first);
            }
            if self.is_straight_on((last + 1) % self.count()) {
                last = (last + 1) % self.count();
            }
        }
        let look = self.look(side);
        let along = |beside: usize| {
            let way = self.way(beside);
            way * (by / way.dot(look))
        };
        let mut slid = self.clone();
        let end = (last + 1) % self.count();
        let mut corner = (first + 1) % self.count();
        while corner != end {
            slid.corners[corner] += look * by;
            corner = (corner + 1) % self.count();
        }
        slid.corners[first] += along(self.before(first));
        slid.corners[end] += along(end);
        slid
    }

    /// Makes a side this long without turning any. What goes on from the end that is not held slides
    /// along with that.
    pub fn with_length(&self, side: usize, length: f64, holds: Holds) -> Self {
        let next = (side + 1) % self.count();
        let (from, moves, beside) = match holds {
            Holds::First => (side, next, next),
            Holds::Second => (next, side, self.before(side)),
        };
        let [from, moved] = [from, moves].map(|corner| self.corners[corner]);
        let to = from + (moved - from).normalize_or_zero() * length;
        if self.is_straight_on(moves) {
            return self.with_corner(moves, to);
        }
        self.slid(beside, (to - moved).dot(self.look(beside)))
    }

    pub fn length(&self, side: usize) -> f64 {
        let [from, to] = self.side(side);
        from.distance(to)
    }

    /// A place that is well inside: where it would balance, or else in the middle of its widest part.
    pub fn heart(&self) -> DVec2 {
        let sum = self.sides().fold(DVec2::ZERO, |sum, [from, to]| {
            sum + (from + to) * from.perp_dot(to)
        });
        let balanced = sum / (6.0 * self.area());
        if self.has(balanced) {
            return balanced;
        }
        let levels = self.levels(self.bounds(), 1).into_iter();
        let spans = levels.flat_map(|y| self.spans(0, y).into_iter().map(move |span| (y, span)));
        let width = |[from, to]: [f64; 2]| to - from;
        let widest = spans.max_by(|(_, a), (_, b)| width(*a).total_cmp(&width(*b)));
        widest.map_or(balanced, |(y, [from, to])| DVec2::new(from.midpoint(to), y))
    }

    /// The same one with a corner somewhere else.
    pub fn with_corner(&self, corner: usize, at: DVec2) -> Self {
        let mut moved = self.clone();
        moved.corners[corner] = at;
        moved
    }

    /// The same one with another corner in the middle of a side, which comes right after that.
    pub fn split(&self, side: usize) -> Self {
        let [from, to] = self.side(side);
        let mut split = self.clone();
        split.corners.insert(side + 1, from.midpoint(to));
        split
    }

    /// The same one with a side straight from the corner before to the one after.
    pub fn without(&self, corner: usize) -> Self {
        let mut left = self.clone();
        left.corners.remove(corner);
        left
    }

    /// Lines across the Y axis that between them meet all that there is of it in a box, however little,
    /// with about as many as `count` if they were as far apart everywhere.
    pub fn levels(&self, [low, high]: [DVec2; 2], count: usize) -> Vec<f64> {
        let corners = self.corners.iter().map(|at| at.y);
        let leaves = [low.x, high.x].into_iter();
        let leaves = leaves.flat_map(|x| self.crossings(1, x).collect::<Vec<_>>());
        let within = |y: &f64| *y > low.y && *y < high.y;
        let mut turns: Vec<_> = corners.chain(leaves).filter(within).collect();
        turns.extend([low.y, high.y]);
        turns.sort_by(f64::total_cmp);
        let apart = (high.y - low.y) / count as f64;
        let between = turns.windows(2).filter(|ends| ends[1] > ends[0]);
        let levels = between.flat_map(|ends| {
            let (from, height) = (ends[0], ends[1] - ends[0]);
            let count = (height / apart).ceil().max(1.0) as usize;
            (0..count).map(move |step| from + height * (step as f64 + 0.5) / count as f64)
        });
        levels.collect()
    }
}

/// The place on a line that is nearest to another.
fn nearest_on([from, to]: [DVec2; 2], at: DVec2) -> DVec2 {
    let along = to - from;
    let share = (at - from).dot(along) / along.length_squared();
    from + along
        * if share.is_finite() {
            share.clamp(0.0, 1.0)
        } else {
            0.0
        }
}

/// Whether a side is at least this long, which one is not that has no length at all.
fn is_long([from, to]: [DVec2; 2], least: f64) -> bool {
    from.distance(to) >= least
}

/// What is wrong with a side from the last of some corners to another place, given that nothing is with
/// those between them. It may not be shorter than `least`.
pub fn fault_to(placed: &[DVec2], at: DVec2, least: f64) -> Option<Fault> {
    let last = placed.len().checked_sub(1)?;
    let next = [placed[last], at];
    if !is_long(next, least) {
        return Some(Fault::Short(last));
    }
    placed.windows(2).enumerate().find_map(|(number, ends)| {
        let at = if number + 1 == last {
            goes_back([ends[0], ends[1]], next).then_some(next[0])
        } else {
            meeting([ends[0], ends[1]], next)
        };
        let sides = [number, last];
        at.map(|at| Fault::Crosses { sides, at })
    })
}

/// Whether a side goes back over the one that it goes on from.
fn goes_back(before: [DVec2; 2], after: [DVec2; 2]) -> bool {
    let [before, after] = [before, after].map(|[from, to]| (to - from).normalize_or_zero());
    before.perp_dot(after).abs() < SAME_WAY && before.dot(after) < 0.0
}

/// What there is of a line in a box.
fn part_within([from, to]: [DVec2; 2], [low, high]: [DVec2; 2]) -> Option<[DVec2; 2]> {
    let along = to - from;
    let (mut enters, mut leaves) = (0.0_f64, 1.0_f64);
    for way in 0..2 {
        if along[way] == 0.0 {
            if !(low[way] - TOUCHING..=high[way] + TOUCHING).contains(&from[way]) {
                return None;
            }
            continue;
        }
        let [one, other] = [low, high].map(|end| (end - from)[way] / along[way]);
        enters = enters.max(one.min(other));
        leaves = leaves.min(one.max(other));
    }
    let ends = [enters, leaves].map(|share| from + along * share);
    (enters < leaves && ends[0].distance(ends[1]) > TOUCHING).then_some(ends)
}

/// Where these lines end, each place once.
pub fn ends_of(lines: &[[DVec2; 2]]) -> Vec<DVec2> {
    let mut places: Vec<DVec2> = Vec::new();
    for &at in lines.iter().flatten() {
        if places.iter().all(|place| place.distance(at) > TOUCHING) {
            places.push(at);
        }
    }
    places
}

/// How far along each of two lines they cross, as shares of those.
fn crossing([from, to]: [DVec2; 2], [start, end]: [DVec2; 2]) -> Option<[f64; 2]> {
    let (along, other) = (to - from, end - start);
    let turn = along.perp_dot(other);
    let shares = [other, along].map(|way| (start - from).perp_dot(way) / turn);
    let is_on = |share: &f64| (0.0..=1.0).contains(share);
    shares.iter().all(is_on).then_some(shares)
}

/// Where two lines cross or touch.
fn meeting(one: [DVec2; 2], other: [DVec2; 2]) -> Option<DVec2> {
    if let Some([along, _]) = crossing(one, other) {
        return Some(one[0].lerp(one[1], along));
    }
    let ends = one.map(|end| (end, nearest_on(other, end)));
    let others = other.map(|end| (end, nearest_on(one, end)));
    let touching = ends.into_iter().chain(others);
    let mut touching = touching.filter(|(end, on)| end.distance(*on) <= TOUCHING);
    touching.next().map(|(end, _)| end)
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEAST: f64 = 0.01;

    fn traced(corners: &[[f64; 2]]) -> Traced {
        Traced::new(
            corners
                .iter()
                .map(|at| DVec2::from(*at))
                .collect::<Vec<_>>(),
        )
    }

    /// The one in the storyboard: up the left, along the top, down a slant and back.
    fn slanted() -> Traced {
        traced(&[[0.0, 0.0], [0.0, 100.0], [160.0, 100.0], [260.0, 0.0]])
    }

    /// A corner with another cut out of it.
    fn notched() -> Traced {
        let corners = [
            [0., 0.],
            [60., 0.],
            [60., 20.],
            [25., 20.],
            [25., 50.],
            [0., 50.],
        ];
        traced(&corners)
    }

    fn lengths(of: &Traced) -> Vec<f64> {
        let round = |length: f64| (length * 1e3).round() / 1e3;
        (0..of.count()).map(|side| round(of.length(side))).collect()
    }

    #[test]
    fn a_typed_length_holds_one_end_and_turns_no_side() {
        let shape = slanted();
        assert_eq!(lengths(&shape), [100.0, 160.0, 141.421, 260.0]);
        let first = shape.with_length(2, 100.0, Holds::First);
        assert_eq!(lengths(&first), [70.711, 160.0, 100.0, 230.711]);
        assert_eq!(first.corner(2), shape.corner(2));
        let second = shape.with_length(2, 100.0, Holds::Second);
        assert_eq!(lengths(&second), [70.711, 189.289, 100.0, 260.0]);
        assert_eq!(second.corner(3), shape.corner(3));

        // A step of a notch gets longer and stays square, whichever way round it was drawn.
        let mut other = notched();
        other.corners.reverse();
        for (shape, side) in [(notched(), 2), (other, 2)] {
            assert_eq!(shape.length(side), 35.0);
            for (holds, expected) in [(Holds::First, 45.0), (Holds::Second, 45.0)] {
                let longer = shape.with_length(side, expected, holds);
                assert_eq!(longer.length(side), expected);
                let turns = (0..6).map(|at| longer.way(at).dot(longer.way((at + 1) % 6)));
                assert!(
                    turns.into_iter().all(|turn| turn.abs() < 1e-12),
                    "{longer:?}"
                );
                assert_eq!(longer.fault(LEAST), None);
            }
        }

        // A triangle can only be as much larger all round.
        let half = traced(&[[0.0, 0.0], [40.0, 0.0], [0.0, 30.0]]);
        let grown = half.with_length(1, 100.0, Holds::First);
        assert_eq!(lengths(&grown), [80.0, 100.0, 60.0]);
        assert_eq!(grown.corner(1), half.corner(1));
    }

    #[test]
    fn what_goes_straight_on_from_a_side_slides_along_with_it() {
        let split = slanted().split(1);
        assert_eq!(split.corner(2), DVec2::new(80.0, 100.0));
        assert_eq!(split.fault(LEAST), None);
        assert_eq!(split.plain(), slanted());
        for side in [1, 2] {
            // It looks up, to the left of where it goes.
            let slid = split.slid(side, 20.0);
            let expected = [[0., 0.], [0., 120.], [80., 120.], [140., 120.], [260., 0.]];
            for (is, expected) in slid.corners.iter().zip(expected) {
                assert!(is.abs_diff_eq(expected.into(), 1e-9), "{side}: {is}");
            }
        }
        // Up to there, another length only moves the corner along.
        let other = split.with_length(1, 30.0, Holds::First);
        assert_eq!(other.corner(2), DVec2::new(30.0, 100.0));
        assert_eq!(other.plain(), slanted());
        assert_eq!(split.without(2), slanted());
    }

    #[test]
    fn sides_that_cross_or_touch_are_found() {
        let fault = |corners: &[[f64; 2]]| traced(corners).fault(LEAST);
        assert_eq!(slanted().fault(LEAST), None);
        assert_eq!(notched().fault(LEAST), None);
        let over = slanted().with_corner(0, DVec2::new(80.0, 115.0));
        let Some(Fault::Crosses { sides, at }) = over.fault(LEAST) else {
            panic!("{:?}", over.fault(LEAST));
        };
        assert_eq!(sides, [1, 3]);
        assert!((at.y - 100.0).abs() < 1e-9 && at.x > 80.0, "{at}");
        // A corner on another side.
        let on = fault(&[[0., 0.], [50., 0.], [50., 40.], [20., 0.], [0., 40.]]);
        assert!(matches!(on, Some(Fault::Crosses { at, .. }) if at == DVec2::new(20.0, 0.0)));
        // Straight back over itself, and no area at all.
        let back = fault(&[[0., 0.], [50., 0.], [20., 0.], [20., 40.]]);
        assert!(matches!(back, Some(Fault::Crosses { .. })), "{back:?}");
        let flat = fault(&[[0., 0.], [50., 0.], [20., 0.]]);
        assert!(matches!(flat, Some(Fault::Crosses { .. })), "{flat:?}");
        assert_eq!(fault(&[[0., 0.], [50., 0.]]), Some(Fault::Open));
        let short = fault(&[[0., 0.], [50., 0.], [50., 0.001], [0., 40.]]);
        assert_eq!(short, Some(Fault::Short(1)));
        let nowhere = fault(&[[0., 0.], [f64::NAN, 0.], [50., 10.], [0., 40.]]);
        assert!(nowhere.is_some());
    }

    #[test]
    fn a_notched_one_is_hollow_where_the_notch_is() {
        let shape = notched();
        assert!(shape.has(DVec2::new(10.0, 40.0)) && shape.has(DVec2::new(50.0, 10.0)));
        assert!(!shape.has(DVec2::new(50.0, 40.0)) && !shape.has(DVec2::new(-1.0, 10.0)));
        assert_eq!(shape.spans(0, 10.0), [[0.0, 60.0]]);
        assert_eq!(shape.spans(1, 40.0), [[0.0, 20.0]]);
        assert!(shape.spans(0, 55.0).is_empty());
        let fork = [
            [0., 0.],
            [60., 0.],
            [60., 50.],
            [40., 50.],
            [40., 20.],
            [20., 20.],
            [20., 50.],
            [0., 50.],
        ];
        assert_eq!(traced(&fork).spans(0, 30.0), [[0.0, 20.0], [40.0, 60.0]]);
        let from = DVec2::new(100.0, 40.0);
        assert_eq!(shape.enters([from, DVec2::new(0.0, 40.0)]), Some(0.75));
        assert_eq!(shape.enters([from, DVec2::new(30.0, 40.0)]), None);
        assert_eq!(shape.nearest_side(DVec2::new(40.0, 22.0)), Some((2, 2.0)));
        assert_eq!(shape.nearest_corner(DVec2::new(61.0, 0.0)), Some((1, 1.0)));
        assert_eq!(shape.reach_along(DVec2::NEG_X), 0.0);
        let l = traced(&[
            [0., 0.],
            [90., 0.],
            [90., 5.],
            [5., 5.],
            [5., 90.],
            [0., 90.],
        ]);
        assert!(slanted().has(slanted().heart()));
        assert!(l.has(l.heart()), "{}", l.heart());
        let mut other = shape.clone();
        other.corners.reverse();
        assert_eq!([shape.area(), other.area()], [1950.0, -1950.0]);
        assert_eq!(other.anticlockwise().area(), 1950.0);
    }

    #[test]
    fn only_what_is_in_a_box_is_gone_round() {
        let shape = notched();
        let all: Vec<_> = shape.sides().collect();
        assert_eq!(
            shape.round_within([DVec2::splat(-9.0), DVec2::splat(90.0)]),
            all
        );
        assert_eq!(ends_of(&all).len(), 6);
        // Flush with two edges of it, as they are in single precision, and over the other two.
        let room = [DVec2::new(1e-5, -1e-5), DVec2::new(50.0, 30.0)];
        let inside = shape.round_within(room);
        let around = Traced::round(inside.iter().copied()).expect("still closed");
        assert_eq!(around.count(), 6);
        assert!((around.area().abs() - (50.0 * 20.0 + 25.0 * 10.0)).abs() < 0.01);
        // In two pieces.
        let room = [DVec2::new(-9.0, 10.0), DVec2::new(20.0, 90.0)];
        assert_eq!(shape.round_within(room).len(), 4);
        // All of the box is inside, and then none of it is.
        let room = [DVec2::new(5.0, 5.0), DVec2::new(20.0, 15.0)];
        assert_eq!(ends_of(&shape.round_within(room)).len(), 4);
        let room = [DVec2::new(30.0, 30.0), DVec2::new(50.0, 45.0)];
        assert_eq!(shape.round_within(room), [[DVec2::ZERO; 2]; 0]);

        let mut lines = all.clone();
        lines.swap(1, 4);
        lines[2].reverse();
        let round = Traced::round(lines.clone()).expect("closed");
        assert_eq!((round.count(), round.area().abs()), (6, 1950.0));
        lines.pop();
        assert_eq!(Traced::round(lines), None);
    }

    #[test]
    fn the_levels_miss_no_part_however_small() {
        // Only the very tip of a slanted one is in the box.
        let shape = slanted();
        let room = [DVec2::new(255.0, -50.0), DVec2::new(400.0, 500.0)];
        let levels = shape.levels(room, 5);
        let met = levels.iter().flat_map(|y| shape.spans(0, *y));
        assert!(
            met.into_iter().any(|[_, end]| end > room[0].x),
            "{levels:?}"
        );
        let even = shape.levels(shape.bounds(), 5);
        assert_eq!(even.len(), 5, "{even:?}");
    }
}
