//! Making all of a body longer or shorter along one of its own axes.

use glam::DVec3;

use super::axes::Axis;
use super::changes::{End, Size};
use super::frame::OwnBox;

/// A way to give a body with only flat sides another shape that has just as many of them.
pub trait Remake {
    /// Where a corner of the body goes.
    fn point(&self, point: DVec3) -> DVec3;
    /// Which way a side looks that looked this way.
    fn normal(&self, normal: DVec3) -> DVec3;
    /// How much room a body takes up that took up this much.
    fn volume(&self, before: f64) -> f64;
}

/// Where a stretch takes each point of a body, and which way its sides look after it.
#[derive(Clone, Copy, Debug)]
pub struct Stretch {
    own: OwnBox,
    axis: Axis,
    /// The end that moves. The opposite one stays where it is.
    end: End,
    /// How many times as long it gets.
    factor: f64,
}

impl Stretch {
    /// Makes a body that just fits inside a box of its own this long.
    pub fn new(own: &OwnBox, axis: Axis, end: End, length: f64) -> Self {
        Self {
            own: *own,
            axis,
            end,
            factor: length / Size::Stretched(axis, end).within(own),
        }
    }

    fn outwards(&self) -> DVec3 {
        self.own.frame.outwards(self.axis, self.end)
    }
}

impl Remake for Stretch {
    fn point(&self, point: DVec3) -> DVec3 {
        let from_still = self.own.depth(point, self.axis, self.end.opposite());
        point + self.outwards() * from_still * (self.factor - 1.0)
    }

    /// One that slopes gets steeper or flatter.
    fn normal(&self, normal: DVec3) -> DVec3 {
        let along = normal.dot(self.outwards());
        let turned = normal + self.outwards() * along * (1.0 / self.factor - 1.0);
        turned.normalize_or(normal)
    }

    fn volume(&self, before: f64) -> f64 {
        before * self.factor
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_side_still_looks_straight_away_from_its_own_edges() {
        let own = OwnBox::upright([DVec3::new(1.0, 2.0, 3.0), DVec3::new(9.0, 12.0, 7.0)]);
        let corners = [[1.0, 2.0, 3.0], [9.0, 12.0, 4.0], [5.0, 3.0, 7.0]].map(DVec3::from);
        let across = |[a, b, c]: [DVec3; 3]| (b - a).cross(c - a).normalize();
        for (axis, end, length) in [(Axis::Y, End::Max, 25.0), (Axis::Z, End::Min, 1.6)] {
            let stretch = Stretch::new(&own, axis, end, length);
            let after = across(corners.map(|corner| stretch.point(corner)));
            assert!(stretch.normal(across(corners)).abs_diff_eq(after, 1e-12));
        }
    }

    #[test]
    fn the_opposite_end_stays_where_it_is() {
        let own = OwnBox::upright([DVec3::ZERO, DVec3::splat(10.0)]);
        for (end, still, to) in [(End::Max, 0.0, 25.0), (End::Min, 10.0, -15.0)] {
            let stretch = Stretch::new(&own, Axis::X, end, 25.0);
            let at = |x: f64| stretch.point(DVec3::new(x, 3.0, 4.0));
            assert_eq!(at(still), DVec3::new(still, 3.0, 4.0));
            assert_eq!(at(10.0 - still), DVec3::new(to, 3.0, 4.0));
        }
    }
}
