//! How large a piece something has to be made from, and what drawing on that makes of it.

use glam::{DMat3, DVec2, DVec3};

use super::axes::Axis;
use super::drawing::{Drawing, Pull};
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
            let across = DVec2::new(x.dot(way), y.dot(way));
            let [below, above] = [-across, across].map(|way| drawing.figure.reach_along(way));
            let foot = drawing.middle.dot(way);
            for end in [foot, foot + up.dot(way) * out] {
                min[axis] = min[axis].min(end - below);
                max[axis] = max[axis].max(end + above);
            }
        }
        Self {
            reach: [min, max],
            ..self
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::viewport::drawing::Figure;
    use crate::viewport::polygon::Polygon;

    #[test]
    fn a_triangle_over_an_edge_only_takes_as_much_more_as_it_reaches_that_way() {
        let board = OwnBox::upright([DVec3::ZERO, DVec3::new(100.0, 50.0, 18.0)]);
        let house = Polygon {
            sides: 3,
            across: 30.0,
            has_point_down: false,
        };
        let drawn = |at: [f64; 3]| Drawing {
            ways: DVec3::AXES,
            middle: at.into(),
            figure: Figure::Polygon(house),
            pull: Pull::By(5.0),
        };
        // Its point goes 20 mm up from its middle, and its foot 10 mm down.
        for (y, width) in [(5.0, 55.0), (45.0, 65.0), (25.0, 50.0)] {
            let size = Stock::of(&board).with(&drawn([50.0, y, 18.0])).size();
            let expected = DVec3::new(100.0, width, 23.0);
            assert!(size.abs_diff_eq(expected, 1e-9), "{y}: {size}");
        }
    }
}
