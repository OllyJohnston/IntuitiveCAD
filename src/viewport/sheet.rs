//! The sheet being worked on, and the point on it that the pointer is over.

use glam::{DVec2, DVec3};

use super::axes::WorkPlane;
use super::camera::Camera;
use super::mesh::Mesh;
use super::picking::{MIN_SLOPE, Ray, is_in_sight, plane_under};
use crate::snap::Snap;
use crate::workspace::Workspace;

/// How far a surface may be in front of the sheet, as a share of its distance, and still lie on it.
const TOUCHING: f64 = 1e-6;

#[derive(Clone, Copy, Debug)]
pub struct Sheet {
    pub workspace: Workspace,
    pub plane: WorkPlane,
}

/// What the pointer is doing on the sheet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Pointing {
    /// Over a panel, over an object, or off the sheet.
    Elsewhere,
    /// The whole sheet is seen edge-on, so no point on it can be told from another.
    EdgeOn,
    At(DVec3),
}

impl Pointing {
    pub fn point(self) -> Option<DVec3> {
        match self {
            Self::At(point) => Some(point),
            Self::Elsewhere | Self::EdgeOn => None,
        }
    }
}

impl Sheet {
    /// Two opposite corners.
    pub fn corners(&self) -> [DVec3; 2] {
        self.workspace.sheet(self.plane)
    }

    /// Where a ray meets the sheet, within its edges and not at too shallow an angle.
    pub fn under(&self, ray: Ray) -> Option<DVec3> {
        let [min, max] = self.corners();
        let point = plane_under(ray, self.plane)?;
        self.plane
            .axes()
            .into_iter()
            .map(|axis| axis as usize)
            .all(|axis| (min[axis]..=max[axis]).contains(&point[axis]))
            .then_some(point)
    }

    /// Whether the sheet is too close to edge-on, all over, to work on.
    pub fn is_edge_on(&self, camera: &Camera) -> bool {
        // The part nearest the eye is the part seen most squarely.
        let [min, max] = self.corners();
        let nearest = camera.eye().clamp(min, max);
        let sight = camera.sight_to(nearest).normalize_or_zero();
        sight.dot(self.plane.normal().direction()).abs() < MIN_SLOPE
    }

