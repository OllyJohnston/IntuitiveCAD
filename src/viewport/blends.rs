//! Rounding and bevelling the edges of a body, and how far that can go: the straight ones between flat
//! faces, and the rims where a round side meets a flat face square on.

use std::f64::consts::{FRAC_PI_2, TAU};
use std::ops::Range;
use std::sync::Arc;

use glam::{DMat3, DVec2, DVec3};
use serde::{Deserialize, Serialize};

use super::mirror::is_reflected;
use super::outline::{self, Side};

/// Points closer together than this many millimetres are the same.
const SAME: f64 = 1e-5;
/// The sine of the angle between two faces, or two edges, below which one runs smoothly on into the
/// other.
const SMOOTH: f64 = 2e-3;
/// How much of the most that there is room for can be used. All of it would leave nothing of a face.
const USABLE: f64 = 1.0 - 1e-4;

/// What becomes of an edge.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Blend {
    /// Part of a circle, with its radius as the size.
    Round,
    /// A slope that takes as much, which is the size, off both of the faces.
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

/// Names an edge by the faces that it lies between, as those keep their numbers for longer than it
/// does.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EdgeRef {
    /// The lower number first.
    between: [u32; 2],
    /// Which one it is of those between the same two faces, which are all on one line or circle.
    nth: u32,
}

impl EdgeRef {
    pub fn between(self) -> [u32; 2] {
        self.between
    }

    /// Which one it is of those between the same faces.
    pub fn nth(self) -> u32 {
        self.nth
    }

    /// Another one between the same faces.
    pub fn with_nth(self, nth: u32) -> Self {
        Self { nth, ..self }
    }
}

/// Edges of one body that are given the same size together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Blending {
    pub edges: Vec<EdgeRef>,
    pub blend: Blend,
    /// In millimetres.
    pub size: f64,
}

/// Names edges that were rounded or bevelled together.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct BlendRef {
    edges: Vec<EdgeRef>,
    /// Which one it is of those with the same names, as an edge leaves its name to the next one.
    nth: u32,
}

impl BlendRef {
    pub fn count(&self) -> usize {
        self.edges.len()
    }

    /// Whether these are edges that were done like that.
    pub fn is_of(&self, blending: &Blending) -> bool {
        self.edges == blending.edges
    }
}

/// Edges that were rounded or bevelled together, and what came of them.
#[derive(Clone, Debug)]
pub struct Blended {
    pub blending: Blending,
    /// The same edges, with all that they ran on into.
    pub run: Vec<EdgeRef>,
    /// The numbers of the faces that it made.
    pub faces: Range<u32>,
    /// What went round the flat faces of the body just before.
    pub before: Arc<Vec<Border>>,
}

impl Blended {
    /// The same on a body that is somewhere else, with where each point of it is then. If `turn` makes
    /// a mirror image of it, the edges between two faces come in another order.
    pub fn on(&self, goes_to: impl Fn(DVec3) -> DVec3, turn: DMat3) -> Self {
        let mut after = self.clone();
        let is_image = is_reflected(turn);
        for border in after.borders() {
            border.look = turn * border.look;
            border.is_left ^= is_image;
            for place in border.places() {
                *place = goes_to(*place);
            }
        }
        if is_image {
            let before = Arc::clone(&after.before);
            for edge in after.blending.edges.iter_mut().chain(&mut after.run) {
                let same = edge_at(&self.before, *edge);
                let same = same.and_then(|same| ref_to(&before, same.number));
                *edge = same.unwrap_or(*edge);
            }
        }
        after
    }

    /// What went round the faces, to put it somewhere else along with the body.
    pub fn borders(&mut self) -> &mut Vec<Border> {
        Arc::make_mut(&mut self.before)
    }
}

/// The name for one of all that was done to a body.
pub fn blend_ref(all: &[Blended], index: usize) -> BlendRef {
    let edges = &all[index].blending.edges;
    let earlier = all[..index].iter();
    let same = earlier.filter(|other| other.blending.edges == *edges);
    BlendRef {
        edges: edges.clone(),
        nth: same.count() as u32,
    }
}

