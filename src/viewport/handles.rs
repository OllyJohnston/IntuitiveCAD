//! What to drag a selected body by: an arrow along each axis to move it, a square on each side to
//! resize it, and a ring on one corner to scale it.

use glam::{DVec2, DVec3};

use super::axes::Axis;
use super::camera::{Camera, millimetres_per_pixel_at_unit_depth};
use super::changes::End;
use super::frame::OwnBox;
use super::sizes::{Pull, Side, Sizes};
use super::timber::{Facing, Mitre, Timber};

/// How long an arrow is when seen from the side, and how far from the body it starts, in points.
const LENGTH: f64 = 64.0;
const GAP: f64 = 16.0;
/// An arrow seen so nearly end-on that it looks shorter than this, in points, is left out, as
/// nobody could tell which way to drag it.
const SHORTEST: f64 = 22.0;
/// How near one of these the pointer must be to take hold of it, in points.
const GRIP: f64 = 9.0;

#[derive(Clone, Copy, Debug, PartialEq)]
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
pub fn handles(camera: &Camera, viewport: DVec2, bounds: [DVec3; 2], scale: f64) -> Vec<Handle> {
    let arrow = |axis| arrow(camera, viewport, bounds, (axis, End::Max), scale);
    Axis::ALL.into_iter().filter_map(arrow).collect()
}

/// The arrow that points away from one side of a body with these bounds, unless that is towards the
/// eye or away from it.
pub fn arrow(
    camera: &Camera,
    viewport: DVec2,
    bounds: [DVec3; 2],
    (axis, end): (Axis, End),
    scale: f64,
) -> Option<Handle> {
    let [min, max] = bounds;
    let (side, outwards) = match end {
        End::Min => (min, -axis.direction()),
        End::Max => (max, axis.direction()),
    };
    let mut base = min.midpoint(max);
    base[axis as usize] = side[axis as usize];
    arrow_from(camera, viewport, (base, outwards, axis), scale)
}

/// The arrow that starts near a point and goes a way that is called after an axis, unless that is
/// towards the eye or away from it.
pub fn arrow_from(
    camera: &Camera,
    viewport: DVec2,
    (base, outwards, axis): (DVec3, DVec3, Axis),
    scale: f64,
) -> Option<Handle> {
    let pixel = camera.sight_to(base).length() * millimetres_per_pixel_at_unit_depth(viewport);
    let at = |points: f64| camera.pixel_of(base + outwards * points * scale * pixel, viewport);
    let ends = [at(GAP)?, at(GAP + LENGTH)?];
    let is_plain = ends[0].distance(ends[1]) >= SHORTEST * scale;
    is_plain.then_some(Handle { axis, base, ends })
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

/// Bodies that look smaller than this from corner to corner, in points, have no room for squares
/// between which to take hold of the body itself.
const LEAST_ROOM: f64 = 60.0;
/// How far a side may face away, as the cosine of the angle, and still have its square. Seen from
/// straight above, upright sides are the edges of the body.
const FACING_AWAY: f64 = 0.25;
/// What is less than this towards the eye, as the same cosine, is seen edge on.
const EDGE_ON: f64 = 0.01;

/// A square or the ring.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SizeHandle {
    pub pull: Pull,
    pub place: DVec3,
    /// In pixels.
    pub at: DVec2,
}

impl SizeHandle {
    pub fn new(camera: &Camera, viewport: DVec2, sizes: &Sizes, pull: Pull) -> Option<Self> {
        let place = pull.place(sizes)?;
        let at = camera.pixel_of(place, viewport)?;
        Some(Self { pull, place, at })
    }
}

