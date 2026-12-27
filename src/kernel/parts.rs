//! What each merged body was put together from, and how big those parts are. For one that was cut, that
//! is what there was before.

use std::collections::HashMap;
use std::rc::Rc;

use glam::{DMat3, DVec3};

use super::protocol::{
    Board, BoardRef, BodyId, Boolean, CutOut, KernelCommand, Merged, Names, PartId, PartOf, StepId,
};
use super::shape::{Outcome, Shape};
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
    /// What was cut out of it since.
    cuts: Vec<Removed>,
}

/// The room that a body took out of a piece, which goes wherever that does.
#[derive(Clone)]
struct Removed {
    cutter: Rc<Body>,
    clearance: f64,
    motion: Motion,
}

impl Removed {
    fn shape(&self) -> Outcome<Shape> {
        let Motion { turn, by } = self.motion;
        Ok(self.cutter.shape.grown(self.clearance)?.carried(turn, by))
    }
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

    fn carry(&mut self, next: Motion) {
        self.motion = self.motion.then(next);
        for cut in &mut self.cuts {
            cut.motion = cut.motion.then(next);
        }
    }

    /// What there is of it by now, which can be several shapes: what else there is of the body may be
    /// all that holds them together.
    fn left(&self) -> Outcome<Vec<Shape>> {
        let whole = self.shape()?;
        if self.cuts.is_empty() {
            return Ok(vec![whole]);
        }
        let cuts: Vec<_> = self
            .cuts
            .iter()
            .map(Removed::shape)
            .collect::<Outcome<_>>()?;
        whole.left_after(&cuts)
    }

