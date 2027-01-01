//! Finds what lies under the cursor by casting a ray through the scene.

use glam::{DVec2, DVec3, DVec4};

use super::axes::WorkPlane;
use super::camera::{Camera, corners_of};
use super::mesh::Mesh;

/// Below this slope a ray meets a plane so far away that using the hit would fling the view, and
/// one point on the plane is hard to tell from the next.
pub const MIN_SLOPE: f64 = 0.05;

/// How far past its sides a triangle still counts as hit, as a share of its size. Without it, rounding
/// lets a ray slip through between two that share a side.
const SEAM: f64 = 1e-9;

/// How far something may be in front of an edge, as a share of its distance, without hiding it.
const TOUCHING: f64 = 1e-3;

/// Something to select on a body. Faces and edges go by their numbers in its mesh.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Part {
    Whole,
    Face(u32),
    /// The faces from one number to just before another.
    Faces {
        from: u32,
        to: u32,
    },
    Edge(u32),
}

/// A half-line in world space with a unit-length direction.
#[derive(Clone, Copy, Debug)]
pub struct Ray {
    pub origin: DVec3,
    pub direction: DVec3,
}

impl Ray {
    pub fn at(self, distance: f64) -> DVec3 {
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

/// Whether a point is inside the window with nothing in front of it.
pub fn is_seen(camera: &Camera, viewport: DVec2, point: DVec3, bodies: &[Mesh]) -> bool {
    camera.pixel_of(point, viewport).is_some_and(|pixel| {
        let is_inside = pixel.cmpge(DVec2::ZERO).all() && pixel.cmple(viewport).all();
        let tolerance = point.distance(camera.eye()) * TOUCHING;
        is_inside && is_in_sight(camera.ray(pixel, viewport), point, bodies, tolerance)
    })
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

/// A pointer in the window, all in pixels.
#[derive(Clone, Copy, Debug)]
pub struct Aim {
    pub viewport: DVec2,
    pub cursor: DVec2,
    /// How near an edge counts as being on it.
    pub reach: f64,
}

/// The edge that the pointer is near, or else the face under it, and the place of its body.
pub fn part_under(camera: &Camera, aim: Aim, bodies: &[Mesh]) -> Option<(usize, Part)> {
    edge_near(camera, aim, bodies)
        .map(|(body, edge)| (body, Part::Edge(edge)))
        .or_else(|| {
            let ray = camera.ray(aim.cursor, aim.viewport);
            let faces = bodies.iter().enumerate();
            faces
                .filter_map(|(index, body)| Some((index, body.face_under(ray)?)))
                .min_by(|(_, (a, _)), (_, (b, _))| a.total_cmp(b))
                .map(|(index, (_, face))| (index, Part::Face(face)))
        })
}

/// The nearest edge in sight that the pointer is near, on any body.
pub fn edge_near(camera: &Camera, aim: Aim, bodies: &[Mesh]) -> Option<(usize, u32)> {
    let projection = camera.clip_from_world(aim.viewport);
    let nearby = bodies.iter().enumerate().filter(|(_, body)| {
        body.bounds()
            .is_none_or(|bounds| aim.is_near(camera, bounds))
    });
    let mut spots: Vec<_> = nearby
        .flat_map(|(index, body)| {
            body.pieces().filter_map(move |(edge, ends)| {
                let ends = ends.map(|end| projection * end.extend(1.0));
                let spot = aim.nearest_on(ends)?;
                Some((spot, (index, edge)))
            })
        })
        .collect();
    // Edges that look to be in the same place, one behind another, go by which is in front.
    spots.sort_by(|(a, _), (b, _)| {
        let steps = |spot: &Spot| (2.0 * spot.offset).round();
        let depth_first = || b.depth.total_cmp(&a.depth);
        steps(a).total_cmp(&steps(b)).then_with(depth_first)
    });
    let world_from_clip = projection.inverse();
    let is_seen = |spot: &Spot| {
        let ray = camera.ray(spot.pixel, aim.viewport);
        let point = world_from_clip.project_point3(spot.ndc(aim.viewport));
        is_in_sight(ray, point, bodies, point.distance(camera.eye()) * TOUCHING)
    };
    spots
        .into_iter()
        .find(|(spot, _)| is_seen(spot))
        .map(|(_, edge)| edge)
}

/// The part of an edge that is nearest to the pointer on screen.
#[derive(Clone, Copy, Debug)]
struct Spot {
    pixel: DVec2,
    /// As in clip space, where nearer is greater.
    depth: f64,
    /// How far from the pointer, in pixels.
    offset: f64,
}

impl Spot {
    fn ndc(&self, viewport: DVec2) -> DVec3 {
        let [x, y] = (self.pixel / viewport * 2.0 - 1.0).to_array();
        DVec3::new(x, -y, self.depth)
    }
}

impl Aim {
    /// Whether the pointer is over a box, given by two opposite corners, or nearly so.
    fn is_near(&self, camera: &Camera, bounds: [DVec3; 2]) -> bool {
        let corners: Option<Vec<_>> = corners_of(bounds)
            .map(|corner| camera.pixel_of(corner, self.viewport))
            .collect();
        // Partly behind the camera, it could be anywhere.
        corners.is_none_or(|corners| {
            let min = corners.iter().copied().reduce(DVec2::min);
            let max = corners.iter().copied().reduce(DVec2::max);
            min.zip(max).is_some_and(|(min, max)| {
                let nearest = self.cursor.clamp(min, max);
                nearest.distance(self.cursor) <= self.reach
            })
        })
    }

    /// Whether the pointer is within reach of a line, in sight or not.
    pub fn is_by(&self, camera: &Camera, ends: [DVec3; 2]) -> bool {
        let projection = camera.clip_from_world(self.viewport);
        let ends = ends.map(|end| projection * end.extend(1.0));
        self.nearest_on(ends).is_some()
    }

    /// The nearest point within reach of a line in clip space.
    fn nearest_on(&self, [from, to]: [DVec4; 2]) -> Option<Spot> {
        let ends = span_in_front(from, to)?.map(|share| from.lerp(to, share));
        // Straight lines stay straight on screen, and depth changes evenly along them.
        let [from, to] = ends.map(|end| {
            let ndc = end.truncate() / end.w;
            let pixel = DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * self.viewport;
            pixel.extend(ndc.z)
        });
        let along = (to - from).truncate();
        let share = (self.cursor - from.truncate()).dot(along)
            / along.length_squared().max(f64::MIN_POSITIVE);
        let nearest = from.lerp(to, share.clamp(0.0, 1.0));
        let pixel = nearest.truncate();
        let offset = pixel.distance(self.cursor);
        (offset <= self.reach).then_some(Spot {
            pixel,
            depth: nearest.z,
            offset,
        })
    }
}

/// The part of a line in clip space, from 0 to 1, that lies beyond the near plane. Behind the
/// camera nothing has a place on screen.
pub fn span_in_front(start: DVec4, end: DVec4) -> Option<[f64; 2]> {
    let depth = |point: DVec4| point.w - point.z;
    let (from, to) = (depth(start), depth(end));
    let crossing = from / (from - to);
    match (from >= 0.0, to >= 0.0) {
        (true, true) => Some([0.0, 1.0]),
        (true, false) => Some([0.0, crossing]),
        (false, true) => Some([crossing, 1.0]),
        (false, false) => None,
    }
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
    (u.min(v) >= -SEAM && u + v <= 1.0 + SEAM && distance > 0.0).then_some(distance)
}

#[cfg(test)]
mod tests {
    use std::slice;
    use std::time::Duration;

    use glam::Vec3;

    use super::super::camera::StandardView;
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

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const REACH: f64 = 6.0;

    fn aim(cursor: DVec2) -> Aim {
        Aim {
            viewport: VIEWPORT,
            cursor,
            reach: REACH,
        }
    }

    fn block(min: [f32; 3], max: [f32; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(min.into(), max.into(), Vec3::ONE);
        mesh.sort_triangles();
        mesh.outlined()
    }

    fn blocks() -> [Mesh; 2] {
        [
            block([0.0; 3], [20.0; 3]),
            block([-60.0, 10.0, 0.0], [-35.0, 60.0, 30.0]),
        ]
    }

    fn views() -> Vec<Camera> {
        let middle = DVec3::new(-5.0, 20.0, 10.0);
        let eyes = [
            [90.0, -110.0, 80.0],
            [-90.0, -80.0, 90.0],
            [60.0, 150.0, -70.0],
        ];
        let mut views = Vec::from(eyes.map(|eye| Camera::looking_at(middle, eye.into())));
        let mut above = Camera::looking_at(middle, eyes[0].into());
        above.show(StandardView::Top);
        above.advance(Duration::from_secs(5));
        views.push(above);
        views
    }

    #[test]
    fn pointing_near_an_edge_in_sight_finds_it_from_either_side() {
        let bodies = blocks();
        for camera in views() {
            let mut found = 0;
            for (body, mesh) in bodies.iter().enumerate() {
                for (edge, line) in (0..).zip(&mesh.edges) {
                    let middle = line.ends[0].lerp(line.ends[1], 0.4);
                    let [from, to] = line
                        .ends
                        .map(|end| camera.pixel_of(end, VIEWPORT).expect("in front"));
                    let sight = camera.sight_to(middle);
                    let faces_us = line.faces.iter().any(|face| face.dot(sight) < -1e-6);
                    let pixel = camera.pixel_of(middle, VIEWPORT).expect("in front");
                    let clear = middle + (line.faces[0] + line.faces[1]) * 0.01;
                    let clear_ray = camera.ray(camera.pixel_of(clear, VIEWPORT).unwrap(), VIEWPORT);
                    if !faces_us || !is_in_sight(clear_ray, clear, &bodies, 0.0) {
                        continue;
                    }
                    found += 1;
                    let square = (to - from).normalize().perp();
                    for side in [-4.0, 0.0, 4.0] {
                        let cursor = pixel + square * side;
                        let part = part_under(&camera, aim(cursor), &bodies);
                        assert_eq!(
                            part,
                            Some((body, Part::Edge(edge))),
                            "{line:?} {side} from {}",
                            camera.eye()
                        );
                    }
                    for side in [-9.0, 9.0] {
                        let cursor = pixel + square * side;
                        let near = edge_near(&camera, aim(cursor), &bodies);
                        assert_ne!(near, Some((body, edge)), "{line:?} {side}");
                    }
                }
            }
            assert!(found >= 8, "only {found}");
        }
    }

    #[test]
    fn an_edge_behind_another_body_is_not_found() {
        let wall = block([-50.0, -20.0, -50.0], [70.0, -18.0, 70.0]);
        let camera = Camera::looking_at(DVec3::splat(10.0), DVec3::new(20.0, -90.0, 40.0));
        let behind = DVec3::new(8.0, 0.0, 20.0);
        let cursor = camera.pixel_of(behind, VIEWPORT).expect("in front");
        let [block, _] = blocks();
        let part = |bodies: &[Mesh]| part_under(&camera, aim(cursor), bodies);
        assert_eq!(part(slice::from_ref(&block)), Some((0, Part::Edge(1))));
        assert_eq!(part(&[block, wall]), Some((1, Part::Face(3))));
    }

    #[test]
    fn away_from_every_edge_the_face_under_the_pointer_is_found() {
        let bodies = blocks();
        for camera in views() {
            // A box's faces look along X, Y and Z in turn, first up and then down each.
            let faces = [
                (0, DVec3::new(20.0, 10.0, 10.0), DVec3::X),
                (3, DVec3::new(10.0, 0.0, 10.0), DVec3::NEG_Y),
                (4, DVec3::new(10.0, 10.0, 20.0), DVec3::Z),
                (5, DVec3::new(10.0, 10.0, 0.0), DVec3::NEG_Z),
            ];
            for (face, middle, normal) in faces {
                let cursor = camera.pixel_of(middle, VIEWPORT).expect("in front");
                let expected = Some((0, Part::Face(face)));
                let part = part_under(&camera, aim(cursor), &bodies);
                let is_seen = camera.sight_to(middle).normalize().dot(normal) < -0.05;
                assert_eq!(
                    part == expected,
                    is_seen,
                    "{face}: {part:?} from {}",
                    camera.eye()
                );
            }
        }
        let sky = aim(DVec2::new(5.0, 5.0));
        assert_eq!(part_under(&views()[0], sky, &bodies), None);
    }

    #[test]
    fn an_edge_that_runs_past_the_camera_can_still_be_found() {
        // Standing on a long beam, whose near end is behind.
        let beam = [block([-5.0, -500.0, -10.0], [5.0, 500.0, 0.0])];
        let camera = Camera::looking_at(DVec3::new(0.0, 60.0, 0.0), DVec3::new(0.0, 0.0, 30.0));
        let ahead = DVec3::new(5.0, 50.0, 0.0);
        let cursor = camera.pixel_of(ahead, VIEWPORT).expect("in front");
        let Some((0, edge)) = edge_near(&camera, aim(cursor + DVec2::X), &beam) else {
            panic!("nothing found");
        };
        let ends = beam[0].edges[edge as usize].ends;
        assert!(ends.iter().all(|end| end.x == 5.0 && end.z == 0.0));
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
