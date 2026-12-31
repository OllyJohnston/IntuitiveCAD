//! What each merged body was put together from, and how big those parts are. For one that was cut, that
//! is what there was before.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use glam::{DMat3, DVec3};

use super::cutting;
use super::protocol::{
    Board, BoardRef, BodyId, Boolean, CutOut, CutSite, Feature, Fit, KernelCommand, Merged, Names,
    PartId, PartOf, Reshape, StepId,
};
use super::roundings::Roundings;
use super::shape::{Outcome, Shape};
use super::steps::{Body, Drawn, draw};
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::Figure;
use crate::viewport::finish::{Coat, Material};
use crate::viewport::frame::OwnBox;
use crate::viewport::picking::Part;
use crate::viewport::sizes::{Sizes, round_about};
use crate::viewport::stock::Stock;

/// Lengths closer together than this many millimetres are the same. Meshes are in single precision.
const CLOSE: f64 = 1e-3;

/// An edit that is in effect, with the bodies that it was worked out from.
pub struct Edit<'a> {
    pub step: StepId,
    pub command: &'a KernelCommand,
    pub from: &'a [Option<Rc<Body>>],
}

/// Where something has gone to since, without changing its size.
#[derive(Clone, Copy)]
struct Motion {
    /// This makes a mirror image of it as well if it was mirrored.
    turn: DMat3,
    by: DVec3,
}

impl From<(DMat3, DVec3)> for Motion {
    fn from((turn, by): (DMat3, DVec3)) -> Self {
        Self { turn, by }
    }
}

impl Motion {
    const NONE: Self = Self {
        turn: DMat3::IDENTITY,
        by: DVec3::ZERO,
    };

    fn shift(by: DVec3) -> Self {
        Self { by, ..Self::NONE }
    }

    /// Where an edit takes a body that was like `before` until then, other than by its shape changing.
    fn of(command: &KernelCommand, before: &Body) -> Option<Self> {
        Some(match command {
            KernelCommand::MoveBody { by, .. } => Self::shift(*by),
            KernelCommand::SnapToFloor { .. } => Self::shift(before.contact.to_floor()),
            KernelCommand::RotateBody { rotation, .. } => {
                rotation.motion(&before.mesh, &before.contact)?.into()
            }
            KernelCommand::MirrorBody { mirror, .. } => mirror.motion(&before.contact).into(),
            &KernelCommand::ResizeBody {
                size: size @ (Size::Diameter(_) | Size::Across(_)),
                length,
                ..
            } => {
                let own = OwnBox::of(&before.mesh, &before.contact);
                Self::shift(size.lift(&own, length))
            }
            _ => return None,
        })
    }

    fn apply(self, point: DVec3) -> DVec3 {
        self.turn * point + self.by
    }

    fn then(self, next: Self) -> Self {
        Self {
            turn: next.turn * self.turn,
            by: next.turn * self.by + next.by,
        }
    }

    fn back(self) -> Self {
        let turn = self.turn.transpose();
        Self {
            turn,
            by: turn * -self.by,
        }
    }
}

/// A body as it was when it went into a merge.
#[derive(Clone)]
struct Piece {
    id: PartId,
    given: Option<String>,
    /// Along with all that has been drawn out of it since.
    made: Rc<Body>,
    /// Without any of that.
    bare: Rc<Body>,
    motion: Motion,
    /// What all of the merged body has been made of since, and which way the grain went when this
    /// was made.
    coat: Option<(Material, DVec3)>,
    /// What was cut out of it or drawn out of it since, in that order.
    since: Vec<Since>,
}

#[derive(Clone)]
enum Since {
    Less(Removed),
    /// This is there now, for all that was cut before.
    More(Removed),
}

impl Since {
    fn what(&mut self) -> &mut Removed {
        let (Self::Less(what) | Self::More(what)) = self;
        what
    }
}

/// The room that a body took out of a piece, which goes wherever that does.
#[derive(Clone)]
pub struct Removed {
    cutter: Rc<Body>,
    clearance: f64,
    motion: Motion,
}

