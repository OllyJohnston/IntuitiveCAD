//! How large a piece something has to be made from, and what drawing on that makes of it.

use glam::{DMat3, DVec3};

use super::axes::Axis;
use super::drawing::{Drawing, Figure, Pull};
use super::frame::OwnBox;

/// The box around a piece, along its own axes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Stock {
    ways: [DVec3; 3],
    /// Where it starts and ends along each of those, from the origin of the world.
    reach: [DVec3; 2],
}

impl Stock {
    pub fn of(own: &OwnBox) -> Self {
        let ways = own.frame.directions();
        let origin = own.frame.to_world(DVec3::ZERO);
        let from = DVec3::from_array(ways.map(|way| way.dot(origin)));
        Self {
            ways,
            reach: own.reach.map(|end| end + from),
        }
    }

    /// The same one turned about the origin, or mirrored, and then moved.
    pub fn carried(self, turn: DMat3, by: DVec3) -> Self {
        let ways = self.ways.map(|way| turn * way);
        let on = DVec3::from_array(ways.map(|way| way.dot(by)));
        Self {
            ways,
            reach: self.reach.map(|end| end + on),
        }
    }

    /// Along its own axes.
    pub fn size(&self) -> DVec3 {
        self.reach[1] - self.reach[0]
    }

    /// Large enough to have a shape stand out of it as well.
    pub fn with(self, drawing: &Drawing) -> Self {
        let Pull::By(out) = drawing.pull else {
            return self;
        };
        let [x, y, up] = drawing.ways;
        let [mut min, mut max] = self.reach;
        for axis in Axis::ALL {
            let axis = axis as usize;
            let way = self.ways[axis];
            let (x, y) = (x.dot(way), y.dot(way));
            let half = match drawing.figure {
                Figure::Rectangle([wide, high]) => (x.abs() * wide + y.abs() * high) / 2.0,
                Figure::Circle { radius } => x.hypot(y) * radius,
            };
            let foot = drawing.middle.dot(way);
            for end in [foot, foot + up.dot(way) * out] {
                min[axis] = min[axis].min(end - half);
                max[axis] = max[axis].max(end + half);
            }
        }
        Self {
            reach: [min, max],
            ..self
        }
    }
}
