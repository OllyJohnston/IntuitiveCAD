//! What each merged body was put together from, and how big those parts are.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{DMat3, DVec3};

use super::protocol::{BodyId, Boolean, KernelCommand, Merged, Names, PartId, PartOf, StepId};
use super::steps::Body;
use crate::viewport::finish::{Coat, Material};
use crate::viewport::picking::Part;
use crate::viewport::sizes::Sizes;

/// An edit that is in effect, with the bodies that it was worked out from and what came of it.
pub struct Edit<'a> {
    pub step: StepId,
    pub command: &'a KernelCommand,
    pub from: &'a [Option<Rc<Body>>],
}

/// Where something has gone to since, without changing its size.
#[derive(Clone, Copy)]
struct Motion {
    turn: DMat3,
    by: DVec3,
}

impl Motion {
    const NONE: Self = Self {
        turn: DMat3::IDENTITY,
        by: DVec3::ZERO,
    };

    fn then(self, next: Self) -> Self {
        Self {
            turn: next.turn * self.turn,
            by: next.turn * self.by + next.by,
        }
    }
}

/// A body as it was when it went into a merge.
#[derive(Clone)]
struct Piece {
    id: PartId,
    given: Option<String>,
    made: Rc<Body>,
    motion: Motion,
    /// What all of the merged body has been made of since.
    material: Option<Material>,
}

impl Piece {
    fn described(&self) -> PartOf {
        let Body { mesh, contact, .. } = &*self.made;
        let sizes = Sizes::of(mesh, contact);
        let coat = Coat::on(mesh, &sizes.own).map(|coat| coat.material);
        let Motion { turn, by } = self.motion;
        let outline = mesh.pieces_of(Part::Whole);
        PartOf {
            id: self.id,
            given: self.given.clone(),
            sizes: sizes.listed(),
            material: self.material.or(coat),
            color: mesh.vertices.first().map(|vertex| vertex.color),
            outline: outline
                .map(|ends| ends.map(|end| turn * end + by))
                .collect(),
        }
    }
}

#[derive(Default)]
struct Assembly {
    pieces: Vec<Piece>,
    /// Whether all of it was made another size, so that its parts are no longer as big as they were.
    is_resized: bool,
}

/// Every body that was merged, by going through all the edits in effect in order.
pub fn merged<'a>(edits: impl Iterator<Item = Edit<'a>>) -> HashMap<BodyId, Merged> {
    let mut all: HashMap<BodyId, Assembly> = HashMap::new();
    let mut names = Names::default();
    for Edit {
        step,
        command,
        from,
    } in edits
    {
        if let KernelCommand::BooleanOp {
            body,
            tools,
            operation,
        } = command
        {
            let joined = [body].into_iter().chain(tools).zip(from);
            let pieces = joined.flat_map(|(&body, made)| {
                let before = all.remove(&body).filter(|before| !before.is_resized);
                let itself = made.iter().map(|made| Piece {
                    id: PartId { merge: step, body },
                    given: names.given.get(&body).cloned(),
                    made: Rc::clone(made),
                    motion: Motion::NONE,
                    material: None,
                });
                before.map_or_else(|| itself.collect(), |before| before.pieces)
            });
            let pieces: Vec<_> = pieces.collect();
            if *operation == Boolean::Union {
                let is_resized = false;
                all.insert(*body, Assembly { pieces, is_resized });
            }
            continue;
        }
        if let KernelCommand::RenameBody { body, name } = command {
            names.give(*body, name);
        }
        let assembly = command.body().and_then(|body| all.get_mut(&body));
        if let Some((assembly, Some(before))) = assembly.zip(from.first()) {
            assembly.follow(command, before);
        }
        if let KernelCommand::DeleteBody { body } = command {
            all.remove(body);
        }
    }
    let described = all.into_iter().map(|(body, assembly)| {
        let merged = Merged {
            parts: assembly.pieces.iter().map(Piece::described).collect(),
            is_resized: assembly.is_resized,
        };
        (body, merged)
    });
    described.collect()
}

impl Assembly {
    /// Goes along with an edit of the merged body, which was like `before` until then.
    fn follow(&mut self, command: &KernelCommand, before: &Body) {
        let mut shift = |by| {
            for piece in &mut self.pieces {
                piece.motion.by += by;
            }
        };
        match command {
            KernelCommand::MoveBody { by, .. } => shift(*by),
            KernelCommand::SnapToFloor { .. } => shift(before.contact.to_floor()),
            KernelCommand::RotateBody { rotation, .. } => {
                if let Some((turn, by)) = rotation.motion(&before.mesh, &before.contact) {
                    for piece in &mut self.pieces {
                        piece.motion = piece.motion.then(Motion { turn, by });
                    }
                }
            }
            KernelCommand::SetMaterial { coat, .. } => {
                for piece in &mut self.pieces {
                    piece.material = Some(coat.material);
                }
            }
            KernelCommand::ResizeBody { .. }
            | KernelCommand::ScaleBody { .. }
            | KernelCommand::MitreEnd { .. }
            | KernelCommand::SlopeBody { .. } => self.is_resized = true,
            _ => {}
        }
    }
}
