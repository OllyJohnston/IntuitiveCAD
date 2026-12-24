//! Straight edges of bodies, and which way the faces beside each one look.

use glam::DVec3;

use super::axes::Axis;

/// The sine of the widest angle between two directions that count as the same.
const PARALLEL_TOLERANCE: f64 = 1e-6;

#[derive(Clone, Copy, Debug)]
pub struct Edge {
    pub ends: [DVec3; 2],
    /// Which way the two faces that meet here look, outwards.
    pub faces: [DVec3; 2],
}

impl Edge {
    pub fn length(&self) -> f64 {
        self.ends[0].distance(self.ends[1])
    }

    /// Of unit length, from the first end to the second.
    pub fn direction(&self) -> DVec3 {
        (self.ends[1] - self.ends[0]).normalize()
    }

    /// Of unit length, away from whichever end is at the point given.
    pub fn leaving(&self, end: DVec3) -> DVec3 {
        let [from, to] = self.ends;
        if from.distance_squared(end) < to.distance_squared(end) {
            self.direction()
        } else {
            -self.direction()
        }
    }

    /// Whether the edge runs along a line in the given direction, either way.
    pub fn is_along(&self, direction: DVec3) -> bool {
        self.direction().cross(direction).length() < PARALLEL_TOLERANCE
    }

    /// The axis that the edge runs along, if it runs along any.
    pub fn axis(&self) -> Option<Axis> {
        Axis::ALL
            .into_iter()
            .find(|axis| self.is_along(axis.direction()))
    }
}

/// All twelve edges of a box, given by two opposite corners, four along each axis in turn.
pub fn edges_of(bounds: [DVec3; 2]) -> impl Iterator<Item = Edge> {
    Axis::ALL.into_iter().flat_map(move |along| {
        let across = match along {
            Axis::X => [Axis::Y, Axis::Z],
            Axis::Y => [Axis::X, Axis::Z],
            Axis::Z => [Axis::X, Axis::Y],
        };
        [[0, 0], [0, 1], [1, 0], [1, 1]].map(|sides| {
            let mut edge = Edge {
                ends: bounds,
                faces: across.map(Axis::direction),
            };
            for ((axis, side), face) in across.into_iter().zip(sides).zip(&mut edge.faces) {
                for end in &mut edge.ends {
                    end[axis as usize] = bounds[side][axis as usize];
                }
                if side == 0 {
                    *face = -*face;
                }
            }
            edge
        })
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_has_four_different_edges_along_each_axis() {
        let (min, max) = (DVec3::new(-1.0, 2.0, 5.0), DVec3::new(4.0, 9.0, 7.0));
        let edges: Vec<_> = edges_of([min, max]).collect();
        assert_eq!(edges.len(), 12);
        for (index, edge) in edges.iter().enumerate() {
            let along = Axis::ALL[index / 4];
            assert_eq!(edge.axis(), Some(along));
            let reach = edge.ends[1] - edge.ends[0];
            assert_eq!(reach, (max - min) * along.direction());
            assert!(edges[..index].iter().all(|other| other.ends != edge.ends));
        }
    }

    #[test]
    fn a_sloping_edge_runs_along_no_axis() {
        let slope = Edge {
            ends: [DVec3::ZERO, DVec3::new(0.0, 40.0, 30.0)],
            faces: [DVec3::X, DVec3::new(0.0, -0.6, 0.8)],
        };
        assert_eq!(slope.length(), 50.0);
        assert_eq!(slope.axis(), None);
        assert!(slope.is_along(DVec3::new(0.0, -0.8, -0.6)));
        for (end, along) in slope.ends.into_iter().zip([0.2, -0.2]) {
            let expected = DVec3::new(0.0, 4.0, 3.0) * along;
            assert!(slope.leaving(end).abs_diff_eq(expected, 1e-12));
        }
    }

    #[test]
    fn the_faces_beside_an_edge_look_away_from_the_box() {
        let (min, max) = (DVec3::new(-1.0, 2.0, 5.0), DVec3::new(4.0, 9.0, 7.0));
        let middle = (min + max) / 2.0;
        for edge in edges_of([min, max]) {
            let [a, b] = edge.faces;
            assert_eq!(a.dot(b), 0.0);
            for face in edge.faces {
                assert_eq!(face.dot(edge.direction()), 0.0);
                assert!((edge.ends[0] - middle).dot(face) > 0.0);
            }
        }
    }
}
