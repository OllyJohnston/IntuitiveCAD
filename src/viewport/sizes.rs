//! Where a body is and how big it is, and which of its sides can be moved to change that.

use std::collections::{BTreeMap, BTreeSet};

use glam::{DVec3, Vec3};

use super::axes::Axis;
use super::changes::{Change, End, Kept, Size, slope};
use super::floor_contact::FloorContact;
use super::frame::{Frame, OwnBox};
use super::mesh::{Mesh, Vertex};
use super::round::Round;
use super::slot::RoundEnds;
use super::timber::Timber;
use super::wedge::{NOT_A_WEDGE, Steepness, Wedge};

/// How many millimetres apart two sums of the same lengths may come out.
const ROUNDING: f64 = 1e-6;
/// The cosine of the widest angle, a tenth of a degree, that still counts as facing straight out.
const STRAIGHT_OUT: f32 = 0.999_998;
/// The cosine of the least angle, a thousandth of a degree off a right one, that still counts as one.
const LEVEL: f32 = 2e-5;

/// Where a body is said to be: its lowest corner along X, Y and Z, except that anything round is
/// placed by its middle. Its height is always that of its lowest point.
pub fn position_of(mesh: &Mesh, contact: &FloorContact) -> DVec3 {
    let [min, max] = contact.bounds;
    let Some(round) = whole_round(mesh, contact.bounds) else {
        return min;
    };
    let along = round.ends[1] - round.ends[0];
    let middle = min.midpoint(max);
    let across = |axis: usize| along[axis].abs() < ROUNDING;
    DVec3::new(
        if across(0) { middle.x } else { min.x },
        if across(1) { middle.y } else { min.y },
        min.z,
    )
}

/// The round side that reaches as far as all of the body does.
fn whole_round(mesh: &Mesh, [min, max]: [DVec3; 2]) -> Option<&Round> {
    let is_whole = |bounds: [DVec3; 2]| {
        bounds[0].abs_diff_eq(min, ROUNDING) && bounds[1].abs_diff_eq(max, ROUNDING)
    };
    mesh.rounds.iter().find(|round| is_whole(round.bounds()))
}

/// Which of a body's own axes it is round about, if it is round all over.
pub fn round_about(mesh: &Mesh, contact: &FloorContact, own: &OwnBox) -> Option<Axis> {
    if let Some(sharp) = &mesh.sharp {
        return round_about(&sharp.mesh, &sharp.contact, own);
    }
    let along = whole_round(mesh, contact.bounds)?.axis();
    let is_along =
        |axis: &Axis| along.dot(own.frame.direction(*axis)).abs() > f64::from(STRAIGHT_OUT);
    Axis::ALL.into_iter().find(is_along)
}

/// A side that can be pulled out or pushed in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// What moving it changes.
    pub size: Size,
    /// The axis that it looks most nearly along, which gives it its colour and its name.
    pub axis: Axis,
    pub end: End,
    /// Which way it looks, and moves.
    pub outwards: DVec3,
    /// The middle of the side itself.
    pub middle: DVec3,
    /// How short pushing it in can make that size before another part of the body is in the way.
    pub least: f64,
}

/// Something on a body to change its size by.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pull {
    /// One side of it, to pull out or push in.
    Side(Side),
    /// A corner of the box of its own around it, to scale all of it.
    Corner([End; 3]),
}

impl Pull {
    /// Where it is on a body with these sizes, which may have changed since.
    pub fn place(self, sizes: &Sizes) -> Option<DVec3> {
        match self {
            Self::Side(own) => {
                let is_same = |side: &&Side| {
                    (side.size, side.axis, side.end) == (own.size, own.axis, own.end)
                };
                sizes.sides.iter().find(is_same).map(|side| side.middle)
            }
            Self::Corner(ends) => Some(sizes.own.corner(ends)),
        }
    }
}

/// One size as it stands.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Listed {
    pub size: Size,
    /// In millimetres.
    pub length: f64,
    /// Whether there are flat or round sides to move.
    pub can_change: bool,
    pub kept: Kept,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sizes {
    /// The box around the body along the axes, and the one that is turned along with it.
    pub bounds: [DVec3; 2],
    pub own: OwnBox,
    /// The point that it is placed by.
    pub position: DVec3,
    pub sides: Vec<Side>,
    /// The triangle that it is, if it is one with a slope to set the angle of.
    pub wedge: Option<Wedge>,
    /// Which of its own axes it is round about, if any.
    round_about: Option<Axis>,
    /// What to call each of its own axes.
    called: [Axis; 3],
}

