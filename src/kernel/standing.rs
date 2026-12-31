//! What stands out at one end of a body, and stays as it is while the rest of that changes length.

use std::collections::HashMap;

use cadrum::{Edge, Face, Solid, SurfaceKind};
use glam::{DMat3, DVec3, Vec3};

use super::protocol::Boolean;
use super::shape::{IN_THE_WAY, Outcome, Raised, Shape, check_length, explain, is_along, is_same};
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::frame::OwnBox;
use crate::viewport::stretch::Remake;

/// How far something that holds all of the end of a body goes on around it, in millimetres.
const BEYOND: f64 = 1.0;

/// Where the points of a body go when one end of it moves along with what stands out there.
struct EndMoved {
    own: OwnBox,
    side: (Axis, End),
    /// How far in from the end it moves as it is.
    kept: f64,
    by: DVec3,
    /// How much room it takes up after that.
    volume: f64,
}

impl Remake for EndMoved {
    fn point(&self, point: DVec3) -> DVec3 {
        let (axis, end) = self.side;
        let depth = self.own.depth(point, axis, end);
        let is_moving = depth < self.kept || is_same(depth, self.kept);
        point + if is_moving { self.by } else { DVec3::ZERO }
    }

    fn normal(&self, normal: DVec3) -> DVec3 {
        normal
    }

    fn volume(&self, _before: f64) -> f64 {
        self.volume
    }
}

impl Shape {
    /// The same body, taking note that these are what was drawn out of it last.
    pub fn with_raised(mut self, raised: &[Self]) -> Self {
        let sides = self.sides();
        let raised = raised.iter().filter_map(|raised| {
            let out = raised.frame.direction(Axis::Z);
            let end = |way| Some(nearest_level(&sides, raised.end(way)?, out)?.0);
            // Where it covers all of a side, there is nothing to tell it from the rest of the body.
            let (on, tip) = (end(-out)?, end(out)?);
            Some(Raised { on, tip })
        });
        let raised: Vec<_> = raised.collect();
        self.names.raised.extend(raised);
        self
    }

    /// The side that something in this shape stands on, by the ways that it goes, and how far it is
    /// beside that.
    pub fn side_under(&self, raised: &Self) -> Option<(u32, f64)> {
        let out = raised.frame.direction(Axis::Z);
        nearest_level(&self.sides(), raised.end(-out)?, out)
    }

    /// The side that something was cut into from, level with where that begins, and how far it is beside
    /// that.
    pub fn side_level_with(&self, cutter: &Self) -> Option<(u32, f64)> {
        let out = cutter.frame.direction(Axis::Z);
        nearest_level(&self.sides(), cutter.end(out)?, out)
    }

    /// The middle of the first side that looks this way.
    fn end(&self, way: DVec3) -> Option<DVec3> {
        let mut faces = self.solid.iter_face();
        faces.find(|face| looks(face, way)).map(Face::center)
    }

