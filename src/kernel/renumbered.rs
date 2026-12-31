//! Later edits that go by the numbers of faces, which are others once a hole or a shape before them has
//! more or fewer sides.

use std::collections::HashMap;
use std::rc::Rc;

use glam::DVec3;

use super::parts::HoleMade;
use super::protocol::{BodyId, HoleChange, HoleEdit, KernelCommand, StepId};
use super::steps::Body;
use super::timeline::Timeline;
use crate::viewport::blends::{Blend, Blending};
use crate::viewport::drawing::Figure;

/// What an edit does to the sides of a hole or of a shape that stands out.
pub enum Sides {
    /// Nothing that would make them count differently.
    Same,
    /// The corners between them go somewhere else, by which one can end up beside the body.
    Moved,
    Others,
}

pub fn sides_after(edit: &KernelCommand, holes: &[HoleMade]) -> Sides {
    let KernelCommand::ChangeHole(HoleChange {
        cut,
        edit: HoleEdit::Reshape(reshape),
        ..
    }) = edit
    else {
        return Sides::Same;
    };
    let made = holes.iter().find(|hole| hole.cut == *cut);
    let figure = made.and_then(|hole| hole.figure.as_ref());
    match (&reshape.traced, reshape.polygon, figure) {
        (Some(traced), ..) if traced.has_other_sides => Sides::Others,
        (Some(_), ..) => Sides::Moved,
        (None, _, Some(Figure::Outline(_))) if reshape.by != DVec3::ZERO => Sides::Moved,
        (None, Some(after), Some(Figure::Polygon(before))) if after.sides != before.sides => {
            Sides::Others
        }
        _ => Sides::Same,
    }
}

/// Finds edges that were rounded or bevelled after a cut that made faces count differently, and that go
/// by any of those. `was` has every edit with what its bodies were like before it, and `is_same` says
/// whether a face of a body that was cut there is still the one with that number.
pub fn in_the_way<'a>(
    timeline: &Timeline,
    cut: StepId,
    was: impl Fn(StepId) -> &'a [Option<Rc<Body>>],
    is_same: impl Fn(BodyId, u32) -> bool,
) -> Option<String> {
    // The first number on each body that can be that of another face by now, and which body has the same
    // ones since the cut, if any does.
    let mut from: HashMap<BodyId, (u32, Option<BodyId>)> = HashMap::new();
    let mut found: Vec<&Blending> = Vec::new();
    let steps = timeline.wanted().skip_while(|step| step.id != cut);
    for step in steps {
        let command = &step.command;
        let next_face = |wanted: BodyId| {
            let mut bodies = command.numbers().zip(was(step.id));
            let (_, body) = bodies.find(|(body, _)| *body == wanted)?;
            Some(body.as_ref()?.shape.names.next_face())
        };
        if let Some((of, copies)) = command.copies() {
            if let Some(&first) = from.get(&of) {
                from.extend(copies.into_iter().map(|(body, _)| (body, first)));
            }
            continue;
        }
        // Whatever comes of a body gets new numbers on another, all of them after those that has.
        let given_to = match command {
            KernelCommand::CutWith(own) if step.id == cut || from.contains_key(&own.cutter) => {
                own.from.iter().map(|site| site.body).collect()
            }
            KernelCommand::BooleanOp { body, tools, .. }
                if tools.iter().any(|tool| from.contains_key(tool)) =>
            {
                vec![*body]
            }
            _ => Vec::new(),
        };
        for body in given_to {
            if let Some(first) = next_face(body) {
                let cut = (step.id == cut).then_some(body);
                from.entry(body).or_insert((first, cut));
            }
        }
        match command {
            KernelCommand::BlendEdges { body, blending } => {
                let goes_by_others = from.get(body).is_some_and(|(first, cut)| {
                    let is_kept = |face| cut.is_some_and(|cut| is_same(cut, face));
                    let mut faces = blending.edges.iter().flat_map(|edge| edge.between());
                    faces.any(|face| face >= *first && !is_kept(face))
                });
                found.extend(goes_by_others.then_some(blending));
            }
            KernelCommand::SharpenEdges { which, .. } => {
                let undone = found.iter().rposition(|own| which.is_of(own));
                undone.map(|undone| found.remove(undone));
            }
            // Those go by the numbers of edges, none of which last.
            KernelCommand::FilletEdges { body, .. } if from.contains_key(body) => {
                return Some(told(Blend::Round, false));
            }
            _ => {}
        }
    }
    let first = found.first()?;
    Some(told(first.blend, first.edges.len() == 1))
}

fn told(blend: Blend, is_one: bool) -> String {
    let done = match blend {
        Blend::Round => "rounded",
        Blend::Bevel => "bevelled",
    };
    if is_one {
        format!("An edge that was {done} later goes by these corners. Remove that first.")
    } else {
        format!("Edges that were {done} later go by these corners. Remove those first.")
    }
}