impl Removed {
    /// How it has been turned since.
    pub fn turn(&self) -> DMat3 {
        self.motion.turn
    }

    /// How far another one that the same body took is from this one.
    pub fn to(&self, other: &Self) -> DVec3 {
        other.motion.by - self.motion.by
    }

    /// The body that took it, as that would lie there now.
    pub fn cutter(&self) -> Shape {
        let Motion { turn, by } = self.motion;
        self.cutter.shape.carried(turn, by)
    }

    pub fn shape(&self) -> Outcome<Shape> {
        let Motion { turn, by } = self.motion;
        Ok(self.cutter.shape.grown(self.clearance)?.carried(turn, by))
    }
}

impl Piece {
    fn described(&self) -> PartOf {
        let Drawn { mesh, contact } = self.drawn();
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
        let Drawn { mesh, contact } = self.drawn();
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
        for since in &mut self.since {
            let what = since.what();
            what.motion = what.motion.then(next);
        }
    }

    /// What it looks like as it was made. That is only found out once it is of interest, as it takes far
    /// longer than all the rest.
    fn drawn(&self) -> &Drawn {
        match draw([(&self.id.body, &self.made)]) {
            Ok(()) => &self.made,
            Err((_, reason)) => {
                log::warn!(reason; "A larger piece could not be drawn");
                &self.bare
            }
        }
    }

    /// Goes along with what was drawn out of it, which makes it take a larger piece.
    fn gain(&mut self, raised: &[Removed]) {
        let made = &self.made.shape;
        let more = raised.iter().map(|raised| {
            let Motion { turn, by } = raised.motion.then(self.motion.back());
            let shape = &raised.cutter.shape;
            shape.carried(turn, by).looking_like(made)
        });
        let more: Vec<_> = more.collect();
        // All at once, as this takes longer the more there is of it already.
        let larger = made.combine(&more.iter().collect::<Vec<_>>(), Boolean::Union);
        let larger = larger.map(|larger| larger.with_raised(&more));
        match larger {
            Ok(larger) => self.made = Body::left(larger, HashSet::new()),
            Err(reason) => log::warn!(reason; "A piece could not be made larger"),
        }
        self.since.extend(raised.iter().cloned().map(Since::More));
    }

    /// The box around what it takes to make it, where that is now.
    fn stock(&self) -> Stock {
        let Drawn { mesh, contact } = self.drawn();
        let Motion { turn, by } = self.motion;
        Stock::of(&OwnBox::of(mesh, contact)).carried(turn, by)
    }

    /// What there is of it by now, which can be several shapes: what else there is of the body may be
    /// all that holds them together.
    fn left(&self) -> Outcome<Vec<Shape>> {
        let mut pieces = vec![self.shape()?];
        for run in self.since.chunk_by(|one, next| {
            let is_less = |since| matches!(since, &Since::Less(_));
            is_less(one) && is_less(next)
        }) {
            if let [Since::More(more)] = run {
                pieces = with(pieces, more.shape()?)?;
                continue;
            }
            let cuts = run.iter().filter_map(|since| match since {
                Since::Less(cut) => Some(cut.shape()),
                Since::More(_) => None,
            });
            let cuts: Vec<_> = cuts.collect::<Outcome<_>>()?;
            let left = pieces.iter().map(|piece| piece.left_after(&cuts));
            pieces = left
                .collect::<Outcome<Vec<_>>>()?
                .into_iter()
                .flatten()
                .collect();
        }
        Ok(pieces)
    }

    /// The piece that it was at first where it is now, as if nothing had been done to it since.
    fn shape(&self) -> Outcome<Shape> {
        let Motion { turn, by } = self.motion;
        let Body { shape, .. } = &*self.bare;
        let Drawn { mesh, contact } = &**self.bare;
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
        let edges = self.drawn().mesh.pieces_of(Part::Whole);
        edges.map(|ends| ends.map(|end| turn * end + by)).collect()
    }
}

