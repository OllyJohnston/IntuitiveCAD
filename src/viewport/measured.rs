//! The edges to measure a body along. Where one is round at both ends the straight ones fall short of how
//! long it is, so that lines beside it stand in for them.

use glam::DVec3;

use super::blends::Border;
use super::box_edges::Edge;
use super::camera::Camera;
use super::mesh::Mesh;
use super::round::Round;

/// Places closer together than this many millimetres are the same.
const SAME: f64 = 1e-5;

/// Half a circle at one end of a flat face or of a hole in that.
struct Arc {
    face: u32,
    middle: DVec3,
    radius: f64,
    ends: [DVec3; 2],
    /// Which way it bulges, of unit length.
    out: DVec3,
    /// How far what is round goes on from here.
    depth: DVec3,
}

impl Arc {
    fn of(border: &Border) -> Option<Self> {
        let [from, .., to] = border.points[..] else {
            return None;
        };
        let halfway = border.points[border.points.len() / 2];
        let [middle, far] = border.round.as_ref()?.axis;
        let radius = from.distance(middle);
        let is_half = border.points.len() > 2 && (from.midpoint(to)).distance(middle) < SAME;
        let across = (to - from).try_normalize()?;
        let out = (halfway - middle).reject_from_normalized(across);
        Some(Self {
            face: border.face,
            middle,
            radius,
            ends: [from, to],
            out: out.try_normalize().filter(|_| is_half)?,
            depth: far - middle,
        })
    }

    /// Whether another one closes the same shape, as straight sides go from one to the other.
    fn is_opposite(&self, other: &Self) -> bool {
        let apart = self.middle - other.middle;
        self.face == other.face
            && self.out.abs_diff_eq(-other.out, SAME)
            && apart.length() > SAME
            && (apart.dot(self.out) - apart.length()).abs() < SAME
            && (self.radius - other.radius).abs() < SAME
    }
}

/// The edges that stick out, but for each that goes from one round end to another the whole length of that,
/// and after those how wide and how thick such parts are.
pub fn edges(mesh: &Mesh, camera: &Camera) -> Vec<Edge> {
    let mut edges = mesh.edges.clone();
    let arcs: Vec<_> = mesh.borders.iter().filter_map(Arc::of).collect();
    let mut thick: Vec<Edge> = Vec::new();
    for (index, one) in arcs.iter().enumerate() {
        let Some(other) = arcs[index + 1..]
            .iter()
            .find(|other| one.is_opposite(other))
        else {
            continue;
        };
        let longer = one.out * one.radius;
        let is_at = |at: DVec3, arc: &Arc| arc.ends.iter().any(|end| end.distance(at) < SAME);
        let mut beside = None;
        for edge in &mut edges {
            let [from, to] = edge.ends;
            if is_at(from, one) && is_at(to, other) {
                edge.ends = [from + longer, to - longer];
            } else if is_at(to, one) && is_at(from, other) {
                edge.ends = [from - longer, to + longer];
            } else {
                continue;
            }
            beside = Some((edge.faces, from.midpoint(to)));
        }
        let Some((faces, at)) = beside else {
            continue;
        };
        // Which way its sides look: away from its middle, or into the hole that it is.
        let sideways = at - one.middle.midpoint(other.middle);
        let looks_out = faces.map(|face| face.dot(sideways) / one.radius);
        let faces_out = looks_out.into_iter().find(|out| out.abs() > 0.5);
        let Some(out) = faces_out.map(f64::signum) else {
            continue;
        };
        for arc in [one, other] {
            let tip = arc.out * arc.radius;
            edges.push(Edge {
                ends: arc.ends.map(|end| end + tip),
                faces: faces.map(|face| {
                    let is_side = face.dot(sideways).abs() / arc.radius > 0.5;
                    if is_side { arc.out * out } else { face }
                }),
            });
            if out > 0.0 {
                thick.extend(sides_of(arc, camera));
            }
        }
    }
    // Both of its ends say that, but it is the same line.
    let is_same = |a: &Edge, b: &Edge| {
        let [from, to] = b.ends;
        let is =
            |ends: [DVec3; 2]| a.ends[0].distance(ends[0]) + a.ends[1].distance(ends[1]) < SAME;
        is([from, to]) || is([to, from])
    };
    for (index, edge) in thick.iter().enumerate() {
        if !thick[..index].iter().any(|other| is_same(other, edge)) {
            edges.push(*edge);
        }
    }
    edges
}

/// The lines down a round end that it is seen to end at.
fn sides_of(arc: &Arc, camera: &Camera) -> Vec<Edge> {
    let round = Round {
        ends: [arc.middle, arc.middle + arc.depth],
        radius: arc.radius,
        is_hole: false,
    };
    let is_there = |edge: &Edge| (edge.ends[0] - arc.middle).dot(arc.out) > -SAME;
    round.lengths(camera).into_iter().filter(is_there).collect()
}
