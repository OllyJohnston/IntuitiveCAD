//! Rounding and bevelling the straight edges between the flat faces of a body, and how far that can go.

use std::f64::consts::FRAC_PI_2;

use glam::DVec3;
use serde::{Deserialize, Serialize};

/// Points closer together than this many millimetres are the same.
const SAME: f64 = 1e-5;
/// The sine of the angle between two faces below which there is no edge between them to speak of.
const SMOOTH: f64 = 2e-3;
/// How much of the most that there is room for can be used. All of it would leave nothing of a face.
const USABLE: f64 = 1.0 - 1e-4;

/// What becomes of an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    /// Part of a circle, with its radius as the size.
    Round,
    /// A flat side that takes as much, which is the size, off both of the faces.
    Bevel,
}

impl Blend {
    pub const ALL: [Self; 2] = [Self::Round, Self::Bevel];

    /// What it is, as a command.
    pub fn name(self) -> &'static str {
        match self {
            Self::Round => "Round",
            Self::Bevel => "Bevel",
        }
    }
}

/// Names a straight edge by the faces that it lies between, as those keep their numbers for longer
/// than it does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeRef {
    /// The lower number first.
    between: [u32; 2],
    /// Which one it is of those between the same two faces, which are all on one line.
    nth: u32,
}

/// Edges of one body that are given the same size together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blending {
    pub edges: Vec<EdgeRef>,
    pub blend: Blend,
    /// In millimetres.
    pub size: f64,
}

/// One edge of a flat face.
#[derive(Clone, Debug)]
pub struct Border {
    pub face: u32,
    pub edge: u32,
    /// Its ends if it is straight, or else as many points along it as it takes.
    pub points: Vec<DVec3>,
    /// Which way the face looks.
    pub look: DVec3,
    /// Whether the face is on the left of it, as seen from outside and going along the points.
    pub is_left: bool,
}

impl Border {
    /// The straight lines that it is drawn as.
    pub fn pieces(&self) -> impl Iterator<Item = [DVec3; 2]> {
        self.points.array_windows().copied()
    }

    /// Whether this is the other one, or what is left of it.
    fn is_part_of(&self, other: &Self) -> bool {
        let is_on = |point: &DVec3| other.pieces().any(|piece| away(*point, piece) < SAME);
        self.face == other.face && self.points.iter().all(is_on)
    }

    fn is_straight(&self) -> bool {
        self.points.len() == 2
    }

    fn ends(&self) -> [DVec3; 2] {
        [self.points[0], self.points[self.points.len() - 1]]
    }

    /// Which way the face is from a piece of it that goes this way.
    fn inwards(&self, along: DVec3) -> DVec3 {
        let left = self.look.cross(along).normalize_or_zero();
        if self.is_left { left } else { -left }
    }

    /// Which way the face is from the piece of it at one of its ends.
    fn inwards_at(&self, end: usize) -> DVec3 {
        let last = self.points.len() - 1;
        let [from, to] = if end == 0 { [0, 1] } else { [last - 1, last] };
        self.inwards(self.points[to] - self.points[from])
    }
}

/// A straight edge between two flat faces.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FlatEdge {
    pub number: u32,
    pub ends: [DVec3; 2],
    faces: [u32; 2],
    /// Which way each face looks, and lies from here.
    looks: [DVec3; 2],
    inwards: [DVec3; 2],
}

impl FlatEdge {
    pub fn middle(&self) -> DVec3 {
        self.ends[0].midpoint(self.ends[1])
    }

    /// Which way the new surface comes in from the edge, right between the two faces.
    pub fn towards(&self) -> DVec3 {
        (self.inwards[0] + self.inwards[1]).normalize()
    }

    /// Half of the angle between the two faces.
    fn half_angle(&self) -> f64 {
        self.inwards[0].angle_between(self.inwards[1]) / 2.0
    }

    /// How far the middle of the new surface is from the edge, for each millimetre of its size.
    pub fn depth(&self, blend: Blend) -> f64 {
        match blend {
            Blend::Round => 1.0 / self.half_angle().sin() - 1.0,
            Blend::Bevel => self.half_angle().cos(),
        }
    }