/// These pieces with one more, which holds together those that it touches.
fn with(pieces: Vec<Shape>, more: Shape) -> Outcome<Vec<Shape>> {
    let mut more = match pieces.first() {
        Some(piece) => more.looking_like(piece),
        None => more,
    };
    let mut apart = Vec::new();
    for piece in pieces {
        if Shape::fit(&[&piece, &more])? == Fit::Touching {
            more = piece.combine(&[&more], Boolean::Union)?;
        } else {
            apart.push(piece);
        }
    }
    apart.push(more);
    Ok(apart)
}

#[derive(Default)]
struct Assembly {
    /// Those with an edit of their own, which none in a copy has.
    parts: Vec<Piece>,
    boards: Vec<Piece>,
    /// Whether all of it was made another size, so that its parts are no longer as big as they were.
    is_resized: bool,
    /// What was cut out of it or stands out of it, or of what it was merged from. Unlike the boards, these are known
    /// for as long as they are where they were in it.
    holes: Vec<HoleMade>,
}

/// What one cut took out of a body, or added to it.
#[derive(Clone)]
pub struct HoleMade {
    pub cut: StepId,
    pub cutter: BodyId,
    /// The same as in a [`CutOut`].
    pub clearance: Option<f64>,
    pub sites: Vec<CutSite>,
    pub removed: Removed,
    /// How far from what made it that was when it was cut.
    pub place: DVec3,
    /// Whether it is where what made it was, and not one that was repeated from that.
    pub is_first: bool,
    /// Whether it is only a copy of the hole that was made.
    pub is_copy: bool,
    /// Whether the body was stretched since, which leaves the hole another shape.
    pub is_stretched: bool,
    /// Whether it stands out of the body, so that nothing was cut at all.
    pub is_raised: bool,
    /// Whether it was a body of its own then, which may have been merged into this one since.
    pub is_piece: bool,
    /// The same as in a [`Hole`](super::protocol::Hole).
    pub figure: Option<Figure>,
}

impl HoleMade {
    pub fn feature(&self) -> Feature {
        match (self.is_piece, self.is_raised) {
            (true, _) => Feature::Piece,
            (false, true) => Feature::Raised,
            (false, false) => Feature::Hole,
        }
    }

    /// What was cut out or added, where that was at the time.
    pub fn as_made(&self) -> Outcome<Shape> {
        self.removed.cutter.shape.duplicate(self.place)
    }

    /// Something that was there at the time, gone along with this since.
    pub fn as_it_went(&self, there: &Shape) -> Shape {
        let Motion { turn, by } = Motion::shift(-self.place).then(self.removed.motion);
        there.carried(turn, by)
    }

    /// Goes along with one side of a body moving, or with what stands out there.
    fn follow_side(&mut self, side: &MovedSide) {
        let vertices = self.removed.cutter.mesh.vertices.iter();
        let places = vertices.map(|vertex| vertex.position.as_dvec3());
        let depths = places.map(|at| side.depth(self.removed.motion.apply(at)));
        let [least, most] = depths.fold([f64::INFINITY, f64::NEG_INFINITY], |[least, most], at| {
            [least.min(at), most.max(at)]
        });
        if side.kept > 0.0 && most <= side.kept + CLOSE {
            let by = Motion::shift(side.by);
            self.removed.motion = self.removed.motion.then(by);
        } else if self.is_raised && least < CLOSE || least + CLOSE < side.kept {
            self.is_stretched = true;
        }
    }
}

/// A side of a body that moves to give it another length.
struct MovedSide {
    own: OwnBox,
    axis: Axis,
    end: End,
    /// How far in from there it all moves as it is.
    kept: f64,
    by: DVec3,
}

impl MovedSide {
    /// All that goes somewhere else in a body that gets another length.
    fn all_of(command: &KernelCommand, before: &Body) -> Vec<Self> {
        let &KernelCommand::ResizeBody {
            size: size @ Size::Along(axis, end),
            length,
            keeps_raised,
            ..
        } = command
        else {
            return Vec::new();
        };
        let own = OwnBox::of(&before.mesh, &before.contact);
        let grown = length - size.within(&own);
        let moved = |axis, end, kept, by| Self {
            own,
            axis,
            end,
            kept,
            by: own.frame.outwards(axis, end) * by,
        };
        if let Some(round) = own.round_ends.filter(|round| round.across == axis) {
            // What is in the middle of a round end stays there, and all the rest halfway across.
            let half = grown / 2.0;
            let ends = End::ALL.map(|end| moved(round.along, end, round.kept_at(end), -half));
            let all = moved(axis, end, f64::INFINITY, half);
            return ends.into_iter().chain([all]).collect();
        }
        let kept = if keeps_raised {
            own.kept_at(axis, end)
        } else {
            0.0
        };
        vec![moved(axis, end, kept, grown)]
    }

