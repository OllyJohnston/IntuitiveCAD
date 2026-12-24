//! Finds a free place for a copy of a body, in line with it along X.

use glam::DVec3;

/// The space left between a copy and whatever is beside it, in millimetres.
const GAP: f64 = 10.0;
/// Bodies that overlap by less than this many millimetres only touch.
const TOLERANCE: f64 = 1e-6;

/// The corners of a box where each coordinate is lowest and highest.
type Bounds = [DVec3; 2];

/// How far a copy of a body goes from it: to the first free place on its right, or on its left if
/// only that is still on the sheet. `all` are the boxes around every body, this one included.
pub fn beside(body: Bounds, all: &[Bounds], sheet: Bounds) -> DVec3 {
    let place = |hop: fn(Bounds, Bounds) -> f64| {
        let mut place = body;
        while let Some(&other) = all.iter().find(|&&other| is_in_the_way(place, other)) {
            let by = DVec3::X * hop(place, other);
            place = place.map(|corner| corner + by);
        }
        place
    };
    let right = place(|place, other| other[1].x + GAP - place[0].x);
    let left = place(|place, other| other[0].x - GAP - place[1].x);
    let is_on_sheet = |place: Bounds| place[0].x >= sheet[0].x && place[1].x <= sheet[1].x;
    let chosen = if is_on_sheet(left) && !is_on_sheet(right) {
        left
    } else {
        right
    };
    chosen[0] - body[0]
}

/// Whether something would run into another body, or come too close to it along X.
fn is_in_the_way(place: Bounds, other: Bounds) -> bool {
    let apart = DVec3::X * GAP - TOLERANCE;
    place[0].cmplt(other[1] + apart).all() && other[0].cmplt(place[1] + apart).all()
}

#[cfg(test)]
mod tests {
    use super::*;

    const SHEET: Bounds = [
        DVec3::new(-125.0, -125.0, 0.0),
        DVec3::new(125.0, 125.0, 0.0),
    ];

    fn block(min: [f64; 3], size: [f64; 3]) -> Bounds {
        let min = DVec3::from(min);
        [min, min + DVec3::from(size)]
    }

    /// How far along X a copy of the first of these goes, which is the only way that it does.
    #[track_caller]
    fn shift(all: &[Bounds]) -> f64 {
        let by = beside(all[0], all, SHEET);
        assert_eq!((by.y, by.z), (0.0, 0.0));
        by.x
    }

    #[test]
    fn a_copy_goes_just_to_the_right_of_the_body() {
        let body = block([-30.0, 5.0, 3.0], [20.0, 40.0, 10.0]);
        assert_eq!(shift(&[body]), 30.0);
    }

    #[test]
    fn a_copy_goes_past_whatever_is_in_the_way() {
        let body = block([-100.0, 0.0, 0.0], [20.0, 20.0, 20.0]);
        let near = block([-75.0, 10.0, 0.0], [20.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, near]), 55.0);
        // The room between these two is too little, whichever of them is looked at first.
        let far = block([-30.0, -10.0, 10.0], [15.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, near, far]), 95.0);
        assert_eq!(shift(&[body, far, near]), 95.0);
        // There is just enough with the gap on either side.
        let further = block([-15.0, 0.0, 0.0], [20.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, near, further]), 55.0);
        // Too close is in the way as well.
        let close = block([-66.0, 0.0, 0.0], [20.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, close]), 64.0);
    }

    #[test]
    fn only_what_is_level_with_the_body_is_in_the_way() {
        let body = block([-50.0, 0.0, 10.0], [20.0, 20.0, 20.0]);
        let board = block([-100.0, -50.0, 0.0], [200.0, 100.0, 10.0]);
        let overhead = block([-20.0, 0.0, 30.0], [20.0, 20.0, 5.0]);
        let aside = block([-20.0, 20.0, 10.0], [20.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, board, overhead, aside]), 30.0);
    }

    #[test]
    fn a_copy_goes_to_the_left_if_only_that_is_on_the_sheet() {
        let body = block([80.0, 0.0, 0.0], [30.0, 20.0, 20.0]);
        assert_eq!(shift(&[body]), -40.0);
        let near = block([45.0, 0.0, 0.0], [20.0, 20.0, 20.0]);
        assert_eq!(shift(&[body, near]), -75.0);
        // Just fitting is enough to stay on the right.
        let fits = block([55.0, 0.0, 0.0], [30.0, 20.0, 20.0]);
        assert_eq!(shift(&[fits]), 40.0);
        // With no room on either side it is on the right after all.
        let long = block([-100.0, 0.0, 0.0], [200.0, 20.0, 20.0]);
        assert_eq!(shift(&[long]), 210.0);
    }
}
