//! What each merged body was put together from, and how big those parts are.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{DMat3, DVec3};

use super::protocol::{
    Board, BodyId, Boolean, KernelCommand, Merged, Names, PartId, PartOf, StepId,
};
use super::steps::Body;
use crate::viewport::axes::Axis;
use crate::viewport::finish::{Coat, Material};
use crate::viewport::frame::OwnBox;
use crate::viewport::picking::Part;
use crate::viewport::sizes::{Sizes, round_about};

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
    /// What all of the merged body has been made of since, and which way the grain went when this
    /// was made.
    coat: Option<(Material, DVec3)>,
}

impl Piece {
    fn described(&self) -> PartOf {
        let Body { mesh, contact, .. } = &*self.made;
        let sizes = Sizes::of(mesh, contact);
        let coat = Coat::on(mesh, &sizes.own).map(|coat| coat.material);
        PartOf {
            id: self.id,
            given: self.given.clone(),
            sizes: sizes.listed(),
            material: self.coat.map(|(material, _)| material).or(coat),
            color: mesh.vertices.first().map(|vertex| vertex.color),
            outline: self.outline(),
        }
    }

    fn as_board(&self) -> Board {
        let Body { mesh, contact, .. } = &*self.made;
        let own = OwnBox::of(mesh, contact);
        let nearest = |grain: DVec3| {
            let lean = |axis: Axis| own.frame.direction(axis).dot(grain).abs();
            let axes = Axis::ALL.into_iter();
            let nearest = axes.max_by(|a, b| lean(*a).total_cmp(&lean(*b)));
            nearest.unwrap_or(Axis::X)
        };
        let since = self
            .coat
            .map(|(material, grain)| (material, nearest(grain)));
        Board {
            body: self.id.body,
            given: self.given.clone(),
            size: own.reach[1] - own.reach[0],
            round_about: round_about(mesh, contact, &own),
            made_of: since.or_else(|| Coat::on(mesh, &own).map(|coat| (coat.material, coat.along))),
            outline: self.outline(),
        }
    }

    fn outline(&self) -> Vec<[DVec3; 2]> {
        let Motion { turn, by } = self.motion;
        let edges = self.made.mesh.pieces_of(Part::Whole);
        edges.map(|ends| ends.map(|end| turn * end + by)).collect()
    }
}

#[derive(Default)]
struct Assembly {
    /// Those with an edit of their own, which none in a copy has.
    parts: Vec<Piece>,
    boards: Vec<Piece>,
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
            let mut joined = Assembly::default();
            for (&body, made) in [body].into_iter().chain(tools).zip(from) {
                let before = all.remove(&body).filter(|before| !before.is_resized);
                let mut before = before.unwrap_or_default();
                let itself = made.iter().map(|made| Piece {
                    id: PartId { merge: step, body },
                    given: names.given.get(&body).cloned(),
                    made: Rc::clone(made),
                    motion: Motion::NONE,
                    coat: None,
                });
                for pieces in [&mut before.parts, &mut before.boards] {
                    if pieces.is_empty() {
                        pieces.extend(itself.clone());
                    }
                }
                joined.parts.append(&mut before.parts);
                joined.boards.append(&mut before.boards);
            }
            if *operation == Boolean::Union {
                all.insert(*body, joined);
            }
            continue;
        }
        if let KernelCommand::DuplicateBody { body, of, by } = command
            && let Some(original) = all.get(of)
        {
            let mut copy = Assembly {
                parts: Vec::new(),
                boards: original.boards.clone(),
                is_resized: original.is_resized,
            };
            copy.shift(*by);
            all.insert(*body, copy);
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
            parts: assembly.parts.iter().map(Piece::described).collect(),
            is_resized: assembly.is_resized,
            boards: assembly.boards.iter().map(Piece::as_board).collect(),
        };
        (body, merged)
    });
    described.collect()
}

impl Assembly {
    fn pieces(&mut self) -> impl Iterator<Item = &mut Piece> {
        self.parts.iter_mut().chain(&mut self.boards)
    }

    fn shift(&mut self, by: DVec3) {
        for piece in self.pieces() {
            piece.motion.by += by;
        }
    }

    /// Goes along with an edit of the merged body, which was like `before` until then.
    fn follow(&mut self, command: &KernelCommand, before: &Body) {
        match command {
            KernelCommand::MoveBody { by, .. } => self.shift(*by),
            KernelCommand::SnapToFloor { .. } => self.shift(before.contact.to_floor()),
            KernelCommand::RotateBody { rotation, .. } => {
                if let Some((turn, by)) = rotation.motion(&before.mesh, &before.contact) {
                    for piece in self.pieces() {
                        piece.motion = piece.motion.then(Motion { turn, by });
                    }
                }
            }
            KernelCommand::SetMaterial { coat, .. } => {
                let own = OwnBox::of(&before.mesh, &before.contact);
                let grain = own.frame.direction(coat.along);
                for piece in self.pieces() {
                    let grain = piece.motion.turn.transpose() * grain;
                    piece.coat = Some((coat.material, grain));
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