    fn depth(&self, at: DVec3) -> f64 {
        self.own.depth(at, self.axis, self.end)
    }
}

/// Every body that was merged or cut, and what each of those is made up of.
#[derive(Default)]
pub struct Assemblies {
    all: HashMap<BodyId, Assembly>,
    /// Which point each turn went about, as seen from the middle of the bounds.
    pivots: HashMap<StepId, DVec3>,
    /// Where each body has gone to since it was made.
    placed: HashMap<BodyId, Motion>,
    /// The point that each turn went about, or that a mirror stood on, as the body lay when it was made.
    points: HashMap<StepId, DVec3>,
    /// How long each change of length left what is between the shapes that stand out.
    lengths: HashMap<StepId, f64>,
    /// How far up each step took its body to put that on the floor.
    lifts: HashMap<StepId, f64>,
    /// The bodies that were drawn on another one as something with no corners of its own to move, along
    /// with their copies.
    plain_pieces: HashSet<BodyId>,
    pub roundings: Roundings,
    pub names: Names,
}

/// One of the boards that a body was merged from.
pub struct BoardOf {
    pub at: BoardRef,
    /// The body that it was made as, and what the user had called that.
    pub named: (BodyId, Option<String>),
    /// What there is of it by now, in as many pieces as that is.
    pub shapes: Vec<Shape>,
    /// The piece that it takes.
    pub stock: Stock,
}