impl Sizes {
    pub fn of(mesh: &Mesh, contact: &FloorContact) -> Self {
        let (bounds, position) = (contact.bounds, position_of(mesh, contact));
        let own = OwnBox::of(mesh, contact);
        let (mesh, contact) = match &mesh.sharp {
            Some(sharp) => (&sharp.mesh, &sharp.contact),
            None => (mesh, contact),
        };
        let round_about = round_about(mesh, contact, &own);
        let across = round_about.map(|about| Across::of(&own, about));
        let called = across
            .as_ref()
            .map_or(own.frame.called(), |across| across.called);
        let round = round_faces(mesh);
        let sides = Axis::ALL.into_iter().flat_map(|axis| match &across {
            Some(across) if across.about != axis => across.sides(&own, axis),
            _ if own.polygon.is_some() && axis != Axis::Z => {
                sides_across(&own, axis, called[axis as usize])
            }
            _ => {
                let called = called[axis as usize];
                let side = |end| side_at(mesh, &round, &own, axis, called, end);
                End::ALL.into_iter().filter_map(side).collect()
            }
        });
        Self {
            bounds,
            own,
            position,
            sides: sides.collect(),
            wedge: Wedge::of(mesh, &own).filter(|_| round.is_empty()),
            round_about,
            called,
        }
    }

    /// Those of a plain box.
    #[cfg(test)]
    pub fn of_box(bounds: [DVec3; 2]) -> Self {
        let own = OwnBox::upright(bounds);
        let side = |axis: Axis, end: End| {
            let outwards = own.frame.outwards(axis, end);
            Side {
                size: Size::Along(axis, end),
                axis,
                end,
                outwards,
                middle: own.middle() + outwards * (bounds[1] - bounds[0]) / 2.0,
                least: 0.0,
            }
        };
        let sides = Axis::ALL.into_iter();
        Self {
            bounds,
            own,
            position: bounds[0],
            sides: sides
                .flat_map(|axis| End::ALL.map(|end| side(axis, end)))
                .collect(),
            wedge: None,
            round_about: None,
            called: Axis::ALL,
        }
    }

    /// The sizes to show under X, Y and Z, which are those that go most nearly along each. A round
    /// body has only two.
    pub fn listed(&self) -> [Option<Listed>; 3] {
        let along = self.round_about.map(|about| self.called[about as usize]);
        let first_across = Axis::ALL.into_iter().find(|axis| Some(*axis) != along);
        Axis::ALL.map(|axis| {
            let size = match self.round_about {
                Some(about) if along != Some(axis) => {
                    (first_across == Some(axis)).then_some(Size::Diameter(about))?
                }
                _ => {
                    let own = self.own_axis(axis);
                    let end = self.upper_end(own);
                    let others = [Size::Stretched(own, end), Size::Across(own)];
                    let mut sizes = self.sides.iter().map(|side| side.size);
                    let other = sizes.find(|size| others.contains(size));
                    other.unwrap_or(Size::Along(own, end))
                }
            };
            Some(Listed {
                size,
                length: size.within(&self.own),
                can_change: self.sides.iter().any(|side| side.size == size),
                kept: size.kept(&self.own),
            })
        })
    }