    /// The ways to pull something to make the size larger: right in, or along either of the faces. Each
    /// comes with how far that goes for each millimetre of the size.
    pub fn ways(&self, blend: Blend) -> [(DVec3, f64); 3] {
        let setback = self.setback(blend);
        let [one, other] = self.inwards;
        [
            (self.towards(), self.depth(blend)),
            (one, setback),
            (other, setback),
        ]
    }

    /// How much is taken off each face, for each millimetre of the size.
    fn setback(&self, blend: Blend) -> f64 {
        match blend {
            Blend::Round => (FRAC_PI_2 - self.half_angle()).tan(),
            Blend::Bevel => 1.0,
        }
    }

    fn is_between(&self, faces: [u32; 2]) -> bool {
        self.faces == faces
    }
}

/// Every edge that can be rounded or bevelled, each once.
pub fn flat_edges(borders: &[Border]) -> impl Iterator<Item = FlatEdge> {
    let straight = borders.iter().enumerate();
    straight
        .filter(|(_, border)| border.is_straight())
        .filter_map(|(index, one)| {
            let mut rest = borders[index + 1..].iter();
            let other = rest.find(|other| other.edge == one.edge)?;
            let is_edge = one.face != other.face && one.look.cross(other.look).length() > SMOOTH;
            let [low, high] = if one.face < other.face {
                [one, other]
            } else {
                [other, one]
            };
            is_edge.then(|| FlatEdge {
                number: one.edge,
                ends: one.ends(),
                faces: [low.face, high.face],
                looks: [low.look, high.look],
                inwards: [low, high].map(|border| border.inwards_at(0)),
            })
        })
}

/// Those between the same two faces, in the order that they are in on the line between those.
fn all_between(borders: &[Border], faces: [u32; 2]) -> Vec<FlatEdge> {
    let mut edges: Vec<_> = flat_edges(borders)
        .filter(|edge| edge.is_between(faces))
        .collect();
    let along = |edge: &FlatEdge| {
        let [low, high] = edge.looks;
        edge.middle().dot(low.cross(high))
    };
    edges.sort_by(|a, b| along(a).total_cmp(&along(b)));
    edges
}

/// How far a point is from a straight line between two others.
fn away(point: DVec3, [from, to]: [DVec3; 2]) -> f64 {
    let along = to - from;
    let share = (point - from).dot(along) / along.length_squared();
    point.distance(from + along * share.clamp(0.0, 1.0))
}

/// What goes round the surfaces that a body got by rounding or bevelling edges of it, out of what went
/// round its flat faces before and what does now.
pub fn around_new<'a>(before: &[Border], now: &'a [Border]) -> impl Iterator<Item = &'a Border> {
    let is_old = |border: &Border| {
        let mut old = before.iter();
        old.any(|old| old.edge == border.edge || border.is_part_of(old))
    };
    now.iter().filter(move |border| {
        let is_bevel = before.iter().all(|old| old.face != border.face);
        // A line with only one flat face beside it goes along something round.
        let beside = now.iter().filter(|other| other.edge == border.edge);
        is_bevel || (!is_old(border) && beside.count() == 1)
    })
}

/// The name for an edge that has this number, if it can be rounded or bevelled.
pub fn ref_to(borders: &[Border], number: u32) -> Option<EdgeRef> {
    let edge = flat_edges(borders).find(|edge| edge.number == number)?;
    let between = edge.faces;
    let all = all_between(borders, between);
    let nth = all.iter().position(|edge| edge.number == number)?;
    Some(EdgeRef {
        between,
        nth: u32::try_from(nth).ok()?,
    })
}

/// The edge that has this name.
pub fn edge_at(borders: &[Border], at: EdgeRef) -> Option<FlatEdge> {
    let all = all_between(borders, at.between);
    all.get(at.nth as usize).copied()
}

/// The largest size that there is room for on all of the faces beside these edges, at most.
pub fn most(borders: &[Border], edges: &[FlatEdge], blend: Blend) -> f64 {
    let mut faces: Vec<_> = edges.iter().flat_map(|edge| edge.faces).collect();
    faces.sort_unstable();
    faces.dedup();
    let room = |face: u32| {
        let own: Vec<_> = borders
            .iter()
            .filter(|border| border.face == face)
            .collect();
        Outline::new(own, edges, blend).room()
    };
    let most = faces.into_iter().map(room).fold(f64::INFINITY, f64::min);
    most * USABLE
}