    /// All that is flat.
    fn sides(&self) -> Vec<Flat<'_>> {
        let faces = self.solid.iter_face();
        let sides = faces.filter_map(|face| {
            Some(Flat {
                face,
                number: self.names.faces[&face.id()],
                middle: face.center(),
                look: look_of(face)?,
            })
        });
        sides.collect()
    }

    /// How far in from each end of a body in this box of its own the shapes begin that stand out there.
    pub fn standing_out(&self, own: &OwnBox) -> [DVec3; 2] {
        if self.names.raised.is_empty() {
            return [DVec3::ZERO; 2];
        }
        let sides = self.sides();
        let numbered: HashMap<_, _> = sides.iter().map(|side| (side.number, side)).collect();
        let raised = self.names.raised.iter().filter_map(|raised| {
            let on = numbered.get(&raised.on)?;
            Some((*on, numbered.get(&raised.tip).copied()))
        });
        let raised: Vec<_> = raised.collect();
        End::ALL.map(|end| {
            let along = |axis| self.standing_out_at(own, (axis, end), &raised);
            DVec3::from(Axis::ALL.map(along))
        })
    }

    /// The same at only one end, given what every one of those shapes stands on and where it ends.
    fn standing_out_at(
        &self,
        own: &OwnBox,
        (axis, end): (Axis, End),
        raised: &[(&Flat<'_>, Option<&Flat<'_>>)],
    ) -> f64 {
        let outwards = own.frame.outwards(axis, end);
        let depth = |side: &Flat| own.depth(side.middle, axis, end);
        let raised = raised.iter().filter(|(on, _)| on.looks(outwards));
        // One that has lost its end reaches as far as there is anything.
        let raised = raised.map(|(on, tip)| [depth(on), tip.map_or(0.0, depth)]);
        let mut raised: Vec<_> = raised.collect();
        raised.sort_by(|[a, _], [b, _]| a.total_cmp(b));
        // One can stand on another, but one lower down on a step of the body is not at its end.
        let furthest = raised.iter().fold(0.0, |furthest, &[on, tip]| {
            let is_at_end = tip < furthest || is_same(tip, furthest);
            if is_at_end { on } else { furthest }
        });
        if furthest == 0.0 {
            return 0.0;
        }
        let depth = |face: &Face| own.depth(face.center(), axis, end);
        let looks_out = |face: &&Face| looks(face, outwards) && is_same(depth(face), furthest);
        let shoulder: Vec<_> = self.solid.iter_face().filter(looks_out).collect();
        if self.runs_straight_out(&shoulder, outwards) {
            return furthest;
        }
        // Where the edges around it were rounded, that goes along as well.
        let depth = |point| own.depth(point, axis, end);
        self.straight_from(&shoulder, depth, outwards)
            .unwrap_or(0.0)
    }

    /// How deep it is to where everything runs the way that these faces look, if that is no further
    /// than those beside them reach.
    fn straight_from(
        &self,
        faces: &[&Face],
        depth: impl Fn(DVec3) -> f64,
        outwards: DVec3,
    ) -> Option<f64> {
        let points = |face: &Face| {
            let ends = |edge: &Edge| [edge.start_point(), edge.end_point()];
            face.iter_edge().flat_map(ends).collect::<Vec<_>>()
        };
        let is_straight = |face: &Face| {
            let mut points = points(face).into_iter();
            points.all(|point| face.project(point).1.dot(outwards).abs() < 1e-9)
        };
        let beside = self.faces_beside_edges();
        let edges = faces.iter().flat_map(|face| face.iter_edge());
        let around = edges.flat_map(|edge| &beside[&edge.id()]);
        let round = around.filter(|face| !looks(face, outwards) && !is_straight(face));
        let depths = round.flat_map(|face| points(face)).map(&depth);
        let from = depths.max_by(f64::total_cmp)?;
        let is_across = |face: &&Face| {
            let depths = points(face).into_iter().map(&depth);
            let [least, most] = depths.fold([f64::INFINITY, 0.0], |[least, most], depth| {
                [least.min(depth), depth.max(most)]
            });
            let is_before = |one: f64, other: f64| one < other && !is_same(one, other);
            is_before(least, from) && is_before(from, most)
        };
        let mut across = self.solid.iter_face().filter(is_across);
        across.all(is_straight).then_some(from)
    }

    /// Makes a body longer or shorter, with what stands out at the end that moves going along as it is.
    pub(super) fn with_end_moved(
        &self,
        own: &OwnBox,
        axis: Axis,
        end: End,
        length: f64,
    ) -> Outcome<Self> {
        let kept = own.kept_at(axis, end);
        let rest = length - kept;
        check_length(rest).map_err(|_| IN_THE_WAY)?;
        let own = own.all_one();
        let room = end_of(&own, axis, end, kept)?;
        let standing = self.shared_with(&room)?;
        let in_the_way = |_| IN_THE_WAY.to_owned();
        let bare = self.combine(&[&room], Boolean::Subtract);
        let before = Size::Along(axis, end).within(&own);
        let bare_box = own.with_length(axis, end, before - kept);
        let bare = bare.map_err(in_the_way)?;
        let bare = bare.with_side_moved(&bare_box, axis, end, rest);
        let bare = bare.map_err(in_the_way)?;
        let by = own.frame.outwards(axis, end) * (length - before);
        let standing = standing.into_iter().map(|part| part.solid.translate(by));
        let standing: Vec<_> = standing.collect();
        let whole = cadrum::Boolean::from(&bare.solid);
        let whole = standing.iter().fold(whole, |whole, part| whole + part);
        let whole = whole.build().map_err(explain)?;
        let expected = bare.solid.volume() + standing.iter().map(Solid::volume).sum::<f64>();
        if (whole.volume() - expected).abs() > 1e-9 * expected {
            return Err(IN_THE_WAY.into());
        }
        let moved = EndMoved {
            own,
            side: (axis, end),
            kept,
            by,
            volume: expected,
        };
        let whole = bare.becomes(whole);
        // Where it was put together again there can be seams that were not there before. Those between
        // parts that look different can only be kept by building it anew.
        let same = whole.numbered_like(self, &moved);
        let same = same.or_else(|| whole.seamless().ok()?.numbered_like(self, &moved));
        let same = same.or_else(|| self.remade(&moved).ok());
        same.ok_or_else(|| IN_THE_WAY.into())
    }

    /// The same shape with the numbers and looks of what it was made from, whose points went there. The
    /// library does not say what became of each part, but it is plain from where they are. There is
    /// none if any part is left over, for whatever is done to that later would then go astray.
    fn numbered_like(&self, before: &Self, moved: &EndMoved) -> Option<Self> {
        let mut were: Vec<_> = before.solid.iter_edge().collect();
        let edges = self.solid.iter_edge().map(|edge| {
            let same = were.iter().position(|was| is_edge(edge, was, moved))?;
            let was = were.swap_remove(same);
            Some((edge.id(), before.names.edges[&was.id()]))
        });
        let edges: HashMap<_, _> = edges.collect::<Option<_>>()?;
        let around = |face: &Face, numbers: &HashMap<u64, u32>| {
            let mut around: Vec<_> = face.iter_edge().map(|edge| numbers[&edge.id()]).collect();
            around.sort_unstable();
            around
        };
        let mut faces_were: HashMap<_, _> = before
            .solid
            .iter_face()
            .map(|face| {
                (
                    around(face, &before.names.edges),
                    before.names.faces[&face.id()],
                )
            })
            .collect();
        let faces = self.solid.iter_face();
        let faces = faces.map(|face| Some((face.id(), faces_were.remove(&around(face, &edges))?)));
        let faces: HashMap<_, _> = faces.collect::<Option<_>>()?;
        let is_all = were.is_empty() && faces.len() == before.names.faces.len();
        is_all.then(|| Self {
            names: before.names.on(faces, edges),
            finishes: before.finishes.clone(),
            ..self.same()
        })
    }
}