impl Assemblies {
    /// Goes along with the next edit in effect.
    pub fn follow(&mut self, edit: &Edit<'_>) {
        let Edit {
            step,
            command,
            from,
        } = *edit;
        self.roundings.follow(step, command, from);
        if let Some((body, Some(before))) = command.body().zip(from.first()) {
            self.note(step, command, (body, before));
        }
        if let Some((of, copies)) = command.copies() {
            let mut bodies = command.numbers().zip(from);
            let made = bodies.find(|(body, _)| *body == of);
            let Some(made) = made.and_then(|(_, made)| made.as_ref()) else {
                return;
            };
            for (body, placed) in copies {
                let motion = placed.motion(&made.contact).into();
                self.placed.insert(body, self.placed(of).then(motion));
                if let Some(original) = self.all.get(&of) {
                    self.all.insert(body, original.copied(motion));
                }
                if self.plain_pieces.contains(&of) {
                    self.plain_pieces.insert(body);
                }
            }
            return;
        }
        if let Some((body, Some(before))) = command.body().zip(from.first())
            && let Some(motion) = Motion::of(command, before)
        {
            self.placed.insert(body, self.placed(body).then(motion));
            if let Some(assembly) = self.all.get_mut(&body) {
                assembly.carry(motion);
            }
        }
        match command {
            KernelCommand::BooleanOp {
                body,
                tools,
                operation,
            } => self.join(step, [body].into_iter().chain(tools), from, *operation),
            // Any other body of its own gets another size like all the rest.
            KernelCommand::CutWith(cut)
                if cut.adds_body() && !matches!(cut.figure(), Some(Figure::Outline(_))) =>
            {
                self.plain_pieces.insert(cut.cutter);
            }
            KernelCommand::CutWith(cut) => {
                let was = |wanted| {
                    let mut bodies = command.numbers().zip(from);
                    let body = bodies.find(|(body, _)| *body == wanted);
                    body.and_then(|(_, body)| body.as_ref())
                };
                // It could be cut with just now.
                let Ok(cutter) = cutting::cutter_of(cut, was) else {
                    return;
                };
                let places = cut.places();
                let removed = places.into_iter().map(|by| Removed {
                    cutter: Rc::clone(&cutter),
                    clearance: cut.clearance.unwrap_or_default(),
                    motion: Motion::shift(by),
                });
                let removed: Vec<_> = removed.collect();
                if cut.adds_body() {
                    let piece = self.all.entry(cut.cutter).or_default();
                    return piece.note(&removed[..1], (step, cut), &cut.from);
                }
                for (body, made) in command.numbers().zip(from).skip(1) {
                    // What it is cut from is as large as it was before.
                    let whole = self.piece(step, body, made);
                    let assembly = self.all.entry(body).or_default();
                    if assembly.boards.is_empty() {
                        assembly.boards.extend(whole);
                        assembly.is_resized = false;
                    }
                    assembly.take_up(&removed, (step, cut), body);
                }
                if cut.clearance.is_none() {
                    self.all.remove(&cut.cutter);
                } else if let Some(assembly) = self.all.get_mut(&cut.cutter) {
                    for Reshape { by, sizes, .. } in &cut.reshaped {
                        assembly.shift(*by);
                        if !sizes.is_empty() {
                            assembly.is_resized = true;
                            assembly.stretch_piece();
                        }
                    }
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

    /// Takes note of what an edit goes by that has to do with how large its body is, for when that is
    /// changed before it.
    fn note(&mut self, step: StepId, command: &KernelCommand, (body, before): (BodyId, &Body)) {
        let at_first = |point| self.placed(body).back().apply(point);
        match command {
            KernelCommand::RotateBody { rotation, .. } => {
                let pivot = rotation.pivot_on(&before.mesh, &before.contact);
                self.points.insert(step, at_first(pivot));
                self.pivots.insert(step, pivot - before.contact.middle());
                let motion = Motion::of(command, before);
                let lift = motion.map(|motion| (motion.apply(pivot) - pivot).z);
                self.lifts.extend(lift.map(|lift| (step, lift)));
            }
            KernelCommand::SnapToFloor { .. } => {
                self.lifts.insert(step, before.contact.to_floor().z);
            }
            KernelCommand::MirrorBody { mirror, .. } => {
                let mut on = before.contact.middle();
                on[mirror.axis as usize] = mirror.at(&before.contact);
                self.points.insert(step, at_first(on));
            }
            KernelCommand::ResizeBody {
                size,
                length,
                keeps_raised: true,
                ..
            } => {
                let own = OwnBox::of(&before.mesh, &before.contact);
                let standing: f64 = size.standing_out(&own).iter().sum();
                self.lengths.insert(step, length - standing);
            }
            _ => {}
        }
    }

    /// Where a body has gone to since it was made.
    fn placed(&self, body: BodyId) -> Motion {
        self.placed.get(&body).copied().unwrap_or(Motion::NONE)
    }

    /// How much longer a part of a merged body is than it was when it went into that, for what has
    /// been drawn out of it since.
    pub fn gained(&self, whole: BodyId, part: PartId, axis: Axis) -> f64 {
        let mut parts = self.all.get(&whole).into_iter().flat_map(|own| &own.parts);
        parts.find(|own| own.id == part).map_or(0.0, |part| {
            let [made, bare] = [part.drawn(), &part.bare].map(|drawn| {
                let [min, max] = OwnBox::of(&drawn.mesh, &drawn.contact).reach;
                (max - min)[axis as usize]
            });
            made - bare
        })
    }

    fn piece(&self, step: StepId, body: BodyId, made: &Option<Rc<Body>>) -> Option<Piece> {
        Some(Piece {
            id: PartId { merge: step, body },
            given: self.names.given.get(&body).cloned(),
            made: Rc::clone(made.as_ref()?),
            bare: Rc::clone(made.as_ref()?),
            motion: Motion::NONE,
            coat: None,
            since: Vec::new(),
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
            let mut before = self.all.remove(&body).unwrap_or_default();
            joined.holes.append(&mut before.holes);
            if before.is_resized {
                before = Assembly::default();
            }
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
                stock: piece.stock(),
            })
        });
        boards.collect()
    }

    /// The boards that something was cut out of as if none of it had been, given which of them those are.
    /// Nothing is known of a body that was given another size since.
    pub fn uncut(
        &self,
        body: BodyId,
        cut: &Removed,
        is_wanted: impl Fn(BoardRef) -> bool,
    ) -> Option<Vec<Shape>> {
        let assembly = self.all.get(&body).filter(|own| !own.is_resized)?;
        let is_only = assembly.boards.len() == 1;
        let boards = assembly.boards();
        let boards = boards.filter(|(at, _)| is_only || is_wanted(*at));
        let left = boards.map(|(_, piece)| {
            let mut piece = piece.clone();
            piece.since.retain(|since| {
                let is_it = |less: &Removed| Rc::ptr_eq(&less.cutter, &cut.cutter);
                !matches!(since, Since::Less(less) if is_it(less))
            });
            piece.left().ok()
        });
        let left: Option<Vec<_>> = left.collect();
        Some(left?.into_iter().flatten().collect())
    }

    /// The piece that a body was cut from, if that is known and only one.
    pub fn stock(&self, body: BodyId) -> Option<Stock> {
        let assembly = self.all.get(&body).filter(|own| !own.is_resized)?;
        match &*assembly.boards {
            [only] => Some(only.stock()),
            _ => None,
        }
    }

    /// Which point a turn went about, as seen from the middle of the bounds.
    pub fn pivot(&self, turn: StepId) -> Option<DVec3> {
        self.pivots.get(&turn).copied()
    }

    /// The point that a turn went about, or that a mirror stood on, as its body lay when it was made.
    pub fn point(&self, step: StepId) -> Option<DVec3> {
        self.points.get(&step).copied()
    }

    /// Where such a point is by now.
    pub fn now_at(&self, body: BodyId, point: DVec3) -> DVec3 {
        self.placed(body).apply(point)
    }

    /// How long a change of length left a body, without what stands out of it.
    pub fn length(&self, step: StepId) -> Option<f64> {
        self.lengths.get(&step).copied()
    }

    /// How far up a step took its body to put that on the floor.
    pub fn lift(&self, step: StepId) -> Option<f64> {
        self.lifts.get(&step).copied()
    }

    /// What was cut out of a body or stands out of it, latest last.
    pub fn holes(&self, body: BodyId) -> &[HoleMade] {
        self.all.get(&body).map_or(&[], |own| &own.holes)
    }

    /// Every body with something cut out of it, and what that is.
    pub fn all_holes(&self) -> impl Iterator<Item = (BodyId, &HoleMade)> {
        let all = self.all.iter();
        all.flat_map(|(&body, own)| own.holes.iter().map(move |hole| (body, hole)))
    }

    /// Whether all of a body was drawn on another one, but not corner by corner.
    pub fn is_plain_piece(&self, body: BodyId) -> bool {
        self.plain_pieces.contains(&body) && !self.is_merged(body)
    }

    /// The body that another one went into, unless that is still one of its own.
    pub fn whole_with(&self, board: BodyId) -> BodyId {
        let mut all = self.all.iter();
        // Copies of that have the same boards, but no parts with an edit of their own.
        let whole = all.find(|(_, own)| {
            let mut parts = own.parts.iter();
            own.boards.len() > 1 && parts.any(|part| part.id.body == board)
        });
        whole.map_or(board, |(whole, _)| *whole)
    }

    /// Whether a body was merged from several.
    pub fn is_merged(&self, body: BodyId) -> bool {
        let assembly = self.all.get(&body);
        assembly.is_some_and(|own| own.boards.len() > 1)
    }

    /// What there is to say of them all.
    pub fn described(&self) -> HashMap<BodyId, Merged> {
        // A piece that nothing has been done to is a body like any other.
        let all = self.all.iter().filter(|(_, own)| !own.boards.is_empty());
        let described = all.map(|(&body, assembly)| {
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

    /// What there is to know of a copy that has gone there.
    fn copied(&self, motion: Motion) -> Self {
        let holes = self.holes.iter().cloned();
        let holes = holes.map(|hole| HoleMade {
            is_copy: true,
            ..hole
        });
        let mut copy = Self {
            parts: Vec::new(),
            boards: self.boards.clone(),
            is_resized: self.is_resized,
            holes: holes.collect(),
        };
        copy.carry(motion);
        copy
    }

    /// Takes note of what a cut took out of those of the boards of a `body` that it was about, or added
    /// to them.
    fn take_up(&mut self, removed: &[Removed], (step, cut): (StepId, &CutOut), body: BodyId) {
        let sites = cut.from.iter().copied();
        let sites: Vec<_> = sites.filter(|site| site.body == body).collect();
        let is_any = |at| {
            sites
                .iter()
                .any(|site| site.board.is_none_or(|board| board == at))
        };
        let is_it: Vec<_> = self.boards().map(|(at, _)| (at, is_any(at))).collect();
        let boards = self.boards.iter_mut().zip(is_it);
        for (piece, (at, _)) in boards.filter(|(_, (_, is_it))| *is_it) {
            if !cut.is_raised() {
                piece.since.extend(removed.iter().cloned().map(Since::Less));
                continue;
            }
            piece.gain(removed);
            // Later ones are copies, which cannot be changed by themselves.
            let mut parts = self.parts.iter_mut();
            if let Some(part) = parts.find(|part| at.nth == 0 && part.id == at.id) {
                part.made = Rc::clone(&piece.made);
            }
        }
        self.note(removed, (step, cut), &sites);
    }

    /// Takes note of the holes or shapes that came of a cut.
    fn note(&mut self, removed: &[Removed], (step, cut): (StepId, &CutOut), sites: &[CutSite]) {
        let holes = removed.iter().enumerate();
        self.holes.extend(holes.map(|(nth, removed)| HoleMade {
            cut: step,
            cutter: cut.cutter,
            clearance: cut.clearance,
            sites: sites.to_vec(),
            // It has not gone anywhere since.
            place: removed.motion.by,
            removed: removed.clone(),
            is_first: nth == 0,
            is_copy: false,
            is_stretched: false,
            is_raised: cut.is_raised(),
            is_piece: cut.adds_body(),
            figure: cut.figure(),
        }));
    }

    fn shift(&mut self, by: DVec3) {
        self.carry(Motion::shift(by));
    }

    fn carry(&mut self, next: Motion) {
        for piece in self.pieces() {
            piece.carry(next);
        }
        for hole in &mut self.holes {
            hole.removed.motion = hole.removed.motion.then(next);
        }
    }

    fn stretch(&mut self) {
        for hole in &mut self.holes {
            hole.is_stretched = true;
        }
    }

    /// Takes note of this being another size, if it is a piece that was drawn, with nothing else to it.
    fn stretch_piece(&mut self) {
        if self.boards.len() < 2 {
            let mut holes = self.holes.iter_mut();
            if let Some(piece) = holes.find(|hole| hole.is_piece) {
                piece.is_stretched = true;
            }
        }
    }

    /// Goes along with an edit of the merged body, which was like `before` until then, other than by
    /// going wherever that goes.
    fn follow(&mut self, command: &KernelCommand, before: &Body) {
        match command {
            KernelCommand::SetMaterial { coat, .. } => {
                let own = OwnBox::of(&before.mesh, &before.contact);
                let grain = own.frame.direction(coat.along);
                for piece in self.pieces() {
                    let grain = piece.motion.turn.transpose() * grain;
                    piece.coat = Some((coat.material, grain));
                }
            }
            KernelCommand::ResizeBody { size, .. } => {
                self.is_resized = true;
                self.stretch_piece();
                if matches!(size, Size::Stretched(..)) {
                    self.stretch();
                }
                for side in MovedSide::all_of(command, before) {
                    self.holes
                        .iter_mut()
                        .for_each(|hole| hole.follow_side(&side));
                }
            }
            KernelCommand::MitreEnd { .. } => {
                self.is_resized = true;
                self.stretch_piece();
            }
            KernelCommand::ScaleBody { .. } | KernelCommand::SlopeBody { .. } => {
                self.is_resized = true;
                self.stretch();
            }
            _ => {}
        }
    }
}
