//! Straight lengths of timber with square sides, and the mitres that slope their ends.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use super::axes::{Axis, WorkPlane};
use super::changes::{End, rounding};
use super::frame::{Frame, OwnBox};
use super::mesh::Mesh;
use super::stretch::Remake;
use crate::grid::SIZE_LIMITS;

/// What to say of a mitre that would leave nothing of one side.
pub const TOO_SHORT: &str = "The object is too short for that mitre.";
/// Exact lengths that are closer than this many millimetres are the same.
const SAME: f64 = 1e-5;
/// How much of a direction can go along the timber and still be square to it.
const SQUARE: f64 = 1e-5;

/// One of the sides of a body, by which of its own axes it looks along.
pub type Facing = (Axis, End);

/// How one end slopes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Slant {
    /// The side that it leaves shortest. The opposite one keeps its full length.
    pub short: Facing,
    /// How much shorter that is, for each millimetre between the two.
    run: f64,
}

impl Slant {
    /// What a saw that reads nothing for a square cut is set to, in degrees.
    pub fn degrees(self) -> f64 {
        self.run.atan().to_degrees()
    }
}

/// How the ends of a timber slope. It stays the same however the timber is moved, turned or resized.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Mitres {
    /// Which of the body's own axes the timber goes along.
    pub along: Axis,
    slants: [Option<Slant>; 2],
}

impl Mitres {
    fn square(along: Axis) -> Self {
        let slants = [None; 2];
        Self { along, slants }
    }

    pub fn is_square(&self) -> bool {
        self.slants == [None; 2]
    }

    /// Those of a body that just fits inside a box of its own, if it is a timber at all. A plain
    /// block is one along any of its axes.
    pub fn of(mesh: &Mesh, frame: Frame, reach: [DVec3; 2]) -> Option<Self> {
        let corners = corners_of(mesh, frame, reach, [12, 8])?;
        let mut axes = Axis::ALL.into_iter();
        axes.find_map(|along| Self::from_corners(&corners, reach, along))
    }

    /// Those of a body with these corners, if it runs straight along an axis with square sides.
    fn from_corners(corners: &[DVec3], reach: [DVec3; 2], along: Axis) -> Option<Self> {
        let across = WorkPlane::across(along).axes();
        let near = |a: f64, b: f64| (a - b).abs() < SAME;
        // How far in from either end each of the four long edges stops.
        let depths = long_edges(across).map(|sides| {
            let is_on = |corner: &&DVec3| {
                let mut sides = sides.iter();
                sides.all(|&(axis, end)| {
                    near(corner[axis as usize], reach[end as usize][axis as usize])
                })
            };
            let ends = corners.iter().filter(is_on);
            let ends: Vec<_> = ends.map(|corner| corner[along as usize]).collect();
            let &[one, other] = ends.as_slice() else {
                return None;
            };
            let [min, max] = reach.map(|corner| corner[along as usize]);
            Some([one.min(other) - min, max - one.max(other)])
        });
        let [Some(a), Some(b), Some(c), Some(d)] = depths else {
            return None;
        };
        let depths = [a, b, c, d];
        let slant = |end: End| -> Option<Option<Slant>> {
            let depth = |edge: usize| depths[edge][end as usize];
            if (0..4).all(|edge| near(depth(edge), 0.0)) {
                return Some(None);
            }
            let mut sides = across
                .into_iter()
                .flat_map(|axis| End::ALL.map(|end| (axis, end)));
            let slant = sides.find_map(|short| {
                let is_short = |edge: usize| long_edges(across)[edge].contains(&short);
                let most = (0..4).map(depth).fold(0.0, f64::max);
                let mut edges = 0..4;
                let is_right =
                    edges.all(|edge| near(depth(edge), if is_short(edge) { most } else { 0.0 }));
                let (axis, _) = short;
                let width = (reach[1] - reach[0])[axis as usize];
                let run = most / width;
                is_right.then_some(Slant { short, run })
            });
            slant.map(Some)
        };
        let [min, max] = End::ALL.map(slant);
        let slants = [min?, max?];
        Some(Self { along, slants })
    }
}