/// Which one of all that was done to a body has this name.
pub fn blend_at(all: &[Blended], at: &BlendRef) -> Option<usize> {
    (0..all.len()).find(|&index| blend_ref(all, index) == *at)
}

/// One edge of a flat face.
#[derive(Clone, Debug)]
pub struct Border {
    pub face: u32,
    /// The face on the other side.
    pub beside: Option<u32>,
    pub edge: u32,
    /// Its ends if it is straight, or else as many points along it as it takes.
    pub points: Vec<DVec3>,
    /// Which way the face looks.
    pub look: DVec3,
    /// Whether the face is on the left of it, as seen from outside and going along the points.
    pub is_left: bool,
    /// What is on the other side, if that is round and meets the face square on.
    pub round: Option<RoundSide>,
}

/// A round side, as seen from a rim that it has or from part of one.
#[derive(Clone, Debug)]
pub struct RoundSide {
    pub face: u32,
    /// The middle of the rim, and a point from there along the axis to where the round side is.
    pub axis: [DVec3; 2],
    /// Beside the axis, where counting the parts of the rim starts.
    pub start: DVec3,
    /// The other edges that go round it, each with the point on the axis that it comes up to.
    pub others: Vec<(u32, DVec3)>,
}

impl RoundSide {
    fn along(&self) -> DVec3 {
        (self.axis[1] - self.axis[0]).normalize_or_zero()
    }

    /// Which way a point of the rim is from its middle.
    fn out(&self, point: DVec3) -> DVec3 {
        (point - self.axis[0]).normalize_or_zero()
    }

    /// How far round the rim a point is, in radians.
    fn place(&self, point: DVec3) -> f64 {
        let start = self.start - self.axis[0];
        let across = self.along().cross(start);
        let out = point - self.axis[0];
        out.dot(across).atan2(out.dot(start)).rem_euclid(TAU)
    }

    /// The size at which its edge comes to another, which may be coming the other way.
    fn room(&self, is_chosen: impl Fn(u32) -> bool) -> f64 {
        let ahead = |point: DVec3| (point - self.axis[0]).dot(self.along());
        let others = self.others.iter();
        others
            .map(|&(edge, point)| ahead(point) / if is_chosen(edge) { 2.0 } else { 1.0 })
            .fold(f64::INFINITY, f64::min)
    }
}

impl Border {
    /// Every point that says where it is, to put it somewhere else.
    pub fn places(&mut self) -> impl Iterator<Item = &mut DVec3> {
        let round = self.round.iter_mut().flat_map(|round| {
            let others = round.others.iter_mut().map(|(_, point)| point);
            round
                .axis
                .iter_mut()
                .chain([&mut round.start])
                .chain(others)
        });
        self.points.iter_mut().chain(round)
    }

    /// The straight lines that it is drawn as.
    pub fn pieces(&self) -> impl Iterator<Item = [DVec3; 2]> {
        self.points.array_windows().copied()
    }

    fn is_straight(&self) -> bool {
        self.points.len() == 2
    }

    fn ends(&self) -> [DVec3; 2] {
        [self.points[0], self.points[self.points.len() - 1]]
    }

    /// Which way it goes at a point of it, if it is straight or a rim.
    fn direction_at(&self, point: DVec3) -> DVec3 {
        let chord = |from: usize| (self.points[from + 1] - self.points[from]).normalize_or_zero();
        let Some(round) = self.round.as_ref().filter(|_| !self.is_straight()) else {
            return chord(0);
        };
        let round_it = |point: DVec3| round.along().cross(round.out(point));
        round_it(point) * round_it(self.points[0]).dot(chord(0)).signum()
    }

    /// Which way the face is from a point of it, if it is straight or a rim.
    fn inwards_at(&self, point: DVec3) -> DVec3 {
        let left = self.look.cross(self.direction_at(point));
        if self.is_left { left } else { -left }
    }