    /// How to give the slope of a wedge a new angle, or else why that cannot be done, in words for
    /// the user. The bottom side keeps its length, and what is on the floor stays there.
    pub fn sloped(&self, to: Steepness) -> Result<Change, &'static str> {
        let wedge = self.wedge.ok_or(NOT_A_WEDGE)?;
        let [_, across] = wedge.axes();
        let slope = wedge.sloped(to, self.upper_end(across))?;
        Ok(Change::Slope(slope))
    }

    /// Which of the body's own axes goes by this name.
    fn own_axis(&self, called: Axis) -> Axis {
        let mut own = Axis::ALL.into_iter();
        own.find(|own| self.called[*own as usize] == called)
            .expect("each name is used once")
    }

    /// Which end of one of its own axes is higher up, or else further along the axis that it is
    /// called after. A body on the floor stays on it when that side moves.
    fn upper_end(&self, own: Axis) -> End {
        let direction = self.own.frame.direction(own);
        let is_level = direction.z.abs() < ROUNDING;
        let along = if is_level {
            direction[self.called[own as usize] as usize]
        } else {
            direction.z
        };
        if along < 0.0 { End::Min } else { End::Max }
    }

    /// Whether this corner of its own box is one of the four higher ones.
    pub fn is_upper(&self, ends: [End; 3]) -> bool {
        let upright = self.own_axis(Axis::Z);
        ends[upright as usize] == self.upper_end(upright)
    }
}

/// The faces that are round, if only partly.
fn round_faces(mesh: &Mesh) -> BTreeSet<u32> {
    let mut looks = BTreeMap::new();
    let is_round = |vertex: &&Vertex| {
        let first = *looks.entry(vertex.face).or_insert(vertex.normal);
        first.dot(vertex.normal) <= STRAIGHT_OUT
    };
    let round = mesh.vertices.iter().filter(is_round);
    round.map(|vertex| vertex.face).collect()
}

/// The side at one end of a body, if there is a way to move it. One that everything beside runs
/// straight out from moves by itself. From any other the body stretches, if no faces are `round`.
fn side_at(
    mesh: &Mesh,
    round: &BTreeSet<u32>,
    own: &OwnBox,
    axis: Axis,
    called: Axis,
    end: End,
) -> Option<Side> {
    let outwards = own.frame.outwards(axis, end);
    if let Some(mitres) = own.mitres {
        // Any side of it can go by itself, as the mitres keep their angle.
        let timber = Timber::new(own, mitres.along);
        return Some(Side {
            size: Size::Along(axis, end),
            axis: called,
            end,
            outwards,
            middle: timber.middle_of((axis, end)),
            least: timber.limits(axis)[0],
        });
    }
    let depth = |point: DVec3| own.depth(point, axis, end);
    let rounding = own.rounding();
    let is_on_side = |vertex: &&Vertex| depth(vertex.position.as_dvec3()) < rounding;
    let middle = middle_of_face(mesh, outwards.as_vec3(), |vertex| is_on_side(&vertex));
    let goes_straight = mesh.vertices.iter().filter(is_on_side).all(|vertex| {
        let along = vertex.normal.dot(outwards.as_vec3());
        // Where a round face meets the side, it looks the same way.
        let is_part_of_it = along > STRAIGHT_OUT && !round.contains(&vertex.face);
        is_part_of_it || along.abs() < LEVEL
    });
    let is_straight = middle.is_some() && goes_straight;
    // A round end moves as it is, and pulling out a side between two of them makes those wider.
    let is_round = |ends: &RoundEnds| [ends.along, ends.across].contains(&axis);
    let on_round = own.round_ends.filter(is_round).map(|_| {
        let half = own.size(axis) / 2.0;
        own.middle() + outwards * half
    });
    let (size, middle, least) = if let Some(middle) = on_round.or(middle.filter(|_| is_straight)) {
        let size = Size::Along(axis, end);
        let depths = mesh
            .vertices
            .iter()
            .map(|vertex| depth(vertex.position.as_dvec3()));
        // What stands out goes along with it.
        let standing = own.kept_at(axis, end);
        let next = depths.filter(|&depth| depth >= standing + rounding);
        let least = size.within(own) - next.fold(f64::INFINITY, f64::min) + standing;
        (size, middle, least)
    } else if round.is_empty() {
        let middle = middle.or_else(|| {
            let pieces = mesh.pieces().map(|(_, ends)| ends);
            let on_side = pieces.filter(|ends| ends.iter().all(|&point| depth(point) < rounding));
            let length = |[from, to]: &[DVec3; 2]| from.distance(*to);
            let longest = on_side.max_by(|a, b| length(a).total_cmp(&length(b)));
            longest.map(|[from, to]| from.midpoint(to))
        });
        let point = || mesh.vertices.iter().find(is_on_side);
        let middle = middle.or_else(|| Some(point()?.position.as_dvec3()));
        (Size::Stretched(axis, end), middle?, 0.0)
    } else {
        return None;
    };
    Some(Side {
        size,
        axis: called,
        end,
        outwards,
        middle,
        least,
    })
}

