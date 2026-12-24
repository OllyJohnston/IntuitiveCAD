//! The rings to turn a selected body by, one around each axis, and the pivot in the middle of them.

use std::f64::consts::TAU;

use glam::{DVec2, DVec3};

use super::axes::Axis;
use super::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use super::mesh::Mesh;
use super::picking::is_seen;

/// How many straight pieces make up a ring.
const PIECES: u32 = 96;
/// How far around a body the rings are, as a share of how far it reaches.
const ROOM: f64 = 1.12;
/// The smallest a ring looks, in points, and the largest, as a share of the window.
const LEAST_RADIUS: f64 = 48.0;
const MOST_RADIUS: f64 = 0.4;
/// A ring seen so nearly edge-on that the cosine of the angle is less is left out, as nobody could
/// tell which way to drag it.
const EDGE_ON: f64 = 0.12;
/// How far behind the pivot still counts as level with it, as a share of the radius. A ring seen from
/// straight above has no far side.
const LEVEL: f64 = 0.02;
/// How near a ring or the pivot the pointer must be to take hold of it, in points.
const GRIP: f64 = 9.0;

/// A short straight piece of a ring that can be seen.
#[derive(Clone, Copy, Debug)]
pub struct Piece {
    /// In pixels.
    pub ends: [DVec2; 2],
    pub middle: DVec3,
    /// Whether it is on the far side of the pivot.
    pub is_far: bool,
}

impl Piece {
    fn distance_to(&self, cursor: DVec2) -> f64 {
        let along = self.ends[1] - self.ends[0];
        let share = (cursor - self.ends[0]).dot(along) / along.length_squared();
        cursor.distance(self.ends[0] + along * share.clamp(0.0, 1.0))
    }
}

#[derive(Clone, Debug)]
pub struct Ring {
    pub axis: Axis,
    pub pieces: Vec<Piece>,
}

#[derive(Clone, Debug)]
pub struct Rings {
    pub pivot: DVec3,
    /// Where that is, in pixels.
    pub at: DVec2,
    /// In millimetres.
    pub radius: f64,
    pub rings: Vec<Ring>,
}

/// Something to take hold of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hold {
    Pivot,
    /// A ring, near a point on it.
    Ring(Axis, DVec3),
}

impl Rings {
    /// The rings around `pivot` for a body that reaches as far as `reach` from its middle, except
    /// where `bodies` are in front. `scale` is how many pixels there are to a point.
    pub fn new(
        camera: &Camera,
        viewport: DVec2,
        pivot: DVec3,
        reach: f64,
        bodies: &[Mesh],
        scale: f64,
    ) -> Option<Self> {
        let at = camera.pixel_of(pivot, viewport)?;
        let sight = camera.sight_to(pivot);
        let pixel = sight.length() * millimetres_per_pixel_at_unit_depth(viewport);
        let least = LEAST_RADIUS * scale;
        let most = (viewport.min_element() * MOST_RADIUS).max(least);
        let radius = (reach * ROOM).clamp(least * pixel, most * pixel);
        let sight = sight.normalize();
        let is_plain = |axis: &Axis| axis.direction().dot(sight).abs() >= EDGE_ON;
        let ring = |axis| {
            let [u, v] = across(axis);
            let point = |step: u32| pivot + around([u, v], step) * radius;
            let piece = |step: u32| {
                let [from, to] = [point(step), point(step + 1)];
                let middle = from.midpoint(to);
                let ends = [from, to].map(|end| camera.pixel_of(end, viewport));
                let [Some(from), Some(to)] = ends else {
                    return None;
                };
                is_seen(camera, viewport, middle, bodies).then_some(Piece {
                    ends: [from, to],
                    middle,
                    is_far: (middle - pivot).dot(sight) > LEVEL * radius,
                })
            };
            Ring {
                axis,
                pieces: (0..PIECES).filter_map(piece).collect(),
            }
        };
        Some(Self {
            pivot,
            at,
            radius,
            rings: Axis::ALL.into_iter().filter(is_plain).map(ring).collect(),
        })
    }

    /// What the pointer is on. The pivot is in front of the rings, and their near sides of their far
    /// ones.
    pub fn under(&self, cursor: DVec2, scale: f64) -> Option<Hold> {
        if self.at.distance(cursor) <= GRIP * scale {
            return Some(Hold::Pivot);
        }
        let pieces = self.rings.iter();
        let pieces = pieces.flat_map(|ring| ring.pieces.iter().map(|piece| (ring.axis, piece)));
        let near = pieces
            .map(|(axis, piece)| (piece.distance_to(cursor), axis, piece))
            .filter(|(distance, ..)| *distance <= GRIP * scale);
        let nearest = near.min_by(|(a, _, one), (b, _, other)| {
            one.is_far.cmp(&other.is_far).then(a.total_cmp(b))
        });
        nearest.map(|(_, axis, piece)| Hold::Ring(axis, piece.middle))
    }
}

/// Two directions at right angles to an axis and to each other, anticlockwise about it.
fn across(axis: Axis) -> [DVec3; 2] {
    let u = axis.direction().any_orthonormal_vector();
    [u, axis.direction().cross(u)]
}

fn around([u, v]: [DVec3; 2], step: u32) -> DVec3 {
    let (sin, cos) = (f64::from(step) / f64::from(PIECES) * TAU).sin_cos();
    u * cos + v * sin
}