    /// The same as a side of an outline, on a plane with these two directions.
    fn side(&self, [across, up]: [DVec3; 2], speed: f64) -> Side {
        let points = self.points.iter();
        let points = points.map(|point| DVec2::new(point.dot(across), point.dot(up)));
        let mut points: Vec<_> = points.collect();
        if !self.is_left {
            points.reverse();
        }
        Side { points, speed }
    }
}

/// An edge that can be rounded or bevelled.
#[derive(Clone, Copy, Debug)]
pub struct SharpEdge<'a> {
    pub number: u32,
    border: &'a Border,
    beside: Beside<'a>,
}

/// What is on the other side of an edge from a flat face.
#[derive(Clone, Copy, Debug)]
enum Beside<'a> {
    Flat(&'a Border),
    Round(&'a RoundSide),
}

/// One point of an edge, and which way each of the faces beside it lies from there.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Spot {
    pub at: DVec3,
    inwards: [DVec3; 2],
}

impl<'a> SharpEdge<'a> {
    fn faces(&self) -> [u32; 2] {
        let other = match self.beside {
            Beside::Flat(border) => border.face,
            Beside::Round(round) => round.face,
        };
        let face = self.border.face;
        [face.min(other), face.max(other)]
    }

    /// The straight lines that it is drawn as.
    pub fn pieces(&self) -> impl Iterator<Item = [DVec3; 2]> + 'a {
        self.border.pieces()
    }

    /// Halfway along it if it is straight, or else as near to a point as it comes.
    pub fn spot(&self, near: DVec3) -> Spot {
        let border = self.border;
        let at = if border.is_straight() {
            border.points[0].midpoint(border.points[1])
        } else {
            let points = border.points.iter().copied();
            let nearest = points.min_by(|a, b| {
                let away = |point: &DVec3| point.distance_squared(near);
                away(a).total_cmp(&away(b))
            });
            nearest.unwrap_or(near)
        };
        let beside = match self.beside {
            Beside::Flat(other) => other.inwards_at(at),
            Beside::Round(round) => round.along(),
        };
        Spot {
            at,
            inwards: [border.inwards_at(at), beside],
        }
    }

    /// Any point of it, as good as all others.
    pub fn middle(&self) -> Spot {
        self.spot(self.border.points[self.border.points.len() / 2])
    }

    /// Where it comes among those between the same two faces.
    fn order(&self) -> f64 {
        match self.beside {
            Beside::Flat(other) => {
                let (low, high) = if self.border.face < other.face {
                    (self.border, other)
                } else {
                    (other, self.border)
                };
                self.middle().at.dot(low.look.cross(high.look))
            }
            Beside::Round(round) => round.place(self.middle().at),
        }
    }

    /// Whether this runs smoothly on into another edge of the same face at one of its ends.
    fn runs_into(&self, other: &Self) -> bool {
        let is_round = |edge: &Self| matches!(edge.beside, Beside::Round(_));
        if !is_round(self) && !is_round(other) {
            return false;
        }
        let borders = |edge: &Self| {
            let beside = match edge.beside {
                Beside::Flat(border) => Some(border),
                Beside::Round(_) => None,
            };
            [Some(edge.border), beside].into_iter().flatten()
        };
        borders(self).any(|own| {
            borders(other)
                .filter(|other| other.face == own.face)
                .any(|other| {
                    let ends = own.ends().into_iter();
                    let mut met = ends.filter(|end| {
                        let mut theirs = other.ends().into_iter();
                        theirs.any(|their| their.distance(*end) < SAME)
                    });
                    met.any(|at| {
                        let ways = [own, other].map(|border| border.inwards_at(at));
                        ways[0].cross(ways[1]).length() < SMOOTH && ways[0].dot(ways[1]) > 0.0
                    })
                })
        })
    }
}

impl Spot {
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
}

