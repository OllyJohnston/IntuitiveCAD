//! Where a body is and how big it is, and which of its sides can be moved to change that.

use std::collections::BTreeMap;

use glam::DVec3;

use super::axes::Axis;
use super::changes::{End, Size, slope};
use super::floor_contact::FloorContact;
use super::frame::{Frame, OwnBox};
use super::mesh::{Mesh, Vertex};
use super::round::Round;

/// How many millimetres apart two sums of the same lengths may come out.
const ROUNDING: f64 = 1e-6;
/// The cosine of the widest angle, a tenth of a degree, that still counts as facing straight out.
const STRAIGHT_OUT: f32 = 0.999_998;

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
fn round_about(mesh: &Mesh, contact: &FloorContact, own: &OwnBox) -> Option<Axis> {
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
}

#[derive(Clone, Debug, PartialEq)]
pub struct Sizes {
    /// The box around the body along the axes, and the one that is turned along with it.
    pub bounds: [DVec3; 2],
    pub own: OwnBox,
    /// The point that it is placed by.
    pub position: DVec3,
    pub sides: Vec<Side>,
    /// Which of its own axes it is round about, if any.
    round_about: Option<Axis>,
    /// What to call each of its own axes.
    called: [Axis; 3],
}

impl Sizes {
    pub fn of(mesh: &Mesh, contact: &FloorContact) -> Self {
        let own = OwnBox::of(mesh, contact);
        let round_about = round_about(mesh, contact, &own);
        let across = round_about.map(|about| Across::of(&own, about));
        let called = across
            .as_ref()
            .map_or(own.frame.called(), |across| across.called);
        let sides = Axis::ALL.into_iter().flat_map(|axis| match &across {
            Some(across) if across.about != axis => across.sides(&own, axis),
            _ => flat_sides(mesh, &own, axis, called[axis as usize]),
        });
        Self {
            bounds: contact.bounds,
            own,
            position: position_of(mesh, contact),
            sides: sides.collect(),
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
                    Size::Along(own, self.upper_end(own))
                }
            };
            Some(Listed {
                size,
                length: size.within(&self.own),
                can_change: self.sides.iter().any(|side| side.size == size),
            })
        })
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

/// The two sides of a body across one of its own axes, if both are flat.
fn flat_sides(mesh: &Mesh, own: &OwnBox, axis: Axis, called: Axis) -> Vec<Side> {
    let sides = End::ALL.map(|end| flat_side(mesh, own, axis, called, end));
    let [Some(low), Some(high)] = sides else {
        return Vec::new();
    };
    vec![low, high]
}

fn flat_side(mesh: &Mesh, own: &OwnBox, axis: Axis, called: Axis, end: End) -> Option<Side> {
    let outwards = own.frame.outwards(axis, end);
    let depth = |point: DVec3| own.depth(point, axis, end);
    let rounding = own.rounding();
    let is_on_side = |point: DVec3| depth(point) < rounding;
    // The largest of the faces there, as the middle of them all may be beside the body.
    let mut faces = BTreeMap::<u32, (f64, DVec3)>::new();
    let looks_out = |vertex: &Vertex| vertex.normal.dot(outwards.as_vec3()) > STRAIGHT_OUT;
    for triangle in mesh.indices.as_chunks::<3>().0 {
        let vertices = triangle.map(|index| mesh.vertices[index as usize]);
        let corners = vertices.map(|vertex| vertex.position.as_dvec3());
        if vertices.iter().all(looks_out) && corners.into_iter().all(is_on_side) {
            let [a, b, c] = corners;
            let area = (b - a).cross(c - a).length() / 2.0;
            let face = faces.entry(vertices[0].face).or_default();
            face.0 += area;
            face.1 += (a + b + c) / 3.0 * area;
        }
    }
    let largest = faces.into_values().max_by(|a, b| a.0.total_cmp(&b.0));
    let (area, sum) = largest.filter(|(area, _)| *area > 0.0)?;
    let points = mesh
        .vertices
        .iter()
        .map(|vertex| vertex.position.as_dvec3());
    let next = points.map(depth).filter(|&depth| depth >= rounding);
    let size = Size::Along(axis, end);
    Some(Side {
        size,
        axis: called,
        end,
        outwards,
        middle: sum / area,
        least: size.within(own) - next.fold(f64::INFINITY, f64::min),
    })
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
    use glam::Vec3;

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
    fn a_slope_leaves_only_the_straight_sides_to_move() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let sizes = sizes(&Mesh::prism(&outline, DVec3::X * 20.0, Vec3::ONE));
        let axes: Vec<_> = sizes.sides.iter().map(|side| side.axis).collect();
        assert_eq!(axes, [Axis::X; 2]);
        let listed = sizes.listed().map(|listed| {
            let listed = listed.expect("three sizes");
            (listed.length, listed.can_change)
        });
        assert_eq!(listed, [(20.0, true), (40.0, false), (30.0, false)]);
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
    fn a_body_with_no_straight_sides_can_only_be_scaled() {
        let [a, b, c, tip] = [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::ONE].map(|corner| corner * 20.0);
        let mut mesh = Mesh::default();
        for face in [[a, c, b], [a, b, tip], [b, c, tip], [c, a, tip]] {
            mesh.push_face(&face, Vec3::ONE);
        }
        let sizes = sizes(&mesh);
        assert!(sizes.sides.is_empty());
        let can_change = |listed: Option<Listed>| listed.is_some_and(|listed| listed.can_change);
        assert!(!sizes.listed().into_iter().any(can_change));
    }
}
