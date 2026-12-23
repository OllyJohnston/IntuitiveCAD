//! Sorts the triangles of a mesh into nested boxes, so that a ray need only try the few near it.

use glam::DVec3;

use super::picking::{Ray, distance_to_triangle};

/// Boxes with no more triangles than this are not divided any further.
const LEAF: usize = 4;

/// How much wider to make each box, as a share of how far out it is and at least in millimetres, so
/// that rays along its sides never slip past.
const MARGIN: f64 = 1e-6;

/// Boxes within boxes. The first holds everything, and each is followed by its first half.
#[derive(Clone, Debug, Default)]
pub struct TriangleTree {
    nodes: Vec<Node>,
}

#[derive(Clone, Debug)]
struct Node {
    bounds: [DVec3; 2],
    contents: Contents,
}

#[derive(Clone, Debug)]
enum Contents {
    /// Where the second half is among the nodes.
    Halves {
        second: usize,
    },
    Triangles {
        first: usize,
        count: usize,
    },
}

/// Where a ray first meets some triangles.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// How far along the ray.
    pub distance: f64,
    /// The place of the triangle among the others.
    pub triangle: usize,
}

impl Hit {
    /// Tries triangles one by one, given the corners of each by its place.
    pub fn nearest(
        ray: Ray,
        triangles: impl Iterator<Item = usize>,
        corners: impl Fn(usize) -> [DVec3; 3],
    ) -> Option<Self> {
        triangles
            .filter_map(|triangle| {
                let distance = distance_to_triangle(ray, corners(triangle))?;
                Some(Self { distance, triangle })
            })
            .min_by(|a, b| a.distance.total_cmp(&b.distance))
    }
}

impl TriangleTree {
    /// Sorts `triangles` into the order that the tree finds them in.
    pub fn sort<T>(triangles: &mut [T], corners: impl Fn(&T) -> [DVec3; 3]) -> Self {
        let mut tree = Self::default();
        if !triangles.is_empty() {
            tree.divide(triangles, 0, &corners);
        }
        tree
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }

    /// The box around every triangle.
    pub fn bounds(&self) -> Option<[DVec3; 2]> {
        self.nodes.first().map(|node| node.bounds)
    }

    /// Follows the triangles somewhere else.
    pub fn shift(&mut self, by: DVec3) {
        for node in &mut self.nodes {
            let moved = node.bounds.map(|corner| corner + by);
            node.bounds = with_margin(moved);
        }
    }

    fn divide<T>(
        &mut self,
        triangles: &mut [T],
        first: usize,
        corners: &impl Fn(&T) -> [DVec3; 3],
    ) {
        let bounds = bounds_of(triangles.iter().flat_map(corners));
        let count = triangles.len();
        let index = self.nodes.len();
        self.nodes.push(Node {
            bounds,
            contents: Contents::Triangles { first, count },
        });
        if count <= LEAF {
            return;
        }
        let middle = |triangle: &T| corners(triangle).into_iter().sum::<DVec3>();
        let [min, max] = bounds_of(triangles.iter().map(middle));
        let longest = (max - min).max_position();
        let half = count / 2;
        triangles.select_nth_unstable_by(half, |a, b| {
            middle(a)[longest].total_cmp(&middle(b)[longest])
        });
        let (before, after) = triangles.split_at_mut(half);
        self.divide(before, first, corners);
        self.nodes[index].contents = Contents::Halves {
            second: self.nodes.len(),
        };
        self.divide(after, first + half, corners);
    }

    /// The nearest triangle along the ray, given the corners of each one by its place.
    pub fn nearest(&self, ray: Ray, corners: impl Fn(usize) -> [DVec3; 3]) -> Option<Hit> {
        let enters = |index: usize| ray.enters(self.nodes[index].bounds);
        let mut nearest: Option<Hit> = None;
        let mut waiting = Vec::new();
        if !self.nodes.is_empty() {
            waiting.extend(enters(0).map(|distance| (distance, 0)));
        }
        while let Some((distance, index)) = waiting.pop() {
            if nearest.is_some_and(|hit| distance > hit.distance) {
                continue;
            }
            match self.nodes[index].contents {
                Contents::Triangles { first, count } => {
                    let hit = Hit::nearest(ray, first..first + count, &corners);
                    let nearer = |hit: &Hit| nearest.is_none_or(|old| hit.distance < old.distance);
                    nearest = hit.filter(nearer).or(nearest);
                }
                Contents::Halves { second } => {
                    let mut halves = [index + 1, second].map(|half| Some((enters(half)?, half)));
                    // The nearer one goes last, to be looked into first.
                    if let [Some((a, _)), Some((b, _))] = halves
                        && a < b
                    {
                        halves.reverse();
                    }
                    waiting.extend(halves.into_iter().flatten());
                }
            }
        }
        nearest
    }
}

