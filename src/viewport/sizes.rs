//! Where a body is and how big it is, and which of its sides can be moved to change that.

use std::collections::BTreeMap;

use glam::DVec3;

use super::axes::Axis;
use super::changes::{End, Size, rounding};
use super::floor_contact::FloorContact;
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

/// The axis that a body is round about, if it is round all over and lies along one.
fn round_about(mesh: &Mesh, bounds: [DVec3; 2]) -> Option<Axis> {
    let round = whole_round(mesh, bounds)?;
    let along = (round.ends[1] - round.ends[0]).normalize();
    let is_along = |axis: &Axis| along.dot(axis.direction()).abs() > f64::from(STRAIGHT_OUT);
    Axis::ALL.into_iter().find(is_along)
}

/// A side that can be pulled out or pushed in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Side {
    /// What moving it changes.
    pub size: Size,
    pub axis: Axis,
    pub end: End,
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
    /// A corner of the box around it, to scale all of it.
    Corner([End; 3]),
}

impl Pull {
    /// Where it is on a body with these sizes, which may have changed since.
    pub fn place(self, sizes: &Sizes) -> Option<DVec3> {
        match self {
            Self::Side(own) => {
                let is_same = |side: &&Side| (side.axis, side.end) == (own.axis, own.end);
                sizes.sides.iter().find(is_same).map(|side| side.middle)
            }
            Self::Corner(ends) => Some(corner_of(sizes.bounds, ends)),
        }
    }
}

/// The corner of a box at these ends.
pub fn corner_of(bounds: [DVec3; 2], ends: [End; 3]) -> DVec3 {
    let along = |axis: usize| bounds[ends[axis] as usize][axis];
    DVec3::new(along(0), along(1), along(2))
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
    /// The box around the body.
    pub bounds: [DVec3; 2],
    /// The point that it is placed by.
    pub position: DVec3,
    pub sides: Vec<Side>,
    round_about: Option<Axis>,
}

impl Sizes {
    pub fn of(mesh: &Mesh, contact: &FloorContact) -> Self {
        let bounds = contact.bounds;
        let round_about = round_about(mesh, bounds);
        let sides = Axis::ALL.into_iter().flat_map(|axis| match round_about {
            Some(about) if about != axis => round_sides(bounds, about, axis),
            _ => flat_sides(mesh, bounds, axis),
        });
        Self {
            bounds,
            position: position_of(mesh, contact),
            sides: sides.collect(),
            round_about,
        }
    }

    /// Those of a plain box.
    #[cfg(test)]
    pub fn of_box(bounds: [DVec3; 2]) -> Self {
        let side = |axis: Axis, end: End| Side {
            size: Size::Along(axis, end),
            axis,
            end,
            middle: bounds[0].midpoint(bounds[1])
                + end.outwards(axis) * (bounds[1] - bounds[0]) / 2.0,
            least: 0.0,
        };
        let sides = Axis::ALL.into_iter();
        Self {
            bounds,
            position: bounds[0],
            sides: sides
                .flat_map(|axis| End::ALL.map(|end| side(axis, end)))
                .collect(),
            round_about: None,
        }
    }

    /// The sizes to show under X, Y and Z. A round body has only two.
    pub fn listed(&self) -> [Option<Listed>; 3] {
        let is_across = |axis: &Axis| self.round_about.is_some_and(|about| about != *axis);
        let first_across = Axis::ALL.into_iter().find(is_across);
        Axis::ALL.map(|axis| {
            let size = match self.round_about {
                Some(about) if about != axis => {
                    (first_across == Some(axis)).then_some(Size::Diameter(about))?
                }
                _ => Size::Along(axis, End::Max),
            };
            Some(Listed {
                size,
                length: size.within(self.bounds),
                can_change: self.sides.iter().any(|side| side.size == size),
            })
        })
    }
}

/// The two sides of a body across an axis, if both are flat.
fn flat_sides(mesh: &Mesh, bounds: [DVec3; 2], axis: Axis) -> Vec<Side> {
    let sides = End::ALL.map(|end| flat_side(mesh, bounds, axis, end));
    let [Some(low), Some(high)] = sides else {
        return Vec::new();
    };
    vec![low, high]
}

fn flat_side(mesh: &Mesh, bounds: [DVec3; 2], axis: Axis, end: End) -> Option<Side> {
    let outwards = end.outwards(axis);
    let depth = |point: DVec3| (bounds[end as usize] - point).dot(outwards);
    let is_on_side = |point: DVec3| depth(point) < rounding(bounds);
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
    let next = points.map(depth).filter(|&depth| depth >= rounding(bounds));
    let size = Size::Along(axis, end);
    Some(Side {
        size,
        axis,
        end,
        middle: sum / area,
        least: size.within(bounds) - next.fold(f64::INFINITY, f64::min),
    })
}

/// Where a body that is round about one axis reaches furthest along another.
fn round_sides(bounds: [DVec3; 2], about: Axis, axis: Axis) -> Vec<Side> {
    let [min, max] = bounds;
    let ends = End::ALL.into_iter();
    // One that lies on something stays on it.
    let ends = ends.filter(|&end| axis != Axis::Z || end == End::Max);
    let side = |end: End| Side {
        size: Size::Diameter(about),
        axis,
        end,
        middle: min.midpoint(max) + end.outwards(axis) * (max - min) / 2.0,
        least: 0.0,
    };
    ends.map(side).collect()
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
            (listed.size.name(), listed.length)
        });
        assert_eq!(listed, [("Width", 30.0), ("Depth", 20.0), ("Height", 10.0)]);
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
            assert_eq!(listed.map(|listed| Some(listed?.size.name())), expected);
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
