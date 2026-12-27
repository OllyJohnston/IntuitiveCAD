//! Round bodies and holes: exactly where they are, and which lines to measure them along.

use glam::DVec3;

use super::box_edges::Edge;
use super::camera::Camera;
use super::picking::Ray;

/// How many times to improve on where the side of a round body seems to end.
const SILHOUETTE_STEPS: usize = 24;
/// How far past where the side ends, in radians, counts as just out of sight.
const PAST_SILHOUETTE: f64 = 1e-6;
/// The sine of the angle below which two directions are one, and how far apart in millimetres two radii
/// of the same hole can be.
const SAME_WAY: f64 = 1e-6;
const SAME_WIDTH: f64 = 1e-6;

/// A round side that goes all the way round, between two whole rims.
#[derive(Clone, Copy, Debug)]
pub struct Round {
    /// The middle of each rim.
    pub ends: [DVec3; 2],
    pub radius: f64,
    /// Whether it is a hole, with the body around it.
    pub is_hole: bool,
}

/// Where a ray goes into a round hole.
#[derive(Clone, Copy, Debug)]
pub struct Entered {
    /// How far along the ray that is.
    pub distance: f64,
    /// A point on the side of the hole nearby, and which way that looks.
    pub side: DVec3,
    pub look: DVec3,
}

impl Round {
    /// Where a ray goes in at either end, if this is a hole and it does.
    pub fn entered_by(&self, ray: Ray) -> Option<Entered> {
        let axis = self.axis();
        let slant = ray.direction.dot(axis);
        let end = if slant > 0.0 {
            self.ends[0]
        } else {
            self.ends[1]
        };
        let distance = (end - ray.origin).dot(axis) / slant;
        let off = ray.origin + ray.direction * distance - end;
        let is_in = self.is_hole && distance > 0.0 && off.length() < self.radius;
        is_in.then(|| {
            let out = off.try_normalize();
            let out = out.unwrap_or_else(|| axis.any_orthonormal_vector());
            Entered {
                distance,
                side: self.ends[0].midpoint(self.ends[1]) + out * self.radius,
                look: -out,
            }
        })
    }

    /// Whether another one is as wide and goes the same way.
    pub fn is_like(&self, other: &Self) -> bool {
        let is_parallel = self.axis().cross(other.axis()).length() < SAME_WAY;
        is_parallel && (self.radius - other.radius).abs() < SAME_WIDTH
    }

    /// Of unit length, from the first end to the second.
    pub fn axis(&self) -> DVec3 {
        (self.ends[1] - self.ends[0]).normalize()
    }

    /// The box around both rims.
    pub fn bounds(&self) -> [DVec3; 2] {
        let axis = self.axis();
        let reach = (DVec3::ONE - axis * axis).max(DVec3::ZERO).map(f64::sqrt) * self.radius;
        let [from, to] = self.ends;
        [from.min(to) - reach, from.max(to) + reach]
    }

    /// The lowest point of each rim, unless they are level all the way round.
    pub fn lowest(&self) -> Option<[DVec3; 2]> {
        let down = DVec3::NEG_Z.reject_from_normalized(self.axis());
        let down = down.try_normalize()? * self.radius;
        Some(self.ends.map(|end| end + down))
    }

    /// Where to show how wide it is: across each end that can be seen, or else in front of both.
    pub fn widths(&self, camera: &Camera) -> Vec<Edge> {
        let axis = self.axis();
        let ends = [(self.ends[0], -axis), (self.ends[1], axis)];
        let across = |middle: DVec3| {
            let across = axis.cross(camera.sight_to(middle)).try_normalize();
            across.unwrap_or_else(|| axis.any_orthonormal_vector()) * self.radius
        };
        let seen: Vec<_> = ends
            .into_iter()
            .filter(|(middle, outwards)| camera.sight_to(*middle).dot(*outwards) < 0.0)
            .map(|(middle, outwards)| Edge {
                ends: [middle - across(middle), middle + across(middle)],
                faces: [outwards; 2],
            })
            .collect();
        if !seen.is_empty() || self.is_hole {
            return seen;
        }
        let in_front = |(middle, outwards)| {
            let sight = camera.sight_to(middle).reject_from_normalized(axis);
            let front = -sight.try_normalize()?;
            let nearest = middle + front * self.radius;
            Some(Edge {
                ends: [nearest - across(middle), nearest + across(middle)],
                faces: [outwards, front],
            })
        };
        ends.into_iter().filter_map(in_front).collect()
    }

