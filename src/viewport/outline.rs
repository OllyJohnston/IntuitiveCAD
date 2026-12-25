//! How far chosen sides of a flat outline can move inwards before it no longer holds together.

use std::f64::consts::{PI, TAU};

use glam::DVec2;

/// Points closer together than this many millimetres are the same.
const SAME: f64 = 1e-5;
/// The sine of the angle between two sides below which one runs smoothly on into the other.
const SMOOTH: f64 = 2e-3;
/// How many distances to try on the way to the furthest one.
const TRIES: u32 = 32;
/// How many times to halve what is left between the last that is possible and the first that is not.
const HALVINGS: u32 = 40;

/// One side of an outline, which has the inside on its left.
#[derive(Clone, Debug)]
pub struct Side {
    /// Its ends if it is straight, or else as many points along it as it takes.
    pub points: Vec<DVec2>,
    /// How far it moves inwards for each step.
    pub speed: f64,
}

/// What a side runs along.
#[derive(Clone, Copy, Debug)]
enum Course {
    Line {
        from: DVec2,
        /// Of unit length.
        along: DVec2,
    },
    Circle {
        middle: DVec2,
        radius: f64,
        /// 1 if it goes round anticlockwise, or else -1.
        turn: f64,
    },
}

impl Course {
    fn between(from: DVec2, to: DVec2) -> Self {
        let along = (to - from).normalize_or_zero();
        Self::Line { from, along }
    }

    /// The line or circle that all of these points are on, if there is one.
    fn through(points: &[DVec2]) -> Option<Self> {
        if let [from, to] = points {
            return Some(Self::between(*from, *to));
        }
        let third = points.len() / 3;
        let [a, b, c] = [0, third, 2 * third].map(|index| points[index]);
        let (ab, ac) = (b - a, c - a);
        let area = 2.0 * ab.perp_dot(ac);
        let to_middle = (ac.perp() * ab.length_squared() - ab.perp() * ac.length_squared()) / area;
        let middle = a - to_middle;
        let radius = to_middle.length();
        let is_on_it = |point: &DVec2| (point.distance(middle) - radius).abs() < SAME;
        (radius.is_finite() && points.iter().all(is_on_it)).then(|| Self::Circle {
            middle,
            radius,
            turn: area.signum(),
        })
    }

    /// The same one so far to the left.
    fn moved(self, by: f64) -> Self {
        match self {
            Self::Line { from, along } => Self::Line {
                from: from + along.perp() * by,
                along,
            },
            Self::Circle {
                middle,
                radius,
                turn,
            } => Self::Circle {
                middle,
                radius: radius - turn * by,
                turn,
            },
        }
    }

    /// Which way it goes at a point of it.
    fn direction_at(self, point: DVec2) -> DVec2 {
        match self {
            Self::Line { along, .. } => along,
            Self::Circle { middle, turn, .. } => (point - middle).perp().normalize_or_zero() * turn,
        }
    }

    /// Where it meets another one, if they do more than touch.
    fn meets(self, other: Self) -> [Option<DVec2>; 2] {
        match (self, other) {
            (Self::Line { from, along }, Self::Line { from: at, along: b }) => {
                let across = along.perp_dot(b);
                let is_parallel = across.abs() < f64::EPSILON;
                let point =
                    (!is_parallel).then(|| from + along * ((at - from).perp_dot(b) / across));
                [point, None]
            }
            (Self::Line { from, along }, Self::Circle { middle, radius, .. }) => {
                let nearest = from + along * (middle - from).dot(along);
                let half = radius.powi(2) - nearest.distance_squared(middle);
                [-1.0, 1.0].map(|way| (half > 0.0).then(|| nearest + along * way * half.sqrt()))
            }
            (Self::Circle { .. }, Self::Line { .. }) => other.meets(self),
            (
                Self::Circle { middle, radius, .. },
                Self::Circle {
                    middle: other,
                    radius: their,
                    ..
                },
            ) => {
                let apart = other - middle;
                let square = apart.length_squared();
                let share = (square + radius.powi(2) - their.powi(2)) / (2.0 * square);
                let half = radius.powi(2) / square - share.powi(2);
                [-1.0, 1.0].map(|way| {
                    (half > 0.0).then(|| middle + apart * share + apart.perp() * way * half.sqrt())
                })
            }
        }
    }
}