/// The squares on the sides that can be seen, and the ring.
pub fn size_handles(
    camera: &Camera,
    viewport: DVec2,
    sizes: &Sizes,
    scale: f64,
) -> Vec<SizeHandle> {
    let handle = |pull| SizeHandle::new(camera, viewport, sizes, pull);
    let corners = End::ALL.map(|z| End::ALL.map(|y| End::ALL.map(|x| [x, y, z])));
    let corners = corners.into_iter().flatten().flatten();
    let corners: Vec<_> = corners.map(Pull::Corner).filter_map(handle).collect();
    let places = || corners.iter().map(|corner| corner.at);
    let [least, most] = [DVec2::min, DVec2::max].map(|furthest| places().reduce(furthest));
    let looks = least.zip(most).map(|(least, most)| least.distance(most));
    if looks.is_none_or(|looks| looks < LEAST_ROOM * scale) {
        return Vec::new();
    }
    let can_be_pulled = |side: &&Side| {
        let sight = camera.sight_to(side.middle).normalize();
        let away = side.outwards.dot(sight);
        let end_on = (1.0 - (SHORTEST / LENGTH).powi(2)).sqrt();
        (-end_on..FACING_AWAY).contains(&away)
    };
    let sides = sizes.sides.iter().filter(can_be_pulled);
    let squares = sides.filter_map(|&side| handle(Pull::Side(side)));
    let mut handles: Vec<_> = squares.collect();
    let ring = ring(camera, viewport, sizes, [&corners, &handles], scale);
    handles.extend(ring);
    handles
}

/// The upper corner that looks furthest from the point that stays where it is, as the closer they
/// are, the more a small movement of the pointer does. One with a square on it is only for want of
/// any other.
fn ring(
    camera: &Camera,
    viewport: DVec2,
    sizes: &Sizes,
    [corners, squares]: [&[SizeHandle]; 2],
    scale: f64,
) -> Option<SizeHandle> {
    let stays = camera.pixel_of(sizes.position, viewport)?;
    let distance = |corner: &SizeHandle| corner.at.distance(stays);
    let upper = corners.iter().copied();
    let upper =
        upper.filter(|corner| matches!(corner.pull, Pull::Corner(ends) if sizes.is_upper(ends)));
    let far = upper.filter(|corner| distance(corner) >= SHORTEST * scale);
    let is_free = |corner: &SizeHandle| {
        let mut squares = squares.iter();
        squares.all(|square| square.at.distance(corner.at) > 2.0 * GRIP * scale)
    };
    far.max_by(|a, b| {
        let by_room = is_free(a).cmp(&is_free(b));
        by_room.then(distance(a).total_cmp(&distance(b)))
    })
}

/// A square on the edge between the end of a timber and one of its sides.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EndHandle {
    pub side: Facing,
    pub place: DVec3,
    /// In pixels.
    pub at: DVec2,
}

/// The squares on those edges of the end being mitred that can be seen, and always the one at the
/// short side, as that is what to go on dragging.
pub fn end_handles(
    camera: &Camera,
    viewport: DVec2,
    own: &OwnBox,
    Mitre {
        along, end, short, ..
    }: Mitre,
) -> Vec<EndHandle> {
    let timber = Timber::new(own, along);
    let sides = timber.across().into_iter();
    let sides = sides.flat_map(|axis| End::ALL.map(|end| (axis, end)));
    let handles = sides.filter_map(|side| {
        let [place, _] = timber.end_edge(end, side);
        let sight = camera.sight_to(place).normalize();
        let looks = [timber.end_normal(end), own.frame.outwards(side.0, side.1)];
        let away = looks.map(|look| look.dot(sight));
        // From straight above, both can be seen edge on.
        let is_seen = side == short
            || away.iter().any(|away| *away < -EDGE_ON)
            || away.iter().all(|away| *away < FACING_AWAY);
        let at = camera.pixel_of(place, viewport).filter(|_| is_seen)?;
        Some(EndHandle { side, place, at })
    });
    handles.collect()
}

/// The square on the end of a timber that the pointer is on.
pub fn end_handle_under(handles: &[EndHandle], cursor: DVec2, scale: f64) -> Option<EndHandle> {
    let distance = |handle: &EndHandle| handle.at.distance(cursor);
    let nearest = handles.iter().copied();
    let nearest = nearest.min_by(|a, b| distance(a).total_cmp(&distance(b)));
    nearest.filter(|nearest| distance(nearest) <= GRIP * scale)
}

