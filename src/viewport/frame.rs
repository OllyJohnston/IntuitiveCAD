//! Which way a body's own sides look, which is not along the axes once it has been turned.

use glam::{DMat3, DVec2, DVec3};

use super::axes::Axis;
use super::changes::{End, rounding};
use super::floor_contact::FloorContact;
use super::mesh::{Mesh, bounds_of};
use super::polygon::Polygon;
use super::round::Round;
use super::slot::RoundEnds;
use super::timber::Mitres;

/// Parts of a direction this close to nothing or to one are exactly that, so that quarter turns
/// come out exact however they are made up.
const EXACT: f64 = 1e-12;
/// How much better a different set of names must fit to be used, so that rounding never decides.
const CLEARLY: f64 = 1e-9;

/// Where a body's own X, Y and Z go. It goes along with the body as that is moved and turned.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Frame {
    turn: DMat3,
    origin: DVec3,
}

impl Frame {
    /// One whose own X, Y and Z go these ways.
    pub fn along(directions: [DVec3; 3]) -> Self {
        let turn = DMat3::from_cols_array_2d(&directions.map(|direction| direction.to_array()));
        Self {
            turn,
            ..Self::default()
        }
    }

    /// The same frame facing another way, about the same origin.
    pub fn tipped(self, by: DMat3) -> Self {
        let exact = |part: f64| {
            let whole = part.round();
            if (part - whole).abs() < EXACT {
                whole
            } else {
                part
            }
        };
        let turn = by * self.turn;
        let turn = turn.to_cols_array().map(exact);
        Self {
            turn: DMat3::from_cols_array(&turn),
            ..self
        }
    }

    pub fn turned(self, by: DMat3, pivot: DVec3) -> Self {
        Self {
            origin: pivot + by * (self.origin - pivot),
            ..self.tipped(by)
        }
    }

    pub fn moved(self, by: DVec3) -> Self {
        Self {
            origin: self.origin + by,
            ..self
        }
    }

    pub fn scaled(self, about: DVec3, factor: f64) -> Self {
        Self {
            origin: about + (self.origin - about) * factor,
            ..self
        }
    }

    pub fn direction(self, axis: Axis) -> DVec3 {
        self.turn.col(axis as usize)
    }

    /// Which way the body's own side at that end looks.
    pub fn outwards(self, axis: Axis, end: End) -> DVec3 {
        match end {
            End::Min => -self.direction(axis),
            End::Max => self.direction(axis),
        }
    }

    pub fn to_own(self, point: DVec3) -> DVec3 {
        self.turn.transpose() * (point - self.origin)
    }

    pub fn to_world(self, own: DVec3) -> DVec3 {
        self.origin + self.turn * own
    }

    /// Which ways its own axes go.
    pub fn directions(self) -> [DVec3; 3] {
        Axis::ALL.map(|axis| self.direction(axis))
    }

    /// Whether every side looks straight along an axis.
    pub fn is_square(self) -> bool {
        let parts = self.turn.to_cols_array();
        parts.iter().all(|part| part.fract() == 0.0)
    }

    /// What to call each of its own axes, all of them different. The one that goes up the most is Z,
    /// so that the height always is, and the others are named after what they go most nearly along.
    pub fn called(self) -> [Axis; 3] {
        use Axis::{X, Y, Z};
        let part = |own: usize, world: Axis| self.turn.col(own)[world as usize].abs();
        // Each keeps the name that it had unless another clearly fits better.
        let upright = [1, 0].into_iter().fold(2, |best, own| {
            if part(own, Z) > part(best, Z) + CLEARLY {
                own
            } else {
                best
            }
        });
        let [first, second] = match upright {
            0 => [2, 1],
            1 => [0, 2],
            _ => [0, 1],
        };
        let as_they_were = part(first, X) + part(second, Y);
        let is_swapped = part(first, Y) + part(second, X) > as_they_were + CLEARLY;
        let mut called = [Z; 3];
        [called[first], called[second]] = if is_swapped { [Y, X] } else { [X, Y] };
        called
    }
}

/// The box around a body that is turned along with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OwnBox {
    pub frame: Frame,
    /// Its lowest and highest corner, as seen in that frame.
    pub reach: [DVec3; 2],
    /// How the ends of the body slope, if it is a timber with a mitre.
    pub mitres: Option<Mitres>,
    /// How far in from the lowest and the highest corner those shapes begin that stand out there. When
    /// the body changes length, they stay as they are.
    pub standing_out: [DVec3; 2],
    /// Which ends of the body are round, which they stay when it gets another size.
    pub round_ends: Option<RoundEnds>,
    /// What the body looks like along its own Z, if it has equal sides all round. Those stay equal when it
    /// gets another size.
    pub polygon: Option<Polygon>,
}

impl OwnBox {
    pub fn of(mesh: &Mesh, contact: &FloorContact) -> Self {
        if let Some(sharp) = &mesh.sharp {
            return Self::of(&sharp.mesh, &sharp.contact);
        }
        let own = Self::around(mesh, contact);
        let mitres = Mitres::of(mesh, own.frame, own.reach);
        Self {
            mitres: mitres.filter(|mitres| !mitres.is_square() && mesh.polygon.is_none()),
            standing_out: mesh.standing_out,
            round_ends: mesh.round_ends,
            polygon: mesh.polygon,
            ..own
        }
    }