/// A side as it is after some steps.
#[derive(Clone, Copy, Debug)]
struct Piece {
    side: usize,
    course: Course,
    from: DVec2,
    to: DVec2,
    /// How far round it goes, if it is on a circle.
    sweep: f64,
}

impl Piece {
    fn has(&self, point: DVec2) -> bool {
        match self.course {
            Course::Line { from, along } => {
                let place = |point: DVec2| (point - from).dot(along);
                (place(self.from)..=place(self.to)).contains(&place(point))
            }
            Course::Circle { middle, turn, .. } => {
                round_from(self.from - middle, point - middle, turn) <= self.sweep
            }
        }
    }

    fn is_an_end(&self, point: DVec2) -> bool {
        [self.from, self.to]
            .iter()
            .any(|end| end.distance(point) < SAME)
    }

    fn crosses(&self, other: &Self) -> bool {
        let points = self.course.meets(other.course).into_iter().flatten();
        points.into_iter().any(|point| {
            let is_corner = self.is_an_end(point) && other.is_an_end(point);
            !is_corner && self.has(point) && other.has(point)
        })
    }

    /// How far round a point it goes, in radians and anticlockwise.
    fn around(&self, point: DVec2) -> f64 {
        let (from, to) = (self.from - point, self.to - point);
        let straight = from.perp_dot(to).atan2(from.dot(to));
        match self.course {
            Course::Line { .. } => straight,
            Course::Circle {
                middle,
                radius,
                turn,
            } => {
                let is_within = point.distance(middle) < radius;
                if self.sweep >= TAU {
                    return if is_within { turn * TAU } else { 0.0 };
                }
                let chord = self.to - self.from;
                let is_beyond_chord = chord.perp_dot(point - self.from) * turn < 0.0;
                if is_within && is_beyond_chord {
                    straight + turn * TAU
                } else {
                    straight
                }
            }
        }
    }
}

/// How far round it is from one direction to another, going the way of `turn`.
fn round_from(from: DVec2, to: DVec2, turn: f64) -> f64 {
    (from.perp_dot(to) * turn)
        .atan2(from.dot(to))
        .rem_euclid(TAU)
}

/// How many steps the sides can move, which is without end if none of them does.
pub fn room(sides: &[Side]) -> f64 {
    let speeds = sides.iter().map(|side| side.speed);
    let slowest = speeds.filter(|speed| *speed > 0.0).reduce(f64::min);
    let points = || sides.iter().flat_map(|side| &side.points).copied();
    let bounds = points().reduce(DVec2::min).zip(points().reduce(DVec2::max));
    let Some((slowest, (min, max))) = slowest.zip(bounds) else {
        return f64::INFINITY;
    };
    let outline = Outline::new(sides);
    let furthest = min.distance(max) / slowest;
    let tries = (1..=TRIES).map(|step| furthest * f64::from(step) / f64::from(TRIES));
    let mut possible = 0.0;
    for distance in tries {
        if outline.holds_after(distance) {
            possible = distance;
            continue;
        }
        let mut impossible = distance;
        for _ in 0..HALVINGS {
            let middle = f64::midpoint(possible, impossible);
            if outline.holds_after(middle) {
                possible = middle;
            } else {
                impossible = middle;
            }
        }
        return possible;
    }
    possible
}

struct Outline<'a> {
    sides: &'a [Side],
    /// What each starts and ends on. For one that is neither straight nor round, those differ.
    courses: Vec<[Course; 2]>,
    /// The side that starts where each ends, which is itself if it goes all the way round.
    next: Vec<Option<usize>>,
    /// All of the sides on each way round.
    loops: Vec<Vec<usize>>,
    /// Whether each side moves, or one of its ends does.
    is_moving: Vec<bool>,
    /// How often each way round goes round the start of each other one.
    windings: Vec<i32>,
}