/// Whether the pointer is on a dot, both in pixels.
pub fn is_on_dot(dot: DVec2, cursor: DVec2, scale: f64) -> bool {
    dot.distance(cursor) <= GRIP * scale
}

/// The square or ring that the pointer is on.
pub fn size_handle_under(handles: &[SizeHandle], cursor: DVec2, scale: f64) -> Option<SizeHandle> {
    let distance = |handle: &SizeHandle| handle.at.distance(cursor);
    let nearest = handles.iter().copied();
    let nearest = nearest.min_by(|a, b| distance(a).total_cmp(&distance(b)));
    nearest.filter(|nearest| distance(nearest) <= GRIP * scale)
}

#[cfg(test)]
mod tests {
    use super::super::camera::StandardView;
    use super::super::floor_contact::FloorContact;
    use super::super::mesh::Mesh;
    use super::*;
    use glam::Vec3;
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

    /// Which edges of the end that looks along X have a square.
    fn sides_seen(camera: &Camera, degrees: f64) -> Vec<Facing> {
        let mitre = Mitre {
            along: Axis::X,
            end: End::Max,
            short: (Axis::Y, End::Min),
            degrees,
        };
        let own = OwnBox::upright(BOUNDS).mitred(mitre).expect("a timber");
        let squares = end_handles(camera, VIEWPORT, &own, mitre);
        for square in &squares {
            let found = end_handle_under(&squares, square.at, 1.0).expect("on it");
            assert_eq!(found.side, square.side);
            // On the edge as it slopes now.
            let back = (20.0 - square.place.y) * degrees.to_radians().tan();
            assert!((square.place.x - (30.0 - back)).abs() < 1e-9, "{square:?}");
        }
        squares.into_iter().map(|square| square.side).collect()
    }

    #[test]
    fn an_end_has_a_square_on_each_edge_that_can_be_seen() {
        const NEAR: Facing = (Axis::Y, End::Min);
        const FAR: Facing = (Axis::Y, End::Max);
        const UNDER: Facing = (Axis::Z, End::Min);
        const TOP: Facing = (Axis::Z, End::Max);
        for degrees in [0.0, 30.0] {
            let all = [NEAR, FAR, UNDER, TOP];
            assert_eq!(sides_seen(&seen_from(StandardView::Right), degrees), all);
            let from_above = sides_seen(&seen_from(StandardView::Top), degrees);
            assert_eq!(from_above, [NEAR, FAR, TOP], "{degrees}");
        }
        // Behind the timber are only the edges that its near sides end in.
        let from_behind = sides_seen(&seen_from(StandardView::Left), 0.0);
        assert!(!from_behind.contains(&UNDER), "{from_behind:?}");
    }