/// Which sides each of the four long edges of a timber is between.
pub(super) fn long_edges([first, second]: [Axis; 2]) -> [[Facing; 2]; 4] {
    let [a, b] = End::ALL;
    [[a, a], [b, a], [a, b], [b, b]].map(|[one, other]| [(first, one), (second, other)])
}

/// The corners of a body with flat sides, as seen in its frame, if it has just so many edges and
/// corners.
pub(super) fn corners_of(
    mesh: &Mesh,
    frame: Frame,
    reach: [DVec3; 2],
    [edges, count]: [usize; 2],
) -> Option<Vec<DVec3>> {
    if mesh.edges.len() != edges || !mesh.hollows.is_empty() || !mesh.rounds.is_empty() {
        return None;
    }
    let mut corners: Vec<DVec3> = Vec::new();
    for end in mesh.edges.iter().flat_map(|edge| edge.ends) {
        let end = frame.to_own(end);
        if !corners.iter().any(|corner| corner.abs_diff_eq(end, SAME)) {
            corners.push(end);
        }
    }
    // Anything else about it, such as a hole that is not quite round, has points of its own.
    let furthest = [DVec3::ZERO, DVec3::ONE].map(|share| {
        let at = |axis: usize| reach[share[axis] as usize][axis];
        frame.to_world(DVec3::new(at(0), at(1), at(2)))
    });
    let slack = 2.0 * rounding(furthest);
    let mut vertices = mesh.vertices.iter();
    let is_plain = vertices.all(|vertex| {
        let at = frame.to_own(vertex.position.as_dvec3());
        corners.iter().any(|corner| corner.abs_diff_eq(at, slack))
    });
    (corners.len() == count && is_plain).then_some(corners)
}

/// How to slope one end, whatever it was like before.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mitre {
    /// Which of the body's own axes the timber goes along, and at which end of it this is.
    pub along: Axis,
    pub end: End,
    /// The side to leave shortest.
    pub short: Facing,
    /// What the saw is set to, from nothing for a square end to less than 90.
    pub degrees: f64,
}

impl Mitre {
    /// The box of its own that a body is in once it has been mitred, if that can be done.
    pub fn applied(self, mesh: &Mesh, own: &OwnBox) -> Option<OwnBox> {
        Mitres::of(mesh.before_blends(), own.frame, own.reach)?;
        own.mitred(self)
    }
}

impl OwnBox {
    /// The same box once one end of the body in it slopes like this, if that makes sense.
    pub fn mitred(self, mitre: Mitre) -> Option<Self> {
        let Mitre {
            along,
            end,
            short,
            degrees,
        } = mitre;
        let mut mitres = self.mitres.unwrap_or(Mitres::square(along));
        if mitres.along != along || short.0 == along || !(0.0..90.0).contains(&degrees) {
            return None;
        }
        let run = degrees.to_radians().tan();
        mitres.slants[end as usize] = (degrees > 0.0).then_some(Slant { short, run });
        Some(Self {
            mitres: Some(mitres).filter(|mitres| !mitres.is_square()),
            ..self
        })
    }
}

/// A timber as long as a box, with these mitres.
#[derive(Clone, Copy, Debug)]
pub struct Timber {
    own: OwnBox,
    mitres: Mitres,
}

impl Timber {
    /// One in a box of its own, which is taken to go along this axis if both ends are square.
    pub fn new(own: &OwnBox, along: Axis) -> Self {
        let mitres = own.mitres.unwrap_or(Mitres::square(along));
        Self { own: *own, mitres }
    }

