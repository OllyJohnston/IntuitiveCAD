//! Making the image of a body in a mirror.

use std::sync::Arc;

use glam::{DMat3, DVec3};
use serde::{Deserialize, Serialize};

use super::axes::Axis;
use super::changes::End;
use super::floor_contact::FloorContact;
use super::mesh::{Mesh, Sharp, bounds_of};

/// How far off a direction can be, as parts of one, that is still the same but for rounding.
const STRAIGHT: f64 = 1e-5;

/// A mirror that is square to an axis, by where it leaves the image of a body.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Mirror {
    pub axis: Axis,
    /// How far along the axis the image is from the room that the body takes up. The mirror stands
    /// halfway, so that it goes right through the middle of the body for one that stays there.
    pub by: f64,
}

/// The matrix that turns everything into its mirror image, through the origin.
pub fn reflection(axis: Axis) -> DMat3 {
    let along = axis.direction();
    DMat3::from_diagonal(DVec3::ONE - 2.0 * along)
}

/// Which end of an axis a face of a body looks straight towards, or why it does not, in a few words
/// for the user.
pub fn facing(mesh: &Mesh, face: u32) -> Result<(Axis, End), &'static str> {
    let vertices = mesh.vertices.iter().filter(|vertex| vertex.face == face);
    let mut looks = vertices.map(|vertex| vertex.normal.as_dvec3());
    let look = looks.next().ok_or("Not on a side")?;
    if looks.any(|other| other.distance(look) > STRAIGHT) {
        return Err("Round side");
    }
    let ways = Axis::ALL.into_iter().flat_map(|axis| {
        let ends = [(-axis.direction(), End::Min), (axis.direction(), End::Max)];
        ends.map(|(way, end)| (way, (axis, end)))
    });
    let mut straight = ways.filter(|(way, _)| way.distance(look) < STRAIGHT);
    straight.next().map(|(_, side)| side).ok_or("At an angle")
}

/// Whether a turn makes a mirror image.
pub fn is_reflected(turn: DMat3) -> bool {
    turn.determinant() < 0.0
}

impl Mirror {
    /// Where on the axis it stands, for a body that is there.
    pub fn at(self, contact: &FloorContact) -> f64 {
        (contact.middle() + self.axis.direction() * self.by / 2.0)[self.axis as usize]
    }

    /// How a point of a body goes to that of the image: first through the matrix, and then shifted.
    pub fn motion(self, contact: &FloorContact) -> (DMat3, DVec3) {
        let by = self.axis.direction() * 2.0 * self.at(contact);
        (reflection(self.axis), by)
    }

    /// The image of a body, unless there is nothing of that.
    pub fn apply(self, mesh: &Mesh, contact: &FloorContact) -> Option<(Mesh, FloorContact)> {
        let (turn, by) = self.motion(contact);
        let pivot = by / 2.0;
        let image = |mesh: &Mesh, contact: &FloorContact| {
            let bounds = contact.bounds.into_iter();
            let bounds = bounds_of(bounds.map(|corner| turn * corner + by))?;
            Some(mesh.mirrored(turn, pivot).settled(bounds, 0.0))
        };
        let mut whole = image(mesh, contact)?;
        if let Some(sharp) = &mesh.sharp {
            let sharp = Sharp::new(image(&sharp.mesh, &sharp.contact)?)?;
            whole.sharp = Some(Arc::new(sharp));
        }
        let contact = FloorContact::of(&whole)?;
        Some((whole, contact))
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    /// The sides of a mesh by how they face a mirror.
    fn sides(mesh: &Mesh) -> Vec<Result<(Axis, End), &'static str>> {
        let mut faces: Vec<_> = mesh.vertices.iter().map(|vertex| vertex.face).collect();
        faces.sort_unstable();
        faces.dedup();
        faces.into_iter().map(|face| facing(mesh, face)).collect()
    }

    #[test]
    fn only_a_flat_side_that_looks_along_an_axis_can_face_a_mirror() {
        let corners = [[0.0, 0.0], [40.0, 0.0], [0.0, 30.0]];
        let corners = corners.map(|[y, z]| DVec3::new(0.0, y, z));
        let ramp = sides(&Mesh::prism(&corners, DVec3::X * 20.0, Vec3::ONE));
        for side in [
            Ok((Axis::X, End::Min)),
            Ok((Axis::X, End::Max)),
            Ok((Axis::Y, End::Min)),
            Ok((Axis::Z, End::Min)),
            Err("At an angle"),
        ] {
            assert!(ramp.contains(&side), "{side:?} in {ramp:?}");
        }
        assert_eq!(ramp.len(), 5);

        let mut rod = Mesh::rod([DVec3::ZERO, DVec3::Z * 30.0], 5.0, Vec3::ONE);
        // The kernel makes one face of all that goes round it.
        for vertex in &mut rod.vertices {
            if vertex.normal.z.abs() < 0.5 {
                vertex.face = 99;
            }
        }
        let ends = [Ok((Axis::Z, End::Min)), Ok((Axis::Z, End::Max))];
        let found = sides(&rod);
        assert!(ends.iter().all(|end| found.contains(end)), "{found:?}");
        assert_eq!((found.len(), found[2]), (3, Err("Round side")));
        assert_eq!(facing(&rod, 100), Err("Not on a side"));
    }
}
