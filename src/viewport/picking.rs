//! Finds what lies under the cursor by casting a ray through the scene.

use glam::DVec3;

use super::axes::WorkPlane;
use super::mesh::Mesh;

/// Below this slope a ray meets a plane so far away that using the hit would fling the view, and
/// one point on the plane is hard to tell from the next.
pub const MIN_SLOPE: f64 = 0.05;

/// A half-line in world space with a unit-length direction.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: DVec3,
    pub direction: DVec3,
}

impl Ray {
    fn at(self, distance: f64) -> DVec3 {
        self.origin + self.direction * distance
    }

    /// Whether the ray passes through a box, given by two opposite corners.
    pub fn passes_through(self, bounds: [DVec3; 2]) -> bool {
        self.enters(bounds).is_some()
    }

    /// How far along the ray it enters a box, which is nowhere ahead if it starts inside.
    pub fn enters(self, [min, max]: [DVec3; 2]) -> Option<f64> {
        let to_min = (min - self.origin) / self.direction;
        let to_max = (max - self.origin) / self.direction;
        let enters = to_min.min(to_max).max_element();
        let leaves = to_min.max(to_max).min_element();
        let enters = enters.max(0.0);
        (leaves >= enters).then_some(enters)
    }

    /// The point on the ray's line closest to `point`.
    pub fn closest_to(self, point: DVec3) -> DVec3 {
        self.at((point - self.origin).dot(self.direction))
    }
}

/// The nearest body under the ray, or the floor (Z = 0) where no body is hit.
pub fn surface_under(ray: Ray, bodies: &[Mesh]) -> Option<DVec3> {
    nearest_body(ray, bodies)
        .map(|(_, distance)| distance)
        .map(|distance| ray.at(distance))
        .or_else(|| plane_under(ray, WorkPlane::XY))
}

/// Where the ray meets a plane, unless it only skims it.
pub fn plane_under(ray: Ray, plane: WorkPlane) -> Option<DVec3> {
    let normal = plane.normal().direction();
    let slope = ray.direction.dot(normal);
    let distance = -ray.origin.dot(normal) / slope;
    (slope.abs() >= MIN_SLOPE && distance > 0.0).then(|| ray.at(distance))
}

/// Which of the bodies is the nearest under the ray.
pub fn body_under(ray: Ray, bodies: &[Mesh]) -> Option<usize> {
    nearest_body(ray, bodies).map(|(body, _)| body)
}

/// Whether nothing comes between the start of the ray and a point on it, give or take `tolerance`.
pub fn is_in_sight(ray: Ray, point: DVec3, bodies: &[Mesh], tolerance: f64) -> bool {
    let reach = (point - ray.origin).dot(ray.direction) - tolerance;
    nearest_body(ray, bodies).is_none_or(|(_, distance)| distance >= reach)
}

fn nearest_body(ray: Ray, bodies: &[Mesh]) -> Option<(usize, f64)> {
    bodies
        .iter()
        .enumerate()
        .filter_map(|(index, body)| Some((index, body.nearest_to(ray)?)))
        .min_by(|(_, a), (_, b)| a.total_cmp(b))
}

/// Möller–Trumbore intersection, hitting triangles from either side.
pub fn distance_to_triangle(ray: Ray, [a, b, c]: [DVec3; 3]) -> Option<f64> {
    let (ab, ac) = (b - a, c - a);
    let p = ray.direction.cross(ac);
    let determinant = ab.dot(p);
    if determinant == 0.0 {
        return None;
    }
    let to_origin = ray.origin - a;
    let u = to_origin.dot(p) / determinant;
    let q = to_origin.cross(ab);
    let v = ray.direction.dot(q) / determinant;
    let distance = ac.dot(q) / determinant;
    (u >= 0.0 && v >= 0.0 && u + v <= 1.0 && distance > 0.0).then_some(distance)
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;

    #[test]
    fn a_ray_passes_through_a_box_only_ahead_of_it() {
        let block = [DVec3::new(-1.0, -1.0, 0.0), DVec3::new(1.0, 1.0, 2.0)];
        for (origin, towards, expected) in [
            ([5.0, 0.0, 1.0], [0.0, 0.0, 1.0], true),
            ([5.0, 0.0, 1.0], [9.0, 0.0, 1.0], false),
            ([5.0, 0.0, 1.0], [0.0, 3.0, 1.0], false),
            ([5.0, 4.0, 7.0], [0.9, 0.9, 1.9], true),
            ([0.0, 0.0, 1.0], [0.0, 1.0, 1.0], true),
            ([1.5, 0.0, 9.0], [1.5, 0.0, 0.0], false),
        ] {
            let origin = DVec3::from(origin);
            let direction = (DVec3::from(towards) - origin).normalize();
            let ray = Ray { origin, direction };
            assert_eq!(
                ray.passes_through(block),
                expected,
                "{origin} to {towards:?}"
            );
        }
    }

    fn cube(min: f32, max: f32) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::splat(min), Vec3::splat(max), Vec3::ONE);
        mesh
    }

    fn ray(origin: [f64; 3], direction: [f64; 3]) -> Ray {
        Ray {
            origin: DVec3::from(origin),
            direction: DVec3::from(direction).normalize(),
        }
    }

    #[track_caller]
    fn assert_hits(ray: Ray, bodies: &[Mesh], expected: [f64; 3]) {
        let hit = surface_under(ray, bodies).expect("the ray should hit something");
        assert!(hit.abs_diff_eq(expected.into(), 1e-9), "{hit}");
    }

    #[test]
    fn nearest_body_wins_regardless_of_order() {
        let down = ray([5.0, 5.0, 100.0], [0.0, 0.0, -1.0]);
        assert_hits(down, &[cube(0.0, 10.0), cube(0.0, 30.0)], [5.0, 5.0, 30.0]);
        assert_hits(down, &[cube(0.0, 30.0), cube(0.0, 10.0)], [5.0, 5.0, 30.0]);
    }

    #[test]
    fn a_point_is_in_sight_unless_a_body_is_nearer() {
        let down = ray([5.0, 5.0, 100.0], [0.0, 0.0, -1.0]);
        let bodies = [cube(0.0, 10.0)];
        for (height, expected) in [(50.0, true), (10.0, true), (9.0, false), (-5.0, false)] {
            let point = DVec3::new(5.0, 5.0, height);
            assert_eq!(is_in_sight(down, point, &bodies, 0.01), expected);
        }
        assert!(is_in_sight(down, DVec3::ZERO, &[], 0.01));
    }

    #[test]
    fn floor_is_hit_beside_a_body_and_from_beneath() {
        let bodies = [cube(0.0, 10.0)];
        assert_hits(
            ray([50.0, 0.0, 50.0], [1.0, 0.0, -1.0]),
            &bodies,
            [100.0, 0.0, 0.0],
        );
        assert_hits(
            ray([50.0, 0.0, -50.0], [0.0, 0.0, 1.0]),
            &bodies,
            [50.0, 0.0, 0.0],
        );
    }

    #[test]
    fn surfaces_behind_the_ray_are_ignored() {
        let up = ray([5.0, 5.0, 40.0], [0.0, 0.0, 1.0]);
        assert!(surface_under(up, &[cube(0.0, 30.0)]).is_none());
    }

    #[test]
    fn floor_near_the_horizon_is_ignored() {
        let grazing = ray([0.0, 0.0, 50.0], [1.0, 0.0, -0.01]);
        assert!(surface_under(grazing, &[]).is_none());
    }
}