impl<'a> Outline<'a> {
    fn new(sides: &'a [Side]) -> Self {
        let courses = sides.iter().map(|Side { points, .. }| {
            let last = points.len() - 1;
            Course::through(points).map_or_else(
                || {
                    [
                        Course::between(points[0], points[1]),
                        Course::between(points[last - 1], points[last]),
                    ]
                },
                |course| [course; 2],
            )
        });
        let next: Vec<_> = sides
            .iter()
            .map(|side| {
                let end = side.points[side.points.len() - 1];
                let starts_there = |other: &Side| other.points[0].distance(end) < SAME;
                sides.iter().position(starts_there)
            })
            .collect();
        let moves = |index: usize| sides[index].speed > 0.0;
        let previous = |index: usize| next.iter().position(|next| *next == Some(index));
        let is_moving = (0..sides.len()).map(|index| {
            moves(index) || next[index].is_some_and(moves) || previous(index).is_some_and(moves)
        });
        let mut outline = Self {
            sides,
            courses: courses.collect(),
            is_moving: is_moving.collect(),
            loops: loops(&next),
            next,
            windings: Vec::new(),
        };
        outline.windings = outline
            .pieces_after(0.0)
            .map(|pieces| outline.windings_of(&pieces))
            .unwrap_or_default();
        outline
    }

    /// Whether it is still the same outline, only narrower, once every side has moved this far.
    fn holds_after(&self, distance: f64) -> bool {
        let Some(pieces) = self.pieces_after(distance) else {
            return false;
        };
        let moving = pieces.iter().filter(|piece| self.is_moving[piece.side]);
        let is_crossed = moving.into_iter().any(|piece| {
            let mut others = pieces.iter().filter(|other| other.side != piece.side);
            others.any(|other| piece.crosses(other))
        });
        !is_crossed && self.windings_of(&pieces) == self.windings
    }

    /// Where every side is once all have moved this far, unless one of them has gone by then.
    fn pieces_after(&self, distance: f64) -> Option<Vec<Piece>> {
        let moved = |side: usize, end: usize| {
            self.courses[side][end].moved(self.sides[side].speed * distance)
        };
        let corners = (0..self.sides.len()).map(|side| {
            let points = &self.sides[side].points;
            let end = points[points.len() - 1];
            let [before, after] = [self.courses[side][1], self.courses[self.next[side]?][0]];
            let turns = |at: DVec2, before: Course, after: Course| {
                before.direction_at(at).perp_dot(after.direction_at(at))
            };
            let turn = turns(end, before, after);
            let by = self.sides[side].speed * distance;
            if turn.abs() < SMOOTH {
                return Some(end + before.direction_at(end).perp() * by);
            }
            let (before, after) = (moved(side, 1), moved(self.next[side]?, 0));
            let points = before.meets(after).into_iter().flatten();
            // Of two places where they meet, only one has the inside on the same side.
            let mut points = points.filter(|&at| turns(at, before, after) * turn > 0.0);
            points.next()
        });
        let corners: Vec<_> = corners.collect::<Option<_>>()?;
        let mut pieces = Vec::with_capacity(self.sides.len());
        for (side, Side { points, .. }) in self.sides.iter().enumerate() {
            let previous = self.next.iter().position(|next| *next == Some(side))?;
            let (from, to) = (corners[previous], corners[side]);
            let courses = &self.courses[side];
            let last = points.len() - 1;
            if points.len() > 2 && matches!(courses[0], Course::Line { .. }) {
                // Something else than a line or a circle, which has only its ends moved.
                let at = |index: usize| match index {
                    0 => from,
                    index if index == last => to,
                    index => points[index],
                };
                pieces.extend((0..last).map(|index| {
                    let (from, to) = (at(index), at(index + 1));
                    let course = Course::between(from, to);
                    Piece {
                        side,
                        course,
                        from,
                        to,
                        sweep: 0.0,
                    }
                }));
                continue;
            }
            let course = moved(side, 0);
            let sweep = match course {
                Course::Line { along, .. } => {
                    if (to - from).dot(along) <= 0.0 {
                        return None;
                    }
                    0.0
                }
                Course::Circle { radius, .. } if radius <= 0.0 => return None,
                Course::Circle { .. } if previous == side => TAU,
                Course::Circle { middle, turn, .. } => {
                    let shift = |before: DVec2, now: DVec2| {
                        let round = round_from(before - middle, now - middle, turn);
                        if round > PI { round - TAU } else { round }
                    };
                    let whole = round_from(points[0] - middle, points[last] - middle, turn);
                    let sweep = whole + shift(points[last], to) - shift(points[0], from);
                    if !(0.0..TAU).contains(&sweep) {
                        return None;
                    }
                    sweep
                }
            };
            pieces.push(Piece {
                side,
                course,
                from,
                to,
                sweep,
            });
        }
        Some(pieces)
    }