    /// Which end of the timber a face is, if it is one and can be mitred.
    pub fn end_of(mesh: &Mesh, own: &OwnBox, face: u32) -> Option<Facing> {
        let mesh = mesh.before_blends();
        Mitres::of(mesh, own.frame, own.reach)?;
        let mut vertices = mesh.vertices.iter();
        let looks = vertices
            .find(|vertex| vertex.face == face)?
            .normal
            .as_dvec3();
        let axes = match own.mitres {
            Some(mitres) => vec![mitres.along],
            None => Axis::ALL.to_vec(),
        };
        let mut ends = axes
            .into_iter()
            .flat_map(|axis| End::ALL.map(|end| (axis, end)));
        ends.find(|&(along, end)| {
            let normal = Self::new(own, along).end_normal(end);
            normal.abs_diff_eq(looks, SQUARE)
        })
    }

    pub fn slant(&self, end: End) -> Option<Slant> {
        self.mitres.slants[end as usize]
    }

    pub fn across(&self) -> [Axis; 2] {
        WorkPlane::across(self.mitres.along).axes()
    }

    /// From one side to the opposite one.
    pub fn width(&self, axis: Axis) -> f64 {
        let [min, max] = self.own.reach;
        (max - min)[axis as usize]
    }

    /// How far in the sloping end is at a point, as seen in its frame.
    fn depth(&self, end: End, at: DVec3) -> f64 {
        self.slant(end).map_or(0.0, |Slant { short, run }| {
            let (axis, end) = short;
            let long = self.own.reach[end.opposite() as usize][axis as usize];
            (at[axis as usize] - long).abs() * run
        })
    }

    /// Where a line along the timber through this point comes out at one end.
    fn at_end(&self, end: End, at: DVec3) -> f64 {
        let furthest = self.own.reach[end as usize][self.mitres.along as usize];
        match end {
            End::Min => furthest + self.depth(end, at),
            End::Max => furthest - self.depth(end, at),
        }
    }

    /// Which way an end looks.
    pub fn end_normal(&self, end: End) -> DVec3 {
        let outwards = |(axis, end): Facing| self.own.frame.outwards(axis, end);
        let square = outwards((self.mitres.along, end));
        self.slant(end).map_or(square, |Slant { short, run }| {
            (square + outwards(short) * run).normalize()
        })
    }

    /// The middle of the edge between an end and a side, along with where it would be if that end
    /// were square.
    pub fn end_edge(&self, end: End, (axis, side): Facing) -> [DVec3; 2] {
        let along = self.mitres.along as usize;
        let [min, max] = self.own.reach;
        let mut at = min.midpoint(max);
        at[axis as usize] = self.own.reach[side as usize][axis as usize];
        let ends = [self.at_end(end, at), self.own.reach[end as usize][along]];
        ends.map(|end| {
            at[along] = end;
            self.own.frame.to_world(at)
        })
    }

    /// The corners of an end, one after another round it, each along with where it would be if that
    /// end were square.
    pub fn end_corners(&self, end: End) -> [[DVec3; 2]; 4] {
        let along = self.mitres.along as usize;
        let [a, b, d, c] = long_edges(self.across());
        [a, b, c, d].map(|sides| {
            let mut at = DVec3::ZERO;
            for (axis, side) in sides {
                at[axis as usize] = self.own.reach[side as usize][axis as usize];
            }
            let ends = [self.at_end(end, at), self.own.reach[end as usize][along]];
            ends.map(|end| {
                at[along] = end;
                self.own.frame.to_world(at)
            })
        })
    }

    /// The middle of one of its sides or ends.
    pub fn middle_of(&self, (axis, end): Facing) -> DVec3 {
        let along = self.mitres.along;
        let [min, max] = self.own.reach;
        let mut at = min.midpoint(max);
        if axis == along {
            at[along as usize] = self.at_end(end, at);
        } else {
            at[axis as usize] = self.own.reach[end as usize][axis as usize];
            let [min, max] = End::ALL.map(|end| self.at_end(end, at));
            at[along as usize] = min.midpoint(max);
        }
        self.own.frame.to_world(at)
    }

    /// How much the mitres take off a long edge, as so many millimetres and so many times the size
    /// along `axis`.
    fn taken_off(&self, sides: [Facing; 2], axis: Axis) -> [f64; 2] {
        let slants = self.mitres.slants.iter().flatten();
        let slants = slants.filter(|slant| sides.contains(&slant.short));
        slants.fold([0.0; 2], |[fixed, times], slant| {
            if slant.short.0 == axis {
                [fixed, times + slant.run]
            } else {
                [fixed + slant.run * self.width(slant.short.0), times]
            }
        })
    }