/// The box around some points, and a little more.
fn bounds_of(points: impl Iterator<Item = DVec3>) -> [DVec3; 2] {
    let empty = [DVec3::INFINITY, DVec3::NEG_INFINITY];
    let [min, max] = points.fold(empty, |[min, max], point| [min.min(point), max.max(point)]);
    with_margin([min, max])
}

fn with_margin([min, max]: [DVec3; 2]) -> [DVec3; 2] {
    let largest = min.abs().max(max.abs()).max_element();
    let margin = DVec3::splat(MARGIN * (1.0 + largest));
    [min - margin, max + margin]
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;

    use super::*;

    /// A bumpy sheet of small triangles, with level and upright rays along its lines as well.
    fn hills(side: usize) -> Vec<[DVec3; 3]> {
        let at = |x: usize, y: usize| {
            let height = ((x * 7 + y * 13) % 5) as f64;
            DVec3::new(x as f64, y as f64, height)
        };
        (0..side * side)
            .flat_map(|index| {
                let (x, y) = (index % side, index / side);
                let [a, b, c, d] = [at(x, y), at(x + 1, y), at(x + 1, y + 1), at(x, y + 1)];
                [[a, b, c], [a, c, d]]
            })
            .collect()
    }

    fn rays() -> impl Iterator<Item = Ray> {
        (0..400).map(|index| {
            let spread = |step: usize| (index * step % 41) as f64;
            let origin = DVec3::new(spread(3), spread(17), 30.0);
            let direction = match index % 3 {
                0 => -DVec3::Z,
                1 => DVec3::new(spread(5) - 20.0, spread(11) - 20.0, -30.0).normalize(),
                _ => {
                    return Ray {
                        origin: DVec3::new(-5.0, spread(7), 2.0),
                        direction: DVec3::X,
                    };
                }
            };
            Ray { origin, direction }
        })
    }

    #[test]
    fn finds_just_what_trying_every_triangle_would() {
        for side in [1, 2, 40] {
            let mut triangles = hills(side);
            let everything = triangles.clone();
            let tree = TriangleTree::sort(&mut triangles, |triangle| *triangle);
            assert_eq!(triangles.len(), everything.len());
            let mut hits = 0;
            for ray in rays() {
                let tried = everything
                    .iter()
                    .filter_map(|t| distance_to_triangle(ray, *t));
                let expected = tried.min_by(f64::total_cmp);
                let hit = tree.nearest(ray, |index| triangles[index]);
                assert_eq!(hit.map(|hit| hit.distance), expected, "{ray:?}");
                let again = hit.and_then(|hit| distance_to_triangle(ray, triangles[hit.triangle]));
                assert_eq!(again, expected, "a different triangle: {ray:?}");
                hits += usize::from(expected.is_some());
            }
            assert!(hits > 0);
        }
    }

    #[test]
    fn tries_only_a_few_of_many_triangles() {
        let mut triangles = hills(200);
        let tree = TriangleTree::sort(&mut triangles, |triangle| *triangle);
        let tried = Cell::new(0);
        let rays: Vec<_> = rays().filter(|ray| ray.direction.z < 0.0).collect();
        for &ray in &rays {
            tree.nearest(ray, |index| {
                tried.set(tried.get() + 1);
                triangles[index]
            });
        }
        let count = rays.len();
        assert_eq!(triangles.len(), 80_000);
        assert!(
            tried.get() > 0 && tried.get() < 100 * count,
            "{tried:?} for {count}"
        );
    }

    #[test]
    fn nothing_is_found_among_no_triangles() {
        let tree = TriangleTree::sort(&mut [], |triangle: &[DVec3; 3]| *triangle);
        let down = Ray {
            origin: DVec3::Z,
            direction: -DVec3::Z,
        };
        assert_eq!(tree.nearest(down, |_| unreachable!()), None);
    }
}