    fn windings_of(&self, pieces: &[Piece]) -> Vec<i32> {
        let starts = self.loops.iter().filter_map(|sides| {
            let start = pieces.iter().find(|piece| piece.side == sides[0])?;
            Some((sides, start.from))
        });
        let starts: Vec<_> = starts.collect();
        let mut windings = Vec::new();
        for (sides, _) in &starts {
            for (others, start) in &starts {
                if sides == others {
                    continue;
                }
                let own = pieces.iter().filter(|piece| sides.contains(&piece.side));
                let round: f64 = own.map(|piece| piece.around(*start)).sum();
                windings.push((round / TAU).round() as i32);
            }
        }
        windings
    }
}

/// The sides that follow on from one another, until they are back where they started.
fn loops(next: &[Option<usize>]) -> Vec<Vec<usize>> {
    let mut loops: Vec<Vec<usize>> = Vec::new();
    for start in 0..next.len() {
        if loops.iter().any(|sides| sides.contains(&start)) {
            continue;
        }
        let mut sides = vec![start];
        let mut at = next[start];
        while let Some(side) = at.filter(|side| !sides.contains(side)) {
            sides.push(side);
            at = next[side];
        }
        loops.push(sides);
    }
    loops
}

#[cfg(test)]
mod tests {
    use super::*;

    fn line(from: [f64; 2], to: [f64; 2], speed: f64) -> Side {
        let points = [from, to].map(DVec2::from).to_vec();
        Side { points, speed }
    }

    /// Part of a circle, from one angle to another in degrees.
    fn arc(middle: [f64; 2], radius: f64, [from, to]: [f64; 2], speed: f64) -> Side {
        let at = |step: u32| {
            let angle = (from + (to - from) * f64::from(step) / 24.0).to_radians();
            DVec2::from(middle) + DVec2::from_angle(angle) * radius
        };
        let points = (0..=24).map(at).collect();
        Side { points, speed }
    }

    /// A rectangle from the origin, with a speed for each side from the lowest one on.
    fn rectangle(width: f64, height: f64, speeds: [f64; 4]) -> Vec<Side> {
        let corners = [[0.0, 0.0], [width, 0.0], [width, height], [0.0, height]];
        let sides = (0..4).map(|side| line(corners[side], corners[(side + 1) % 4], speeds[side]));
        sides.collect()
    }

    #[track_caller]
    fn assert_room(sides: &[Side], expected: f64) {
        let room = room(sides);
        assert!(
            (room - expected).abs() < 1e-4,
            "{room} instead of {expected}"
        );
    }

    #[test]
    fn sides_move_until_one_of_them_is_gone() {
        assert_room(&rectangle(40.0, 10.0, [1.0, 0.0, 0.0, 0.0]), 10.0);
        assert_room(&rectangle(40.0, 10.0, [1.0, 0.0, 1.0, 0.0]), 5.0);
        assert_room(&rectangle(40.0, 10.0, [1.0, 0.0, 3.0, 0.0]), 2.5);
        assert_room(&rectangle(40.0, 10.0, [0.0, 1.0, 0.0, 0.0]), 40.0);
        assert_room(&rectangle(40.0, 10.0, [1.0; 4]), 5.0);
        assert_eq!(room(&rectangle(40.0, 10.0, [0.0; 4])), f64::INFINITY);
    }

    #[test]
    fn a_disc_can_shrink_to_its_middle() {
        assert_room(&[arc([3.0, 4.0], 10.0, [0.0, 360.0], 1.0)], 10.0);
    }