/// The ways to pull a body with equal sides wider along one of the axes across it.
fn sides_across(own: &OwnBox, axis: Axis, called: Axis) -> Vec<Side> {
    let is_lying = own.frame.direction(Axis::Z).z.abs() < 1.0 - ROUNDING;
    let sides = End::ALL.into_iter().filter_map(|end| {
        let outwards = own.frame.outwards(axis, end);
        // One that lies on something stays on it.
        let is_underneath = is_lying && outwards.z < -ROUNDING;
        let middle = own.polygon.map(|polygon| own.middle_of(polygon))?;
        let mut at = middle.extend(own.reach[0].midpoint(own.reach[1]).z);
        at[axis as usize] = own.reach[end as usize][axis as usize];
        (!is_underneath).then(|| Side {
            size: Size::Across(axis),
            axis: called,
            end,
            outwards,
            middle: own.frame.to_world(at),
            least: 0.0,
        })
    });
    sides.collect()
}

/// The middle of the largest face that looks this way and is all where it should be, as the middle
/// of all such faces may be beside the body.
fn middle_of_face(
    mesh: &Mesh,
    outwards: Vec3,
    is_there: impl Fn(&Vertex) -> bool,
) -> Option<DVec3> {
    let mut faces = BTreeMap::<u32, (f64, DVec3)>::new();
    let looks_out = |vertex: &Vertex| vertex.normal.dot(outwards) > STRAIGHT_OUT;
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let vertices = triangle.map(|index| mesh.vertices[index as usize]);
        if vertices
            .iter()
            .all(|vertex| looks_out(vertex) && is_there(vertex))
        {
            let [a, b, c] = vertices.map(|vertex| vertex.position.as_dvec3());
            let area = (b - a).cross(c - a).length() / 2.0;
            let face = faces.entry(vertices[0].face).or_default();
            face.0 += area;
            face.1 += (a + b + c) / 3.0 * area;
        }
    }
    let largest = faces.into_values().max_by(|a, b| a.0.total_cmp(&b.0));
    let (area, sum) = largest.filter(|(area, _)| *area > 0.0)?;
    Some(sum / area)
}

/// The ways to pull a round body wider. Turning it about its own axis does not show, so these do not
/// follow that.
struct Across {
    about: Axis,
    /// Which way they are, in place of the body's own axes.
    frame: Frame,
    called: [Axis; 3],
}

impl Across {
    fn of(own: &OwnBox, about: Axis) -> Self {
        let along = own.frame.direction(about);
        let mut directions = [along; 3];
        let [first, second] = [1, 2].map(|on| (about as usize + on) % 3);
        // One goes level and the other as far up as it can, except across an upright body.
        let up = DVec3::Z.reject_from_normalized(along);
        [directions[first], directions[second]] = if up.length() < ROUNDING {
            [DVec3::X, DVec3::Y]
        } else {
            let up = up.normalize();
            [up.cross(along), up]
        };
        let called = Frame::along(directions).called();
        // The level one goes the way of the axis that it is called after.
        if directions[first][called[first] as usize] < 0.0 {
            directions[first] = -directions[first];
        }
        Self {
            about,
            frame: Frame::along(directions),
            called,
        }
    }