    /// The whole piece where it is now, as if nothing had been cut out of it since.
    fn shape(&self) -> Outcome<Shape> {
        let Motion { turn, by } = self.motion;
        let Body {
            shape,
            mesh,
            contact,
        } = &*self.made;
        let Some((material, _)) = self.coat else {
            return Ok(shape.carried(turn, by));
        };
        let own = OwnBox::of(mesh, contact);
        let made_of = self.as_board().made_of;
        let along = made_of.map_or(Axis::X, |(_, along)| along);
        let coated = shape.coated(&own, Coat::new(material, along, &own))?;
        Ok(coated.carried(turn, by))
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

/// Every body that was merged or cut, and what each of those is made up of.
#[derive(Default)]
pub struct Assemblies {
    all: HashMap<BodyId, Assembly>,
    pub names: Names,
}

/// One of the boards that a body was merged from.
pub struct BoardOf {
    pub at: BoardRef,
    /// The body that it was made as, and what the user had called that.
    pub named: (BodyId, Option<String>),
    /// What there is of it by now, in as many pieces as that is.
    pub shapes: Vec<Shape>,
}

impl Assemblies {
    /// Goes along with the next edit in effect.
    pub fn follow(&mut self, edit: &Edit<'_>) {
        let Edit {
            step,
            command,
            from,
        } = *edit;
        match command {
            KernelCommand::BooleanOp {
                body,
                tools,
                operation,
            } => self.join(step, [body].into_iter().chain(tools), from, *operation),
            KernelCommand::CutWith(cut) => {
                for (body, made) in command.numbers().zip(from).skip(1) {
                    // What it is cut from is as large as it was before.
                    let whole = self.piece(step, body, made);
                    let assembly = self.all.entry(body).or_insert_with(|| Assembly {
                        parts: Vec::new(),
                        boards: whole.into_iter().collect(),
                        is_resized: false,
                    });
                    if let Some(Some(cutter)) = from.first() {
                        assembly.lose(cutter, cut, body);
                    }
                }
                if cut.clearance.is_none() {
                    self.all.remove(&cut.cutter);
                }
            }
            KernelCommand::DuplicateBody { body, of, by } => {
                if let Some(original) = self.all.get(of) {
                    let mut copy = Assembly {
                        parts: Vec::new(),
                        boards: original.boards.clone(),
                        is_resized: original.is_resized,
                    };
                    copy.shift(*by);
                    self.all.insert(*body, copy);
                }
            }
            KernelCommand::RenameBody { body, name } => self.names.give(*body, name),
            KernelCommand::DeleteBody { body } => {
                self.all.remove(body);
            }
            command => {
                let assembly = command.body().and_then(|body| self.all.get_mut(&body));
                if let Some((assembly, Some(before))) = assembly.zip(from.first()) {
                    assembly.follow(command, before);
                }
            }
        }
    }

    fn piece(&self, step: StepId, body: BodyId, made: &Option<Rc<Body>>) -> Option<Piece> {
        Some(Piece {
            id: PartId { merge: step, body },
            given: self.names.given.get(&body).cloned(),
            made: Rc::clone(made.as_ref()?),
            motion: Motion::NONE,
            coat: None,
            cuts: Vec::new(),
        })
    }

    fn join<'a>(
        &mut self,
        step: StepId,
        bodies: impl Iterator<Item = &'a BodyId>,
        from: &[Option<Rc<Body>>],
        operation: Boolean,
    ) {
        let mut joined = Assembly::default();
        let mut into = None;
        for (&body, made) in bodies.zip(from) {
            into.get_or_insert(body);
            let before = self.all.remove(&body).filter(|before| !before.is_resized);
            let mut before = before.unwrap_or_default();
            let itself = self.piece(step, body, made);
            // One that was only ever cut or copied goes by the name that it has now.
            if let ([only], Some(itself)) = (&mut *before.boards, &itself) {
                only.id = itself.id;
                only.given.clone_from(&itself.given);
            }
            for pieces in [&mut before.parts, &mut before.boards] {
                if pieces.is_empty() {
                    pieces.extend(itself.clone());
                }
            }
            joined.parts.append(&mut before.parts);
            joined.boards.append(&mut before.boards);
        }
        if let Some(into) = into.filter(|_| operation == Boolean::Union) {
            self.all.insert(into, joined);
        }
    }

    /// The boards of a body that was merged, if it is still known where those are. Something that was
    /// only ever one piece has none.
    pub fn boards(&self, body: BodyId) -> Outcome<Vec<BoardOf>> {
        let assembly = self.all.get(&body);
        let assembly = assembly.filter(|own| !own.is_resized && own.boards.len() > 1);
        let boards = assembly.into_iter().flat_map(Assembly::boards);
        let boards = boards.map(|(at, piece)| {
            Ok(BoardOf {
                at,
                named: (piece.id.body, piece.given.clone()),
                shapes: piece.left()?,
            })
        });
        boards.collect()
    }

    /// Whether a body was merged from several.
    pub fn is_merged(&self, body: BodyId) -> bool {
        let assembly = self.all.get(&body);
        assembly.is_some_and(|own| own.boards.len() > 1)
    }

    /// What there is to say of them all.
    pub fn described(&self) -> HashMap<BodyId, Merged> {
        let described = self.all.iter().map(|(&body, assembly)| {
            let merged = Merged {
                parts: assembly.parts.iter().map(Piece::described).collect(),
                is_resized: assembly.is_resized,
                boards: assembly.boards.iter().map(Piece::as_board).collect(),
            };
            (body, merged)
        });
        described.collect()
    }
}

impl Assembly {
    fn pieces(&mut self) -> impl Iterator<Item = &mut Piece> {
        self.parts.iter_mut().chain(&mut self.boards)
    }

    fn boards(&self) -> impl Iterator<Item = (BoardRef, &Piece)> {
        let mut seen: HashMap<PartId, usize> = HashMap::new();
        self.boards.iter().map(move |piece| {
            let count = seen.entry(piece.id).or_default();
            let nth = *count;
            *count += 1;
            (BoardRef { id: piece.id, nth }, piece)
        })
    }

    /// Takes note of what a cut took out of those of the boards of a `body` that it was about.
    fn lose(&mut self, cutter: &Rc<Body>, cut: &CutOut, body: BodyId) {
        let sites = || cut.from.iter().filter(|site| site.body == body);
        let is_cut = |at| sites().any(|site| site.board.is_none_or(|board| board == at));
        let is_cut: Vec<_> = self.boards().map(|(at, _)| is_cut(at)).collect();
        for (piece, _) in self
            .boards
            .iter_mut()
            .zip(is_cut)
            .filter(|(_, is_cut)| *is_cut)
        {
            piece.cuts.push(Removed {
                cutter: Rc::clone(cutter),
                clearance: cut.clearance.unwrap_or_default(),
                motion: Motion::NONE,
            });
        }
    }

    fn shift(&mut self, by: DVec3) {
        let turn = DMat3::IDENTITY;
        for piece in self.pieces() {
            piece.carry(Motion { turn, by });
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
                        piece.carry(Motion { turn, by });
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
