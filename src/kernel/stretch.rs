//! Stretching an exact solid one way, by building it anew from its flat faces.

use std::collections::HashMap;

use cadrum::{Edge, Face, Solid, Surface, SurfaceKind};
use glam::DVec3;

use super::shape::{Names, Outcome, Shape, check_length, check_point, explain, loops_of};
use crate::viewport::stretch::Stretch;

impl Shape {
    /// The body with every point where a stretch takes it. Each face and edge keeps its number and
    /// each face its colour.
    pub fn stretched(&self, stretch: &Stretch) -> Outcome<Self> {
        let is_flat = |face: &Face| {
            let surface = face.surface();
            surface.is_some_and(|surface| surface.kind == SurfaceKind::Plane)
        };
        if !self.solid.iter_face().all(is_flat) {
            return Err("Only an object without round parts can be stretched.".into());
        }
        let edges = self.solid.iter_edge();
        let edges = edges.map(|edge| Ok((edge.id(), stretched_edge(edge, stretch)?)));
        let edges = edges.collect::<Outcome<HashMap<_, _>>>()?;
        let faces = self.solid.iter_face();
        let faces = faces.map(|face| stretched_face(face, &edges, stretch));
        let faces = faces.collect::<Outcome<Vec<_>>>()?;
        let solid = Solid::sew(&faces, Edge::precision_distance()).map_err(explain)?;
        let expected = self.solid.volume() * stretch.factor;
        if (solid.volume() - expected).abs() > 1e-9 * expected {
            return Err("The object cannot be stretched that far.".into());
        }
        Ok(self.passed_on_to(solid, stretch))
    }

    /// Gives what was built anew the numbers and colours of what it was built from. The library does
    /// not say which is which, but it is plain from where they are.
    fn passed_on_to(&self, solid: Solid, stretch: &Stretch) -> Self {
        let faces = self.solid.iter_face().map(|face| {
            let center = face.center();
            let normal = stretch.normal(face.project(center).1);
            (face.id(), [stretch.point(center), normal])
        });
        let faces = matched(faces.collect(), solid.iter_face(), |face| {
            let center = face.center();
            (face.id(), [center, face.project(center).1])
        });
        let line = |[from, to]: [DVec3; 2]| [from.midpoint(to), to - from];
        let edges = self.solid.iter_edge();
        let edges = edges.map(|edge| (edge.id(), line(ends_of(edge, stretch))));
        let edges = matched(edges.collect(), solid.iter_edge(), |edge| {
            (edge.id(), line([edge.start_point(), edge.end_point()]))
        });

        let colors = self.solid.colormap();
        let painted = faces
            .iter()
            .filter_map(|(new, old)| Some((*new, *colors.get(old)?)));
        let mut solid = match colors.get(&self.solid.id()) {
            Some(&color) => solid.color(color),
            None => solid,
        };
        solid.colormap_mut().extend(painted);
        let numbers = |matched: Vec<(u64, u64)>, names: &HashMap<u64, u32>| {
            matched
                .into_iter()
                .map(|(new, old)| (new, names[&old]))
                .collect()
        };
        let names = Names {
            next: self.names.next,
            faces: numbers(faces, &self.names.faces),
            edges: numbers(edges, &self.names.edges),
        };
        Self {
            solid,
            names,
            frame: self.frame,
        }
    }
}

/// The identity of each new part beside that of the old one most like it. Each is described by its
/// middle and a direction, which may have come out the other way round.
fn matched<'a, Part: 'a>(
    old: Vec<(u64, [DVec3; 2])>,
    new: impl Iterator<Item = &'a Part>,
    described: impl Fn(&Part) -> (u64, [DVec3; 2]),
) -> Vec<(u64, u64)> {
    let nearest = |new: [DVec3; 2]| {
        let off = |[middle, along]: &[DVec3; 2]| {
            let turned = along.distance(new[1]).min(along.distance(-new[1]));
            middle.distance(new[0]) + turned
        };
        let nearest = old.iter().min_by(|a, b| off(&a.1).total_cmp(&off(&b.1)));
        nearest.expect("a solid has faces and edges").0
    };
    new.map(|part| {
        let (id, place) = described(part);
        (id, nearest(place))
    })
    .collect()
}

fn ends_of(edge: &Edge, stretch: &Stretch) -> [DVec3; 2] {
    [edge.start_point(), edge.end_point()].map(|end| stretch.point(end))
}

fn stretched_edge(edge: &Edge, stretch: &Stretch) -> Outcome<Edge> {
    let [from, to] = ends_of(edge, stretch);
    // Checked first, as the library stops the whole program if it cannot do this.
    check_point(from)?;
    check_point(to)?;
    check_length(from.distance(to))?;
    Edge::line(from, to).map_err(explain)
}

/// The same face between the edges that have been stretched, which go by their old identities.
fn stretched_face(face: &Face, edges: &HashMap<u64, Edge>, stretch: &Stretch) -> Outcome<Face> {
    let normal = stretch.normal(face.project(face.center()).1);
    let mut around = Vec::new();
    for (index, one) in loops_of(face).into_iter().enumerate() {
        let mut one: Vec<_> = one.into_iter().map(|edge| &edges[&edge.id()]).collect();
        // The library wants the face to be on the left all the way round, and so around a hole too.
        let is_hole = index > 0;
        if (area_within(&one).dot(normal) < 0.0) != is_hole {
            one.reverse();
        }
        around.extend(one);
    }
    let first = around.first().ok_or("A face has no edges.")?;
    let plane = Surface {
        origin: first.start_point(),
        axis_z: normal,
        axis_x: normal.any_orthonormal_vector(),
        kind: SurfaceKind::Plane,
    };
    Face::face(&plane, around).map_err(explain)
}

/// The area within straight edges that follow one another, along the way that it looks if they go
/// round it anticlockwise.
fn area_within(edges: &[&Edge]) -> DVec3 {
    let ends = |edge: &Edge| [edge.start_point(), edge.end_point()];
    let (Some(first), Some(last)) = (edges.first(), edges.last()) else {
        return DVec3::ZERO;
    };
    let is_on = |point: DVec3, edge: &Edge| {
        let nearest = ends(edge).map(|end| end.distance(point));
        nearest[0].min(nearest[1])
    };
    let [from, to] = ends(first);
    // It starts where the first one meets the last.
    let start = if is_on(from, last) <= is_on(to, last) {
        from
    } else {
        to
    };
    let (mut at, mut area) = (start, DVec3::ZERO);
    for edge in edges {
        let [from, to] = ends(edge);
        let next = if from.distance(at) <= to.distance(at) {
            to
        } else {
            from
        };
        area += (at - start).cross(next - start) / 2.0;
        at = next;
    }
    area
}
