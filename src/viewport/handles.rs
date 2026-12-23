//! The three arrows beside a selected body, one along each axis, to drag it by.

use glam::{DVec2, DVec3};

use super::axes::Axis;
use super::camera::{Camera, millimetres_per_pixel_at_unit_depth};

/// How long an arrow is when seen from the side, and how far from the body it starts, in points.
const LENGTH: f64 = 64.0;
const GAP: f64 = 16.0;
/// An arrow seen so nearly end-on that it looks shorter than this, in points, is left out, as
/// nobody could tell which way to drag it.
const SHORTEST: f64 = 22.0;
/// How near an arrow the pointer must be to take hold of it, in points.
const GRIP: f64 = 9.0;

#[derive(Clone, Copy, Debug)]
pub struct Handle {
    pub axis: Axis,
    /// The middle of the side of the body that it points away from.
    pub base: DVec3,
    /// Its tail and its tip, in pixels.
    pub ends: [DVec2; 2],
}

impl Handle {
    fn distance_to(&self, cursor: DVec2) -> f64 {
        let [tail, tip] = self.ends;
        let along = tip - tail;
        let share = (cursor - tail).dot(along) / along.length_squared();
        cursor.distance(tail + along * share.clamp(0.0, 1.0))
    }
}

/// The arrows for a body with these bounds. `scale` is how many pixels there are to a point.
pub fn handles(
    camera: &Camera,
    viewport: DVec2,
    [min, max]: [DVec3; 2],
    scale: f64,
) -> Vec<Handle> {
    let arrow = |axis: Axis| {
        let mut base = min.midpoint(max);
        base[axis as usize] = max[axis as usize];
        let pixel = camera.sight_to(base).length() * millimetres_per_pixel_at_unit_depth(viewport);
        let at = |points: f64| {
            let point = base + axis.direction() * points * scale * pixel;
            camera.pixel_of(point, viewport)
        };
        let ends = [at(GAP)?, at(GAP + LENGTH)?];
        let is_plain = ends[0].distance(ends[1]) >= SHORTEST * scale;
        is_plain.then_some(Handle { axis, base, ends })
    };
    Axis::ALL.into_iter().filter_map(arrow).collect()
}

/// The arrow that the pointer is on.
pub fn handle_under(handles: &[Handle], cursor: DVec2, scale: f64) -> Option<Handle> {
    let distance = |handle: &Handle| handle.distance_to(cursor);
    handles
        .iter()
        .copied()
        .min_by(|a, b| distance(a).total_cmp(&distance(b)))
        .filter(|nearest| distance(nearest) <= GRIP * scale)
}

#[cfg(test)]
mod tests {
    use super::super::camera::StandardView;
    use super::*;
    use std::time::Duration;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const BOUNDS: [DVec3; 2] = [DVec3::ZERO, DVec3::new(30.0, 20.0, 10.0)];

    fn seen_from(view: StandardView) -> Camera {
        let mut camera = Camera::close_up();
        camera.show(view);
        for _ in 0..60 {
            camera.advance(Duration::from_millis(16));
        }
        camera
    }

    fn axes(camera: &Camera) -> Vec<Axis> {
        let handles = handles(camera, VIEWPORT, BOUNDS, 1.0);
        handles.iter().map(|handle| handle.axis).collect()
    }

    #[test]
    fn arrows_start_beside_the_body_and_point_the_positive_way() {
        let camera = Camera::close_up();
        let handles = handles(&camera, VIEWPORT, BOUNDS, 1.0);
        assert_eq!(handles.len(), 3);
        let bases = handles.iter().map(|handle| handle.base);
        let expected = [
            DVec3::new(30.0, 10.0, 5.0),
            DVec3::new(15.0, 20.0, 5.0),
            DVec3::new(15.0, 10.0, 10.0),
        ];
        assert_eq!(bases.collect::<Vec<_>>(), expected);
        for handle in handles {
            let place = |point| camera.pixel_of(point, VIEWPORT).expect("in front");
            let way = place(handle.base + handle.axis.direction()) - place(handle.base);
            let [tail, tip] = handle.ends;
            assert!((tip - tail).normalize().dot(way.normalize()) > 0.99);
        }
    }

    #[test]
    fn an_arrow_seen_end_on_is_left_out() {
        assert_eq!(axes(&seen_from(StandardView::Top)), [Axis::X, Axis::Y]);
        assert_eq!(axes(&seen_from(StandardView::Front)), [Axis::X, Axis::Z]);
        assert_eq!(axes(&seen_from(StandardView::Right)), [Axis::Y, Axis::Z]);
    }

    #[test]
    fn arrows_are_the_same_length_on_screen_from_near_and_far() {
        for (distance, scale) in [(1.0, 1.0), (30.0, 1.0), (3.0, 2.0)] {
            let mut camera = seen_from(StandardView::Front);
            camera.zoom(BOUNDS[1], distance);
            for handle in handles(&camera, VIEWPORT, BOUNDS, scale) {
                let length = handle.ends[0].distance(handle.ends[1]) / scale;
                assert!((length - LENGTH).abs() < 1.0, "{length} from {distance}");
            }
        }
    }

    #[test]
    fn the_arrow_nearest_the_pointer_is_the_one_to_drag() {
        let handles = handles(&Camera::close_up(), VIEWPORT, BOUNDS, 1.0);
        for handle in &handles {
            let [tail, tip] = handle.ends;
            let aside = (tip - tail).perp().normalize();
            let under = |cursor| handle_under(&handles, cursor, 1.0).map(|found| found.axis);
            let near_tip = tail.lerp(tip, 0.9);
            assert_eq!(under(near_tip + aside * 6.0), Some(handle.axis));
            assert_eq!(under(tip + (tip - tail).normalize() * 12.0), None);
        }
        assert!(handle_under(&[], DVec2::ZERO, 1.0).is_none());
    }
}