/// How far a body reaches from a point.
pub fn reach_of(mesh: &Mesh, from: DVec3) -> f64 {
    let vertices = mesh.vertices.iter();
    let furthest = vertices.map(|vertex| vertex.position.as_dvec3().distance_squared(from));
    furthest.fold(0.0, f64::max).sqrt()
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use glam::Vec3;

    use super::super::camera::StandardView;
    use super::*;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const MIDDLE: DVec3 = DVec3::new(15.0, 10.0, 5.0);

    fn block() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.0), Vec3::ONE);
        mesh
    }

    fn rings_at(camera: &Camera, pivot: DVec3, bodies: &[Mesh], scale: f64) -> Rings {
        let reach = reach_of(&block(), MIDDLE);
        Rings::new(camera, VIEWPORT, pivot, reach, bodies, scale).expect("in front")
    }

    fn seen_from(view: StandardView) -> Camera {
        let mut camera = Camera::close_up();
        camera.show(view);
        for _ in 0..60 {
            camera.advance(Duration::from_millis(16));
        }
        camera
    }

    #[test]
    fn rings_go_all_the_way_round_the_body_wherever_the_pivot_is() {
        for pivot in [MIDDLE, DVec3::ZERO] {
            let rings = rings_at(&Camera::close_up(), pivot, &[], 1.0);
            assert_eq!(rings.rings.len(), 3);
            let half_diagonal = MIDDLE.length();
            assert!((rings.radius - half_diagonal * ROOM).abs() < 1e-6);
            for ring in &rings.rings {
                assert_eq!(ring.pieces.len(), PIECES as usize);
                for piece in &ring.pieces {
                    let arm = piece.middle - pivot;
                    assert!(arm.dot(ring.axis.direction()).abs() < 1e-9);
                    assert!((arm.length() / rings.radius - 1.0).abs() < 1e-3);
                }
            }
        }
    }

    #[test]
    fn a_ring_seen_edge_on_is_left_out() {
        for (view, axis) in [
            (StandardView::Top, Axis::Z),
            (StandardView::Front, Axis::Y),
            (StandardView::Right, Axis::X),
        ] {
            let rings = rings_at(&seen_from(view), MIDDLE, &[], 1.0);
            let axes: Vec<_> = rings.rings.iter().map(|ring| ring.axis).collect();
            assert_eq!(axes, [axis]);
            let is_level = |piece: &Piece| !piece.is_far;
            assert!(rings.rings[0].pieces.iter().all(is_level), "{axis:?}");
        }
    }

    #[test]
    fn rings_are_never_too_small_to_hold_or_too_big_to_see() {
        for (distance, scale, expected) in [
            (0.05, 1.0, 320.0),
            (40.0, 1.0, LEAST_RADIUS),
            (40.0, 2.0, 2.0 * LEAST_RADIUS),
        ] {
            let mut camera = seen_from(StandardView::Top);
            camera.zoom(MIDDLE, distance);
            let rings = rings_at(&camera, MIDDLE, &[], scale);
            for piece in &rings.rings[0].pieces {
                let looks = piece.ends[0].distance(rings.at);
                assert!((looks - expected).abs() < 1.0, "{looks} from {distance}");
            }
        }
    }

    #[test]
    fn a_ring_can_be_held_wherever_it_shows() {
        let bodies = [block()];
        let camera = Camera::close_up();
        let rings = rings_at(&camera, MIDDLE, &bodies, 1.0);
        for ring in &rings.rings {
            let shown = ring.pieces.len();
            assert!((40..96).contains(&shown), "the body hides some of {shown}");
            for piece in &ring.pieces {
                let near = |hold| matches!(hold, Some(Hold::Ring(..)));
                assert!(near(rings.under(piece.ends[0], 1.0)));
                assert!(is_seen(&camera, VIEWPORT, piece.middle, &bodies));
            }
            // Where no other ring is near.
            let is_alone = |piece: &&Piece| {
                let others = rings.rings.iter().filter(|other| other.axis != ring.axis);
                let mut others = others.flat_map(|other| &other.pieces);
                others.all(|other| other.distance_to(piece.ends[0]) > 2.0 * GRIP)
            };
            let alone: Vec<_> = ring.pieces.iter().filter(is_alone).collect();
            assert!(!alone.is_empty());
            for piece in alone {
                let Some(Hold::Ring(axis, near)) = rings.under(piece.ends[0], 1.0) else {
                    panic!("nothing there");
                };
                assert_eq!(axis, ring.axis);
                assert!(near.distance(piece.middle) < rings.radius * 0.2);
            }
        }
        assert_eq!(rings.under(DVec2::new(5.0, 5.0), 1.0), None);
    }

    #[test]
    fn the_pivot_is_in_front_of_the_rings() {
        let rings = rings_at(&Camera::close_up(), MIDDLE, &[block()], 1.0);
        for (away, scale, expected) in [
            (0.0, 1.0, Some(Hold::Pivot)),
            (8.0, 1.0, Some(Hold::Pivot)),
            (12.0, 1.0, None),
            (16.0, 2.0, Some(Hold::Pivot)),
        ] {
            assert_eq!(rings.under(rings.at + DVec2::X * away, scale), expected);
        }
    }

    #[test]
    fn there_are_no_rings_behind_the_camera() {
        let camera = Camera::close_up();
        let behind = camera.eye() - camera.sight_to(MIDDLE);
        assert!(Rings::new(&camera, VIEWPORT, behind, 10.0, &[], 1.0).is_none());
    }
}