    /// Where the body reaches furthest along one of these.
    fn sides(&self, own: &OwnBox, axis: Axis) -> Vec<Side> {
        let size = Size::Diameter(self.about);
        let radius = size.within(own) / 2.0;
        let slope = slope(own.frame.direction(self.about));
        let side = |end: End| {
            let outwards = self.frame.outwards(axis, end);
            // One that lies on something stays on it.
            let is_underneath = slope > ROUNDING && outwards.z < -ROUNDING;
            (!is_underneath).then(|| Side {
                size,
                axis: self.called[axis as usize],
                end,
                outwards,
                middle: own.middle() + outwards * radius,
                least: 0.0,
            })
        };
        End::ALL.into_iter().filter_map(side).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sizes(mesh: &Mesh) -> Sizes {
        Sizes::of(mesh, &FloorContact::of(mesh).expect("not empty"))
    }

    fn side(sizes: &Sizes, axis: Axis, end: End) -> Side {
        let found = sizes.sides.iter();
        let mut found = found.filter(|side| side.axis == axis && side.end == end);
        let side = *found.next().expect("a side to move");
        assert!(found.next().is_none(), "only one");
        side
    }

    #[test]
    fn a_box_is_placed_by_its_lowest_corner_and_a_cylinder_by_its_middle() {
        let place = |mesh: &Mesh| position_of(mesh, &FloorContact::of(mesh).expect("not empty"));
        let mut block = Mesh::default();
        // Across the axes, where the corner nearest the origin would keep changing.
        block.push_box(
            Vec3::new(-20.0, 5.0, 2.0),
            Vec3::new(10.0, 9.0, 8.0),
            Vec3::ONE,
        );
        assert_eq!(place(&block), DVec3::new(-20.0, 5.0, 2.0));

        let rod = |from: DVec3, along: DVec3| Mesh::rod([from, from + along], 4.0, Vec3::ONE);
        let base = DVec3::new(30.0, -12.0, 7.0);
        for (along, expected) in [
            (DVec3::Z * 25.0, base),
            (DVec3::X * 25.0, DVec3::new(30.0, -12.0, 3.0)),
            (DVec3::Y * -25.0, DVec3::new(30.0, -37.0, 3.0)),
        ] {
            let place = place(&rod(base, along));
            assert!(place.abs_diff_eq(expected, 1e-9), "{along}: {place}");
        }
    }

    #[test]
    fn every_side_of_a_box_can_be_moved() {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0), Vec3::ONE);
        let sizes = sizes(&mesh);
        assert_eq!(sizes.sides.len(), 6);
        for (axis, end, middle) in [
            (Axis::X, End::Max, DVec3::new(30.0, 10.0, 5.0)),
            (Axis::Y, End::Min, DVec3::new(15.0, 0.0, 5.0)),
            (Axis::Z, End::Max, DVec3::new(15.0, 10.0, 10.0)),
        ] {
            let side = side(&sizes, axis, end);
            assert_eq!(side.size, Size::Along(axis, end));
            assert!(side.middle.abs_diff_eq(middle, 1e-9) && side.least == 0.0);
        }
        let listed = sizes.listed().map(|listed| {
            let listed = listed.expect("three sizes");
            assert!(listed.can_change);
            (listed.size, listed.length)
        });
        let expected = [(Axis::X, 30.0), (Axis::Y, 20.0), (Axis::Z, 10.0)];
        let expected = expected.map(|(axis, length)| (Size::Along(axis, End::Max), length));
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_side_stops_at_the_next_part_and_its_middle_is_on_the_body() {
        // A post beside a wide block, off to one side of it.
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(50.0, 50.0, 30.0), Vec3::ONE);
        mesh.push_box(
            Vec3::new(5.0, 5.0, 30.0),
            Vec3::new(15.0, 15.0, 80.0),
            Vec3::ONE,
        );
        let sizes = sizes(&mesh);
        let top = side(&sizes, Axis::Z, End::Max);
        let middle = DVec3::new(10.0, 10.0, 80.0);
        assert!(top.middle.abs_diff_eq(middle, 1e-9) && top.least == 30.0);
        let right = side(&sizes, Axis::X, End::Max);
        let middle = DVec3::new(50.0, 25.0, 15.0);
        assert!(right.middle.abs_diff_eq(middle, 1e-9));
        assert_eq!(right.least, 15.0);
        assert_eq!(side(&sizes, Axis::X, End::Min).least, 45.0);
    }

    #[test]
    fn a_slope_makes_the_sides_that_it_reaches_stretch() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let sizes = sizes(&Mesh::prism(&outline, DVec3::X * 20.0, Vec3::ONE));
        // In the middle of the side, or else of the edge.
        for (axis, end, middle) in [
            (Axis::Y, End::Min, [10.0, 0.0, 0.0]),
            (Axis::Y, End::Max, [10.0, 40.0, 15.0]),
            (Axis::Z, End::Min, [10.0, 20.0, 0.0]),
            (Axis::Z, End::Max, [10.0, 40.0, 30.0]),
        ] {
            let side = side(&sizes, axis, end);
            assert_eq!(side.size, Size::Stretched(axis, end));
            assert!(side.middle.abs_diff_eq(middle.into(), 1e-4), "{side:?}");
            assert_eq!(side.least, 0.0);
        }
        for end in End::ALL {
            let straight = side(&sizes, Axis::X, end);
            assert_eq!(straight.size, Size::Along(Axis::X, end));
        }
        let listed = sizes.listed().map(|listed| {
            let listed = listed.expect("three sizes");
            assert!(listed.can_change);
            (listed.size, listed.length)
        });
        let expected = [
            (Size::Along(Axis::X, End::Max), 20.0),
            (Size::Stretched(Axis::Y, End::Max), 40.0),
            (Size::Stretched(Axis::Z, End::Max), 30.0),
        ];
        assert_eq!(listed, expected);
    }

    #[test]
    fn a_cylinder_has_a_diameter_and_a_length_whichever_way_it_lies() {
        for (axis, expected) in [
            (Axis::Z, [Some("Diameter"), None, Some("Height")]),
            (Axis::X, [Some("Width"), Some("Diameter"), None]),
            (Axis::Y, [Some("Diameter"), Some("Depth"), None]),
        ] {
            let ends = [DVec3::Z * 4.0, DVec3::Z * 4.0 + axis.direction() * 25.0];
            let sizes = sizes(&Mesh::rod(ends, 4.0, Vec3::ONE));
            let listed = sizes.listed();
            let name = |axis: Axis| Some(listed[axis as usize]?.size.name(axis));
            assert_eq!(Axis::ALL.map(name), expected);
            for listed in listed.into_iter().flatten() {
                let is_round = matches!(listed.size, Size::Diameter(_));
                let length = if is_round { 8.0 } else { 25.0 };
                assert!((listed.length - length).abs() < 1e-6 && listed.can_change);
            }
            let lies_down = axis != Axis::Z;
            assert_eq!(sizes.sides.len(), if lies_down { 5 } else { 6 }, "{axis:?}");
            let is_underneath = |side: &Side| side.axis == Axis::Z && side.end == End::Min;
            assert_eq!(sizes.sides.iter().any(is_underneath), !lies_down);
        }
    }

    #[test]
    fn a_body_with_a_slope_and_a_round_part_only_has_its_straight_sides_to_move() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let mut mesh = Mesh::prism(&outline, DVec3::X * 20.0, Vec3::ONE);
        // One side of it bulges.
        let first = mesh.vertices.last().expect("not empty").face + 1;
        let ends = [DVec3::new(10.0, 35.0, 8.0), DVec3::new(10.0, 45.0, 8.0)];
        let rod = Mesh::rod(ends, 4.0, Vec3::ONE);
        let start = mesh.vertices.len() as u32;
        mesh.vertices
            .extend(rod.vertices.iter().map(|vertex| Vertex {
                // As the kernel has it, with one round side.
                face: match vertex.normal.y {
                    ..-0.5 => first + 1,
                    0.5.. => first + 2,
                    _ => first,
                },
                ..*vertex
            }));
        mesh.indices
            .extend(rod.indices.iter().map(|index| start + index));
        let sizes = sizes(&mesh);
        let axes: Vec<_> = sizes.sides.iter().map(|side| side.size).collect();
        let expected = [
            Size::Along(Axis::X, End::Min),
            Size::Along(Axis::X, End::Max),
            Size::Along(Axis::Y, End::Max),
        ];
        assert_eq!(axes, expected);
        let can_change = sizes
            .listed()
            .map(|listed| listed.expect("three sizes").can_change);
        assert_eq!(can_change, [true, true, false]);
    }

    #[test]
    fn a_body_that_ends_in_a_point_is_pulled_by_it() {
        let [a, b, c, tip] = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE].map(|corner| corner * 20.0);
        let mut mesh = Mesh::default();
        for face in [[a, c, b], [a, b, tip], [b, c, tip], [c, a, tip]] {
            mesh.push_face(&face, Vec3::ONE);
        }
        let sizes = sizes(&mesh);
        assert_eq!(sizes.sides.len(), 6);
        assert_eq!(side(&sizes, Axis::Z, End::Max).middle, tip.as_dvec3());
    }
}