    /// Where to show how long it is: down both sides, just where they pass out of sight.
    pub fn lengths(&self, camera: &Camera) -> Vec<Edge> {
        if self.is_hole {
            return Vec::new();
        }
        let axis = self.axis();
        let middle = self.ends[0].midpoint(self.ends[1]);
        let side = |sign: f64| {
            let sideways = |at: DVec3| (axis.cross(camera.sight_to(at)) * sign).try_normalize();
            let mut outwards = sideways(middle)?;
            for _ in 0..SILHOUETTE_STEPS {
                outwards = sideways(middle + outwards * self.radius)?;
            }
            let on_side = middle + outwards * self.radius;
            let sight = camera.sight_to(on_side).reject_from_normalized(axis);
            let sight = sight.try_normalize()?;
            // Seen from inside, or from too near for the sides to have settled.
            if sight.dot(outwards).abs() > PAST_SILHOUETTE {
                return None;
            }
            Some(Edge {
                ends: self.ends.map(|end| end + outwards * self.radius),
                faces: [
                    (outwards + sight * 2.0 * PAST_SILHOUETTE).normalize(),
                    -sight,
                ],
            })
        };
        [-1.0, 1.0].into_iter().filter_map(side).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROD: Round = Round {
        ends: [DVec3::new(10.0, 20.0, 5.0), DVec3::new(10.0, 20.0, 35.0)],
        radius: 8.0,
        is_hole: false,
    };
    const LYING: Round = Round {
        ends: [DVec3::new(-10.0, 0.0, 8.0), DVec3::new(30.0, 0.0, 8.0)],
        ..ROD
    };

    fn from(eye: [f64; 3]) -> Camera {
        Camera::looking_at(DVec3::new(10.0, 20.0, 20.0), eye.into())
    }

    #[test]
    fn bounds_and_lowest_points_are_exact() {
        let [min, max] = ROD.bounds();
        assert_eq!(min, DVec3::new(2.0, 12.0, 5.0));
        assert_eq!(max, DVec3::new(18.0, 28.0, 35.0));
        assert_eq!(ROD.lowest(), None);
        let [min, max] = LYING.bounds();
        assert_eq!(min, DVec3::new(-10.0, -8.0, 0.0));
        assert_eq!(max, DVec3::new(30.0, 8.0, 16.0));
        let lowest = [DVec3::new(-10.0, 0.0, 0.0), DVec3::new(30.0, 0.0, 0.0)];
        assert_eq!(LYING.lowest(), Some(lowest));
    }

    #[test]
    fn the_width_goes_across_the_end_in_sight_square_to_the_view() {
        for (eye, height) in [([90.0, -60.0, 90.0], 35.0), ([90.0, -60.0, -50.0], 5.0)] {
            let camera = from(eye);
            let widths = ROD.widths(&camera);
            assert_eq!(widths.len(), 1);
            let [from, to] = widths[0].ends;
            assert!((from.distance(to) - 16.0).abs() < 1e-9);
            assert!(
                from.midpoint(to)
                    .abs_diff_eq(DVec3::new(10.0, 20.0, height), 1e-9)
            );
            let sight = camera.sight_to(from.midpoint(to));
            assert!((to - from).dot(sight).abs() < 1e-6);
        }
    }

    #[test]
    fn with_neither_end_in_sight_the_width_is_in_front_of_both() {
        let camera = from([10.0, -100.0, 20.0]);
        let widths = ROD.widths(&camera);
        assert_eq!(widths.len(), 2);
        for width in widths {
            assert!((width.length() - 16.0).abs() < 1e-9);
            assert!(width.ends.iter().all(|end| (end.y - 12.0).abs() < 1e-9));
        }
        let hole = Round {
            is_hole: true,
            ..ROD
        };
        assert!(hole.widths(&camera).is_empty());
        assert!(hole.lengths(&camera).is_empty());
    }

    #[test]
    fn lengths_run_down_the_very_sides_of_the_picture() {
        for eye in [[90.0, -60.0, 90.0], [40.0, 0.0, 20.0], [10.0, -400.0, 25.0]] {
            let camera = from(eye);
            let lengths = ROD.lengths(&camera);
            assert_eq!(lengths.len(), 2, "from {eye:?}");
            for edge in lengths {
                assert!((edge.length() - 30.0).abs() < 1e-9);
                let outwards = (edge.ends[0] - ROD.ends[0]) / ROD.radius;
                assert!((outwards.length() - 1.0).abs() < 1e-9);
                let sight = camera
                    .sight_to(edge.ends[0].midpoint(edge.ends[1]))
                    .normalize();
                assert!(sight.dot(outwards).abs() < 1e-6, "from {eye:?}");
                let hidden = edge.faces.iter().filter(|face| sight.dot(**face) > 0.0);
                assert_eq!(hidden.count(), 1);
            }
        }
    }

    #[test]
    fn seen_from_inside_there_are_no_sides() {
        assert!(ROD.lengths(&from([12.0, 20.0, 21.0])).is_empty());
    }
}
