//! The points on other bodies that one being moved by a point of its own can go to.

use glam::{DVec2, DVec3};

use super::camera::{Camera, corners_of};
use super::floor_contact::FloorContact;
use super::landmarks::{Landmark, in_sight, landmarks, spread};
use super::mesh::Mesh;

/// How close to a body, in points, brings up the points on it.
const NEARBY: f64 = 40.0;
/// How far apart those are at least, in points, so that each can be told from the next.
const APART: f64 = 8.0;

/// Those near a pixel, each with the place of its body. The body at `moving` is in the way of none
/// of them, as it is held in front of where it is to go. `scale` is how many pixels there are to a
/// point.
pub fn points_near(
    camera: &Camera,
    viewport: DVec2,
    pixel: DVec2,
    (meshes, contacts): (&[Mesh], &[FloorContact]),
    moving: usize,
    scale: f64,
) -> Vec<(usize, Landmark)> {
    let in_front = [&meshes[..moving], &meshes[moving + 1..]];
    let others = meshes.iter().zip(contacts).enumerate();
    let others = others.filter(|(other, (_, contact))| {
        *other != moving && is_near(camera, viewport, pixel, contact.bounds, NEARBY * scale)
    });
    let points = others.flat_map(|(other, (mesh, contact))| {
        let all = landmarks(mesh, mesh.balance_point(contact.bounds));
        let seen = in_sight(camera, viewport, all, &in_front);
        seen.into_iter().map(move |mark| (other, mark))
    });
    let points: Vec<_> = points.collect();
    // All at once, so that of two bodies seen in the same place the one in front has the point.
    let marks = points.iter().map(|(_, mark)| *mark).collect();
    let kept = spread(camera, viewport, marks, APART * scale).into_iter();
    let whose = |kept| points.iter().copied().find(|(_, mark)| *mark == kept);
    kept.filter_map(whose).collect()
}

/// Whether a pixel is within `reach` of the rectangle around a box as it looks.
fn is_near(camera: &Camera, viewport: DVec2, pixel: DVec2, bounds: [DVec3; 2], reach: f64) -> bool {
    let corners = || corners_of(bounds).filter_map(|corner| camera.pixel_of(corner, viewport));
    let least = corners().reduce(DVec2::min);
    let most = corners().reduce(DVec2::max);
    least
        .zip(most)
        .is_some_and(|(least, most)| pixel.clamp(least, most).distance(pixel) <= reach)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::viewport::camera::StandardView;
    use crate::viewport::test_scene::block;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);

    /// The places of the bodies with points near a corner of the second block, which is 20 mm each
    /// way, and whether that corner is one of them. The first block is the one being moved.
    fn found(blocks: &[[[f64; 3]; 2]], aside: f64) -> (Vec<usize>, bool) {
        let camera = Camera::close_up();
        let meshes: Vec<_> = blocks.iter().map(|&at| block(at)).collect();
        let contacts = meshes.iter().map(FloorContact::of);
        let contacts: Vec<_> = contacts
            .map(|contact| contact.expect("not empty"))
            .collect();
        let corner = DVec3::new(20.0, 0.0, 20.0);
        let pixel = camera.pixel_of(corner, VIEWPORT).expect("in front");
        let pixel = pixel + DVec2::X * aside;
        let shown = (meshes.as_slice(), contacts.as_slice());
        let points = points_near(&camera, VIEWPORT, pixel, shown, 0, 1.0);
        let has_corner = points
            .iter()
            .any(|(body, mark)| *body == 1 && mark.at.abs_diff_eq(corner, 1e-4));
        let mut bodies: Vec<_> = points.into_iter().map(|(body, _)| body).collect();
        bodies.dedup();
        (bodies, has_corner)
    }

    const TARGET: [[f64; 3]; 2] = [[0.0; 3], [20.0; 3]];
    const FAR_OFF: [[f64; 3]; 2] = [[-300.0, 300.0, 0.0], [20.0; 3]];

    #[test]
    fn a_body_shows_its_points_once_the_one_held_is_near() {
        assert_eq!(found(&[FAR_OFF, TARGET], 0.0), (vec![1], true));
        assert_eq!(found(&[FAR_OFF, TARGET], 30.0), (vec![1], true));
        assert_eq!(found(&[FAR_OFF, TARGET], 400.0), (vec![], false));
        // Never those of the body itself.
        assert_eq!(found(&[TARGET, FAR_OFF], 0.0), (vec![], false));
    }

    #[test]
    fn of_two_bodies_on_top_of_each_other_seen_from_above_the_upper_one_has_the_point() {
        let mut camera = Camera::close_up();
        camera.show(StandardView::Top);
        camera.advance(Duration::from_secs(10));
        let upper = [[0.3, 0.7, 20.0], [20.0; 3]];
        let lower = [[0.3, 0.7, 0.0], [20.0; 3]];
        for blocks in [[FAR_OFF, upper, lower], [FAR_OFF, lower, upper]] {
            let meshes = blocks.map(block);
            let contacts = meshes.each_ref().map(FloorContact::of);
            let contacts = contacts.map(|contact| contact.expect("not empty"));
            let corner = DVec3::new(20.3, 0.7, 40.0);
            let pixel = camera.pixel_of(corner, VIEWPORT).expect("in front");
            let points = points_near(&camera, VIEWPORT, pixel, (&meshes, &contacts), 0, 1.0);
            let at_pixel = |mark: &Landmark| {
                let at = camera.pixel_of(mark.at, VIEWPORT).expect("in front");
                at.distance(pixel) < 1.0
            };
            let there: Vec<_> = points.iter().filter(|(_, mark)| at_pixel(mark)).collect();
            assert_eq!(there.len(), 1, "{there:?}");
            assert!(there[0].1.at.abs_diff_eq(corner, 1e-4), "{there:?}");
        }
    }

    #[test]
    fn only_the_body_in_hand_may_be_in_front_of_a_point() {
        let camera = Camera::close_up();
        let corner = DVec3::new(20.0, 0.0, 20.0);
        let towards_eye = (camera.eye() - corner).normalize();
        let in_front = corner + towards_eye * 40.0 - 5.0;
        let cover = [in_front.to_array(), [10.0; 3]];
        assert_eq!(found(&[cover, TARGET], 0.0), (vec![1], true));
        let (_, has_corner) = found(&[FAR_OFF, TARGET, cover], 0.0);
        assert!(!has_corner);
    }
}
