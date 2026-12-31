//! Which edges were rounded or bevelled, by what is on both sides of them. Those edges go by the numbers
//! of faces, which a change to an earlier step can give to others.

use std::collections::HashMap;
use std::rc::Rc;

use super::protocol::{BodyId, KernelCommand, StepId};
use super::shape::Names;
use super::steps::{Body, draw};
use crate::viewport::blends::{self, Blend, EdgeRef, SharpEdge};
use crate::viewport::mesh::Mesh;

/// An edge by the marks of the faces beside it, and how many there are of which that is as true.
type Known = ([u64; 2], usize);

struct Rounding {
    blend: Blend,
    count: usize,
    /// Without any that is not there. Nothing lasting tells which edges a rounding of the older kind is
    /// of, so that has something for every face of the body.
    edges: Vec<Option<Known>>,
    /// Whether nothing can make them sharp again any more, on at least one body.
    is_final: bool,
}

#[derive(Default)]
pub struct Roundings {
    all: HashMap<StepId, Rounding>,
    /// Those that could be made sharp again, in the order that each body has them in.
    open: HashMap<BodyId, Vec<StepId>>,
    /// Which of them each later step gave another size or made sharp again.
    changed: HashMap<StepId, StepId>,
}

impl Roundings {
    /// Goes along with an edit in effect.
    pub fn follow(&mut self, step: StepId, command: &KernelCommand, from: &[Option<Rc<Body>>]) {
        if let Some((of, copies)) = command.copies() {
            if let Some(open) = self.open.get(&of).cloned() {
                let copies = copies.into_iter();
                self.open
                    .extend(copies.map(|(body, _)| (body, open.clone())));
            }
            return;
        }
        let Some(Some(before)) = from.first() else {
            return;
        };
        match command {
            KernelCommand::BlendEdges { body, .. } | KernelCommand::FilletEdges { body, .. } => {
                self.note(step, command, from);
                let open = self.open.entry(*body).or_default();
                if before.mesh.blends.is_empty() {
                    for step in open.drain(..) {
                        if let Some(rounding) = self.all.get_mut(&step) {
                            rounding.is_final = true;
                        }
                    }
                }
                open.push(step);
            }
            KernelCommand::ReblendEdges { body, which, .. }
            | KernelCommand::SharpenEdges { body, which } => {
                let index = blends::blend_at(&before.mesh.blends, which);
                let open = self.open.entry(*body).or_default();
                let Some(index) = index.filter(|index| *index < open.len()) else {
                    return;
                };
                self.changed.insert(step, open[index]);
                if matches!(command, KernelCommand::SharpenEdges { .. }) {
                    open.remove(index);
                }
            }
            _ => {}
        }
    }

    /// Finds out which edges a step is to round or bevel, even if that is not possible.
    pub fn note(&mut self, step: StepId, command: &KernelCommand, from: &[Option<Rc<Body>>]) {
        let Some((body, Some(before))) = command.body().zip(from.first()) else {
            return;
        };
        if draw([(&body, before)]).is_err() {
            return;
        }
        let names = &before.shape.names;
        let (blend, count, edges) = match command {
            KernelCommand::BlendEdges { blending, .. } => {
                let edges = blending.edges.iter();
                let edges = edges.map(|edge| known(&before.mesh, names, *edge));
                (blending.blend, blending.edges.len(), edges.collect())
            }
            KernelCommand::FilletEdges { edges, .. } => {
                let mut faces: Vec<_> = names.faces.values().copied().collect();
                faces.sort_unstable();
                let marks = faces.into_iter();
                let marks = marks.map(|face| Some(([face.into(), names.mark(face)], 1)));
                (Blend::Round, edges.len(), marks.collect())
            }
            _ => return,
        };
        let rounding = Rounding {
            blend,
            count,
            edges,
            is_final: false,
        };
        self.all.insert(step, rounding);
    }

    /// Whether all that a step did was to round or bevel edges that are sharp again, or to change that.
    /// Then it makes no difference whether it is possible.
    pub fn is_undone(&self, step: StepId) -> bool {
        let of = self.changed.get(&step).unwrap_or(&step);
        let is_open = || self.open.values().any(|open| open.contains(of));
        self.all
            .get(of)
            .is_some_and(|rounding| !rounding.is_final && !is_open())
    }

    /// Says so if the edges that a step rounded are others by now, or no longer whole.
    pub fn lost(&self, step: StepId, now: &Self) -> Option<String> {
        let was = self.all.get(&step)?;
        // Without a body to look at there is something else in the way.
        let is_other = now.all.get(&step)?.edges != was.edges;
        is_other.then(|| told(was.blend, was.count == 1))
    }
}

fn known(mesh: &Mesh, names: &Names, edge: EdgeRef) -> Option<Known> {
    blends::edge_at(&mesh.borders, edge)?;
    let marks = |between: [u32; 2]| {
        let mut marks = between.map(|face| names.mark(face));
        marks.sort_unstable();
        marks
    };
    let own = marks(edge.between());
    let alike = blends::sharp_edges(&mesh.borders);
    let mut alike: Vec<_> = alike.filter(|edge| marks(edge.faces()) == own).collect();
    let mut count = 0;
    while let Some(edge) = alike.pop() {
        let run = blends::with_runs(&mesh.borders, vec![edge]);
        let is_apart = |edge: &SharpEdge| run.iter().all(|own| own.number != edge.number);
        alike.retain(is_apart);
        count += 1;
    }
    Some((own, count))
}

fn told(blend: Blend, is_one: bool) -> String {
    let done = match blend {
        Blend::Round => "rounded",
        Blend::Bevel => "bevelled",
    };
    if is_one {
        format!("An edge that was {done} later would not stay as it is. Remove that first.")
    } else {
        format!("Edges that were {done} later would not stay as they are. Remove those first.")
    }
}