    #[test]
    fn a_hole_grows_until_it_comes_to_something() {
        let hole = |at, radius, speed| arc(at, radius, [360.0, 0.0], speed);
        let plate = |speed| rectangle(40.0, 40.0, [speed; 4]);
        let with = |mut sides: Vec<Side>, holes: Vec<Side>| {
            sides.extend(holes);
            sides
        };
        assert_room(&with(plate(0.0), vec![hole([20.0, 20.0], 10.0, 1.0)]), 10.0);
        assert_room(&with(plate(1.0), vec![hole([20.0, 20.0], 10.0, 1.0)]), 5.0);
        // The hole itself stays, and the plate comes to it.
        assert_room(&with(plate(1.0), vec![hole([20.0, 20.0], 10.0, 0.0)]), 10.0);
        // A small hole is met long before it could be swallowed whole.
        let two = |speed| vec![hole([20.0, 20.0], 5.0, 1.0), hole([28.0, 20.0], 1.0, speed)];
        assert_room(&with(plate(0.0), two(0.0)), 2.0);
        assert_room(&with(plate(0.0), two(1.0)), 1.0);
        // A side comes to a hole in front of it, and not to one that it goes past.
        let low = |x| {
            with(
                rectangle(40.0, 40.0, [1.0, 0.0, 0.0, 0.0]),
                vec![hole([x, 9.0], 2.0, 0.0)],
            )
        };
        assert_room(&low(20.0), 7.0);
    }

    #[test]
    fn a_side_that_runs_on_into_a_round_end_goes_with_it() {
        let slot = |end: f64| {
            vec![
                line([0.0, 0.0], [30.0, 0.0], 1.0),
                arc([30.0, 10.0], 10.0, [-90.0, 90.0], 1.0),
                line([30.0, 20.0], [0.0, 20.0], 1.0),
                line([0.0, 20.0], [0.0, 0.0], end),
            ]
        };
        assert_room(&slot(0.0), 10.0);
        assert_room(&slot(1.0), 10.0);
        let corners = |radius: f64| {
            let far = 40.0 - radius;
            let ends = [[far, radius], [far, far], [radius, far], [radius, radius]];
            let starts = [[radius, 0.0], [40.0, radius], [far, 40.0], [0.0, far]];
            let stops = [[far, 0.0], [40.0, far], [radius, 40.0], [0.0, radius]];
            let sides = (0..4).flat_map(|side| {
                let angle = 90.0 * (side as f64 - 1.0);
                [
                    line(starts[side], stops[side], 1.0),
                    arc(ends[side], radius, [angle, angle + 90.0], 1.0),
                ]
            });
            sides.collect::<Vec<_>>()
        };
        assert_room(&corners(5.0), 5.0);
    }

    #[test]
    fn a_round_bump_goes_once_its_circle_no_longer_reaches_the_side_that_it_is_on() {
        let sides = [
            line([0.0, 0.0], [40.0, 0.0], 1.0),
            line([40.0, 0.0], [40.0, 10.0], 1.0),
            arc([40.0, 20.0], 10.0, [-90.0, 90.0], 1.0),
            line([40.0, 30.0], [40.0, 40.0], 1.0),
            line([40.0, 40.0], [0.0, 40.0], 1.0),
            line([0.0, 40.0], [0.0, 0.0], 1.0),
        ];
        assert_room(&sides, 5.0);
    }

    #[test]
    fn a_side_slides_along_a_round_one_beside_it() {
        // The flat of a D moves towards the furthest point of its circle.
        let flat = |middle: f64| {
            let across = (100.0 - middle * middle).sqrt();
            let half = (across / 10.0).acos().to_degrees();
            let from = if middle < 0.0 { -half } else { half };
            vec![
                line([0.0, across], [0.0, -across], 1.0),
                arc([-middle, 0.0], 10.0, [from - 90.0, 90.0 - from], 0.0),
            ]
        };
        assert_room(&flat(0.0), 10.0);
        assert_room(&flat(5.0), 5.0);
        assert_room(&flat(-5.0), 15.0);
    }

    #[test]
    fn a_side_that_is_neither_straight_nor_round_is_not_run_into() {
        let bulge = [
            [40.0, 0.0],
            [36.0, 10.0],
            [34.0, 20.0],
            [36.0, 30.0],
            [40.0, 40.0],
        ];
        let mut sides = rectangle(40.0, 40.0, [0.0, 0.0, 0.0, 1.0]);
        sides[1].points = bulge.map(DVec2::from).to_vec();
        assert_room(&sides, 34.0);
    }
}