/// All that goes round one face, some of which moves inwards as the size of its edge grows.
struct Outline<'a> {
    /// Each with how far it moves for each millimetre of the size.
    borders: Vec<(&'a Border, f64)>,
}

impl<'a> Outline<'a> {
    fn new(borders: Vec<&'a Border>, edges: &[FlatEdge], blend: Blend) -> Self {
        let speed = |border: &Border| {
            let chosen = edges.iter().find(|edge| edge.number == border.edge);
            chosen.map_or(0.0, |edge| edge.setback(blend))
        };
        let borders = borders.into_iter();
        Self {
            borders: borders.map(|border| (border, speed(border))).collect(),
        }
    }

    /// The size at which some part of the outline first disappears, or runs into another.
    fn room(&self) -> f64 {
        let all = 0..self.borders.len();
        all.flat_map(|index| [self.until_gone(index), self.until_in_the_way(index)])
            .fold(f64::INFINITY, f64::min)
    }

    /// How the point at one end of a border moves, for each millimetre of the size.
    fn velocity(&self, index: usize, end: usize) -> DVec3 {
        let (border, speed) = self.borders[index];
        let inwards = border.inwards_at(end);
        let at = border.ends()[end];
        let next = self
            .borders
            .iter()
            .enumerate()
            .find_map(|(other, (next, by))| {
                let ends = next.ends();
                let there = (0..2).find(|&end| ends[end].distance(at) < SAME)?;
                (other != index).then(|| (next.inwards_at(there), *by))
            });
        let Some((other, by)) = next else {
            return inwards * speed;
        };
        // It has to stay on both, which are lines that each go in at their own speed.
        let across = (other - inwards * other.dot(inwards)).normalize_or_zero();
        let slant = across.dot(other);
        if slant < SMOOTH {
            return inwards * speed;
        }
        inwards * speed + across * (by - speed * other.dot(inwards)) / slant
    }

    /// The size at which nothing is left of a straight border between the two beside it.
    fn until_gone(&self, index: usize) -> f64 {
        let (border, _) = self.borders[index];
        if !border.is_straight() {
            return f64::INFINITY;
        }
        let [from, to] = border.ends();
        let along = (to - from).normalize_or_zero();
        let grows = (self.velocity(index, 1) - self.velocity(index, 0)).dot(along);
        size_after(from.distance(to), -grows)
    }

