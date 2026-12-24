//! The point that a body is turned about, which can be moved away from the middle of the body.

use glam::DVec3;

use crate::kernel::protocol::BodyId;
use crate::viewport::landmarks::Landmark;

/// Closer than this, in millimetres, it is the middle itself.
const SAME: f64 = 1e-6;
/// How far off, in millimetres, a point of a body can be after all the rounding in making it again.
const NEAR: f64 = 1e-3;

#[derive(Debug, Default)]
pub struct Pivot {
    /// The body being turned.
    body: Option<BodyId>,
    /// Where it was put, unless it is still the middle.
    at: Option<DVec3>,
    /// While it is being dragged, where it was before that.
    before: Option<Option<DVec3>>,
}

impl Pivot {
    /// Goes back to the middle once another body is being turned, or none.
    pub fn follow(&mut self, body: Option<BodyId>) {
        if self.body != body {
            *self = Self {
                body,
                ..Self::default()
            };
        }
    }

    /// Goes back to the middle, to stay there.
    pub fn reset(&mut self) {
        self.settle(None);
    }

    /// Where it is, for a body with this middle.
    pub fn at(&self, middle: DVec3) -> DVec3 {
        self.at.unwrap_or(middle)
    }

    /// Where it is as seen from the middle, unless it is the middle.
    pub fn offset(&self, middle: DVec3) -> Option<DVec3> {
        self.at.map(|at| at - middle)
    }

    /// Puts it somewhere to stay.
    pub fn put(&mut self, at: DVec3, middle: DVec3) {
        self.settle(unless_middle(at, middle));
    }

    fn settle(&mut self, at: Option<DVec3>) {
        self.at = at;
        // Taking hold of it can be what ended the typing that this came from.
        if let Some(before) = &mut self.before {
            *before = at;
        }
    }

    /// Goes along with the body when that is moved.
    pub fn shift(&mut self, body: BodyId, by: DVec3) {
        if self.is_on(body) {
            self.settle(self.at.map(|at| at + by));
        }
    }

    /// Goes back to the middle if a body was changed some other way, such as by undoing, and none of
    /// its `landmarks` are where it was put.
    pub fn check(&mut self, landmarks: &[Landmark]) {
        let is_there = |at: DVec3| landmarks.iter().any(|mark| mark.at.distance(at) < NEAR);
        if !self.at.is_some_and(is_there) {
            self.reset();
        }
    }

    pub fn is_on(&self, body: BodyId) -> bool {
        self.body == Some(body)
    }

    /// Takes it somewhere for as long as it is held.
    pub fn drag(&mut self, to: DVec3, middle: DVec3) {
        self.at = unless_middle(to, middle);
    }

    pub fn grab(&mut self) {
        self.before = Some(self.at);
    }

    pub fn is_held(&self) -> bool {
        self.before.is_some()
    }

    /// Lets go of it, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(before) = self.before.take().filter(|_| put_back) {
            self.at = before;
        }
    }
}

fn unless_middle(at: DVec3, middle: DVec3) -> Option<DVec3> {
    (at.distance(middle) > SAME).then_some(at)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::landmarks::Kind;

    const BODY: Option<BodyId> = Some(BodyId(3));
    const MIDDLE: DVec3 = DVec3::new(15.0, 10.0, 5.0);
    const CORNER: DVec3 = DVec3::new(30.0, 20.0, 10.0);

    fn on_corner() -> Pivot {
        let mut pivot = Pivot::default();
        pivot.follow(BODY);
        pivot.put(CORNER, MIDDLE);
        pivot
    }

    #[test]
    fn it_is_the_middle_wherever_that_goes_until_it_is_put_somewhere() {
        let mut pivot = Pivot::default();
        pivot.follow(BODY);
        assert_eq!(pivot.at(MIDDLE), MIDDLE);
        assert_eq!(pivot.at(CORNER), CORNER);
        assert_eq!(pivot.offset(MIDDLE), None);
        pivot.put(CORNER, MIDDLE);
        assert_eq!(pivot.at(MIDDLE), CORNER);
        assert_eq!(pivot.offset(MIDDLE), Some(CORNER - MIDDLE));
        pivot.put(MIDDLE + DVec3::X * 1e-9, MIDDLE);
        assert_eq!(pivot.offset(MIDDLE), None);
    }

    #[test]
    fn it_stays_for_the_next_turn_but_not_for_the_next_body() {
        let mut pivot = on_corner();
        pivot.follow(BODY);
        assert_eq!(pivot.at(MIDDLE), CORNER);
        for next in [None, Some(BodyId(4))] {
            let mut pivot = on_corner();
            pivot.follow(next);
            pivot.follow(BODY);
            assert_eq!(pivot.at(MIDDLE), MIDDLE);
        }
        pivot.reset();
        assert_eq!(pivot.at(MIDDLE), MIDDLE);
    }

    #[test]
    fn a_drag_can_be_given_up() {
        for (put_back, expected) in [(true, CORNER), (false, DVec3::ZERO)] {
            let mut pivot = on_corner();
            pivot.grab();
            pivot.drag(DVec3::ONE, MIDDLE);
            pivot.drag(DVec3::ZERO, MIDDLE);
            assert!(pivot.is_held());
            pivot.let_go(put_back);
            assert!(!pivot.is_held());
            assert_eq!(pivot.at(MIDDLE), expected);
        }
    }

    #[test]
    fn it_goes_along_with_its_own_body() {
        for (body, expected) in [(BodyId(3), CORNER + DVec3::Z), (BodyId(4), CORNER)] {
            let mut pivot = on_corner();
            pivot.shift(body, DVec3::Z);
            assert_eq!(pivot.at(MIDDLE), expected);
        }
        let mut in_middle = Pivot::default();
        in_middle.follow(BODY);
        in_middle.shift(BodyId(3), DVec3::Z);
        assert_eq!(in_middle.offset(MIDDLE), None);
    }

    #[test]
    fn it_only_stays_on_a_body_put_back_if_the_same_spot_is_still_there() {
        let kind = Kind::Corner;
        let moved = CORNER + DVec3::Z * 5.0;
        // As exact as turning there and back leaves it.
        let same = CORNER + DVec3::X * 1e-9;
        for (corner, expected) in [(same, CORNER), (moved, MIDDLE)] {
            let mut pivot = on_corner();
            pivot.check(&[Landmark { kind, at: corner }]);
            assert_eq!(pivot.at(MIDDLE), expected);
        }
    }

    #[test]
    fn what_was_typed_just_before_taking_hold_is_kept() {
        let mut pivot = on_corner();
        pivot.grab();
        pivot.put(DVec3::X, MIDDLE);
        pivot.let_go(true);
        assert_eq!(pivot.at(MIDDLE), DVec3::X);
    }
}