    #[test]
    fn the_square_of_the_short_side_is_there_even_behind_the_timber() {
        let camera = seen_from(StandardView::Back);
        assert!(sides_seen(&camera, 30.0).contains(&(Axis::Y, End::Min)));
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

    fn boxed(size: DVec3) -> Sizes {
        Sizes::of_box([DVec3::ZERO, size])
    }

    fn pulls(camera: &Camera, sizes: &Sizes) -> Vec<Pull> {
        let handles = size_handles(camera, VIEWPORT, sizes, 1.0);
        handles.into_iter().map(|handle| handle.pull).collect()
    }

    fn sides(pulls: &[Pull]) -> Vec<(Axis, End)> {
        let side = |pull: &Pull| match pull {
            Pull::Side(side) => Some((side.axis, side.end)),
            Pull::Corner(_) => None,
        };
        pulls.iter().filter_map(side).collect()
    }

    #[test]
    fn every_side_in_sight_has_a_square_that_can_be_pulled_along() {
        use End::{Max, Min};
        let sizes = boxed(DVec3::new(30.0, 20.0, 10.0));
        let across = |a, b| vec![(a, Min), (a, Max), (b, Min), (b, Max)];
        for (view, expected) in [
            (StandardView::Top, across(Axis::X, Axis::Y)),
            (StandardView::Front, across(Axis::X, Axis::Z)),
            (StandardView::Right, across(Axis::Y, Axis::Z)),
        ] {
            assert_eq!(sides(&pulls(&seen_from(view), &sizes)), expected);
        }
        let camera = Camera::close_up();
        let seen = sides(&pulls(&camera, &sizes));
        assert_eq!(seen.len(), 3);
        for pull in pulls(&camera, &sizes) {
            if let Pull::Side(side) = pull {
                assert!(camera.sight_to(DVec3::ZERO).dot(side.outwards) < 0.0);
            }
        }
    }

    #[test]
    fn the_ring_is_on_an_upper_corner_well_away_from_the_point_that_stays() {
        let sizes = boxed(DVec3::new(30.0, 20.0, 10.0));
        for camera in [
            Camera::close_up(),
            seen_from(StandardView::Top),
            seen_from(StandardView::Front),
            seen_from(StandardView::Left),
        ] {
            let handles = size_handles(&camera, VIEWPORT, &sizes, 1.0);
            let rings: Vec<_> = handles
                .iter()
                .filter(|handle| matches!(handle.pull, Pull::Corner(_)))
                .collect();
            let [ring] = rings[..] else {
                panic!("{rings:?}");
            };
            assert_eq!(ring.place.z, 10.0);
            let stays = camera.pixel_of(DVec3::ZERO, VIEWPORT).expect("in front");
            assert!(ring.at.distance(stays) > 60.0);
        }
    }

    #[test]
    fn the_ring_is_never_around_a_square_that_is_on_a_corner() {
        // The upper end of a ramp is an edge, which is a corner when seen from the side.
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let ramp = Mesh::prism(&outline, DVec3::X * 20.0, Vec3::ONE);
        let sizes = Sizes::of(&ramp, &FloorContact::of(&ramp).expect("not empty"));
        for view in [StandardView::Left, StandardView::Right] {
            let handles = size_handles(&seen_from(view), VIEWPORT, &sizes, 1.0);
            let (rings, squares): (Vec<&SizeHandle>, Vec<&SizeHandle>) = handles
                .iter()
                .partition(|handle| matches!(handle.pull, Pull::Corner(_)));
            let ring = rings.first().expect("a ring");
            assert_eq!((rings.len(), squares.len()), (1, 4));
            assert!(
                squares
                    .iter()
                    .all(|square| square.at.distance(ring.at) > 2.0 * GRIP)
            );
        }
    }

    #[test]
    fn a_body_that_looks_small_keeps_room_to_be_dragged_itself() {
        let camera = seen_from(StandardView::Front);
        assert!(!pulls(&camera, &boxed(DVec3::splat(30.0))).is_empty());
        // A box this size when everything on the sheet is in view.
        let looks = |size: f64| {
            let ends = [DVec3::ZERO, DVec3::new(size, 0.0, size)];
            let [from, to] = ends.map(|end| camera.pixel_of(end, VIEWPORT).expect("in front"));
            from.distance(to)
        };
        let size = 70.0 / looks(1.0);
        assert!(!pulls(&camera, &boxed(DVec3::splat(size))).is_empty());
        assert!(pulls(&camera, &boxed(DVec3::splat(0.5))).is_empty());
    }

    #[test]
    fn a_square_is_taken_hold_of_only_when_the_pointer_is_on_it() {
        let sizes = boxed(DVec3::splat(30.0));
        let handles = size_handles(&Camera::close_up(), VIEWPORT, &sizes, 1.0);
        assert!(!handles.is_empty());
        for handle in &handles {
            let under = |by| size_handle_under(&handles, handle.at + by, 1.0);
            assert_eq!(under(DVec2::X * 6.0), Some(*handle));
            assert_eq!(under(DVec2::X * 12.0), None);
        }
    }
}
