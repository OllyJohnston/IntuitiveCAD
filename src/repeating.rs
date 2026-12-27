//! Making a row of copies of a body, from asking for that until it is kept or given up.

use glam::DVec3;

use crate::kernel::protocol::{BodyId, KernelCommand};
use crate::mover::{REACH, nearest_on_line};
use crate::shape_maker::{SIZE_LIMITS, tidy};
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::End;
use crate::viewport::measure::Measure;
use crate::viewport::picking::Ray;

/// How few and how many there can be in a row, counting the one that is there already.
pub const FEWEST: u32 = 2;
pub const MOST: u32 = 100;
/// How many there are to begin with.
const FIRST_NUMBER: u32 = 3;
/// How far apart two in a row have to be at least, from the start of one to the start of the next.
const LEAST_STEP: f64 = SIZE_LIMITS.0;
/// Gaps shorter than this many millimetres are none.
const NOTHING: f64 = 1e-6;

/// The corners of a box where each coordinate is lowest and highest.
type Bounds = [DVec3; 2];

/// Which of the two lengths was set last, in millimetres. The other one follows from it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Spacing {
    /// Between one and the next, which is less than nothing where they overlap.
    Gap(f64),
    /// From the outside of the first to the outside of the last.
    Overall(f64),
}

#[derive(Clone, Copy, Debug, PartialEq)]
struct Row {
    number: u32,
    along: Axis,
    /// Whether it goes the way that the numbers on the axis go down.
    is_backwards: bool,
    spacing: Spacing,
}

/// The last one in hand.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The point that stays under the pointer.
    from: DVec3,
    /// What to go back to.
    before: Row,
}

/// How the gaps in a row look.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    Apart,
    /// With no gap at all.
    Closed,
    /// With less than none, so that they are in each other's way unless their shape leaves room.
    Overlapping,
}

/// A row, as it is going to be.
#[derive(Clone, Debug)]
pub struct Repeating {
    body: BodyId,
    /// The box around the body that is there already.
    bounds: Bounds,
    row: Row,
    held: Option<Held>,
}

impl Repeating {
    /// Starts on a row next to a body, across the shorter of the ways that it lies.
    pub fn start(body: BodyId, bounds: Bounds, sheet: Bounds, unit: LengthUnit) -> Self {
        let size = bounds[1] - bounds[0];
        let along = if size.y < size.x { Axis::Y } else { Axis::X };
        let gap = tidy(size[along as usize], unit);
        let mut new = Self {
            body,
            bounds,
            row: Row {
                number: FIRST_NUMBER,
                along,
                is_backwards: false,
                spacing: Spacing::Gap(gap),
            },
            held: None,
        };
        let is_on_sheet = |own: &Self| {
            let axis = along as usize;
            let last = own.last()[axis];
            bounds[0][axis] + last >= sheet[0][axis] && bounds[1][axis] + last <= sheet[1][axis]
        };
        if !is_on_sheet(&new) {
            new.turn_round();
            if !is_on_sheet(&new) {
                new.turn_round();
            }
        }
        new
    }

    pub fn body(&self) -> BodyId {
        self.body
    }

    pub fn number(&self) -> u32 {
        self.row.number
    }

    /// How many more there are going to be.
    pub fn more(&self) -> u32 {
        self.row.number - 1
    }

    /// Whichever length was set last stays as it is.
    pub fn set_number(&mut self, number: u32) {
        self.row.number = number.clamp(FEWEST, MOST);
    }

    pub fn along(&self) -> Axis {
        self.row.along
    }

    /// The body has another size that way, so only the gap is of any use there.
    pub fn set_along(&mut self, along: Axis) {
        if along != self.row.along {
            self.row.spacing = Spacing::Gap(self.gap().max(0.0));
            self.row.along = along;
        }
    }

    /// Has it go the other way from the body.
    pub fn turn_round(&mut self) {
        self.row.is_backwards = !self.row.is_backwards;
    }

    /// How long the body is along the row.
    fn size(&self) -> f64 {
        (self.bounds[1] - self.bounds[0])[self.row.along as usize]
    }

    /// From the start of one to the start of the next.
    fn step(&self) -> f64 {
        match self.row.spacing {
            Spacing::Gap(gap) => self.size() + gap,
            Spacing::Overall(overall) => (overall - self.size()) / f64::from(self.more()),
        }
    }

