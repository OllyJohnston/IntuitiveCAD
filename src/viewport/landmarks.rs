//! The points on a body that a pivot goes to of its own accord when it is dragged near them.

use std::collections::BTreeMap;

use glam::{DVec2, DVec3};

use super::camera::Camera;
use super::mesh::Mesh;
use super::picking::{Aim, is_seen};
use crate::snap::Snap;
use crate::units::LengthUnit;

/// Points closer together than this, in millimetres, are the same one.
const SAME: f64 = 1e-3;
/// How finely the middle of a face is known, in millimetres, as single precision goes no further.
const FACE_STEP: f64 = 1e-4;
/// The cosine of the widest angle between two parts of the same flat face.
const FLAT: f32 = 0.999_99;
/// How far a direction in a surface may be from an axis, as the cosine of what is left of a right angle.
const LEVEL: f64 = 1e-6;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Corner,
    EdgeMiddle,
    /// The middle of a flat face, or of the round end of a hole or cylinder.
    FaceMiddle,
    /// The middle of the body itself, which always shows through.
    BodyMiddle,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self {
            Self::Corner => "Corner",
            Self::EdgeMiddle => "Middle of edge",
            Self::FaceMiddle => "Middle of face",
            Self::BodyMiddle => "Centre",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landmark {
    pub kind: Kind,
    pub at: DVec3,
}

/// Every landmark of a body with this middle.
pub fn landmarks(mesh: &Mesh, middle: DVec3) -> Vec<Landmark> {
    let corners = mesh.edges.iter().flat_map(|edge| edge.ends);
    let along = |[from, to]: [DVec3; 2]| from.midpoint(to);
    let edges = mesh.edges.iter().map(|edge| along(edge.ends));
    let rims = mesh.rounds.iter().flat_map(|round| round.ends);
    let faces = rims.chain(middles_of_faces(mesh));
    let all = corners.map(|at| (Kind::Corner, at));
    let all = all
        .chain(edges.map(|at| (Kind::EdgeMiddle, at)))
        .chain(faces.map(|at| (Kind::FaceMiddle, at)))
        .chain([(Kind::BodyMiddle, middle)]);
    let mut found: Vec<Landmark> = Vec::new();
    for (kind, at) in all {
        if !found.iter().any(|known| known.at.distance(at) < SAME) {
            found.push(Landmark { kind, at });
        }
    }
    found
}

/// The middle of each flat face, going by its area.
fn middles_of_faces(mesh: &Mesh) -> impl Iterator<Item = DVec3> {
    #[derive(Default)]
    struct Face {
        weighed: DVec3,
        area: f64,
        /// Which way it looks, unless it is curved.
        normal: Option<glam::Vec3>,
        is_curved: bool,
    }
    let mut faces: BTreeMap<u32, Face> = BTreeMap::new();
    for (corners, triangle) in mesh.triangles().zip(mesh.indices.as_chunks::<3>().0) {
        let vertices = triangle.map(|index| mesh.vertices[index as usize]);
        let face = faces.entry(vertices[0].face).or_default();
        let normal = *face.normal.get_or_insert(vertices[0].normal);
        face.is_curved |= vertices.iter().any(|own| own.normal.dot(normal) < FLAT);
        let [a, b, c] = corners;
        let area = (b - a).cross(c - a).length();
        face.weighed += (a + b + c) / 3.0 * area;
        face.area += area;
    }
    let flat = faces.into_values();
    let flat = flat.filter(|face| !face.is_curved && face.area > 0.0);
    flat.map(|face| (face.weighed / face.area / FACE_STEP).round() * FACE_STEP)
}

/// Those that can be seen, and the middle of the body.
pub fn in_sight(
    camera: &Camera,
    viewport: DVec2,
    all: Vec<Landmark>,
    bodies: &[Mesh],
) -> Vec<Landmark> {
    let shows = |mark: &Landmark| {
        mark.kind == Kind::BodyMiddle || is_seen(camera, viewport, mark.at, bodies)
    };
    all.into_iter().filter(shows).collect()
}

/// The one that the pointer is nearest to and within reach of.
pub fn nearest(camera: &Camera, aim: Aim, marks: &[Landmark]) -> Option<Landmark> {
    let away = |mark: &Landmark| {
        let pixel = camera.pixel_of(mark.at, aim.viewport)?;
        Some(pixel.distance(aim.cursor)).filter(|away| *away <= aim.reach)
    };
    let near = marks.iter().filter_map(|mark| Some((away(mark)?, *mark)));
    let nearest = near.min_by(|(a, _), (b, _)| a.total_cmp(b));
    nearest.map(|(_, mark)| mark)
}

/// Where a pivot dragged to the pointer ends up on a body: on one of its `marks`, or else on its
/// surface, there on whole steps if the side is square to an axis. None beside the body.
pub fn place_under(
    camera: &Camera,
    aim: Aim,
    mesh: &Mesh,
    marks: &[Landmark],
    snap: Snap,
    unit: LengthUnit,
) -> Option<DVec3> {
    if !snap.is_on {
        let ray = camera.ray(aim.cursor, aim.viewport);
        return mesh.surface_under(ray).map(|(point, _)| point);
    }
    if let Some(mark) = nearest(camera, aim, marks) {
        return Some(mark.at);
    }
    let (point, normal) = mesh.surface_under(camera.ray(aim.cursor, aim.viewport))?;
    // Only the ways that lie in the surface, so as not to leave it.
    let along = |axis: usize| {
        if normal[axis].abs() < LEVEL {
            snap.round(point[axis], unit)
        } else {
            (point[axis] / FACE_STEP).round() * FACE_STEP
        }
    };
    Some(DVec3::new(along(0), along(1), along(2)))
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::kernel::modeler::Modeler;
    use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const SIZE: DVec3 = DVec3::new(30.0, 20.0, 10.0);

    /// A body as the kernel makes it, with all of its edges.
    fn made(command: KernelCommand) -> Mesh {
        match Modeler::default().execute(command) {
            KernelResult::MeshUpdate { mesh, .. } => *mesh,
            result => panic!("{result:?}"),
        }
    }

    fn block() -> Mesh {
        made(KernelCommand::CreateBox {
            body: BodyId(1),
            min: DVec3::ZERO,
            size: SIZE,
            color: Vec3::ONE,
        })
    }

    fn count(marks: &[Landmark], kind: Kind) -> usize {
        marks.iter().filter(|mark| mark.kind == kind).count()
    }

    #[test]
    fn a_box_has_corners_edges_faces_and_a_middle() {
        let marks = landmarks(&block(), SIZE / 2.0);
        assert_eq!(count(&marks, Kind::Corner), 8);
        assert_eq!(count(&marks, Kind::EdgeMiddle), 12);
        assert_eq!(count(&marks, Kind::FaceMiddle), 6);
        let at = |kind, at| marks.contains(&Landmark { kind, at });
        assert!(at(Kind::Corner, SIZE));
        assert!(at(Kind::EdgeMiddle, DVec3::new(15.0, 0.0, 10.0)));
        assert!(at(Kind::FaceMiddle, DVec3::new(30.0, 10.0, 5.0)));
        assert!(at(Kind::BodyMiddle, SIZE / 2.0));
    }

    #[test]
    fn a_cylinder_has_the_middles_of_its_ends() {
        let ends = [DVec3::new(5.0, 6.0, 0.0), DVec3::new(5.0, 6.0, 40.0)];
        let middle = ends[0].midpoint(ends[1]);
        let rod = made(KernelCommand::CreateCylinder {
            body: BodyId(1),
            base: ends[0],
            height: DVec3::Z * 40.0,
            radius: 8.0,
            color: Vec3::ONE,
        });
        let marks = landmarks(&rod, middle);
        let expected = [
            (Kind::FaceMiddle, ends[0]),
            (Kind::FaceMiddle, ends[1]),
            (Kind::BodyMiddle, middle),
        ];
        assert_eq!(marks, expected.map(|(kind, at)| Landmark { kind, at }));
    }

    #[test]
    fn only_a_landmark_in_sight_and_near_the_pointer_takes_the_pivot() {
        let camera = Camera::close_up();
        let bodies = [block()];
        let all = landmarks(&bodies[0], SIZE / 2.0);
        let marks = in_sight(&camera, VIEWPORT, all, &bodies);
        assert_eq!(count(&marks, Kind::Corner), 7, "one is behind the body");
        assert_eq!(count(&marks, Kind::FaceMiddle), 3);
        let corner = DVec3::new(30.0, 0.0, 10.0);
        let at = camera.pixel_of(corner, VIEWPORT).expect("in front");
        let under = |away: f64| {
            let aim = Aim {
                viewport: VIEWPORT,
                cursor: at + DVec2::X * away,
                reach: 10.0,
            };
            nearest(&camera, aim, &marks).map(|mark| mark.at)
        };
        assert_eq!(under(0.0), Some(corner));
        assert_eq!(under(9.0), Some(corner));
        assert_eq!(under(11.0), None);
    }

    #[test]
    fn elsewhere_the_pivot_slides_over_the_surface() {
        let camera = Camera::close_up();
        let block = block();
        let marks = landmarks(&block, SIZE / 2.0);
        let place = |on: DVec3, is_on: bool| {
            let aim = Aim {
                viewport: VIEWPORT,
                cursor: camera.pixel_of(on, VIEWPORT).expect("in front"),
                reach: 3.0,
            };
            let snap = Snap {
                is_on,
                ..Snap::default()
            };
            place_under(&camera, aim, &block, &marks, snap, LengthUnit::Millimetre)
        };
        let on_top = DVec3::new(22.3, 5.8, 10.0);
        assert_eq!(place(on_top, true), Some(DVec3::new(22.0, 6.0, 10.0)));
        let free = place(on_top, false).expect("on it");
        assert!(free.abs_diff_eq(on_top, 1e-4), "{free}");
        assert_eq!(place(DVec3::new(80.0, 5.0, 0.0), true), None);
        // Without snapping, a corner has no pull.
        let beside_corner = SIZE - DVec3::new(0.2, 0.2, 0.0);
        assert_eq!(place(beside_corner, true), Some(SIZE));
        let free = place(beside_corner, false).expect("on it");
        assert!(free.abs_diff_eq(beside_corner, 1e-4), "{free}");
    }
}