    /// The box alone.
    fn around(mesh: &Mesh, contact: &FloorContact) -> Self {
        let frame = mesh.frame;
        if frame.turn == DMat3::IDENTITY {
            return Self::upright(contact.bounds);
        }
        let points = mesh.vertices.iter();
        let points = points.map(|vertex| frame.to_own(vertex.position.as_dvec3()));
        let reach = mesh.own_reach.or_else(|| bounds_of(points));
        // Round sides reach a little beyond the flat triangles that stand in for them.
        let rounds = mesh.rounds.iter().filter(|round| !round.is_hole);
        let rounds = rounds.flat_map(|round| round.seen_in(frame).bounds());
        let reach = bounds_of(reach.into_iter().flatten().chain(rounds));
        reach.map_or(Self::upright(contact.bounds), |reach| Self {
            frame,
            reach,
            mitres: None,
            standing_out: [DVec3::ZERO; 2],
            round_ends: None,
            polygon: None,
        })
    }

    /// That of a body that has not been turned.
    pub fn upright(bounds: [DVec3; 2]) -> Self {
        Self {
            frame: Frame::default(),
            reach: bounds,
            mitres: None,
            standing_out: [DVec3::ZERO; 2],
            round_ends: None,
            polygon: None,
        }
    }

    /// The same box for a body that is all one, whatever was drawn out of it.
    pub fn all_one(self) -> Self {
        Self {
            standing_out: [DVec3::ZERO; 2],
            ..self
        }
    }

    /// How much of the body at one end is only what stands out there.
    pub fn standing_out_at(&self, axis: Axis, end: End) -> f64 {
        self.standing_out[end as usize][axis as usize]
    }

    /// How much of it at one end stays as it is when that moves, for what stands out or is round.
    pub fn kept_at(&self, axis: Axis, end: End) -> f64 {
        let round = self.round_ends.filter(|round| round.along == axis);
        let round = round.map_or(0.0, |round| round.kept_at(end));
        self.standing_out_at(axis, end).max(round)
    }

    /// How long it is along one of its own axes.
    pub fn size(&self, axis: Axis) -> f64 {
        (self.reach[1] - self.reach[0])[axis as usize]
    }

    /// The same at both ends. There has to be something of the body left between them, unless they are
    /// beside one another.
    pub fn standing_out_along(&self, axis: Axis) -> [f64; 2] {
        let [min, max] = self.reach;
        let ends = End::ALL.map(|end| self.standing_out_at(axis, end));
        let is_between = ends[0] + ends[1] < (max - min)[axis as usize];
        if is_between { ends } else { [0.0; 2] }
    }

    /// The same box with the side at one end moved, so that it is this long.
    pub fn with_length(mut self, axis: Axis, end: End, length: f64) -> Self {
        let opposite = self.reach[end.opposite() as usize][axis as usize];
        self.reach[end as usize][axis as usize] = match end {
            End::Min => opposite - length,
            End::Max => opposite + length,
        };
        self
    }

    /// Where the middle of a polygon is that just fits into the box, as seen in its frame. That is not
    /// always halfway up.
    pub fn middle_of(&self, polygon: Polygon) -> DVec2 {
        self.reach[0].truncate() - polygon.upright().bounds()[0]
    }

    /// The same box with a polygon of another size about the same middle, and just as high up.
    pub fn with_polygon(mut self, before: Polygon, sized: Polygon) -> Self {
        let middle = self.middle_of(before);
        for (corner, end) in self.reach.iter_mut().zip(sized.upright().bounds()) {
            *corner = (middle + end).extend(corner.z);
        }
        let down = |axis| -self.frame.direction(axis).z;
        let down = DVec2::new(down(Axis::X), down(Axis::Y));
        let [before, after] = [before, sized].map(|own| own.upright().reach_along(down));
        Self {
            frame: self.frame.moved(DVec3::Z * (after - before)),
            polygon: Some(sized),
            ..self
        }
    }

    /// The corner at these ends.
    pub fn corner(&self, ends: [End; 3]) -> DVec3 {
        let along = |axis: usize| self.reach[ends[axis] as usize][axis];
        let own = DVec3::new(along(0), along(1), along(2));
        self.frame.to_world(own)
    }

    pub fn middle(&self) -> DVec3 {
        let [min, max] = self.reach;
        self.frame.to_world(min.midpoint(max))
    }

    /// The box around it that lies along the axes.
    pub fn bounds(&self) -> [DVec3; 2] {
        let furthest = |towards: End| {
            Axis::ALL.map(|world| {
                let ends = Axis::ALL.map(|own| {
                    let goes_there = self.frame.direction(own)[world as usize] >= 0.0;
                    if goes_there == (towards == End::Max) {
                        End::Max
                    } else {
                        End::Min
                    }
                });
                self.corner(ends)[world as usize]
            })
        };
        End::ALL.map(|end| DVec3::from(furthest(end)))
    }

