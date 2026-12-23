//! Works out which one body, if any, is being looked at close up.

use glam::{DVec2, DVec3};

use super::box_edges::edges_of;
use super::camera::Camera;

/// How much of the window's height a body must fill, one way or the other, to be close up.
const CLOSE_UP: f64 = 0.3;

/// The body that details should be shown for, out of `bodies` given by their enclosing boxes.
///
/// While a body is `pointed_at` it is that one or none. Otherwise the `current` choice is kept for
/// as long as it is close up, and after that the one `straight_ahead` is taken.
pub fn body_in_focus(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[[DVec3; 2]],
    pointed_at: Option<usize>,
    current: Option<usize>,
    straight_ahead: Option<usize>,
) -> Option<usize> {
    let is_close = |index: &usize| {
        bodies
            .get(*index)
            .and_then(|bounds| visible_extent(camera, viewport, *bounds))
            .is_some_and(|extent| extent.max_element() >= CLOSE_UP * viewport.y)
    };
    if pointed_at.is_some() {
        return pointed_at.filter(is_close);
    }
    current
        .filter(is_close)
        .or_else(|| straight_ahead.filter(is_close))
}

/// How wide and high the part of the window that the visible edges of a box span is, in pixels.
fn visible_extent(camera: &Camera, viewport: DVec2, bounds: [DVec3; 2]) -> Option<DVec2> {
    edges_of(bounds)
        .filter_map(|edge| {
            let span = camera.visible_span(edge.ends, viewport)?;
            Some(span.map(|share| edge.ends[0].lerp(edge.ends[1], share)))
        })
        .flatten()
        .filter_map(|point| camera.pixel_of(point, viewport))
        .map(|pixel| [pixel, pixel])
        .reduce(|[min, max], [pixel, _]| [min.min(pixel), max.max(pixel)])
        .map(|[min, max]| max - min)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::axes::WorkPlane;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::test_scene;
    use crate::workspace::Workspace;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    fn scene() -> Vec<[DVec3; 2]> {
        let bodies = test_scene::bodies();
        let contacts = bodies.iter().filter_map(FloorContact::of);
        contacts.map(|contact| contact.bounds).collect()
    }

    fn opening_view() -> Camera {
        let [min, max] = Workspace::default().sheet(WorkPlane::XY);
        Camera::framing(min, max)
    }

    /// The opening view after scrolling in on a body, which stays off to one side.
    fn zoomed_in_on(body: [DVec3; 2], notches: i32) -> Camera {
        let mut camera = opening_view();
        let middle = (body[0] + body[1]) / 2.0;
        camera.focus_on(middle);
        camera.zoom(middle, 0.85_f64.powi(notches));
        camera
    }

    #[test]
    fn nothing_is_in_focus_from_afar_even_when_pointed_at() {
        let bodies = scene();
        for camera in [opening_view(), zoomed_in_on(bodies[2], -5)] {
            for pointed_at in [None, Some(0), Some(1), Some(2), Some(3)] {
                let focus = body_in_focus(
                    &camera, VIEWPORT, &bodies, pointed_at, pointed_at, pointed_at,
                );
                assert_eq!(focus, None, "pointing at {pointed_at:?}");
            }
        }
    }

    #[test]
    fn zooming_in_on_a_body_brings_it_into_focus() {
        let bodies = scene();
        for (index, body) in bodies.iter().enumerate() {
            let camera = zoomed_in_on(*body, 10);
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(index), None, None);
            assert_eq!(focus, Some(index));
        }
    }

    /// Two like blocks side by side, both close up, with the first nearer the middle.
    fn neighbours() -> (Camera, [[DVec3; 2]; 3]) {
        let block = |x: f64, size: f64| {
            let corner = DVec3::new(x, 0.0, 0.0);
            [corner, corner + DVec3::splat(size)]
        };
        let camera =
            Camera::looking_at(DVec3::new(15.0, 10.0, 10.0), DVec3::new(15.0, -50.0, 40.0));
        (
            camera,
            [block(0.0, 20.0), block(25.0, 20.0), block(-8.0, 2.0)],
        )
    }

    #[test]
    fn of_two_close_bodies_the_one_pointed_at_wins() {
        let (camera, bodies) = neighbours();
        for current in [None, Some(0), Some(1)] {
            for pointed_at in [0, 1] {
                let focus = body_in_focus(
                    &camera,
                    VIEWPORT,
                    &bodies,
                    Some(pointed_at),
                    current,
                    Some(0),
                );
                assert_eq!(focus, Some(pointed_at));
            }
        }
    }

    #[test]
    fn pointing_at_no_body_keeps_the_choice_or_takes_the_one_straight_ahead() {
        let (camera, bodies) = neighbours();
        for (current, ahead, expected) in [
            (Some(1), Some(0), Some(1)),
            (Some(0), None, Some(0)),
            (None, Some(1), Some(1)),
            (Some(2), Some(0), Some(0)),
            (None, Some(2), None),
            (None, None, None),
        ] {
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, None, current, ahead);
            assert_eq!(focus, expected, "after {current:?}, facing {ahead:?}");
        }
    }

    #[test]
    fn pointing_at_a_body_too_small_to_see_well_never_picks_another() {
        let (camera, bodies) = neighbours();
        for current in [None, Some(0), Some(1), Some(2)] {
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(2), current, Some(0));
            assert_eq!(focus, None, "after {current:?}");
        }
    }

    #[test]
    fn a_body_reaching_behind_the_camera_is_still_in_focus() {
        let long = [DVec3::new(-5.0, -500.0, 0.0), DVec3::new(5.0, 100.0, 10.0)];
        let camera = Camera::looking_at(DVec3::new(0.0, 0.0, 10.0), DVec3::new(30.0, -20.0, 40.0));
        assert_eq!(
            body_in_focus(&camera, VIEWPORT, &[long], Some(0), None, None),
            Some(0)
        );
    }

    #[test]
    fn a_body_out_of_view_loses_focus() {
        let (_, bodies) = neighbours();
        for eye in [DVec3::new(15.0, 60.0, 10.0), DVec3::new(200.0, 0.0, 10.0)] {
            let away = eye + (eye - DVec3::new(15.0, 10.0, 10.0));
            let camera = Camera::looking_at(away, eye);
            assert_eq!(
                body_in_focus(&camera, VIEWPORT, &bodies, None, Some(0), None),
                None
            );
        }
    }
}