/// Whether an edge is what became of another one whose points went there. It can have come out the
/// other way round.
fn is_edge(edge: &Edge, was: &Edge, moved: &EndMoved) -> bool {
    let ends = |edge: &Edge| {
        [
            (edge.start_point(), edge.start_tangent()),
            (edge.end_point(), -edge.end_tangent()),
        ]
    };
    let to = ends(was).map(|(point, along)| (moved.point(point), along));
    let is_same = |ends: [(DVec3, DVec3); 2]| {
        ends.iter().zip(&to).all(|((point, along), (to, way))| {
            point.abs_diff_eq(*to, 1e-5) && along.abs_diff_eq(*way, 1e-6)
        })
    };
    let [start, end] = ends(edge);
    is_same([start, end]) || is_same([end, start])
}

/// A flat face.
struct Flat<'a> {
    face: &'a Face,
    number: u32,
    middle: DVec3,
    look: DVec3,
}

impl Flat<'_> {
    fn looks(&self, way: DVec3) -> bool {
        is_towards(self.look, way)
    }
}

/// The one nearest to a point that is level with that, and looks this way, and how far off it is.
fn nearest_level(sides: &[Flat<'_>], at: DVec3, out: DVec3) -> Option<(u32, f64)> {
    let level = sides.iter().filter(|side| {
        let is_level = is_same((side.middle - at).dot(out), 0.0);
        is_level && side.looks(out)
    });
    let level = level.map(|side| (side.number, side.face.project(at).0.distance(at)));
    level.min_by(|(_, a), (_, b)| a.total_cmp(b))
}

/// Which way a face looks, if it is flat.
fn look_of(face: &Face) -> Option<DVec3> {
    let surface = face.surface()?;
    (surface.kind == SurfaceKind::Plane).then(|| face.project(face.center()).1)
}

fn looks(face: &Face, way: DVec3) -> bool {
    look_of(face).is_some_and(|look| is_towards(look, way))
}

fn is_towards(look: DVec3, way: DVec3) -> bool {
    look.dot(way) > 0.0 && is_along(look, way)
}

/// All the room that there is within so far of the end of a box, and some more around that.
fn end_of(own: &OwnBox, axis: Axis, end: End, depth: f64) -> Outcome<Shape> {
    let [mut min, mut max] = own.reach;
    min -= BEYOND;
    max += BEYOND;
    let along = axis as usize;
    match end {
        End::Min => max[along] = own.reach[0][along] + depth,
        End::Max => min[along] = own.reach[1][along] - depth,
    }
    let room = Shape::cuboid(min, max - min, Vec3::ONE)?;
    let [x, y, z] = own.frame.directions();
    let turn = DMat3::from_cols(x, y, z);
    Ok(room.carried(turn, own.frame.to_world(DVec3::ZERO)))
}