    /// How far a point is from the side at that end, inwards.
    pub fn depth(&self, point: DVec3, axis: Axis, end: End) -> f64 {
        let own = self.frame.to_own(point)[axis as usize];
        match end {
            End::Min => own - self.reach[0][axis as usize],
            End::Max => self.reach[1][axis as usize] - own,
        }
    }

    /// How far off the points of a mesh in it may be, as they are in single precision.
    pub fn rounding(&self) -> f64 {
        let [min, max] = self.reach;
        let half = DVec3::splat((max - min).length() / 2.0);
        let middle = self.middle();
        rounding([middle - half, middle + half])
    }
}

impl Round {
    /// The same one, as seen in a frame.
    fn seen_in(&self, frame: Frame) -> Self {
        Self {
            ends: self.ends.map(|end| frame.to_own(end)),
            ..*self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn turn(axis: Axis, degrees: f64) -> DMat3 {
        DMat3::from_axis_angle(axis.direction(), degrees.to_radians())
    }

    #[test]
    fn quarter_turns_are_exact_and_so_is_turning_back() {
        for axis in Axis::ALL {
            let quarter = Frame::default().tipped(turn(axis, 90.0));
            assert!(quarter.is_square(), "{axis:?}");
            let slanted = Frame::default().tipped(turn(axis, 37.0));
            assert!(!slanted.is_square(), "{axis:?}");
            assert_eq!(slanted.tipped(turn(axis, -37.0)), Frame::default());
            assert_eq!(slanted.tipped(turn(axis, 53.0)), quarter);
        }
    }

    #[test]
    fn a_size_is_named_after_the_axis_that_it_goes_most_nearly_along() {
        use Axis::{X, Y, Z};
        for (axis, degrees, expected) in [
            (Z, 30.0, [X, Y, Z]),
            // As near to the one as to the other, where it keeps the name that it had.
            (Z, 45.0, [X, Y, Z]),
            (Z, 60.0, [Y, X, Z]),
            (Y, 80.0, [Z, Y, X]),
            (X, -115.0, [X, Z, Y]),
            (X, 180.0, [X, Y, Z]),
        ] {
            let called = Frame::default().tipped(turn(axis, degrees)).called();
            assert_eq!(called, expected, "{axis:?} {degrees}");
        }
    }

    #[test]
    fn the_height_is_always_the_size_that_goes_up_the_most() {
        for first in Axis::ALL {
            for second in Axis::ALL {
                for (a, b) in (0..24).flat_map(|a| (0..24).map(move |b| (a, b))) {
                    let [a, b] = [a, b].map(|step| f64::from(step) * 15.0 + 4.0);
                    let frame = Frame::default().tipped(turn(first, a));
                    let frame = frame.tipped(turn(second, b));
                    let mut named = Axis::ALL.into_iter().zip(frame.called());
                    let height = named.find(|(_, called)| *called == Axis::Z);
                    let rise = |own: Axis| frame.direction(own).z.abs();
                    let height = rise(height.expect("one is").0);
                    let is_highest = Axis::ALL.into_iter().all(|own| rise(own) < height + 1e-6);
                    assert!(is_highest, "{first:?} {a} {second:?} {b}");
                }
            }
        }
    }

    #[test]
    fn a_frame_goes_along_with_its_body() {
        let point = DVec3::new(3.0, -4.0, 5.0);
        let (pivot, about) = (DVec3::new(10.0, 20.0, 30.0), DVec3::new(-7.0, 1.0, 2.0));
        let by = turn(Axis::Y, 25.0);
        let frame = Frame::default().turned(by, pivot);
        let to = pivot + by * (point - pivot);
        assert!(frame.to_own(to).abs_diff_eq(point, 1e-9));
        assert!(frame.to_world(point).abs_diff_eq(to, 1e-9));
        assert!(
            frame
                .moved(about)
                .to_own(to + about)
                .abs_diff_eq(point, 1e-9)
        );
        let scaled = frame.scaled(about, 2.0).to_own(about + (to - about) * 2.0);
        assert!(scaled.abs_diff_eq(point * 2.0, 1e-9));
    }

    #[test]
    fn the_box_along_the_axes_just_holds_all_the_corners() {
        let own = OwnBox {
            mitres: None,
            standing_out: [DVec3::ZERO; 2],
            round_ends: None,
            polygon: None,
            frame: Frame::default().turned(turn(Axis::X, 30.0) * turn(Axis::Z, 200.0), DVec3::ONE),
            reach: [DVec3::new(-3.0, 0.0, 2.0), DVec3::new(8.0, 5.0, 4.0)],
        };
        let ends = End::ALL.map(|x| End::ALL.map(|y| End::ALL.map(|z| [x, y, z])));
        let corners = ends.into_iter().flatten().flatten();
        let expected = bounds_of(corners.map(|ends| own.corner(ends))).expect("eight");
        for (found, expected) in own.bounds().into_iter().zip(expected) {
            assert!(found.abs_diff_eq(expected, 1e-12));
        }
    }
}