/// Every edge that can be rounded or bevelled, each once.
pub fn sharp_edges(borders: &[Border]) -> impl Iterator<Item = SharpEdge<'_>> {
    borders.iter().enumerate().filter_map(|(index, border)| {
        let beside = if let Some(round) = &border.round {
            Beside::Round(round)
        } else {
            let mut rest = borders[index + 1..].iter();
            let other = rest.find(|other| other.edge == border.edge)?;
            let is_edge = border.is_straight()
                && border.face != other.face
                && border.look.cross(other.look).length() > SMOOTH;
            is_edge.then_some(Beside::Flat(other))?
        };
        Some(SharpEdge {
            number: border.edge,
            border,
            beside,
        })
    })
}

/// Those between the same two faces, in the order that they are in on the line or circle there.
fn all_between(borders: &[Border], faces: [u32; 2]) -> Vec<SharpEdge<'_>> {
    let mut edges: Vec<_> = sharp_edges(borders)
        .filter(|edge| edge.faces() == faces)
        .collect();
    edges.sort_by(|a, b| a.order().total_cmp(&b.order()));
    edges
}

/// These edges together with all that any of them runs smoothly on into, which always go along.
pub fn with_runs<'a>(borders: &'a [Border], mut edges: Vec<SharpEdge<'a>>) -> Vec<SharpEdge<'a>> {
    let all: Vec<_> = sharp_edges(borders).collect();
    let mut next = 0;
    while let Some(edge) = edges.get(next).copied() {
        let further = all.iter().filter(|other| edge.runs_into(other));
        for other in further {
            if edges.iter().all(|edge| edge.number != other.number) {
                edges.push(*other);
            }
        }
        next += 1;
    }
    edges
}

/// The edges that go round a face and can be rounded or bevelled.
pub fn around(borders: &[Border], face: u32) -> impl Iterator<Item = SharpEdge<'_>> {
    sharp_edges(borders).filter(move |edge| edge.faces().contains(&face))
}

/// What goes round some of the faces of a body, whether those are flat or not, each edge once.
pub fn around_all<'a>(
    borders: &'a [Border],
    faces: &Range<u32>,
) -> impl Iterator<Item = &'a Border> {
    borders.iter().filter(move |border| {
        let is_beside = border.beside.is_some_and(|beside| faces.contains(&beside));
        // A flat one has it for its own as well.
        let is_own = |own: &Border| own.edge == border.edge && faces.contains(&own.face);
        is_own(border) || (is_beside && !borders.iter().any(is_own))
    })
}

/// The name for an edge that has this number, if it can be rounded or bevelled.
pub fn ref_to(borders: &[Border], number: u32) -> Option<EdgeRef> {
    let edge = sharp_edges(borders).find(|edge| edge.number == number)?;
    let between = edge.faces();
    let all = all_between(borders, between);
    let nth = all.iter().position(|edge| edge.number == number)?;
    Some(EdgeRef {
        between,
        nth: u32::try_from(nth).ok()?,
    })
}

/// The edge that has this name.
pub fn edge_at(borders: &[Border], at: EdgeRef) -> Option<SharpEdge<'_>> {
    let all = all_between(borders, at.between);
    all.get(at.nth as usize).copied()
}

/// The largest size that there is room for on all of the faces beside these edges, at most.
pub fn most(borders: &[Border], edges: &[SharpEdge], blend: Blend) -> f64 {
    let chosen = |number: u32| edges.iter().find(|edge| edge.number == number);
    let rounds = edges.iter().filter_map(|edge| match edge.beside {
        Beside::Flat(_) => None,
        Beside::Round(round) => Some(round.room(|other| chosen(other).is_some())),
    });
    let mut faces: Vec<_> = edges.iter().flat_map(SharpEdge::faces).collect();
    faces.sort_unstable();
    faces.dedup();
    let flats = faces.into_iter().map(|face| {
        let own: Vec<_> = borders
            .iter()
            .filter(|border| border.face == face)
            .collect();
        let speed =
            |border: &Border| chosen(border.edge).map_or(0.0, |edge| edge.middle().setback(blend));
        flat_room(&own, speed)
    });
    flats.chain(rounds).fold(f64::INFINITY, f64::min) * USABLE
}