    pub fn gap(&self) -> f64 {
        match self.row.spacing {
            Spacing::Gap(gap) => gap,
            Spacing::Overall(_) => self.step() - self.size(),
        }
    }

    pub fn overall(&self) -> f64 {
        match self.row.spacing {
            Spacing::Gap(_) => self.size() + self.reach(),
            Spacing::Overall(overall) => overall,
        }
    }

    /// How far the last one is from the body, whichever way that is.
    fn reach(&self) -> f64 {
        match self.row.spacing {
            Spacing::Gap(_) => self.step() * f64::from(self.more()),
            Spacing::Overall(overall) => overall - self.size(),
        }
    }

    pub fn set_gap(&mut self, gap: f64) {
        self.row.spacing = Spacing::Gap(gap);
    }

    pub fn set_overall(&mut self, overall: f64) {
        self.row.spacing = Spacing::Overall(overall);
    }

    pub fn gap_limits(&self) -> (f64, f64) {
        (LEAST_STEP - self.size(), SIZE_LIMITS.1)
    }

    pub fn overall_limits(&self) -> (f64, f64) {
        let least = self.size() + LEAST_STEP * f64::from(self.more());
        (least, SIZE_LIMITS.1.max(least))
    }

    pub fn fit(&self) -> Fit {
        match self.gap() {
            gap if gap > NOTHING => Fit::Apart,
            gap if gap < -NOTHING => Fit::Overlapping,
            _ => Fit::Closed,
        }
    }

    /// Which way it goes.
    fn towards(&self) -> DVec3 {
        let along = self.row.along.direction();
        if self.row.is_backwards { -along } else { along }
    }

    /// How far each new one is from the body.
    pub fn places(&self) -> Vec<DVec3> {
        let by = self.towards() * self.step();
        (1..self.row.number)
            .map(|count| by * f64::from(count))
            .collect()
    }

    /// How far the last one is from the body.
    pub fn last(&self) -> DVec3 {
        self.towards() * self.reach()
    }

    /// The side of the last one that looks away from the body, and the box around it.
    pub fn end(&self) -> (Axis, End, Bounds) {
        let end = if self.row.is_backwards {
            End::Min
        } else {
            End::Max
        };
        let last = self.last();
        (self.row.along, end, self.bounds.map(|corner| corner + last))
    }