    /// How long the shortest of its four long edges is.
    pub fn shortest(&self) -> f64 {
        let along = self.mitres.along;
        let taken = long_edges(self.across()).map(|sides| self.taken_off(sides, along)[0]);
        self.width(along) - taken.into_iter().fold(0.0, f64::max)
    }

    /// How much room it takes up.
    fn volume(&self) -> f64 {
        let along = self.mitres.along;
        let taken = long_edges(self.across()).map(|sides| self.taken_off(sides, along)[0]);
        let length = self.width(along) - taken.into_iter().sum::<f64>() / 4.0;
        let section: f64 = self.across().map(|axis| self.width(axis)).iter().product();
        section * length
    }

    /// The most that an end can slope towards a side, in degrees, with something left of that.
    pub fn most_degrees(&self, end: End, short: Facing) -> f64 {
        let mut others = *self;
        others.mitres.slants[end as usize] = None;
        let along = self.mitres.along;
        let edges = long_edges(self.across()).into_iter();
        let edges = edges.filter(|sides| sides.contains(&short));
        let taken = edges.map(|sides| others.taken_off(sides, along)[0]);
        let room = self.width(along) - taken.fold(0.0, f64::max) - SIZE_LIMITS.0;
        let run = room.max(0.0) / self.width(short.0);
        run.atan().to_degrees()
    }

    /// The least and the most that it can reach along an axis while its mitres stay as they are.
    pub fn limits(&self, axis: Axis) -> [f64; 2] {
        let along = self.mitres.along;
        if axis == along {
            let least = self.width(along) - self.shortest() + SIZE_LIMITS.0;
            return [least, f64::INFINITY];
        }
        let most = long_edges(self.across()).map(|sides| {
            let [fixed, times] = self.taken_off(sides, axis);
            let room = self.width(along) - fixed - SIZE_LIMITS.0;
            if times > 0.0 {
                room / times
            } else {
                f64::INFINITY
            }
        });
        [0.0, most.into_iter().fold(f64::INFINITY, f64::min)]
    }
}

/// Moves the corners of a timber from where they are in one box to where they are in another.
pub struct Reseat {
    from: Timber,
    to: Timber,
}

impl Reseat {
    /// None if neither has a mitre, for which there are simpler ways.
    pub fn new(from: &OwnBox, to: &OwnBox) -> Option<Self> {
        let along = to.mitres.or(from.mitres)?.along;
        let [from, to] = [from, to].map(|own| Timber::new(own, along));
        Some(Self { from, to })
    }
}

/// Moves a place between two others to just as far between two more.
fn share_over(at: f64, [min, max]: [f64; 2], [low, high]: [f64; 2]) -> f64 {
    if [min, max] == [low, high] {
        return at;
    }
    let share = (at - min) / (max - min);
    low * (1.0 - share) + high * share
}

impl Remake for Reseat {
    fn point(&self, point: DVec3) -> DVec3 {
        let Self { from, to } = self;
        let frame = from.own.frame;
        let at = frame.to_own(point);
        let mut goes_to = at;
        for axis in from.across() {
            let index = axis as usize;
            let [was, is] = [from, to].map(|timber| timber.own.reach.map(|corner| corner[index]));
            goes_to[index] = share_over(at[index], was, is);
        }
        let ends = |timber: &Timber, at: DVec3| End::ALL.map(|end| timber.at_end(end, at));
        let along = from.mitres.along as usize;
        goes_to[along] = share_over(at[along], ends(from, at), ends(to, goes_to));
        let by = goes_to - at;
        // What does not move at all stays exactly where it is.
        let ways = Axis::ALL.map(|axis| frame.direction(axis) * by[axis as usize]);
        point + ways.into_iter().sum::<DVec3>()
    }