/// The size at which a flat face no longer holds together, with how far each of the borders that go
/// round it moves inwards for each millimetre of that.
fn flat_room(borders: &[&Border], speed: impl Fn(&Border) -> f64) -> f64 {
    let Some(first) = borders.first() else {
        return f64::INFINITY;
    };
    let across = first.look.any_orthonormal_vector();
    let axes = [across, first.look.cross(across)];
    let sides = borders.iter();
    let sides: Vec<_> = sides
        .map(|border| border.side(axes, speed(border)))
        .collect();
    outline::room(&sides)
}

/// Bodies made by hand, to test against.
#[cfg(test)]
pub mod test_support {
    use super::super::axes::Axis;
    use super::*;

    /// What goes round the ends of an upright cylinder on the origin. Its round side is face 1, and the
    /// rims are edges 6 and 7.
    pub fn rod_borders(radius: f64, height: f64) -> Vec<Border> {
        let rim = |edge: u32, at: f64, other: f64| Border {
            face: edge,
            beside: None,
            edge,
            points: (0..=64)
                .map(|step| {
                    let out = DVec2::from_angle(TAU * f64::from(step % 64) / 64.0) * radius;
                    out.extend(at)
                })
                .collect(),
            look: DVec3::Z * (at - other).signum(),
            is_left: at > other,
            round: Some(RoundSide {
                face: 1,
                axis: [DVec3::Z * at, DVec3::Z * other],
                start: DVec3::new(radius, 0.0, at),
                others: vec![(13 - edge, DVec3::Z * other)],
            }),
        };
        vec![rim(6, 0.0, height), rim(7, height, 0.0)]
    }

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
                        beside: None,
                        edge: edge as u32,
                        points,
                        look,
                        is_left: is_far,
                        round: None,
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
                beside: None,
                edge: number,
                points: points.clone(),
                look: DVec3::Z,
                is_left: true,
                round: None,
            };
            let beyond = Border {
                face: number,
                beside: None,
                edge: number,
                points,
                look: along.cross(DVec3::Z).normalize(),
                is_left: false,
                round: None,
            };
            [own, beyond]
        });
        sides.collect()
    }

    /// The most for some sides of a plate, as far as the plate itself goes.
    fn most_on(corners: &[[f64; 2]], sides: &[u32], blend: Blend) -> f64 {
        let borders = plate(corners);
        let edges: Vec<_> = sharp_edges(&borders)
            .filter(|edge| sides.contains(&edge.number))
            .collect();
        assert_eq!(edges.len(), sides.len());
        let own: Vec<_> = borders.iter().filter(|border| border.face == 100).collect();
        flat_room(&own, |border| {
            let is_chosen = sides.contains(&border.edge);
            if is_chosen {
                edges[0].middle().setback(blend)
            } else {
                0.0
            }
        })
    }

    fn assert_most(corners: &[[f64; 2]], sides: &[u32], expected: f64) {
        for blend in Blend::ALL {
            let most = most_on(corners, sides, blend);
            assert!(
                (most - expected).abs() < 1e-4,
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
        let edge = sharp_edges(&borders).find(|edge| edge.number == 0);
        let edge = edge.expect("still an edge").middle();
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
                beside: None,
                edge,
                points: points.clone(),
                look,
                is_left,
                round: None,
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
        assert!(edge_at(&borders[..2], names[1]).is_none());
    }

    #[test]
    fn smooth_and_curved_edges_are_left_alone() {
        let mut smooth = plate(&BOARD);
        smooth[1].look = DVec3::Z;
        // One that bends has more points.
        smooth[2].points.insert(1, DVec3::new(101.0, 20.0, 0.0));
        smooth[3].points = smooth[2].points.clone();
        let left: Vec<_> = sharp_edges(&smooth).map(|edge| edge.number).collect();
        assert_eq!(left, [2, 3]);
    }
}
