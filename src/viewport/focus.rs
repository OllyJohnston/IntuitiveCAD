//! Works out which one body, if any, is being looked at close up.

use glam::{DVec2, DVec3};

use super::box_edges::edges_of;
use super::camera::Camera;

/// How much of the window's height a body must fill, one way or the other, to be close up.
const CLOSE_UP: f64 = 0.3;
/// The same for one that is pointed at, which is enough for a shelf with the bookcase around it.
const CLOSE_ENOUGH: f64 = 0.2;

/// The body that details should be shown for, out of `bodies` given by their enclosing boxes.
///
/// While a body is `pointed_at` it is that one, if that is close up. Failing that it is the one
/// `selected`, however far away. With neither, the `current` choice is kept for as long as it is
/// close up, and after that the one `straight_ahead` is taken.
pub fn body_in_focus(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[[DVec3; 2]],
    pointed_at: Option<usize>,
    selected: Option<usize>,
    current: Option<usize>,
    straight_ahead: Option<usize>,
) -> Option<usize> {
    let extent = |index: &usize| visible_extent(camera, viewport, *bodies.get(*index)?);
    let fills = |index: &usize, share: f64| {
        extent(index).is_some_and(|extent| extent.max_element() >= share * viewport.y)
    };
    let is_close = |index: &usize| fills(index, CLOSE_UP);
    let selected = selected.filter(|index| extent(index).is_some());
    if pointed_at.is_some() || selected.is_some() {
        return pointed_at
            .filter(|index| fills(index, CLOSE_ENOUGH))
            .or(selected);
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
    fn small_bodies_are_never_in_focus_from_afar() {
        let bodies = scene();
        for camera in [opening_view(), zoomed_in_on(bodies[2], -5)] {
            // The largest body counts when it is pointed at, but not of its own accord.
            for pointed_at in [None, Some(1), Some(2), Some(3)] {
                let ahead = pointed_at.or(Some(0));
                let focus =
                    body_in_focus(&camera, VIEWPORT, &bodies, pointed_at, None, ahead, ahead);
                assert_eq!(focus, None, "pointing at {pointed_at:?}");
            }
        }
    }

    #[test]
    fn zooming_in_on_a_body_brings_it_into_focus() {
        let bodies = scene();
        for (index, body) in bodies.iter().enumerate() {
            let camera = zoomed_in_on(*body, 10);
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(index), None, None, None);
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
                    None,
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
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, None, None, current, ahead);
            assert_eq!(focus, expected, "after {current:?}, facing {ahead:?}");
        }
    }

    #[test]
    fn pointing_at_a_body_too_small_to_see_well_never_picks_another() {
        let (camera, bodies) = neighbours();
        for current in [None, Some(0), Some(1), Some(2)] {
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(2), None, current, Some(0));
            assert_eq!(focus, None, "after {current:?}");
        }
    }

    /// A shelf and a side of a bookcase that can be seen as a whole.
    fn bookcase() -> (Camera, [[DVec3; 2]; 2]) {
        let shelf = [[-382.0, -140.0, 918.0], [382.0, 140.0, 936.0]];
        let side = [[382.0, -150.0, 18.0], [400.0, 150.0, 1818.0]];
        let camera = Camera::looking_at(
            DVec3::new(0.0, 0.0, 900.0),
            DVec3::new(1500.0, -3000.0, 2000.0),
        );
        (camera, [shelf, side].map(|body| body.map(DVec3::from)))
    }

    #[test]
    fn a_shelf_is_close_enough_with_the_whole_bookcase_in_view() {
        let (camera, bodies) = bookcase();
        for index in [0, 1] {
            let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(index), None, Some(1), None);
            assert_eq!(focus, Some(index));
        }
    }

    #[test]
    fn the_body_selected_is_in_focus_however_far_away_unless_another_is_pointed_at() {
        let bodies = scene();
        let far = opening_view();
        let focus =
            |pointed_at| body_in_focus(&far, VIEWPORT, &bodies, pointed_at, Some(2), None, None);
        assert_eq!(focus(None), Some(2));
        assert_eq!(focus(Some(1)), Some(2), "that one is too small");
        let (camera, bodies) = bookcase();
        let focus = body_in_focus(&camera, VIEWPORT, &bodies, Some(1), Some(0), None, None);
        assert_eq!(focus, Some(1));
        let behind = Camera::looking_at(DVec3::Y * -9000.0, DVec3::Y * -5000.0);
        let focus = body_in_focus(&behind, VIEWPORT, &bodies, None, Some(0), None, None);
        assert_eq!(focus, None);
    }

    #[test]
    fn how_near_is_close_enough_goes_by_the_size_of_the_body() {
        // From how far away, in millimetres, a cube is still close enough when pointed at.
        let furthest = |size: f64| {
            let cube = [DVec3::splat(-size / 2.0), DVec3::splat(size / 2.0)];
            let is_in_focus = |distance: &f64| {
                let eye = DVec3::new(0.0, -distance, 0.0);
                let camera = Camera::looking_at(DVec3::ZERO, eye);
                body_in_focus(&camera, VIEWPORT, &[cube], Some(0), None, None, None).is_some()
            };
            let distances = (1..2000).map(|step| f64::from(step) * size / 100.0 + size);
            distances.take_while(is_in_focus).last().expect("some")
        };
        let [small, large] = [10.0, 1100.0].map(furthest);
        assert!((large / small - 110.0).abs() < 1.0, "{small}, {large}");
    }

    #[test]
    fn a_body_reaching_behind_the_camera_is_still_in_focus() {
        let long = [DVec3::new(-5.0, -500.0, 0.0), DVec3::new(5.0, 100.0, 10.0)];
        let camera = Camera::looking_at(DVec3::new(0.0, 0.0, 10.0), DVec3::new(30.0, -20.0, 40.0));
        assert_eq!(
            body_in_focus(&camera, VIEWPORT, &[long], Some(0), None, None, None),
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
                body_in_focus(&camera, VIEWPORT, &bodies, None, None, Some(0), None),
                None
            );
        }
    }
}