    fn normal(&self, normal: DVec3) -> DVec3 {
        let out = normal.dot(self.from.own.frame.direction(self.from.mitres.along));
        if out.abs() < SQUARE {
            return normal;
        }
        let end = if out < 0.0 { End::Min } else { End::Max };
        self.to.end_normal(end)
    }

    fn volume(&self, _: f64) -> f64 {
        self.to.volume()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::changes::Change;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::test_scene::block;

    const LONG: DVec3 = DVec3::new(450.0, 100.0, 50.0);
    const NEAR: Facing = (Axis::Y, End::Min);
    const FAR: Facing = (Axis::Y, End::Max);
    const TOP: Facing = (Axis::Z, End::Max);

    fn mitre(end: End, short: Facing, degrees: f64) -> Change {
        Change::Mitre(Mitre {
            along: Axis::X,
            end,
            short,
            degrees,
        })
    }

    /// The timber after some changes.
    fn timber(changes: &[Change]) -> (Mesh, OwnBox) {
        let mut mesh = block([[0.0; 3], LONG.to_array()]);
        // As the kernel would, so that turning it does not round that off.
        mesh.own_reach = Some([DVec3::ZERO, LONG]);
        let contact = FloorContact::of(&mesh).expect("not empty");
        let start = (mesh, contact);
        let made = changes.iter().fold(start, |(mesh, contact), change| {
            let changed = change.apply(&mesh, &contact);
            changed.unwrap_or_else(|| panic!("{change:?} of {changes:?}"))
        });
        let own = OwnBox::of(&made.0, &made.1);
        (made.0, own)
    }

    /// How long its edges along X are, by which sides they are at.
    fn lengths(changes: &[Change]) -> [f64; 4] {
        let (mesh, _) = timber(changes);
        let sides = [(0, 0), (1, 0), (0, 1), (1, 1)];
        sides.map(|(y, z)| {
            let is_there =
                |end: DVec3| end.y == f64::from(y) * LONG.y && end.z == f64::from(z) * LONG.z;
            let mut edges = mesh.edges.iter();
            let edge = edges.find(|edge| edge.ends.into_iter().all(is_there));
            edge.unwrap_or_else(|| panic!("{y} {z}: {:?}", mesh.edges))
                .length()
        })
    }

    fn assert_close(found: &[f64], expected: &[f64]) {
        let mut pairs = found.iter().zip(expected);
        assert!(
            pairs.all(|(a, b)| a == b || (a - b).abs() < 1e-9),
            "{found:?} {expected:?}"
        );
    }

    #[test]
    fn a_mitre_shortens_one_side_and_leaves_the_opposite_one_its_full_length() {
        for end in End::ALL {
            assert_close(
                &lengths(&[mitre(end, NEAR, 45.0)]),
                &[350.0, 450.0, 350.0, 450.0],
            );
            assert_close(
                &lengths(&[mitre(end, FAR, 45.0)]),
                &[450.0, 350.0, 450.0, 350.0],
            );
            assert_close(
                &lengths(&[mitre(end, TOP, 45.0)]),
                &[450.0, 450.0, 400.0, 400.0],
            );
        }
        let across = 100.0 / 3.0_f64.sqrt();
        let short = LONG.x - across;
        assert_close(
            &lengths(&[mitre(End::Max, NEAR, 30.0)]),
            &[short, LONG.x, short, LONG.x],
        );
    }

    #[test]
    fn mitring_the_same_end_again_replaces_what_it_was() {
        let twice = [mitre(End::Max, NEAR, 45.0), mitre(End::Max, TOP, 45.0)];
        assert_close(&lengths(&twice), &[450.0, 450.0, 400.0, 400.0]);
        let (mesh, own) = timber(&[mitre(End::Max, NEAR, 45.0), mitre(End::Max, NEAR, 0.0)]);
        let (plain, plain_own) = timber(&[]);
        assert_eq!(own, plain_own);
        for (edge, plain) in mesh.edges.iter().zip(&plain.edges) {
            assert!(edge.ends[0].abs_diff_eq(plain.ends[0], 1e-9));
            assert!(edge.ends[1].abs_diff_eq(plain.ends[1], 1e-9));
            assert!(edge.faces[0].abs_diff_eq(plain.faces[0], 1e-9));
            assert!(edge.faces[1].abs_diff_eq(plain.faces[1], 1e-9));
        }
    }

    #[test]
    fn the_slopes_of_a_timber_are_told_from_its_corners_however_it_stands() {
        let turn = |axis| Change::Rotate(Rotation::new(axis, 33.0, None).expect("a turn"));
        let ends = [mitre(End::Max, NEAR, 45.0), mitre(End::Min, TOP, 22.5)];
        for turns in [
            vec![],
            vec![turn(Axis::Z)],
            vec![turn(Axis::Y), turn(Axis::X)],
        ] {
            for changes in [[turns.clone(), ends.to_vec()], [ends.to_vec(), turns]] {
                let (_, own) = timber(&changes.concat());
                let mitres = own.mitres.expect("it has them");
                assert_eq!(mitres.along, Axis::X);
                let [min, max] = mitres.slants.map(|slant| slant.expect("sloping"));
                assert_eq!([min.short, max.short], [TOP, NEAR]);
                assert_close(&[min.degrees(), max.degrees()], &[22.5, 45.0]);
                let [low, high] = own.reach;
                assert!((high - low).abs_diff_eq(LONG, 1e-6), "{own:?}");
            }
        }
        assert_eq!(timber(&[]).1.mitres, None, "both ends are square");
    }

    #[test]
    fn only_a_length_with_square_sides_is_a_timber() {
        let ramp = Mesh::prism(
            &[DVec3::ZERO, DVec3::X * 40.0, DVec3::new(40.0, 0.0, 30.0)],
            DVec3::Y * -20.0,
            glam::Vec3::ONE,
        );
        let contact = FloorContact::of(&ramp).expect("not empty");
        let change = mitre(End::Max, NEAR, 20.0);
        assert!(change.apply(&ramp, &contact).is_none());
        // It is not one across its own mitre.
        let (mesh, own) = timber(&[mitre(End::Max, NEAR, 45.0)]);
        let across = Mitre {
            along: Axis::Z,
            end: End::Max,
            short: NEAR,
            degrees: 20.0,
        };
        assert_eq!(across.applied(&mesh, &own), None);
    }

    #[test]
    fn a_mitre_has_to_leave_something_of_every_side() {
        let (mesh, own) = timber(&[mitre(End::Min, NEAR, 45.0)]);
        let sloped = |degrees| Mitre {
            along: Axis::X,
            end: End::Max,
            short: NEAR,
            degrees,
        };
        let fits = |mitre: Mitre| {
            let own = mitre.applied(&mesh, &own).expect("a timber");
            Timber::new(&own, Axis::X).shortest() > 0.0
        };
        // 350 mm is left of that side, which is 100 mm from the opposite one.
        let most = Timber::new(&own, Axis::X).most_degrees(End::Max, NEAR);
        assert!((most - 3.5_f64.atan().to_degrees()).abs() < 1e-2, "{most}");
        assert!(fits(sloped(most)) && !fits(sloped(most + 0.1)));
        // The far one still has all of its length.
        let far = Timber::new(&own, Axis::X).most_degrees(End::Max, FAR);
        assert!((far - 4.5_f64.atan().to_degrees()).abs() < 1e-2, "{far}");
        assert_eq!(sloped(90.0).applied(&mesh, &own), None);
        assert_eq!(sloped(-1.0).applied(&mesh, &own), None);
    }

    #[test]
    fn only_the_ends_of_a_timber_can_be_mitred() {
        let faces = |mesh: &Mesh, own: &OwnBox| -> Vec<Facing> {
            let faces = (0..6).filter_map(|face| Timber::end_of(mesh, own, face));
            faces.collect()
        };
        let (plain, own) = timber(&[]);
        assert_eq!(
            faces(&plain, &own).len(),
            6,
            "a block has no first way to go"
        );
        let (mesh, own) = timber(&[mitre(End::Max, NEAR, 45.0)]);
        let mut ends = faces(&mesh, &own);
        ends.sort_by_key(|(_, end)| *end == End::Max);
        assert_eq!(ends, [(Axis::X, End::Min), (Axis::X, End::Max)]);
    }

    #[test]
    fn a_new_size_leaves_the_mitres_and_the_other_sizes_as_they_were() {
        let mitres = [
            vec![mitre(End::Max, NEAR, 45.0)],
            vec![mitre(End::Max, NEAR, 45.0), mitre(End::Min, NEAR, 45.0)],
            vec![mitre(End::Max, NEAR, 30.0), mitre(End::Min, FAR, 60.0)],
            vec![mitre(End::Max, NEAR, 45.0), mitre(End::Min, TOP, 22.5)],
        ];
        for mitres in mitres {
            let (_, before) = timber(&mitres);
            for axis in Axis::ALL {
                for end in End::ALL {
                    for share in [0.9, 1.4] {
                        let length = LONG[axis as usize] * share;
                        let resize = Change::Resize {
                            size: crate::viewport::changes::Size::Along(axis, end),
                            called: axis,
                            length,
                        };
                        let changes = [mitres.clone(), vec![resize]].concat();
                        let (_, after) = timber(&changes);
                        let what = format!("{changes:?}: {after:?}");
                        let mut size = LONG;
                        size[axis as usize] = length;
                        let [min, max] = after.reach;
                        assert!((max - min).abs_diff_eq(size, 1e-9), "{what}");
                        let [was, is] = [before, after].map(|own| own.mitres.expect("mitred"));
                        for (was, is) in was.slants.into_iter().zip(is.slants) {
                            assert_eq!(was.map(|was| was.short), is.map(|is| is.short), "{what}");
                            let [was, is] =
                                [was, is].map(|slant| slant.map_or(0.0, Slant::degrees));
                            assert!((was - is).abs() < 1e-9, "{what}");
                        }
                        // The opposite side has not moved.
                        let at = |own: &OwnBox| own.reach[end.opposite() as usize][axis as usize];
                        assert!((at(&before) - at(&after)).abs() < 1e-9, "{what}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_mitred_timber_can_only_get_so_short_or_so_wide() {
        let (_, own) = timber(&[mitre(End::Max, NEAR, 45.0), mitre(End::Min, NEAR, 45.0)]);
        let timber = Timber::new(&own, Axis::X);
        let sliver = SIZE_LIMITS.0;
        // Both ends together take twice the width off the short side.
        assert_close(&timber.limits(Axis::X), &[200.0 + sliver, f64::INFINITY]);
        assert_close(&timber.limits(Axis::Y), &[0.0, 225.0 - sliver / 2.0]);
        assert_eq!(timber.limits(Axis::Z), [0.0, f64::INFINITY]);
    }

    #[test]
    fn the_sloping_end_looks_square_out_of_itself() {
        let (mesh, _) = timber(&[mitre(End::Max, NEAR, 45.0), mitre(End::Min, TOP, 30.0)]);
        let mut looks: Vec<DVec3> = Vec::new();
        for (triangle, corners) in mesh.indices.as_chunks::<3>().0.iter().zip(mesh.triangles()) {
            let [a, b, c] = corners;
            let across = (b - a).cross(c - a).normalize();
            for &corner in triangle {
                let normal = mesh.vertices[corner as usize].normal.as_dvec3();
                assert!(normal.abs_diff_eq(across, 1e-6), "{normal} {across}");
            }
            looks.push(across);
        }
        let slope = DVec3::new(1.0, -1.0, 0.0).normalize();
        assert!(looks.iter().any(|look| look.abs_diff_eq(slope, 1e-6)));
        let edges = mesh.edges.iter().flat_map(|edge| edge.faces);
        let mut edges = edges.filter(|face| face.abs_diff_eq(slope, 1e-9));
        assert!(edges.by_ref().count() == 4, "each edge of that end knows");
    }
}