    /// Why it cannot be made like this, in words for the user.
    pub fn objection(&self) -> Option<&'static str> {
        let (_, _, bounds) = self.end();
        let furthest = bounds.map(|corner| corner.abs().max_element());
        (furthest[0].max(furthest[1]) > REACH).then_some("That row would be too long.")
    }

    /// What to ask of the kernel to make it, with a number for each new one.
    pub fn command(&self, copies: Vec<BodyId>) -> KernelCommand {
        KernelCommand::RepeatBody {
            body: self.body,
            copies,
            by: self.towards() * self.step(),
        }
    }

    /// Takes hold of the last one near a point on it.
    pub fn grab(&mut self, near: DVec3, ray: Ray) {
        let along = self.row.along.direction();
        self.held = Some(Held {
            from: nearest_on_line(near, along, ray).unwrap_or(near),
            before: self.row,
        });
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Where the pointer takes the last one, as how far along the axis from the body, and the point
    /// that it is held by.
    pub fn aimed_at(&self, ray: Ray) -> Option<(f64, DVec3)> {
        let held = self.held?;
        let along = self.row.along.direction();
        let at = nearest_on_line(held.from, along, ray)?;
        let before = Self {
            row: held.before,
            ..self.clone()
        };
        Some(((before.last() + at - held.from).dot(along), at))
    }

    /// Where the last one would be with all of them up against each other, on the side of `last`.
    pub fn closed(&self, last: f64) -> f64 {
        (self.size() * f64::from(self.more())).copysign(last)
    }

    /// The nearest place to that where the whole row is a whole number of steps long.
    pub fn in_steps(&self, last: f64, snap: Snap, unit: LengthUnit) -> f64 {
        let overall = snap.round(self.size() + last.abs(), unit);
        (overall - self.size()).max(0.0).copysign(last)
    }

    /// Puts the last one this far along the axis from the body, and the others evenly between.
    pub fn put_last(&mut self, last: f64) {
        self.row.is_backwards = last.is_sign_negative();
        let (least, most) = self.overall_limits();
        self.set_overall((self.size() + last.abs()).clamp(least, most));
    }

    /// Lets go of it, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(held) = self.held.take().filter(|_| put_back) {
            self.row = held.before;
        }
    }

    /// Its gap, unless there is none, and its overall size. They are along edges on the side of a
    /// viewer, the second of them this far beside it so that both can be told apart.
    pub fn measures(&self, eye: DVec3, beside: f64) -> Vec<Measure> {
        let along = self.row.along;
        let way = along as usize;
        let (across, other) = match along {
            Axis::X => (1, 2),
            Axis::Y => (0, 2),
            Axis::Z => (1, 0),
        };
        let [min, max] = self.bounds;
        let middle = min.midpoint(max);
        let near = |axis: usize| {
            if eye[axis] < middle[axis] {
                [min[axis], max[axis]]
            } else {
                [max[axis], min[axis]]
            }
        };
        let place = |across_at: f64, other_at: f64| {
            move |at: f64| {
                let mut point = DVec3::ZERO;
                (point[way], point[across], point[other]) = (at, across_at, other_at);
                point
            }
        };
        let [first, last] = [DVec3::ZERO, self.last()].map(|by| [min + by, max + by]);
        let next = self.towards() * self.step();
        let gap = if self.row.is_backwards {
            [(max + next)[way], min[way]]
        } else {
            [max[way], (min + next)[way]]
        };
        let gap = Measure {
            along,
            ends: gap.map(place(near(across)[0], near(other)[0])),
            length: self.gap(),
        };
        let ends = [first[0].min(last[0])[way], first[1].max(last[1])[way]];
        let mut overall = [near(across)[0], near(other)[1]];
        // Upwards that is beside the row, and level it is on the floor in front of it.
        let aside = if along == Axis::Z { 1 } else { 0 };
        let centre = [middle[across], middle[other]][aside];
        overall[aside] += beside.copysign(overall[aside] - centre);
        let overall = Measure {
            along,
            ends: ends.map(place(overall[0], overall[1])),
            length: self.overall(),
        };
        let gap = (self.fit() == Fit::Apart).then_some(gap);
        gap.into_iter().chain([overall]).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::snap::Step;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const SHEET: Bounds = [
        DVec3::new(-500.0, -500.0, 0.0),
        DVec3::new(500.0, 500.0, 0.0),
    ];
    /// 60 by 400 by 20 mm.
    const SLAT: Bounds = [DVec3::ZERO, DVec3::new(60.0, 400.0, 20.0)];

    fn slats() -> Repeating {
        let mut row = Repeating::start(BodyId(1), SLAT, SHEET, UNIT);
        row.set_number(5);
        row.set_gap(20.0);
        row
    }

    fn steps() -> Snap {
        Snap {
            is_on: true,
            step: Step::Own(5.0),
        }
    }

    /// Looking straight down at a point on the floor.
    fn down_at(x: f64) -> Ray {
        Ray {
            origin: DVec3::new(x, 200.0, 1000.0),
            direction: -DVec3::Z,
        }
    }

    /// Drags the last one from one place to another in whole steps.
    fn drag(row: &mut Repeating, from: f64, to: f64) {
        row.grab(DVec3::new(from, 200.0, 20.0), down_at(from));
        let (last, _) = row.aimed_at(down_at(to)).expect("in front");
        row.put_last(row.in_steps(last, steps(), UNIT));
        row.let_go(false);
    }

    #[test]
    fn the_gap_and_the_overall_size_follow_from_each_other() {
        let mut row = slats();
        assert_eq!((row.more(), row.overall()), (4, 380.0));
        row.set_overall(400.0);
        assert_eq!(row.gap(), 25.0);
        let places: Vec<_> = row.places().iter().map(|place| place.x).collect();
        assert_eq!(places, [85.0, 170.0, 255.0, 340.0]);
        let KernelCommand::RepeatBody { body, copies, by } = row.command(vec![BodyId(7)]) else {
            panic!("another command");
        };
        assert_eq!(
            (body, copies, by),
            (BodyId(1), vec![BodyId(7)], DVec3::X * 85.0)
        );
    }

    #[test]
    fn another_number_leaves_whichever_length_was_set_last() {
        let mut row = slats();
        row.set_number(6);
        assert_eq!((row.gap(), row.overall()), (20.0, 460.0));
        row.set_overall(400.0);
        row.set_number(3);
        assert_eq!((row.gap(), row.overall()), (110.0, 400.0));
        for (number, expected) in [(0, FEWEST), (5000, MOST)] {
            row.set_number(number);
            assert_eq!(row.number(), expected);
        }
    }

    #[test]
    fn it_starts_across_the_body_and_on_the_sheet() {
        let row = Repeating::start(BodyId(1), SLAT, SHEET, UNIT);
        assert_eq!(row.along(), Axis::X);
        assert!(row.last().x > 0.0 && row.fit() == Fit::Apart);
        let at_the_edge = SLAT.map(|corner| corner + DVec3::X * 430.0);
        let row = Repeating::start(BodyId(1), at_the_edge, SHEET, UNIT);
        assert!(row.last().x < 0.0);
        let rail = [DVec3::ZERO, DVec3::new(400.0, 60.0, 20.0)];
        let mut row = Repeating::start(BodyId(1), rail, SHEET, UNIT);
        assert_eq!(row.along(), Axis::Y);
        // Another way, the overall size would be of something else.
        row.set_overall(1000.0);
        let gap = row.gap();
        row.set_along(Axis::Z);
        assert_eq!((row.gap(), row.last().z), (gap, 2.0 * (20.0 + gap)));
    }

    #[test]
    fn dragging_the_last_one_makes_the_row_so_many_steps_long() {
        let mut row = slats();
        drag(&mut row, 350.0, 372.0);
        assert_eq!((row.overall(), row.gap()), (400.0, 25.0));
        row.set_number(3);
        assert_eq!(row.overall(), 400.0, "as if it was typed");
        // Past the body to its other side.
        drag(&mut row, 350.0, -300.0);
        assert_eq!((row.overall(), row.last().x), (370.0, -310.0));
        let (axis, end, bounds) = row.end();
        assert_eq!((axis, end, bounds[0].x), (Axis::X, End::Min, -310.0));
        // Never all the way back onto the body.
        drag(&mut row, -300.0, 10.0);
        assert!(row.last().x.abs() >= 2.0 * LEAST_STEP * 0.999);
        assert_eq!(row.fit(), Fit::Overlapping);
        row.grab(DVec3::new(0.0, 200.0, 20.0), down_at(0.0));
        row.put_last(300.0);
        row.let_go(true);
        assert!(row.overall() < 100.0, "back where it was");
    }

    #[test]
    fn up_against_each_other_there_is_no_gap() {
        let mut row = slats();
        assert_eq!(row.closed(-7.0), -240.0);
        row.put_last(row.closed(1.0));
        assert_eq!((row.fit(), row.overall()), (Fit::Closed, 300.0));
        assert_eq!(row.measures(DVec3::splat(900.0), 10.0).len(), 1);
        row.set_gap(-5.0);
        assert_eq!((row.fit(), row.overall()), (Fit::Overlapping, 280.0));
    }

    #[test]
    fn a_row_cannot_go_on_for_ever() {
        let mut row = slats();
        assert_eq!(row.objection(), None);
        row.set_gap(90_000.0);
        assert!(row.objection().is_some());
    }

    #[test]
    fn the_lengths_are_drawn_on_the_side_of_the_viewer_and_apart() {
        let mut row = slats();
        let eye = DVec3::new(100.0, -900.0, 700.0);
        for (is_back, gap, overall) in [
            (false, [60.0, 80.0], [0.0, 380.0]),
            (true, [-20.0, 0.0], [-320.0, 60.0]),
        ] {
            assert_eq!(row.row.is_backwards, is_back);
            let [between, all] = row.measures(eye, 10.0)[..] else {
                panic!("two of them");
            };
            assert_eq!(between.ends, gap.map(|x| DVec3::new(x, 0.0, 20.0)));
            assert_eq!(all.ends, overall.map(|x| DVec3::new(x, -10.0, 0.0)));
            assert_eq!((between.length, all.length), (20.0, 380.0));
            row.turn_round();
        }
        row.set_along(Axis::Z);
        let [between, all] = row.measures(eye, 10.0)[..] else {
            panic!("two of them");
        };
        assert_eq!(between.ends, [20.0, 40.0].map(|z| DVec3::new(60.0, 0.0, z)));
        assert_eq!(all.ends, [0.0, 180.0].map(|z| DVec3::new(-10.0, 0.0, z)));
    }
}