    /// The size at which a border comes to any other part of the outline that is in front of it.
    fn until_in_the_way(&self, index: usize) -> f64 {
        let (border, speed) = self.borders[index];
        if speed == 0.0 {
            return f64::INFINITY;
        }
        let [from, to] = border.ends();
        let along = (to - from).normalize_or_zero();
        let length = from.distance(to);
        let inwards = border.inwards_at(0);
        let others = (0..self.borders.len()).filter(|&other| other != index);
        others
            .flat_map(|other| self.points_in_front(other, [from, along], length))
            .map(|(point, velocity)| {
                let ahead = (point - from).dot(inwards);
                if ahead < SAME {
                    return f64::INFINITY;
                }
                size_after(ahead, speed - velocity.dot(inwards))
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// The points of a border that lie straight across from a line, and how each of them moves.
    fn points_in_front(
        &self,
        index: usize,
        [from, along]: [DVec3; 2],
        length: f64,
    ) -> Vec<(DVec3, DVec3)> {
        let (border, speed) = self.borders[index];
        let last = border.points.len() - 1;
        let place = |point: DVec3| (point - from).dot(along);
        let is_across = |point: DVec3| (-SAME..=length + SAME).contains(&place(point));
        let own = border.points.iter().enumerate().map(|(at, &point)| {
            let velocity = match at {
                0 => self.velocity(index, 0),
                at if at == last => self.velocity(index, 1),
                _ => border.inwards(border.points[at + 1] - border.points[at - 1]) * speed,
            };
            (point, velocity)
        });
        // One that goes past an end of the line has none of its own there.
        let pieces = border.points.array_windows::<2>();
        let passing = pieces.flat_map(|&[start, end]| {
            [0.0, length].into_iter().filter_map(move |at| {
                let part = (at - place(start)) / (place(end) - place(start));
                let is_on_it = part > 0.0 && part < 1.0;
                is_on_it.then(|| (start.lerp(end, part), border.inwards(end - start) * speed))
            })
        });
        own.chain(passing)
            .filter(|(point, _)| is_across(*point))
            .collect()
    }
}

/// How large the size is once two parts this far apart have met, if they ever do.
fn size_after(distance: f64, closing: f64) -> f64 {
    if closing > SAME {
        distance / closing
    } else {
        f64::INFINITY
    }
}

/// Bodies made by hand, to test against.
#[cfg(test)]
pub mod test_support {
    use super::super::axes::Axis;
    use super::*;

    /// All that goes round the sides of a box with its lowest corner at the origin.
    pub fn box_borders(size: DVec3) -> Vec<Border> {
        let mut middles: Vec<DVec3> = Vec::new();
        let mut borders = Vec::new();
        for (index, axis) in Axis::ALL.into_iter().enumerate() {
            let u = Axis::ALL[(index + 1) % 3].direction();
            let v = Axis::ALL[(index + 2) % 3].direction();
            for (is_far, look) in [(false, -axis.direction()), (true, axis.direction())] {
                let base = if is_far {
                    axis.direction()
                } else {
                    DVec3::ZERO
                };
                let corners = [base, base + u, base + u + v, base + v].map(|at| at * size);
                for side in 0..4 {
                    let points = vec![corners[side], corners[(side + 1) % 4]];
                    let middle = points[0].midpoint(points[1]);
                    let known = middles.iter().position(|known| *known == middle);
                    let edge = known.unwrap_or_else(|| {
                        middles.push(middle);
                        middles.len() - 1
                    });
                    borders.push(Border {
                        face: (2 * index + usize::from(is_far)) as u32,
                        edge: edge as u32,
                        points,
                        look,
                        is_left: is_far,
                    });
                }
            }
        }
        borders
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The borders of a flat face that looks along Z, with its corners in anticlockwise order. Side
    /// `n` is edge `n`, and beyond each of them is a face that looks straight out.
    fn plate(corners: &[[f64; 2]]) -> Vec<Border> {
        let at = |index: usize| {
            let [x, y] = corners[index % corners.len()];
            DVec3::new(x, y, 0.0)
        };
        let sides = (0..corners.len()).flat_map(|side| {
            let points = vec![at(side), at(side + 1)];
            let number = u32::try_from(side).expect("few");
            let along = points[1] - points[0];
            let own = Border {
                face: 100,
                edge: number,
                points: points.clone(),
                look: DVec3::Z,
                is_left: true,
            };
            let beyond = Border {
                face: number,
                edge: number,
                points,
                look: along.cross(DVec3::Z).normalize(),
                is_left: false,
            };
            [own, beyond]
        });
        sides.collect()
    }

    /// The most for some sides of a plate, as far as the plate itself goes.
    fn most_on(corners: &[[f64; 2]], sides: &[u32], blend: Blend) -> f64 {
        let borders = plate(corners);
        let edges: Vec<_> = flat_edges(&borders)
            .filter(|edge| sides.contains(&edge.number))
            .collect();
        assert_eq!(edges.len(), sides.len());
        let own = borders.iter().filter(|border| border.face == 100).collect();
        Outline::new(own, &edges, blend).room()
    }

    fn assert_most(corners: &[[f64; 2]], sides: &[u32], expected: f64) {
        for blend in Blend::ALL {
            let most = most_on(corners, sides, blend);
            assert!(
                (most - expected).abs() < 1e-9,
                "{sides:?} {blend:?}: {most}"
            );
        }
    }

    const BOARD: [[f64; 2]; 4] = [[0.0, 0.0], [100.0, 0.0], [100.0, 40.0], [0.0, 40.0]];

    #[test]
    fn an_edge_can_take_all_of_a_face_and_two_opposite_ones_half_each() {
        assert_most(&BOARD, &[0], 40.0);
        assert_most(&BOARD, &[1], 100.0);
        assert_most(&BOARD, &[0, 2], 20.0);
        assert_most(&BOARD, &[1, 3], 50.0);
        assert_most(&BOARD, &[0, 1], 40.0);
        assert_most(&BOARD, &[0, 1, 2, 3], 20.0);
    }

    #[test]
    fn all_sides_of_a_triangle_can_go_as_far_as_the_circle_inside_it() {
        let triangle = [[0.0, 0.0], [40.0, 0.0], [0.0, 30.0]];
        assert_most(&triangle, &[0, 1, 2], 10.0);
        assert_most(&triangle, &[0], 30.0);
    }

    #[test]
    fn a_corner_that_sticks_into_a_face_is_in_the_way() {
        let bracket = [
            [0.0, 0.0],
            [100.0, 0.0],
            [100.0, 10.0],
            [15.0, 10.0],
            [15.0, 60.0],
            [0.0, 60.0],
        ];
        assert_most(&bracket, &[0], 10.0);
        assert_most(&bracket, &[5], 15.0);
        // The far side goes past the end of this one, so no corner of it is straight across.
        let notched = [
            [0.0, 0.0],
            [50.0, 0.0],
            [50.0, 5.0],
            [80.0, 30.0],
            [-10.0, 30.0],
            [-10.0, 20.0],
            [0.0, 20.0],
        ];
        assert_most(&notched, &[0], 5.0);
    }

    #[test]
    fn a_sharper_edge_leaves_less_room_to_round_but_not_to_bevel() {
        let mut borders = plate(&BOARD);
        for border in &mut borders {
            if border.face == 0 {
                // It slopes back underneath, which leaves an angle of 60 degrees.
                border.look = DVec3::new(0.0, -(0.75_f64.sqrt()), -0.5);
            }
        }
        let edge = flat_edges(&borders).find(|edge| edge.number == 0);
        let edge = edge.expect("still an edge");
        assert!((edge.half_angle().to_degrees() - 30.0).abs() < 1e-9);
        assert!((edge.setback(Blend::Round) - 3.0_f64.sqrt()).abs() < 1e-9);
        assert_eq!(edge.setback(Blend::Bevel), 1.0);
        // The middle of the round is as far from the middle of its circle as from the edge.
        assert!((edge.depth(Blend::Round) - 1.0).abs() < 1e-9);
    }

    #[test]
    fn edges_between_the_same_faces_are_told_apart_by_their_order() {
        // Two pieces of one line, listed the wrong way round.
        let piece = |edge: u32, from: f64, to: f64| {
            let points = vec![DVec3::X * from, DVec3::X * to];
            let side = |face: u32, look: DVec3, is_left: bool| Border {
                face,
                edge,
                points: points.clone(),
                look,
                is_left,
            };
            [side(4, DVec3::Z, true), side(2, -DVec3::Y, false)]
        };
        let borders = [piece(8, 60.0, 90.0), piece(9, 0.0, 30.0)].concat();
        let names = [8, 9].map(|edge| ref_to(&borders, edge).expect("an edge"));
        assert_ne!(names[0], names[1]);
        for (name, edge) in names.into_iter().zip([8, 9]) {
            assert_eq!(edge_at(&borders, name).map(|edge| edge.number), Some(edge));
        }
        let turned_round = [piece(3, 0.0, 30.0), piece(7, 60.0, 90.0)].concat();
        let after = names.map(|name| edge_at(&turned_round, name).map(|edge| edge.number));
        assert_eq!(after, [Some(7), Some(3)]);
        assert_eq!(ref_to(&borders, 5), None);
        assert_eq!(edge_at(&borders[..2], names[1]), None);
    }

    #[test]
    fn smooth_and_curved_edges_are_left_alone() {
        let mut smooth = plate(&BOARD);
        smooth[1].look = DVec3::Z;
        // One that bends has more points.
        smooth[2].points.insert(1, DVec3::new(101.0, 20.0, 0.0));
        smooth[3].points = smooth[2].points.clone();
        let left: Vec<_> = flat_edges(&smooth).map(|edge| edge.number).collect();
        assert_eq!(left, [2, 3]);
    }
}