    /// What a pointer at `cursor`, in pixels, is pointing at. There is no cursor while the pointer
    /// is busy or elsewhere.
    pub fn pointed_at(
        &self,
        camera: &Camera,
        viewport: DVec2,
        cursor: Option<DVec2>,
        bodies: &[Mesh],
        snap: Snap,
    ) -> Pointing {
        if self.is_edge_on(camera) {
            return Pointing::EdgeOn;
        }
        let point = cursor.and_then(|cursor| {
            let ray = camera.ray(cursor, viewport);
            let point = self.under(ray)?;
            let tolerance = ray.origin.distance(point) * TOUCHING;
            is_in_sight(ray, point, bodies, tolerance).then_some(point)
        });
        point.map_or(Pointing::Elsewhere, |point| {
            Pointing::At(snap.apply(point, self.corners(), self.workspace.unit))
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::Vec3;

    use super::*;
    use crate::snap::Step;
    use crate::viewport::camera::StandardView;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const SNAP: Snap = Snap {
        is_on: true,
        step: Step::Preset(2),
    };

    fn sheet(plane: WorkPlane) -> Sheet {
        Sheet {
            workspace: Workspace::default(),
            plane,
        }
    }

    fn from(eye: [f64; 3]) -> Camera {
        Camera::looking_at(DVec3::new(0.0, 0.0, 60.0), eye.into())
    }

    fn flat(view: StandardView) -> Camera {
        let mut camera = from([200.0, -300.0, 200.0]);
        camera.show(view);
        camera.advance(Duration::from_secs(1));
        camera
    }

    /// What is reported with the pointer over a point in space.
    fn over(plane: WorkPlane, camera: &Camera, point: DVec3, bodies: &[Mesh]) -> Pointing {
        let cursor = camera.pixel_of(point, VIEWPORT);
        assert!(cursor.is_some(), "{point} is behind the camera");
        sheet(plane).pointed_at(camera, VIEWPORT, cursor, bodies, SNAP)
    }

    fn block(min: [f32; 3], max: [f32; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(min.into(), max.into(), Vec3::ONE);
        mesh
    }

    #[test]
    fn the_nearest_step_is_found_on_every_plane_from_either_side() {
        for (plane, near, expected) in [
            (WorkPlane::XY, [21.0, -44.0, 0.0], [20.0, -45.0, 0.0]),
            (WorkPlane::XZ, [-41.0, 0.0, 61.0], [-40.0, 0.0, 60.0]),
            (WorkPlane::YZ, [0.0, 33.0, 12.0], [0.0, 35.0, 10.0]),
        ] {
            for eye in [
                [250.0, -350.0, 260.0],
                [-250.0, 350.0, 260.0],
                [250.0, 350.0, -90.0],
            ] {
                let found = over(plane, &from(eye), near.into(), &[]);
                assert_eq!(
                    found,
                    Pointing::At(expected.into()),
                    "{plane:?} from {eye:?}"
                );
            }
        }
    }

    #[test]
    fn nothing_is_found_off_the_sheet_or_without_a_pointer() {
        let camera = from([250.0, -350.0, 260.0]);
        for (plane, off) in [
            (WorkPlane::XY, [140.0, 0.0, 0.0]),
            (WorkPlane::XZ, [-130.0, 0.0, 20.0]),
            (WorkPlane::XZ, [0.0, 0.0, -10.0]),
        ] {
            let found = over(plane, &camera, off.into(), &[]);
            assert_eq!(found, Pointing::Elsewhere, "{plane:?} at {off:?}");
        }
        let found = sheet(WorkPlane::XY).pointed_at(&camera, VIEWPORT, None, &[], SNAP);
        assert_eq!(found, Pointing::Elsewhere);
    }

    #[test]
    fn a_body_in_front_of_the_sheet_is_pointed_at_instead_but_not_one_behind() {
        let camera = from([0.0, -400.0, 60.0]);
        let at = DVec3::new(10.0, 0.0, 60.0);
        let front = block([-30.0, -80.0, 0.0], [30.0, -40.0, 100.0]);
        let behind = block([-30.0, 40.0, 0.0], [30.0, 80.0, 100.0]);
        assert_eq!(
            over(WorkPlane::XZ, &camera, at, &[front]),
            Pointing::Elsewhere
        );
        assert_eq!(
            over(WorkPlane::XZ, &camera, at, &[behind]),
            Pointing::At(at)
        );
    }

    #[test]
    fn an_edge_on_sheet_says_so_wherever_the_pointer_is() {
        for (view, plane, expected) in [
            (StandardView::Front, WorkPlane::XY, true),
            (StandardView::Front, WorkPlane::XZ, false),
            (StandardView::Front, WorkPlane::YZ, true),
            (StandardView::Top, WorkPlane::XZ, true),
            (StandardView::Top, WorkPlane::XY, false),
        ] {
            let camera = flat(view);
            assert_eq!(
                sheet(plane).is_edge_on(&camera),
                expected,
                "{view:?} {plane:?}"
            );
            let found = sheet(plane).pointed_at(&camera, VIEWPORT, None, &[], SNAP);
            assert_eq!(found == Pointing::EdgeOn, expected);
        }
    }

    #[test]
    fn looking_level_from_above_the_floor_is_not_edge_on() {
        let level = Camera::looking_at(DVec3::new(0.0, 100.0, 80.0), DVec3::new(0.0, -100.0, 80.0));
        assert!(!sheet(WorkPlane::XY).is_edge_on(&level));
        let skimming = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -600.0, 2.0));
        assert!(sheet(WorkPlane::XY).is_edge_on(&skimming));
        let within = Camera::looking_at(DVec3::X * 50.0, DVec3::ZERO);
        assert!(sheet(WorkPlane::XY).is_edge_on(&within));
    }
}
