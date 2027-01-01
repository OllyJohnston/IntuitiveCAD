//! Holds every solid and how it came to be, and carries out one command at a time on them.

use std::collections::{HashMap, HashSet};
use std::iter;
use std::mem;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;

use cadrum::{Solid, Tessellation};

use glam::DVec3;

use super::clashes;
use super::cutting;
use super::holes;
use super::parts::{Assemblies, Edit};
use super::project_file;
use super::protocol::{
    Base, BodyId, Clash, CutOut, Found, Hole, HoleChange, HoleEdit, KernelCommand, KernelResult,
    Merged, PartId, Past, SpareCommand, SpareNews, StepId, Tried, Updated,
};
use super::raised;
use super::shape::{Outcome, Shape, check_length, explain};
use super::spares::Spares;
use super::steps::{Bodies, Body, Drawn, Made, apply, drafts, draw, inputs, try_out, work_out};
use super::timeline::{Timeline, Trouble};
use crate::examples;
use crate::files::{replace, trouble};
use crate::setup::Setup;
use crate::units::LengthUnit;
use crate::viewport::changes::{Size, taken_up};
use crate::viewport::frame::OwnBox;

/// Until there is a way to change what was drawn out of something.
const GONE: &str = "That body is no longer there.";
const MISSED: &str = "The hole would miss the object.";
const SOME_MISSED: &str = "Some of the holes would miss the object.";
const LATER_MISSED: &str = "A later cut would miss the object. Change or remove that first.";

/// Finer than a 3D printer can follow.
const PRINT_DETAIL: Tessellation = Tessellation {
    deflection_linear: 0.01,
    deflection_angular: 0.1,
    relative_linear: false,
};

/// What came of a step the last time, and what it was worked out from.
#[derive(Clone)]
struct Done {
    /// The step as it was carried out, which for a cut depends on the changes to its holes.
    command: KernelCommand,
    from: Vec<Option<Rc<Body>>>,
    made: Made,
}

impl Done {
    fn is_from(&self, command: &KernelCommand, inputs: &[Option<Rc<Body>>]) -> bool {
        let is_same = |(a, b): (&Option<Rc<Body>>, &Option<Rc<Body>>)| match (a, b) {
            (Some(a), Some(b)) => Rc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        self.command == *command && self.from.iter().zip(inputs).all(is_same)
    }
}

#[derive(Default)]
pub struct Modeler {
    bodies: Bodies,
    timeline: Timeline,
    /// Spares working out again whatever a change to the history makes no difference to.
    done: HashMap<StepId, Done>,
    spares: Spares,
    assemblies: Assemblies,
    merged: Arc<HashMap<BodyId, Merged>>,
}

/// What a history comes to.
#[derive(Default)]
struct Built {
    bodies: Bodies,
    assemblies: Assemblies,
    /// The edits that are not possible.
    troubles: HashMap<StepId, Trouble>,
    /// What is to be different about cuts still to come.
    changes: HashMap<StepId, Vec<HoleEdit>>,
    /// What later steps are to go by, by the latest of the edits that say so.
    held: HashMap<StepId, (StepId, Held)>,
    /// The same for how far up they take a piece.
    lifts: HashMap<StepId, (StepId, f64)>,
}

/// What a step went by before anything was changed ahead of it.
#[derive(Clone, Copy)]
enum Held {
    /// The point that a turn goes about, as seen from the middle of its body.
    Pivot(DVec3),
    /// The same, or a point that a mirror stands on, as the body lay when it was made.
    Point(DVec3),
    /// How long to have a body, without what stands out of it.
    Length(f64),
}

impl Built {
    /// Takes note of what a change to a hole makes of later steps.
    fn expect(&mut self, step: StepId, change: &HoleChange) {
        let edits = self.changes.entry(change.cut).or_default();
        edits.push(change.edit.clone());
        let turns = change.turns.iter();
        let turns = turns.map(|(turn, pivot)| (*turn, Held::Pivot(*pivot)));
        let points = change.points.iter();
        let points = points.map(|(later, point)| (*later, Held::Point(*point)));
        let lengths = change.lengths.iter();
        let lengths = lengths.map(|(later, length)| (*later, Held::Length(*length)));
        for (later, held) in turns.chain(points).chain(lengths) {
            hold(&mut self.held, later, (step, held));
        }
        for (later, lift) in &change.lifts {
            hold(&mut self.lifts, *later, (step, *lift));
        }
    }

    /// An edit that goes by what it went by before, whatever has been changed ahead of it.
    fn held_to(&self, step: StepId, command: &KernelCommand) -> KernelCommand {
        let mut command = command.clone();
        if let Some((_, lift)) = self.lifts.get(&step) {
            match &mut command {
                KernelCommand::RotateBody { rotation, .. } => rotation.lifted = Some(*lift),
                KernelCommand::SnapToFloor { body } => {
                    let (body, by) = (*body, DVec3::Z * *lift);
                    command = KernelCommand::MoveBody { body, by };
                }
                _ => {}
            }
        }
        let held = self.held.get(&step).map(|(_, held)| *held);
        let body = command.body().and_then(|body| {
            let made = self.bodies.get(&body)?;
            draw([(&body, made)]).ok()?;
            Some((body, made))
        });
        let Some((held, (body, before))) = held.zip(body) else {
            return command;
        };
        let middle = before.contact.middle();
        match (&mut command, held) {
            (KernelCommand::RotateBody { rotation, .. }, Held::Pivot(pivot)) => {
                rotation.held = Some(pivot);
            }
            (KernelCommand::RotateBody { rotation, .. }, Held::Point(point)) => {
                rotation.held = Some(self.assemblies.now_at(body, point) - middle);
            }
            (KernelCommand::MirrorBody { mirror, .. }, Held::Point(point)) => {
                let off = self.assemblies.now_at(body, point) - middle;
                mirror.by = 2.0 * off[mirror.axis as usize];
            }
            (KernelCommand::ResizeBody { size, length, .. }, Held::Length(rest)) => {
                let own = OwnBox::of(&before.mesh, &before.contact);
                *length = rest + size.standing_out(&own).iter().sum::<f64>();
            }
            _ => {}
        }
        command
    }
}

/// Has the latest edit that says what a step is to go by have its way.
fn hold<T: Copy>(all: &mut HashMap<StepId, (StepId, T)>, step: StepId, by: (StepId, T)) {
    let latest = all.entry(step).or_insert(by);
    if latest.0.0 <= by.0.0 {
        *latest = by;
    }
}

/// What the copies of a piece run into, as those change along with it.
fn clashes_of_copies(built: &Built, piece: BodyId, cut: StepId) -> Outcome<Vec<Clash>> {
    let copies = built.assemblies.all_holes();
    let copies = copies.filter(|(body, hole)| {
        *body != piece && hole.cut == cut && hole.is_copy && !hole.is_stretched
    });
    let mut copies: Vec<_> = copies.collect();
    copies.sort_by_key(|(body, _)| *body);
    let mut found = Vec::new();
    // Two that run into each other are told of once.
    let mut told = vec![piece];
    for (copy, hole) in copies {
        told.push(copy);
        let others = built.bodies.iter().filter(|(id, _)| !told.contains(id));
        let others = others.map(|(&id, body)| (id, &**body));
        clashes::add(&mut found, clashes::of(&[hole.removed.shape()?], others)?);
    }
    Ok(found)
}

impl Modeler {
    /// `spares` is the folder for spare copies, if there is anywhere to put them.
    pub fn new(spares: Option<PathBuf>) -> Self {
        Self {
            spares: Spares::new(spares),
            ..Self::default()
        }
    }

    /// Carries out a command, or changes nothing and says why.
    pub fn execute(&mut self, command: KernelCommand) -> KernelResult {
        let (name, body) = (command.name(), command.subject());
        self.try_execute(command)
            .unwrap_or_else(|message| KernelResult::KernelError {
                body,
                command: name,
                message,
            })
    }

    /// Every edit so far, as it stands now.
    pub fn past(&self) -> Past {
        Past {
            merged: Arc::clone(&self.merged),
            ..self.timeline.past()
        }
    }

    fn try_execute(&mut self, command: KernelCommand) -> Outcome<KernelResult> {
        match command {
            KernelCommand::ExportStep { bodies, path } => {
                let mut file = Vec::new();
                Solid::write_step(self.solids(&bodies)?, &mut file, cadrum::Step::default())
                    .map_err(explain)?;
                save(path, &file)
            }
            KernelCommand::ExportStl { bodies, path } => {
                let mut file = Vec::new();
                Solid::mesh(self.solids(&bodies)?, PRINT_DETAIL)
                    .and_then(|mesh| mesh.write_stl(&mut file))
                    .map_err(explain)?;
                save(path, &file)
            }
            KernelCommand::Try(edit) => Ok(KernelResult::Tried(match *edit {
                KernelCommand::ChangePart { whole, part, edit } => {
                    self.attempt_part(whole, part, *edit)
                }
                edit => self.attempt(&edit),
            })),
            KernelCommand::CheckFit { bodies } => {
                let fit = Shape::fit(&self.shapes(&bodies)?)?;
                Ok(KernelResult::FitChecked { bodies, fit })
            }
            KernelCommand::CheckCut(plan) => {
                let checked = cutting::check(plan, &self.bodies, &self.assemblies)?;
                Ok(KernelResult::CutChecked(checked.into()))
            }
            KernelCommand::FindBoards { body } => {
                let boards = cutting::boards_of(body, &self.bodies, &self.assemblies)?;
                Ok(KernelResult::BoardsFound(body, boards))
            }
            KernelCommand::FindHole(spot) => {
                let mut found = holes::find(spot, &self.bodies, &self.assemblies);
                if let Ok(Some(hole)) = &mut found
                    && hole.is_traced()
                    && hole.base.is_none()
                {
                    hole.opens = self.opened_by(hole);
                }
                Ok(KernelResult::HoleFound(
                    spot,
                    found.map(|hole| hole.map(Box::new)),
                ))
            }
            KernelCommand::CheckHollow { body, open } => {
                let limits = self
                    .bodies
                    .get(&body)
                    .ok_or(GONE)?
                    .shape
                    .hollow_limits(&open);
                Ok(KernelResult::HollowChecked { body, open, limits })
            }
            KernelCommand::NewProject => {
                Ok(self.replace(None, true, Setup::default(), Timeline::default()))
            }
            KernelCommand::StartWith(edits) => {
                let mut timeline = Timeline::default();
                for edit in edits {
                    timeline.add(edit);
                }
                Ok(self.replace(None, true, Setup::default(), timeline))
            }
            KernelCommand::OpenProject { path } if project_file::is_gone(&path) => {
                Ok(KernelResult::ProjectGone { path })
            }
            KernelCommand::OpenProject { path } => {
                let (setup, timeline) = project_file::read(&path)?;
                Ok(self.replace(Some(path), true, setup, timeline))
            }
            KernelCommand::OpenExample { name } => {
                let copied = project_file::parse(examples::file(&name)?)?;
                let setup = copied.setup();
                Ok(self.replace(None, true, setup, copied.history))
            }
            KernelCommand::SaveProject { path, setup } => {
                project_file::write(&path, &setup, &self.timeline)?;
                Ok(KernelResult::ProjectSaved { path, setup })
            }
            KernelCommand::Spare(command) => self.see_to_spares(command),
            KernelCommand::Undo => Ok(self.rebuild(Timeline::undo)),
            KernelCommand::Redo => Ok(self.rebuild(Timeline::redo)),
            KernelCommand::ChangePart { whole, part, edit } => {
                Ok(self.change_part(whole, part, *edit))
            }
            KernelCommand::SwitchStep { step, on } => {
                Ok(self.rebuild(|timeline| timeline.switch(step, on)))
            }
            edit => self.edit(edit),
        }
    }

    /// Works out what an edit would make of its body.
    fn attempt(&self, edit: &KernelCommand) -> Outcome<Box<Tried>> {
        if let KernelCommand::CutWith(cut) = edit {
            let cut_next = (self.timeline.next_step(), cut);
            if cut.is_raised() {
                let shown = raised::shown(cut_next, &self.bodies, &self.assemblies);
                let (host, body, shapes) = shown.map_err(in_words)?;
                let others = self.bodies.iter().map(|(&id, body)| (id, &**body));
                return Ok(Box::new(Tried {
                    clashes: known(clashes::of(&shapes, others)),
                    ..*tried(host, drafts([(host, &body)])?)?
                }));
            }
            let made = cutting::carry_out(cut_next, &self.bodies, &self.assemblies);
            let made = made.map_err(in_words)?;
            let whole = cut.from.first().ok_or(GONE)?.body;
            let made = made
                .iter()
                .filter_map(|(id, body)| Some((*id, body.as_ref()?)));
            return tried(whole, drafts(made)?);
        }
        let made = try_out(edit, &self.bodies).map_err(in_words)?;
        let made = made.ok_or(GONE)?;
        Ok(Box::new(Tried {
            mesh: made.mesh.clone(),
            contact: made.contact.clone(),
            others: Vec::new(),
            clashes: Vec::new(),
        }))
    }

    fn see_to_spares(&mut self, command: SpareCommand) -> Outcome<KernelResult> {
        let told_of = |found: Option<Found>| found.map_or(SpareNews::NoneFound, SpareNews::Found);
        let news = match command {
            SpareCommand::Find => told_of(self.spares.find()),
            SpareCommand::Keep { original, setup } => {
                self.spares.keep(original, &setup, &self.timeline)?;
                SpareNews::Kept
            }
            SpareCommand::Discard => {
                self.spares.discard()?;
                SpareNews::Discarded
            }
            SpareCommand::Recover => {
                let copied = self.spares.open()?;
                let setup = copied.setup();
                let opened = self.replace(copied.original, false, setup, copied.history);
                self.spares.adopt();
                return Ok(opened);
            }
            SpareCommand::Reject => told_of(self.spares.reject()?),
            SpareCommand::Leave => told_of(self.spares.leave()),
        };
        Ok(KernelResult::Spare(news))
    }

    /// Carries out something new. Only what works goes down in the history.
    fn edit(&mut self, edit: KernelCommand) -> Outcome<KernelResult> {
        let body = edit.body().ok_or("There is nothing to change.")?;
        let mut taken: HashSet<_> = self.bodies.keys().copied().collect();
        if !edit.made().into_iter().all(|new| taken.insert(new)) {
            return Err("There is already a body with that number.".into());
        }
        let consumed = edit.tools().to_vec();
        if iter::once(&body)
            .chain(&consumed)
            .collect::<HashSet<_>>()
            .len()
            <= consumed.len()
        {
            return Err("A body cannot be combined with itself.".into());
        }
        let from = inputs(&edit, &self.bodies);
        let step = self.timeline.next_step();
        let made = work_out(step, &edit, &self.bodies, &self.assemblies).map_err(in_words)?;
        let left = made
            .iter()
            .filter_map(|(id, body)| Some((id, body.as_ref()?)));
        draw(left).map_err(|(_, reason)| reason)?;
        let is_about_several = matches!(
            edit,
            KernelCommand::CutWith(_)
                | KernelCommand::RepeatBody { .. }
                | KernelCommand::MirrorBody { copy: Some(_), .. }
        );
        let before = is_about_several.then(|| self.bodies.clone());
        apply(made.clone(), &mut self.bodies);
        let is_renamed = matches!(edit, KernelCommand::RenameBody { .. });
        let step = self.timeline.add(edit.clone());
        let result = match (before, self.bodies.get(&body)) {
            (Some(before), _) => changes(&before, &self.bodies),
            // There is nothing new to draw.
            _ if is_renamed => KernelResult::Rebuilt {
                updated: Vec::new(),
                removed: Vec::new(),
            },
            (None, Some(made)) => KernelResult::MeshUpdate {
                body,
                mesh: made.mesh.clone().into(),
                contact: made.contact.clone(),
                consumed,
            },
            (None, None) => KernelResult::BodyDeleted { body },
        };
        self.assemblies.follow(&Edit {
            step,
            command: &edit,
            from: &from,
        });
        self.merged = Arc::new(self.assemblies.described());
        let done = Done {
            command: edit,
            from,
            made: Ok(made),
        };
        self.done.insert(step, done);
        Ok(result)
    }

    /// Changes the history, and works out the model that it leads to. Nothing is kept until all of
    /// it has been worked out.
    fn rebuild(&mut self, change: impl FnOnce(&mut Timeline)) -> KernelResult {
        let mut timeline = self.timeline.clone();
        change(&mut timeline);
        self.done.retain(|&step, _| timeline.has(step));
        let built = self.carry_out(&timeline);
        self.take_up(timeline, built)
    }

    /// Makes an edit of a part of a merged body, unless that would leave any edit no longer possible.
    fn change_part(&mut self, whole: BodyId, part: PartId, edit: KernelCommand) -> KernelResult {
        match self.with_part_changed(whole, part, edit, Self::carry_out) {
            Ok((timeline, _, built)) => self.take_up(timeline, built),
            Err(reason) => KernelResult::PartRefused {
                body: whole,
                reason,
            },
        }
    }

    /// Works out what such an edit would make of the whole body.
    fn attempt_part(
        &mut self,
        whole: BodyId,
        part: PartId,
        edit: KernelCommand,
    ) -> Outcome<Box<Tried>> {
        let (_, step, built) = self.with_part_changed(whole, part, edit, Self::follow)?;
        // The next one to be tried has the same number.
        self.done.remove(&step);
        let mut made = changed(&self.bodies, &built.bodies);
        if !made.iter().any(|(body, _)| *body == whole) {
            made.push((whole, built.bodies.get(&whole).ok_or(GONE)?));
        }
        Ok(Box::new(Tried {
            clashes: known(self.clashes_in(&built, whole, part.merge)),
            ..*tried(whole, drafts(made)?)?
        }))
    }

    /// What the shapes that a step just carried out has standing out of a body run into.
    fn clashes_in(&self, built: &Built, whole: BodyId, cut: StepId) -> Outcome<Vec<Clash>> {
        let holes = built.assemblies.holes(whole).iter();
        let raised = holes.filter(|hole| hole.is_raised && !hole.is_copy && !hole.is_stretched);
        let (raised, beside): (Vec<_>, Vec<_>) = raised.partition(|hole| hole.cut == cut);
        let Some(site) = raised.first().and_then(|raised| raised.sites.first()) else {
            return Ok(Vec::new());
        };
        let shapes = raised.iter().map(|raised| raised.removed.shape());
        let shapes: Vec<_> = shapes.collect::<Outcome<_>>()?;
        let others = built.bodies.iter().filter(|(id, _)| **id != whole);
        let mut found = clashes::of(&shapes, others.map(|(&id, body)| (id, &**body)))?;
        let before = self.done.get(&cut).and_then(|done| {
            let mut from = done.command.numbers().zip(&done.from);
            from.find(|(body, _)| *body == site.body)?.1.as_ref()
        });
        let before = before.map(|before| &**before);
        let since = beside.into_iter();
        let since = since.filter(|other| self.timeline.is_later(other.cut, cut));
        let since: Vec<_> = since.collect();
        let is_piece = self.timeline.adds_body(cut);
        // All of a piece is what was drawn, and what it stands on is one of the others.
        if !is_piece || built.assemblies.is_merged(whole) {
            found.splice(0..0, clashes::with_own(&raised, whole, before, &since)?);
        }
        if is_piece {
            clashes::add(&mut found, clashes_of_copies(built, whole, cut)?);
        }
        Ok(found)
    }

    /// What a hole is in as if that and all that were repeated from it had never been cut, with the side
    /// that it opens at.
    fn opened_by(&mut self, hole: &Hole) -> Option<Base> {
        let whole = holes::uncut(
            hole,
            holes::made_as(hole, &self.assemblies)?,
            &self.assemblies,
        );
        let whole = match whole {
            Some(whole) => whole,
            None => self.without(hole)?,
        };
        holes::opening(holes::made_as(hole, &self.assemblies)?, whole)
    }

    /// The same worked out by having everything done again, which takes much longer.
    fn without(&mut self, hole: &Hole) -> Option<Vec<Shape>> {
        let gone = HoleEdit::Remove(hole.sites.clone());
        let mut change = HoleChange::new(hole.cut, hole.cutter, gone);
        self.hold_later(hole.body, &mut change);
        let mut timeline = self.timeline.clone();
        timeline.insert(KernelCommand::ChangeHole(change), Some(hole.cut));
        // What is there for real must not have to be done again as well.
        let done = self.done.clone();
        // Whatever went by the hole itself is just left out.
        let built = self.follow(&timeline);
        self.done = done;
        holes::boards_of(hole, built.bodies.get(&hole.body)?, &built.assemblies)
    }

    /// Has a change to a hole say what later steps went by, for them to leave their bodies where they
    /// are.
    fn hold_later(&self, whole: BodyId, change: &mut HoleChange) {
        let steps = self.timeline.since(change.cut);
        let since = steps.iter().map(|step| step.id);
        let known = &self.assemblies;
        if self.timeline.adds_body(change.cut) {
            // Only those of the piece itself, as any copies stand on the floor by themselves.
            let own = steps.iter().filter(|step| {
                let body = step.command.body();
                body == Some(whole) || body == Some(change.cutter)
            });
            let lifts = own.filter_map(|step| Some((step.id, known.lift(step.id)?)));
            change.lifts = lifts.collect();
        }
        if self.timeline.is_raised(change.cut) {
            let point = |step| Some((step, known.point(step)?));
            change.points = since.clone().filter_map(point).collect();
            let length = |step| Some((step, known.length(step)?));
            change.lengths = since.filter_map(length).collect();
        } else {
            let pivot = |step| Some((step, known.pivot(step)?));
            change.turns = since.filter_map(pivot).collect();
        }
    }

    /// Works out the whole history with such an edit in it. How that is done says whether all of it is
    /// drawn as well.
    fn with_part_changed(
        &mut self,
        whole: BodyId,
        part: PartId,
        mut edit: KernelCommand,
        carry_out: impl FnOnce(&mut Self, &Timeline) -> Built,
    ) -> Outcome<(Timeline, StepId, Built)> {
        if let KernelCommand::ChangeHole(change) = &mut edit {
            self.hold_later(whole, change);
        }
        if let KernelCommand::ResizeBody {
            size: Size::Along(axis, _),
            length,
            ..
        } = &mut edit
        {
            // The size is that of all of it, and what was drawn out of it comes later.
            let gained = self.assemblies.gained(whole, part, *axis);
            *length -= gained;
            if gained > 0.0 && check_length(*length).is_err() {
                return Err(taken_up([gained, 0.0], LengthUnit::Millimetre));
            }
        }
        let is_hole = matches!(edit, KernelCommand::ChangeHole(_));
        let is_moved_hole = matches!(
            &edit,
            KernelCommand::ChangeHole(HoleChange {
                edit: HoleEdit::Reshape(_) | HoleEdit::Repeat(_),
                ..
            })
        );
        let mut timeline = self.timeline.clone();
        let step = timeline.insert(edit, Some(part.merge));
        let built = carry_out(self, &timeline);
        let is_in_effect = |step: &StepId| self.timeline.in_effect().any(|own| own.id == *step);
        let is_new = |id: &StepId| *id == step || is_in_effect(id);
        let trouble = {
            let was = &self.assemblies.roundings;
            let steps = timeline.wanted().map(|step| step.id).filter(is_new);
            let mut steps = steps.filter(|step| !was.is_undone(*step));
            steps.find_map(|step| {
                let lost = was.lost(step, &built.assemblies.roundings);
                let trouble = lost.map(Trouble::Failed);
                Some((
                    step,
                    trouble.or_else(|| built.troubles.get(&step).cloned())?,
                ))
            })
        };
        let refused = match trouble {
            Some((of, Trouble::Failed(reason))) if is_hole && cutting::is_miss(&reason) => {
                let missed = if of == part.merge {
                    MISSED
                } else {
                    LATER_MISSED
                };
                Some(missed.to_owned())
            }
            Some((_, trouble)) => Some(in_words(trouble)),
            // A piece of its own does not have to be in or on anything.
            None if !is_moved_hole || self.timeline.adds_body(part.merge) => None,
            None if self.is_missed(whole, part.merge) => Some(MISSED.to_owned()),
            None if self.has_idle_holes(part.merge) => Some(SOME_MISSED.to_owned()),
            None => None,
        };
        if let Some(reason) = refused {
            // The next one to be tried has the same number.
            self.done.remove(&step);
            return Err(reason);
        }
        Ok((timeline, step, built))
    }

    /// Whether a cut that was just carried out took nothing out of what a body came of.
    fn is_missed(&self, whole: BodyId, cut: StepId) -> bool {
        let Some(Done {
            command,
            from,
            made: Ok(made),
        }) = self.done.get(&cut)
        else {
            return true;
        };
        let holes = self.assemblies.holes(whole).iter();
        let holes = holes.filter(|hole| hole.cut == cut);
        let mut sites = holes.flat_map(|hole| &hole.sites);
        let is_left_alone = |body: BodyId| {
            let before = command.numbers().zip(from).find(|(own, _)| *own == body);
            let after = made.iter().find(|(own, _)| *own == body);
            match (before, after) {
                (Some((_, Some(before))), Some((_, Some(after)))) => Rc::ptr_eq(before, after),
                _ => true,
            }
        };
        sites.all(|site| is_left_alone(site.body))
    }

    /// Whether there is nothing at all where one of the holes of a cut that was just carried out is.
    fn has_idle_holes(&self, cut: StepId) -> bool {
        match self.done.get(&cut) {
            Some(Done {
                command: KernelCommand::CutWith(cut),
                from,
                made: Ok(made),
            }) => cutting::has_idle_holes(cut, from, made),
            _ => false,
        }
    }

    /// Works out what all the edits come to, and which of them are not possible.
    fn carry_out(&mut self, timeline: &Timeline) -> Built {
        loop {
            let built = self.follow(timeline);
            let Err((body, reason)) = draw(&built.bodies) else {
                return built;
            };
            // Whatever left it like that is not possible either.
            let left = &built.bodies[&body];
            let is_it = |(_, made): &(_, Option<Rc<Body>>)| {
                made.as_ref().is_some_and(|made| Rc::ptr_eq(made, left))
            };
            let mut steps = timeline.wanted().map(|step| step.id);
            let made_it = |id: &StepId| {
                let made = self.done.get(id).map(|done| &done.made);
                made.is_some_and(|made| made.as_ref().is_ok_and(|made| made.iter().any(is_it)))
            };
            let Some(step) = steps.find(made_it) else {
                return built;
            };
            let done = self.done.get_mut(&step);
            done.into_iter()
                .for_each(|done| done.made = Err(Trouble::Failed(reason.clone())));
        }
    }

    fn follow(&mut self, timeline: &Timeline) -> Built {
        let mut built = Built::default();
        for step in timeline.wanted() {
            let command = match &step.command {
                KernelCommand::ChangeHole(change) if timeline.is_drawn(change.cut) => {
                    // There is no body that it would have to wait for.
                    built.expect(step.id, change);
                    continue;
                }
                KernelCommand::CutWith(cut) => {
                    let changes = built.changes.remove(&step.id).unwrap_or_default();
                    let cut = changes.iter().fold(cut.clone(), CutOut::changed);
                    &KernelCommand::CutWith(cut)
                }
                command => &built.held_to(step.id, command),
            };
            match self.recall(step.id, command, &built) {
                Ok(made) => {
                    apply(made, &mut built.bodies);
                    if let KernelCommand::ChangeHole(change) = command {
                        built.expect(step.id, change);
                    }
                    let done = &self.done[&step.id];
                    built.assemblies.follow(&Edit {
                        step: step.id,
                        command,
                        from: &done.from,
                    });
                }
                Err(trouble) => {
                    let from = &self.done[&step.id].from;
                    let roundings = &mut built.assemblies.roundings;
                    roundings.note(step.id, command, from);
                    built.troubles.insert(step.id, trouble);
                }
            }
        }
        built
    }

    fn take_up(&mut self, mut timeline: Timeline, built: Built) -> KernelResult {
        timeline.note(built.troubles);
        self.timeline = timeline;
        self.merged = Arc::new(built.assemblies.described());
        self.assemblies = built.assemblies;
        let before = mem::replace(&mut self.bodies, built.bodies);
        changes(&before, &self.bodies)
    }

    /// Leaves everything behind for another project, once all of that has been worked out.
    fn replace(
        &mut self,
        path: Option<PathBuf>,
        is_saved: bool,
        setup: Setup,
        timeline: Timeline,
    ) -> KernelResult {
        // Steps of different projects can have the same numbers, so nothing done is kept either.
        let mut opened = Self {
            timeline,
            ..Self::default()
        };
        opened.rebuild(|_| {});
        let bodies = updated(&Bodies::new(), &opened.bodies);
        let next = opened.timeline.next_body();
        opened.spares = mem::take(&mut self.spares);
        *self = opened;
        KernelResult::ProjectOpened {
            path,
            is_saved,
            setup,
            bodies,
            next,
        }
    }

    /// What a step makes of these bodies, which is often what it made of them before.
    fn recall(&mut self, step: StepId, command: &KernelCommand, so_far: &Built) -> Made {
        let from = inputs(command, &so_far.bodies);
        let done = self.done.get(&step);
        if let Some(done) = done.filter(|done| done.is_from(command, &from)) {
            return done.made.clone();
        }
        let made = drawn_for(command, &from)
            .and_then(|()| work_out(step, command, &so_far.bodies, &so_far.assemblies));
        let done = Done {
            command: command.clone(),
            from,
            made: made.clone(),
        };
        self.done.insert(step, done);
        made
    }

    #[cfg(test)]
    pub fn body(&self, body: BodyId) -> Option<&Rc<Body>> {
        self.bodies.get(&body)
    }

    #[cfg(test)]
    pub fn holes_of(&self, body: BodyId) -> &[super::parts::HoleMade] {
        self.assemblies.holes(body)
    }

    fn solids(&self, bodies: &[BodyId]) -> Outcome<Vec<&Solid>> {
        let shapes = self.shapes(bodies)?.into_iter();
        Ok(shapes.map(|shape| &shape.solid).collect())
    }

    fn shapes(&self, bodies: &[BodyId]) -> Outcome<Vec<&Shape>> {
        if bodies.is_empty() {
            return Err("No bodies were chosen.".into());
        }
        let shape = |body| self.bodies.get(body).map(|body| &body.shape);
        let shapes = bodies.iter().map(|body| shape(body).ok_or(GONE.into()));
        shapes.collect()
    }
}

/// What a shape runs into as far as that is known, as it can be made anyway.
fn known(clashes: Outcome<Vec<Clash>>) -> Vec<Clash> {
    clashes.unwrap_or_else(|reason| {
        log::warn!(reason; "What a shape runs into could not be found out");
        Vec::new()
    })
}

/// What there is to show of an edit to a body, given all that would be different.
fn tried(whole: BodyId, mut made: Vec<(BodyId, Drawn)>) -> Outcome<Box<Tried>> {
    let at = made.iter().position(|(body, _)| *body == whole);
    let (_, Drawn { mesh, contact }) = made.swap_remove(at.ok_or(GONE)?);
    let others = made.into_iter().map(|(body, drawn)| Updated {
        body,
        mesh: drawn.mesh,
        contact: drawn.contact,
    });
    Ok(Box::new(Tried {
        mesh,
        contact,
        others: others.collect(),
        clashes: Vec::new(),
    }))
}

/// Draws the bodies that a step goes by the looks of, which for a cut is only what cuts.
fn drawn_for(command: &KernelCommand, from: &[Option<Rc<Body>>]) -> Result<(), Trouble> {
    let count = match command {
        KernelCommand::CutWith(_) => 1,
        KernelCommand::ChangeHole(_) | KernelCommand::RenameBody { .. } => 0,
        _ => from.len(),
    };
    let bodies: Vec<_> = command.numbers().zip(from).take(count).collect();
    let bodies = bodies
        .iter()
        .filter_map(|(id, body)| Some((id, body.as_ref()?)));
    draw(bodies).map_err(|(_, reason)| Trouble::Failed(reason))
}

fn in_words(trouble: Trouble) -> String {
    match trouble {
        Trouble::Resting => GONE.into(),
        Trouble::Failed(reason) => reason,
    }
}

fn changes(before: &Bodies, after: &Bodies) -> KernelResult {
    let updated = updated(before, after);
    let removed = before.keys().filter(|&body| !after.contains_key(body));
    let mut removed: Vec<_> = removed.copied().collect();
    removed.sort();
    KernelResult::Rebuilt { updated, removed }
}

/// The bodies that are new or no longer the same, in the order of their numbers.
fn changed<'a>(before: &Bodies, after: &'a Bodies) -> Vec<(BodyId, &'a Rc<Body>)> {
    let is_new = |(id, body): &(BodyId, &Rc<Body>)| {
        let old = before.get(id);
        old.is_none_or(|old| !Rc::ptr_eq(old, body))
    };
    let all = after.iter().map(|(&id, body)| (id, body));
    let mut changed: Vec<_> = all.filter(is_new).collect();
    changed.sort_by_key(|(id, _)| *id);
    changed
}

fn updated(before: &Bodies, after: &Bodies) -> Vec<Updated> {
    let changed = changed(before, after).into_iter();
    let updated = changed.map(|(body, made)| Updated {
        body,
        mesh: made.mesh.clone(),
        contact: made.contact.clone(),
    });
    updated.collect()
}

fn save(path: PathBuf, file: &[u8]) -> Outcome<KernelResult> {
    replace(&path, file).map_err(|error| {
        log::warn!(error:%; "Objects could not be saved");
        trouble(&error, "The folder is no longer there.")
    })?;
    Ok(KernelResult::ExportComplete { path })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use glam::Vec3;

    use super::super::protocol::{Board, Boolean, Fit, RowState};
    use super::*;
    use crate::mover::Anchor;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends::{self, Blend, Blending, EdgeRef};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::floor_contact::Standing;
    use crate::viewport::frame::OwnBox;
    use crate::viewport::landmarks::{Kind, landmarks};
    use crate::viewport::mesh::Mesh;
    use crate::viewport::mesh::bounds_of;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::sizes::{Listed, position_of};
    use crate::viewport::timber::{Mitre, Timber};
    use crate::viewport::wedge::Slope;
    use crate::workspace::Workspace;

    const BLOCK: BodyId = BodyId(1);
    const DRILL: BodyId = BodyId(2);
    const NEXT: BodyId = BodyId(3);
    const LAST: BodyId = BodyId(4);

    fn block() -> KernelCommand {
        KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::ZERO,
            size: DVec3::splat(20.0),
            color: Vec3::ONE,
        }
    }

    fn drill() -> KernelCommand {
        KernelCommand::CreateCylinder {
            body: DRILL,
            base: DVec3::new(10.0, 10.0, -5.0),
            height: DVec3::Z * 30.0,
            radius: 4.0,
            color: Vec3::ONE,
        }
    }

    fn cut() -> KernelCommand {
        KernelCommand::BooleanOp {
            body: BLOCK,
            tools: vec![DRILL],
            operation: Boolean::Subtract,
        }
    }

    /// A workshop with a block and a drill in it.
    fn modeler() -> Modeler {
        let mut modeler = Modeler::default();
        for command in [block(), drill()] {
            updated(modeler.execute(command));
        }
        modeler
    }

    fn updated(result: KernelResult) -> (BodyId, Mesh, Vec<BodyId>) {
        match result {
            KernelResult::MeshUpdate {
                body,
                mesh,
                consumed,
                ..
            } => (body, *mesh, consumed),
            other => panic!("no new mesh: {other:?}"),
        }
    }

    fn assert_refused(result: KernelResult) {
        let KernelResult::KernelError { message, .. } = result else {
            panic!("should have been refused");
        };
        assert!(!message.is_empty());
    }

    fn highest(mesh: &Mesh) -> f32 {
        let heights = mesh.vertices.iter().map(|vertex| vertex.position.z);
        heights.fold(f32::NEG_INFINITY, f32::max)
    }

    #[test]
    fn a_new_body_comes_back_as_a_mesh() {
        let (body, mesh, consumed) = updated(Modeler::default().execute(block()));
        assert_eq!((body, consumed), (BLOCK, vec![]));
        assert_eq!(mesh.indices.len(), 36);
    }

    #[test]
    fn a_name_in_use_is_not_given_to_a_second_body() {
        let mut modeler = modeler();
        assert_refused(modeler.execute(block()));
        assert_eq!(modeler.bodies.len(), 2);
    }

    #[test]
    fn cutting_uses_the_tool_up() {
        let mut modeler = modeler();
        let (body, _, consumed) = updated(modeler.execute(cut()));
        assert_eq!((body, consumed), (BLOCK, vec![DRILL]));
        assert_refused(modeler.execute(cut()));
    }

    /// The block, one beside it and one beside that.
    fn row_of_blocks() -> Modeler {
        let mut modeler = Modeler::default();
        updated(modeler.execute(block()));
        for (body, x) in [(NEXT, 20.0), (LAST, 40.0)] {
            updated(modeler.execute(KernelCommand::CreateBox {
                body,
                min: DVec3::X * x,
                size: DVec3::splat(20.0),
                color: Vec3::ONE,
            }));
        }
        modeler
    }

    fn merge(tools: &[BodyId]) -> KernelCommand {
        KernelCommand::BooleanOp {
            body: BLOCK,
            tools: tools.into(),
            operation: Boolean::Union,
        }
    }

    #[test]
    fn several_bodies_merge_in_one_step_and_come_apart_in_one() {
        let mut modeler = row_of_blocks();
        let before = model(&modeler);
        let (body, _, consumed) = updated(modeler.execute(merge(&[LAST, NEXT])));
        assert_eq!((body, consumed), (BLOCK, vec![LAST, NEXT]));
        assert_eq!(modeler.bodies.len(), 1);
        assert_eq!(modeler.past().rows.len(), 4);
        modeler.execute(KernelCommand::Undo);
        assert_eq!(model(&modeler), before);
        modeler.execute(KernelCommand::Redo);
        assert_eq!(modeler.bodies.len(), 1);
        rebuilt(switch(&mut modeler, 3, false));
        assert_eq!(model(&modeler), before);
    }

    /// What to ask to give the only merged body's part a new size along one of its axes.
    fn resize_part(modeler: &Modeler, part: usize, axis: Axis, length: f64) -> KernelCommand {
        let part = modeler.merged[&BLOCK].parts[part].id;
        let size = Size::Along(axis, End::Max);
        let edit = KernelCommand::ResizeBody {
            body: part.body,
            size,
            called: axis,
            length,
            keeps_raised: true,
        };
        KernelCommand::ChangePart {
            whole: BLOCK,
            part,
            edit: Box::new(edit),
        }
    }

    fn sizes_of_parts(modeler: &Modeler) -> Vec<[f64; 3]> {
        let parts = modeler.merged[&BLOCK].parts.iter();
        let length = |size: Option<Listed>| size.map_or(0.0, |size| size.length);
        parts.map(|part| part.sizes.map(length)).collect()
    }

    #[test]
    fn a_part_can_be_changed_after_merging_and_the_rest_follows() {
        let mut modeler = row_of_blocks();
        updated(modeler.execute(merge(&[NEXT, LAST])));
        updated(modeler.execute(slide(DVec3::Y * 5.0)));
        let before = model(&modeler);
        let taller = resize_part(&modeler, 1, Axis::Z, 50.0);
        assert_eq!(rebuilt(modeler.execute(taller)), (vec![BLOCK], vec![]));
        let expected = [[20.0; 3], [20.0, 20.0, 50.0], [20.0; 3]];
        assert_eq!(sizes_of_parts(&modeler), expected);
        let bounds = modeler.bodies[&BLOCK].contact.bounds;
        assert!(bounds[0].abs_diff_eq(DVec3::Y * 5.0, 1e-9), "{bounds:?}");
        assert!(bounds[1].abs_diff_eq(DVec3::new(60.0, 25.0, 50.0), 1e-9));
        let rows = modeler.past().rows;
        let names: Vec<_> = rows.iter().map(|row| row.command.name()).collect();
        assert_eq!(names[3..], ["ResizeBody", "BooleanOp", "MoveBody"]);
        modeler.execute(KernelCommand::Undo);
        assert_eq!(model(&modeler), before);
        modeler.execute(KernelCommand::Redo);
        assert_eq!(sizes_of_parts(&modeler), expected);

        // From a file it all comes back the same.
        let kept = serde_json::to_string(&modeler.timeline).expect("plain data");
        let kept: Timeline = serde_json::from_str(&kept).expect("a history");
        let after = model(&modeler);
        let kept = kept.revived().expect("a sound one");
        modeler.replace(None, true, Setup::default(), kept);
        assert_eq!(model(&modeler), after);
        assert_eq!(sizes_of_parts(&modeler), expected);
    }

    #[test]
    fn a_new_name_changes_no_body_and_parts_keep_the_ones_that_they_had() {
        let mut modeler = row_of_blocks();
        let rename = |body, name: &str| KernelCommand::RenameBody {
            body,
            name: name.into(),
        };
        let before = modeler.bodies.clone();
        let nothing = (Vec::new(), Vec::new());
        assert_eq!(rebuilt(modeler.execute(rename(NEXT, "Leg"))), nothing);
        assert!(Rc::ptr_eq(&before[&NEXT], &modeler.bodies[&NEXT]));
        updated(modeler.execute(merge(&[NEXT, LAST])));
        rebuilt(modeler.execute(rename(BLOCK, "Table")));
        assert_eq!(modeler.past().names.of(BLOCK), Some("Table"));
        let given = |modeler: &Modeler| {
            let parts = modeler.merged[&BLOCK].parts.iter();
            parts.map(|part| part.given.clone()).collect::<Vec<_>>()
        };
        assert_eq!(given(&modeler), [None, Some("Leg".into()), None]);
        for (index, name) in [(0, "Top"), (2, "Rail")] {
            let part = modeler.merged[&BLOCK].parts[index].id;
            let renamed = modeler.execute(KernelCommand::ChangePart {
                whole: BLOCK,
                part,
                edit: rename(part.body, name).into(),
            });
            assert_eq!(rebuilt(renamed), nothing);
        }
        let all = ["Top", "Leg", "Rail"].map(|name| Some(name.to_owned()));
        assert_eq!(given(&modeler), all);
        assert_eq!(modeler.past().names.of(BLOCK), Some("Table"));
        // Taking a name back from before the merge leaves all the rest as it is.
        assert_eq!(rebuilt(switch(&mut modeler, 3, false)), nothing);
        let gone = modeler.execute(rename(NEXT, "Foot"));
        assert!(matches!(gone, KernelResult::KernelError { .. }), "{gone:?}");
    }

    #[test]
    fn a_part_that_would_no_longer_fit_is_left_alone_and_another_size_can_be_tried() {
        let mut modeler = row_of_blocks();
        updated(modeler.execute(merge(&[NEXT, LAST])));
        let before = (model(&modeler), modeler.past());
        // The last block would be left behind.
        for length in [10.0, 15.0] {
            let shorter = resize_part(&modeler, 1, Axis::X, length);
            let result = modeler.execute(shorter);
            let is_refused = matches!(&result, KernelResult::PartRefused { body: BLOCK, .. });
            assert!(is_refused, "{result:?}");
            assert_eq!((model(&modeler), modeler.past()), before);
        }
        rebuilt(modeler.execute(resize_part(&modeler, 1, Axis::X, 25.0)));
        assert_eq!(sizes_of_parts(&modeler)[1], [25.0, 20.0, 20.0]);
    }

    #[test]
    fn a_merge_of_merged_bodies_has_all_the_simple_parts_where_they_are_now() {
        let mut modeler = row_of_blocks();
        updated(modeler.execute(merge(&[NEXT])));
        let turn = |axis| KernelCommand::RotateBody {
            body: BLOCK,
            rotation: Rotation::new(axis, 90.0, None).expect("a turn"),
        };
        updated(modeler.execute(slide(DVec3::new(0.0, 0.0, 7.0))));
        updated(modeler.execute(KernelCommand::SnapToFloor { body: BLOCK }));
        updated(modeler.execute(merge(&[LAST])));
        updated(modeler.execute(turn(Axis::Y)));
        updated(modeler.execute(turn(Axis::Z)));
        let merged = &modeler.merged[&BLOCK];
        let parts: Vec<_> = merged.parts.iter().map(|part| part.id.body).collect();
        assert_eq!(parts, [BLOCK, NEXT, LAST]);
        let ends = merged.parts.iter().flat_map(|part| &part.outline).flatten();
        let reach = bounds_of(ends.copied()).expect("edges");
        let bounds = modeler.bodies[&BLOCK].contact.bounds;
        for (reach, bound) in reach.into_iter().zip(bounds) {
            assert!(reach.abs_diff_eq(bound, 1e-4), "{reach} {bound}");
        }

        let scale = KernelCommand::ScaleBody {
            body: BLOCK,
            factor: 2.0,
        };
        assert!(!modeler.merged[&BLOCK].is_resized);
        updated(modeler.execute(scale));
        assert!(modeler.merged[&BLOCK].is_resized);
    }

    #[test]
    fn a_copy_of_a_merged_body_takes_the_same_boards_and_grain_goes_along_with_a_board() {
        let mut modeler = row_of_blocks();
        let turn = |body| KernelCommand::RotateBody {
            body,
            rotation: Rotation::new(Axis::Z, 90.0, None).expect("a turn"),
        };
        let boards = |modeler: &Modeler, body| {
            let boards = modeler.merged[&body].boards.iter();
            let board = |board: &Board| (board.body, board.made_of.map(|(_, along)| along));
            boards.map(board).collect::<Vec<_>>()
        };
        updated(modeler.execute(turn(NEXT)));
        updated(modeler.execute(merge(&[NEXT])));
        let expected = [(BLOCK, Some(Axis::X)), (NEXT, Some(Axis::X))];
        assert_eq!(boards(&modeler, BLOCK), expected);
        updated(modeler.execute(turn(BLOCK)));
        updated(modeler.execute(KernelCommand::SetMaterial {
            body: BLOCK,
            coat: Coat {
                material: Material::Oak,
                along: Axis::X,
                called: Axis::Y,
            },
        }));
        let expected = [(BLOCK, Some(Axis::X)), (NEXT, Some(Axis::Y))];
        assert_eq!(boards(&modeler, BLOCK), expected);

        let copy = BodyId(9);
        updated(modeler.execute(duplicate(BLOCK, copy, 60.0)));
        assert_eq!(boards(&modeler, copy), expected);
        assert!(modeler.merged[&copy].parts.is_empty(), "nothing to change");
        let ends = modeler.merged[&copy].boards.iter();
        let ends = ends.flat_map(|board| &board.outline).flatten();
        let reach = bounds_of(ends.copied()).expect("edges");
        let bounds = modeler.bodies[&copy].contact.bounds;
        assert!(reach[0].abs_diff_eq(bounds[0], 1e-4) && reach[1].abs_diff_eq(bounds[1], 1e-4));
        // It is a single part of whatever it is merged into, but still as many boards.
        updated(modeler.execute(KernelCommand::MoveBody {
            body: copy,
            by: modeler.bodies[&BLOCK].contact.bounds[1].with_z(0.0) * DVec3::X
                - bounds[0] * DVec3::X,
        }));
        updated(modeler.execute(merge(&[copy])));
        assert_eq!(boards(&modeler, BLOCK), [expected, expected].concat());
        let parts = modeler.merged[&BLOCK].parts.iter();
        let parts: Vec<_> = parts.map(|part| part.id.body).collect();
        assert_eq!(parts, [BLOCK, NEXT, copy]);
    }

    #[test]
    fn a_merge_that_no_longer_touches_leaves_the_bodies_apart_and_says_so() {
        let mut modeler = row_of_blocks();
        for command in [
            slide(DVec3::Y * 90.0),
            slide(DVec3::Y * -90.0),
            merge(&[NEXT]),
        ] {
            updated(modeler.execute(command));
        }
        rebuilt(switch(&mut modeler, 4, false));
        assert_eq!(modeler.bodies.len(), 3);
        let state = &modeler.past().rows[5].state;
        assert!(matches!(state, RowState::Failed(reason) if reason.contains("touch")));
        rebuilt(switch(&mut modeler, 4, true));
        assert_eq!(modeler.bodies.len(), 2);
    }

    #[test]
    fn a_body_is_not_merged_with_itself_or_with_another_twice() {
        let mut modeler = row_of_blocks();
        assert_refused(modeler.execute(merge(&[NEXT, BLOCK])));
        assert_refused(modeler.execute(merge(&[NEXT, NEXT])));
        assert_eq!(modeler.bodies.len(), 3);
    }

    #[test]
    fn checking_whether_bodies_fit_changes_nothing() {
        let mut modeler = row_of_blocks();
        let mut check = |bodies: &[BodyId]| {
            let bodies = bodies.to_vec();
            modeler.execute(KernelCommand::CheckFit { bodies })
        };
        let KernelResult::FitChecked { bodies, fit } = check(&[BLOCK, LAST]) else {
            panic!("no answer");
        };
        assert_eq!((bodies, fit), (vec![BLOCK, LAST], Fit::Apart(20.0)));
        assert!(matches!(
            check(&[BLOCK, LAST, NEXT]),
            KernelResult::FitChecked {
                fit: Fit::Touching,
                ..
            }
        ));
        assert_refused(check(&[BLOCK, BodyId(77)]));
        assert!(modeler.past().rows.len() == 3 && modeler.bodies.len() == 3);
    }

    #[test]
    fn a_deleted_body_is_gone_for_good() {
        let mut modeler = modeler();
        let delete = || KernelCommand::DeleteBody { body: BLOCK };
        let deleted = modeler.execute(delete());
        assert!(matches!(deleted, KernelResult::BodyDeleted { body: BLOCK }));
        assert_refused(modeler.execute(cut()));
        assert_refused(modeler.execute(delete()));
        assert_eq!(modeler.bodies.len(), 1);
    }

    #[test]
    fn a_failure_names_the_body_it_is_about() {
        let mut command = block();
        if let KernelCommand::CreateBox { size, .. } = &mut command {
            size.x = 0.0;
        }
        let result = Modeler::default().execute(command);
        assert!(matches!(
            result,
            KernelResult::KernelError {
                body: Some(BLOCK),
                ..
            }
        ));
    }

    /// Every face with its colour and the middle of its corners, and every edge likewise.
    fn parts(mesh: &Mesh, by: DVec3) -> Vec<(u32, String)> {
        let place = |points: Vec<DVec3>| {
            let middle = points.iter().sum::<DVec3>() / points.len() as f64 - by;
            format!("{:.3}", middle + DVec3::splat(1e-6))
        };
        let faces = mesh.vertices.iter().map(|vertex| vertex.face);
        let faces = faces.collect::<BTreeSet<_>>().into_iter().map(|face| {
            let own = || mesh.vertices.iter().filter(|vertex| vertex.face == face);
            let middle = place(own().map(|vertex| vertex.position.as_dvec3()).collect());
            let color = own().next().expect("not empty").color;
            (face, format!("{middle} {color}"))
        });
        let edges = mesh.outline.iter().map(|end| end.edge);
        let edges = edges.collect::<BTreeSet<_>>().into_iter().map(|edge| {
            let own = mesh.outline.iter().filter(|end| end.edge == edge);
            (
                edge,
                place(own.map(|end| end.position.as_dvec3()).collect()),
            )
        });
        faces.chain(edges).collect()
    }

    #[test]
    fn a_moved_body_keeps_its_faces_edges_and_colours() {
        let mut modeler = modeler();
        let (_, before, _) = updated(modeler.execute(cut()));
        let by = DVec3::new(-7.5, 12.25, 40.0);
        let (body, after, consumed) =
            updated(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
        assert_eq!((body, consumed), (BLOCK, vec![]));
        assert_eq!(parts(&after, by), parts(&before, DVec3::ZERO));
        assert_eq!(highest(&after), highest(&before) + 40.0);
    }

    #[test]
    fn a_body_set_down_from_any_height_is_exactly_on_the_floor() {
        for height in [0.02, 0.1, 500.1, 1000.3, 77_777.7] {
            let mut modeler = Modeler::default();
            let mut raised = block();
            if let KernelCommand::CreateBox { min, .. } = &mut raised {
                *min = DVec3::new(33.3, -4.7, height);
            }
            let contact = |result| match result {
                KernelResult::MeshUpdate { contact, .. } => contact,
                other => panic!("no new mesh: {other:?}"),
            };
            let [min, _] = contact(modeler.execute(raised)).bounds;
            assert_eq!(min, DVec3::new(33.3, -4.7, height));
            let by = DVec3::new(0.0, 0.0, -min.z);
            let landed = contact(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
            assert_eq!(landed.standing, Standing::Touching, "from {height}");
            assert!(landed.bounds[0].z.abs() < 1e-9);
        }
    }

    #[test]
    fn a_body_is_not_moved_out_of_reach() {
        let mut modeler = modeler();
        for by in [DVec3::X * 1e9, DVec3::Y * f64::NAN] {
            assert_refused(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
        }
    }

    #[test]
    fn later_commands_build_on_earlier_ones() {
        let mut modeler = modeler();
        let resized = modeler.execute(KernelCommand::ResizeBody {
            body: BLOCK,
            size: Size::Along(Axis::Z, End::Max),
            called: Axis::Z,
            length: 35.0,
            keeps_raised: true,
        });
        let (_, mesh, _) = updated(resized);
        assert_eq!(highest(&mesh), 35.0);
        let corners = mesh.indices.len();
        let rounded = modeler.execute(KernelCommand::FilletEdges {
            body: BLOCK,
            edges: vec![mesh.outline[0].edge],
            radius: 2.0,
        });
        assert!(updated(rounded).1.indices.len() > corners);
    }

    #[test]
    fn a_body_still_turns_about_itself_when_an_earlier_move_is_switched_off() {
        let turn = KernelCommand::RotateBody {
            body: BLOCK,
            rotation: Rotation {
                axis: Axis::X,
                degrees: 40.0,
                pivot: None,
                held: None,
                lifted: None,
            },
        };
        let middle = |modeler: &Modeler| modeler.bodies[&BLOCK].shape.solid.center();
        let mut modeler = modeler();
        updated(modeler.execute(turn.clone()));
        let without = middle(&modeler);
        let mut modeler = self::modeler();
        let row = modeler.past().rows.len();
        updated(modeler.execute(slide(DVec3::new(120.0, 35.0, 0.0))));
        updated(modeler.execute(turn));
        rebuilt(switch(&mut modeler, row, false));
        assert!(middle(&modeler).abs_diff_eq(without, 1e-9));
    }

    #[test]
    fn a_turn_that_makes_no_sense_is_turned_down() {
        let mut modeler = modeler();
        for degrees in [f64::NAN, f64::INFINITY] {
            assert_refused(modeler.execute(KernelCommand::RotateBody {
                body: BLOCK,
                rotation: Rotation {
                    axis: Axis::Z,
                    degrees,
                    pivot: None,
                    held: None,
                    lifted: None,
                },
            }));
        }
    }

    #[test]
    fn a_failed_command_leaves_every_body_as_it_was() {
        let mut modeler = modeler();
        let before = modeler.bodies[&BLOCK].shape.solid.id();
        for command in [
            KernelCommand::FilletEdges {
                body: BLOCK,
                edges: vec![9999],
                radius: 1.0,
            },
            KernelCommand::FilletEdges {
                body: BodyId(77),
                edges: vec![0],
                radius: 1.0,
            },
            KernelCommand::BooleanOp {
                body: BLOCK,
                tools: vec![BodyId(77)],
                operation: Boolean::Union,
            },
        ] {
            assert_refused(modeler.execute(command));
        }
        assert_eq!(modeler.bodies[&BLOCK].shape.solid.id(), before);
        assert_eq!(modeler.bodies.len(), 2);
    }

    fn step(modeler: &Modeler, row: usize) -> StepId {
        modeler.past().rows[row].step
    }

    fn switch(modeler: &mut Modeler, row: usize, on: bool) -> KernelResult {
        let step = step(modeler, row);
        modeler.execute(KernelCommand::SwitchStep { step, on })
    }

    fn slide(by: DVec3) -> KernelCommand {
        KernelCommand::MoveBody { body: BLOCK, by }
    }

    /// Everything that can be told about every body, and in what order.
    fn model(modeler: &Modeler) -> Vec<(u32, Vec<(u32, String)>)> {
        let bodies = modeler.bodies.iter();
        let mut model: Vec<_> = bodies
            .map(|(id, body)| (id.0, parts(&body.mesh, DVec3::ZERO)))
            .collect();
        model.sort();
        model
    }

    #[test]
    fn a_mitre_and_a_later_size_do_not_depend_on_each_other() {
        let timber = KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::ZERO,
            size: DVec3::new(200.0, 40.0, 20.0),
            color: Vec3::ONE,
        };
        let mitre = KernelCommand::MitreEnd {
            body: BLOCK,
            mitre: Mitre {
                along: Axis::X,
                end: End::Max,
                short: (Axis::Y, End::Min),
                degrees: 30.0,
            },
        };
        let wider = KernelCommand::ResizeBody {
            body: BLOCK,
            size: Size::Along(Axis::Y, End::Min),
            called: Axis::Y,
            length: 60.0,
            keeps_raised: true,
        };
        let stands = |modeler: &Modeler| {
            let body = &modeler.bodies[&BLOCK];
            let own = OwnBox::of(&body.mesh, &body.contact);
            let slant = Timber::new(&own, Axis::X).slant(End::Max);
            let size = (own.reach[1] - own.reach[0]).round();
            (size.to_array(), slant.map(|slant| slant.degrees().round()))
        };
        // Made while the mitre is there, and while it is switched off.
        for on in [true, false] {
            let mut modeler = Modeler::default();
            for command in [timber.clone(), mitre.clone()] {
                modeler.execute(command);
            }
            let step = modeler.past().rows[1].step;
            modeler.execute(KernelCommand::SwitchStep { step, on });
            let resized = modeler.execute(wider.clone());
            assert!(
                matches!(resized, KernelResult::MeshUpdate { .. }),
                "{resized:?}"
            );
            for (on, slant) in [(false, None), (true, Some(30.0))] {
                modeler.execute(KernelCommand::SwitchStep { step, on });
                assert_eq!(stands(&modeler), ([200.0, 60.0, 20.0], slant));
                let rows = modeler.past().rows;
                assert_eq!(rows[2].state, RowState::InEffect);
            }
        }
    }

    #[test]
    fn a_typed_angle_holds_whatever_becomes_of_the_size_before_it() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]];
        let size = Size::Stretched(Axis::Y, End::Min);
        let slope = Slope {
            along: Axis::Y,
            side: (Axis::Z, End::Max),
            degrees: 45.0,
        };
        let mut modeler = Modeler::default();
        for command in [
            KernelCommand::CreatePrism {
                body: BLOCK,
                outline: outline.map(|[y, z]| DVec3::new(0.0, y, z)).into(),
                sweep: DVec3::X * 20.0,
                color: Vec3::ONE,
            },
            KernelCommand::ResizeBody {
                body: BLOCK,
                size,
                called: Axis::Y,
                length: 100.0,
                keeps_raised: true,
            },
            KernelCommand::SlopeBody { body: BLOCK, slope },
        ] {
            updated(modeler.execute(command));
        }
        let height_and_depth = |modeler: &Modeler| {
            let [min, max] = modeler.bodies[&BLOCK].contact.bounds;
            [(max - min).y, (max - min).z].map(f64::round)
        };
        assert_eq!(height_and_depth(&modeler), [100.0, 100.0]);
        switch(&mut modeler, 1, false);
        assert_eq!(height_and_depth(&modeler), [40.0, 40.0]);
        switch(&mut modeler, 1, true);
        switch(&mut modeler, 2, false);
        assert_eq!(height_and_depth(&modeler), [100.0, 30.0]);
    }

    #[test]
    fn only_a_wedge_can_be_given_an_angle() {
        let mut modeler = modeler();
        let slope = Slope {
            along: Axis::Y,
            side: (Axis::Z, End::Max),
            degrees: 45.0,
        };
        assert_refused(modeler.execute(KernelCommand::SlopeBody { body: BLOCK, slope }));
    }

    fn duplicate(of: BodyId, body: BodyId, by: f64) -> KernelCommand {
        let by = DVec3::X * by;
        KernelCommand::DuplicateBody { body, of, by }
    }

    fn resize(body: BodyId, length: f64) -> KernelCommand {
        KernelCommand::ResizeBody {
            body,
            size: Size::Along(Axis::Z, End::Max),
            called: Axis::Z,
            length,
            keeps_raised: true,
        }
    }

    fn heights(modeler: &Modeler) -> Vec<(u32, f64)> {
        let height = |body: &Rc<Body>| body.contact.bounds[1].z - body.contact.bounds[0].z;
        let bodies = modeler.bodies.iter();
        let mut heights: Vec<_> = bodies
            .map(|(id, body)| (id.0, height(body).round()))
            .collect();
        heights.sort_by_key(|&(id, _)| id);
        heights
    }

    fn only_heights(modeler: &Modeler) -> Vec<f64> {
        heights(modeler)
            .into_iter()
            .map(|(_, height)| height)
            .collect()
    }

    #[test]
    fn a_copy_follows_what_came_before_it_and_nothing_after() {
        let mut modeler = Modeler::default();
        for command in [
            block(),
            resize(BLOCK, 50.0),
            duplicate(BLOCK, NEXT, 30.0),
            resize(BLOCK, 70.0),
            duplicate(NEXT, LAST, 30.0),
            resize(NEXT, 90.0),
        ] {
            let (body, _, consumed) = updated(modeler.execute(command.clone()));
            assert_eq!((Some(body), consumed), (command.body(), vec![]));
        }
        let after = [(BLOCK.0, 70.0), (NEXT.0, 90.0), (LAST.0, 50.0)];
        assert_eq!(heights(&modeler), after);
        // Without the later sizes, all of them are what the first one was.
        for row in [3, 5] {
            rebuilt(switch(&mut modeler, row, false));
        }
        assert_eq!(only_heights(&modeler), [50.0; 3]);
        rebuilt(switch(&mut modeler, 1, false));
        assert_eq!(only_heights(&modeler), [20.0; 3]);
        rebuilt(switch(&mut modeler, 1, true));
        assert_eq!(only_heights(&modeler), [50.0; 3]);
        // The copies go with whatever they are of, but not when that is only deleted.
        updated(modeler.execute(resize(LAST, 10.0)));
        modeler.execute(KernelCommand::DeleteBody { body: BLOCK });
        assert_eq!(heights(&modeler), [(NEXT.0, 50.0), (LAST.0, 10.0)]);
        rebuilt(switch(&mut modeler, 0, false));
        assert_eq!(heights(&modeler), []);
        assert_eq!(modeler.past().rows[2].state, RowState::Resting);
    }

    #[test]
    fn a_copy_is_undone_and_redone_in_one_step() {
        let mut modeler = Modeler::default();
        updated(modeler.execute(block()));
        let before = model(&modeler);
        updated(modeler.execute(duplicate(BLOCK, NEXT, 30.0)));
        let after = model(&modeler);
        let (updated, removed) = rebuilt(modeler.execute(KernelCommand::Undo));
        assert_eq!((updated, removed), (vec![], vec![NEXT]));
        assert_eq!(model(&modeler), before);
        rebuilt(modeler.execute(KernelCommand::Redo));
        assert_eq!(model(&modeler), after);
    }

    fn repeat(body: BodyId, copies: &[BodyId], by: f64) -> KernelCommand {
        KernelCommand::RepeatBody {
            body,
            copies: copies.into(),
            by: DVec3::X * by,
        }
    }

    #[test]
    fn a_row_is_made_in_one_step_and_each_body_in_it_is_one_of_its_own() {
        let mut modeler = Modeler::default();
        updated(modeler.execute(block()));
        let before = model(&modeler);
        let (new, removed) = rebuilt(modeler.execute(repeat(BLOCK, &[NEXT, LAST], 30.0)));
        assert_eq!((new, removed), (vec![NEXT, LAST], vec![]));
        let left = |modeler: &Modeler, body| modeler.bodies[&body].contact.bounds[0].x;
        let lefts = [BLOCK, NEXT, LAST].map(|body| left(&modeler, body));
        assert_eq!(lefts, [0.0, 30.0, 60.0]);
        updated(modeler.execute(resize(NEXT, 90.0)));
        assert_eq!(only_heights(&modeler), [20.0, 90.0, 20.0]);
        modeler.execute(KernelCommand::Undo);
        let after = model(&modeler);
        let (_, removed) = rebuilt(modeler.execute(KernelCommand::Undo));
        assert_eq!(removed, [NEXT, LAST]);
        assert_eq!(model(&modeler), before);
        rebuilt(modeler.execute(KernelCommand::Redo));
        assert_eq!(model(&modeler), after);
        rebuilt(switch(&mut modeler, 0, false));
        assert_eq!(modeler.past().rows[1].state, RowState::Resting);
    }

    #[test]
    fn a_mirrored_copy_is_made_in_one_step_and_goes_along_with_what_it_is_of() {
        let mirror = |copy, by| KernelCommand::MirrorBody {
            body: BLOCK,
            copy,
            mirror: Mirror { axis: Axis::X, by },
        };
        let mut modeler = Modeler::default();
        let shift = KernelCommand::MoveBody {
            body: BLOCK,
            by: DVec3::X * 7.0,
        };
        for command in [block(), shift] {
            updated(modeler.execute(command));
        }
        let before = model(&modeler);
        let (new, removed) = rebuilt(modeler.execute(mirror(Some(NEXT), 60.0)));
        assert_eq!((new, removed), (vec![NEXT], vec![]));
        let left = |modeler: &Modeler, body| modeler.bodies[&body].contact.bounds[0].x;
        let lefts = |modeler: &Modeler| [BLOCK, NEXT].map(|body| left(modeler, body));
        assert_eq!(lefts(&modeler), [7.0, 67.0]);
        let row = &modeler.past().rows[2];
        assert_eq!(
            (&*row.name, &*row.others),
            ("box 1", &["box 2".to_owned()][..])
        );
        rebuilt(switch(&mut modeler, 1, false));
        assert_eq!(lefts(&modeler), [0.0, 60.0]);
        rebuilt(switch(&mut modeler, 1, true));
        let after = model(&modeler);
        rebuilt(modeler.execute(KernelCommand::Undo));
        rebuilt(modeler.execute(KernelCommand::Undo));
        let (_, removed) = rebuilt(modeler.execute(KernelCommand::Undo));
        assert_eq!(removed, [NEXT]);
        assert_eq!(model(&modeler), before);
        for _ in 0..3 {
            rebuilt(modeler.execute(KernelCommand::Redo));
        }
        assert_eq!(model(&modeler), after);
        assert_refused(modeler.execute(mirror(Some(NEXT), 90.0)));
        assert_refused(modeler.execute(mirror(None, 1e9)));
        let (body, ..) = updated(modeler.execute(mirror(None, 0.0)));
        assert_eq!(body, BLOCK);
        assert_eq!(modeler.bodies.len(), 2);
    }

    #[test]
    fn every_body_in_a_row_needs_a_number_of_its_own() {
        let mut modeler = modeler();
        assert_refused(modeler.execute(repeat(NEXT, &[LAST], 30.0)));
        assert_refused(modeler.execute(repeat(BLOCK, &[NEXT, DRILL], 30.0)));
        assert_refused(modeler.execute(repeat(BLOCK, &[NEXT, NEXT], 30.0)));
        assert_eq!(modeler.bodies.len(), 2);
    }

    #[test]
    fn there_is_no_copying_what_is_not_there_or_onto_another_body() {
        let mut modeler = modeler();
        assert_refused(modeler.execute(duplicate(NEXT, LAST, 30.0)));
        assert_refused(modeler.execute(duplicate(BLOCK, DRILL, 30.0)));
        assert_refused(modeler.execute(duplicate(BLOCK, BLOCK, 30.0)));
        assert_eq!(modeler.bodies.len(), 2);
    }

    /// Two blocks of different colours joined into one, turned so that nothing is square to it.
    fn joined() -> Modeler {
        let mut modeler = Modeler::default();
        for command in [
            block(),
            KernelCommand::CreateBox {
                body: DRILL,
                min: DVec3::new(20.0, 0.0, 0.0),
                size: DVec3::new(15.0, 20.0, 40.0),
                color: Vec3::X,
            },
            merge(&[DRILL]),
            KernelCommand::RotateBody {
                body: BLOCK,
                rotation: Rotation {
                    axis: Axis::Z,
                    degrees: 30.0,
                    pivot: None,
                    held: None,
                    lifted: None,
                },
            },
        ] {
            updated(modeler.execute(command));
        }
        modeler
    }

    #[test]
    fn a_copy_has_the_faces_edges_and_colours_of_the_body() {
        let mut modeler = joined();
        updated(modeler.execute(duplicate(BLOCK, NEXT, 60.0)));
        let [body, copy] = [BLOCK, NEXT].map(|body| &modeler.bodies[&body]);
        assert_eq!(
            parts(&copy.mesh, DVec3::X * 60.0),
            parts(&body.mesh, DVec3::ZERO)
        );
        let colors = |body: &Body| -> BTreeSet<_> {
            let vertices = body.mesh.vertices.iter();
            vertices
                .map(|vertex| vertex.color.to_array().map(f32::to_bits))
                .collect()
        };
        assert_eq!(colors(copy), colors(body));
        assert_eq!(colors(copy).len(), 2);
        let looks = |body: &Body| Axis::ALL.map(|axis| body.mesh.frame.direction(axis));
        assert_eq!(looks(copy), looks(body));
    }

    #[test]
    fn a_copy_shares_no_part_with_the_body_so_the_two_can_be_merged() {
        let mut modeler = joined();
        let by = 60.0;
        updated(modeler.execute(duplicate(BLOCK, NEXT, by)));
        let ids = |body| -> HashSet<_> {
            let shape = &modeler.bodies[&body].shape;
            let faces = shape.solid.iter_face().map(cadrum::Face::id);
            faces
                .chain(shape.solid.iter_edge().map(cadrum::Edge::id))
                .collect()
        };
        assert!(ids(BLOCK).is_disjoint(&ids(NEXT)));
        // Beside it along its own sides, and a little further on so that few of them join up.
        let turned = |x: f64, y: f64| {
            let (sin, cos) = 30_f64.to_radians().sin_cos();
            DVec3::new(x * cos - y * sin, x * sin + y * cos, 0.0)
        };
        let there = turned(5.0, 20.0) - DVec3::X * by;
        updated(modeler.execute(KernelCommand::MoveBody {
            body: NEXT,
            by: there,
        }));
        updated(modeler.execute(merge(&[NEXT])));
        let shape = &modeler.bodies[&BLOCK].shape;
        let volume = 2.0 * (20.0 * 20.0 * 20.0 + 15.0 * 20.0 * 40.0);
        assert!((shape.solid.volume() - volume).abs() < 1e-6 * volume);
        let faces: HashSet<_> = shape.solid.iter_face().map(cadrum::Face::id).collect();
        assert_eq!(shape.names.faces.len(), faces.len());
        for names in [&shape.names.faces, &shape.names.edges] {
            let different: HashSet<_> = names.values().collect();
            assert_eq!(different.len(), names.len());
        }
    }

    #[test]
    fn bodies_put_together_by_the_middles_of_their_faces_can_be_merged() {
        let mut modeler = Modeler::default();
        let size = DVec3::new(20.0 / 3.0, 10.0 / 7.0, 5.1);
        for (body, min) in [(BLOCK, DVec3::splat(0.7)), (NEXT, DVec3::splat(33.3))] {
            updated(modeler.execute(KernelCommand::CreateBox {
                body,
                min,
                size,
                color: Vec3::ONE,
            }));
            for (axis, degrees) in [(Axis::Z, 30.0), (Axis::X, 20.0)] {
                let rotation = Rotation {
                    axis,
                    degrees,
                    pivot: None,
                    held: None,
                    lifted: None,
                };
                updated(modeler.execute(KernelCommand::RotateBody { body, rotation }));
            }
        }
        let side = |body: BodyId, outwards: f64| {
            let Drawn { mesh, contact } = &**modeler.bodies[&body];
            let middle = mesh.balance_point(contact.bounds);
            let there = middle + mesh.frame.direction(Axis::X) * size.x / 2.0 * outwards;
            let marks = landmarks(mesh, middle).into_iter();
            let mut marks = marks.filter(|mark| mark.kind == Kind::FaceMiddle);
            marks
                .find(|mark| mark.at.distance(there) < 1e-3)
                .expect("a face")
                .at
        };
        let by = side(BLOCK, 1.0) - side(NEXT, -1.0);
        updated(modeler.execute(KernelCommand::MoveBody { body: NEXT, by }));
        updated(modeler.execute(merge(&[NEXT])));
        let faces = modeler.bodies[&BLOCK].shape.solid.iter_face().count();
        assert_eq!(faces, 6, "nothing sticks out where they meet");
    }

    #[test]
    fn a_point_chosen_to_move_by_stays_on_its_corner_move_after_move() {
        let mut modeler = Modeler::default();
        updated(modeler.execute(KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::splat(0.7),
            size: DVec3::new(20.0 / 3.0, 10.0 / 7.0, 5.1),
            color: Vec3::ONE,
        }));
        updated(modeler.execute(KernelCommand::CreateCylinder {
            body: NEXT,
            base: DVec3::splat(33.3),
            height: DVec3::Z * 7.7,
            radius: 10.0 / 3.0,
            color: Vec3::ONE,
        }));
        for body in [BLOCK, NEXT] {
            for (axis, degrees) in [(Axis::Z, 30.0), (Axis::X, 20.0)] {
                let rotation = Rotation {
                    axis,
                    degrees,
                    pivot: None,
                    held: None,
                    lifted: None,
                };
                updated(modeler.execute(KernelCommand::RotateBody { body, rotation }));
            }
            let seen = |modeler: &Modeler| {
                let Drawn { mesh, contact } = &**modeler.bodies[&body];
                let marks = landmarks(mesh, mesh.balance_point(contact.bounds));
                (marks, position_of(mesh, contact))
            };
            let (marks, position) = seen(&modeler);
            let anchors: Vec<_> = marks
                .into_iter()
                .filter(|mark| mark.kind != Kind::BodyMiddle)
                .map(|mark| Anchor::new(mark, position))
                .collect();
            assert!(!anchors.is_empty());
            for by in [
                DVec3::new(123.4, -56.7, 1.0 / 3.0),
                DVec3::splat(-400.0 / 7.0),
            ] {
                updated(modeler.execute(KernelCommand::MoveBody { body, by }));
                let (marks, position) = seen(&modeler);
                for anchor in &anchors {
                    let there = marks.iter().filter(|mark| mark.kind == anchor.kind);
                    let off = there.map(|mark| mark.at.distance(anchor.at(position)));
                    let off = off.fold(f64::INFINITY, f64::min);
                    assert!(off < 1e-7, "{body:?} {:?}: {off}", anchor.kind);
                }
            }
        }
    }

    #[test]
    fn a_mitre_is_undone_and_redone_in_one_step() {
        let mut modeler = Modeler::default();
        let mitre = Mitre {
            along: Axis::X,
            end: End::Max,
            short: (Axis::Y, End::Min),
            degrees: 45.0,
        };
        modeler.execute(KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::ZERO,
            size: DVec3::new(200.0, 40.0, 20.0),
            color: Vec3::ONE,
        });
        let square = model(&modeler);
        let body = BLOCK;
        updated(modeler.execute(KernelCommand::MitreEnd { body, mitre }));
        let mitred = model(&modeler);
        assert!(mitred != square);
        modeler.execute(KernelCommand::Undo);
        assert_eq!(model(&modeler), square);
        modeler.execute(KernelCommand::Redo);
        assert_eq!(model(&modeler), mitred);
    }

    fn rebuilt(result: KernelResult) -> (Vec<BodyId>, Vec<BodyId>) {
        match result {
            KernelResult::Rebuilt { updated, removed } => {
                let updated = updated.into_iter().map(|updated| updated.body);
                (updated.collect(), removed)
            }
            other => panic!("not rebuilt: {other:?}"),
        }
    }

    /// A block with a hole, moved and stretched.
    fn edited() -> Modeler {
        let mut modeler = modeler();
        let stretch = KernelCommand::ResizeBody {
            body: BLOCK,
            size: Size::Along(Axis::Z, End::Max),
            called: Axis::Z,
            length: 27.0,
            keeps_raised: true,
        };
        for command in [
            stretch,
            cut(),
            slide(DVec3::X * 40.0),
            slide(DVec3::Y * 9.0),
        ] {
            updated(modeler.execute(command));
        }
        modeler
    }

    #[test]
    fn undoing_and_redoing_everything_ends_where_it_began() {
        let mut modeler = edited();
        let mut models = vec![model(&modeler)];
        for _ in 0..6 {
            modeler.execute(KernelCommand::Undo);
            models.push(model(&modeler));
            assert!(models[models.len() - 2] != models[models.len() - 1]);
        }
        assert!(modeler.bodies.is_empty());
        while let Some(expected) = models.pop() {
            assert_eq!(model(&modeler), expected);
            modeler.execute(KernelCommand::Redo);
        }
    }

    #[test]
    fn a_deleted_body_and_a_used_up_one_come_back() {
        let mut modeler = modeler();
        modeler.execute(KernelCommand::DeleteBody { body: DRILL });
        assert_eq!(
            rebuilt(modeler.execute(KernelCommand::Undo)),
            (vec![DRILL], vec![])
        );
        updated(modeler.execute(cut()));
        let undone = rebuilt(modeler.execute(KernelCommand::Undo));
        assert_eq!(undone, (vec![BLOCK, DRILL], vec![]));
        assert_eq!(
            rebuilt(modeler.execute(KernelCommand::Redo)),
            (vec![BLOCK], vec![DRILL])
        );
    }

    #[test]
    fn each_new_size_and_scale_stands_without_the_edits_before_it() {
        let resize = |axis, length| KernelCommand::ResizeBody {
            body: BLOCK,
            size: Size::Along(axis, End::Max),
            called: axis,
            length,
            keeps_raised: true,
        };
        let double = KernelCommand::ScaleBody {
            body: BLOCK,
            factor: 2.0,
        };
        let mut modeler = modeler();
        for command in [
            resize(Axis::Z, 50.0),
            resize(Axis::X, 35.0),
            slide(DVec3::X * 100.0),
            double,
        ] {
            updated(modeler.execute(command));
        }
        let bounds = |modeler: &Modeler| modeler.bodies[&BLOCK].contact.bounds;
        let after = |modeler: &mut Modeler, row: usize| {
            switch(modeler, row, false);
            let bounds = bounds(modeler);
            switch(modeler, row, true);
            bounds
        };
        let corner = DVec3::X * 100.0;
        let all = [corner, corner + DVec3::new(70.0, 40.0, 100.0)];
        assert_eq!(bounds(&modeler), all);
        // Only the height goes back.
        let low = [corner, corner + DVec3::new(70.0, 40.0, 40.0)];
        assert_eq!(after(&mut modeler, 2), low);
        // It is as big as before, where it was before it moved.
        assert_eq!(after(&mut modeler, 4), all.map(|point| point - corner));
        let small = [corner, corner + DVec3::new(35.0, 20.0, 50.0)];
        assert_eq!(after(&mut modeler, 5), small);
        assert_eq!(bounds(&modeler), all);
    }

    #[test]
    fn switching_an_edit_off_keeps_the_later_ones_and_on_again_brings_it_back() {
        let mut modeler = edited();
        let before = model(&modeler);
        let lowest = |modeler: &Modeler| modeler.bodies[&BLOCK].contact.bounds[0];
        let at = lowest(&modeler);
        assert_eq!(
            rebuilt(switch(&mut modeler, 4, false)),
            (vec![BLOCK], vec![])
        );
        assert!(lowest(&modeler).abs_diff_eq(at - DVec3::X * 40.0, 1e-9));
        for row in 0..6 {
            switch(&mut modeler, row, false);
            switch(&mut modeler, row, true);
        }
        switch(&mut modeler, 4, true);
        assert_eq!(model(&modeler), before);
    }

    #[test]
    fn only_what_comes_out_differently_is_worked_out_and_sent_again() {
        let mut modeler = modeler();
        updated(modeler.execute(slide(DVec3::X)));
        updated(modeler.execute(slide(DVec3::Y)));
        let drill = Rc::clone(&modeler.bodies[&DRILL]);
        let block = Rc::clone(&modeler.bodies[&BLOCK]);
        assert_eq!(
            rebuilt(switch(&mut modeler, 2, false)),
            (vec![BLOCK], vec![])
        );
        assert!(Rc::ptr_eq(&drill, &modeler.bodies[&DRILL]));
        switch(&mut modeler, 2, true);
        modeler.execute(KernelCommand::Undo);
        modeler.execute(KernelCommand::Undo);
        // Undoing and redoing find everything as it was, however long it took to make.
        let last = Rc::clone(&modeler.bodies[&BLOCK]);
        modeler.execute(KernelCommand::Undo);
        modeler.execute(KernelCommand::Redo);
        assert!(Rc::ptr_eq(&last, &modeler.bodies[&BLOCK]) && !Rc::ptr_eq(&last, &block));
    }

    fn opened(result: KernelResult) -> (Option<PathBuf>, Setup, Vec<BodyId>, BodyId) {
        match result {
            KernelResult::ProjectOpened {
                path,
                is_saved: true,
                setup,
                bodies,
                next,
            } => {
                let bodies = bodies.into_iter().map(|updated| updated.body);
                (path, setup, bodies.collect(), next)
            }
            other => panic!("not opened: {other:?}"),
        }
    }

    #[test]
    fn a_project_is_opened_as_it_was_saved_whatever_was_there_before() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Bench.icad");
        let setup = Setup {
            sheet: Workspace::default().resized(0, 1200.0),
            ..Setup::default()
        };
        let mut first = edited();
        switch(&mut first, 3, false);
        updated(first.execute(duplicate(BLOCK, LAST, 90.0)));
        first.execute(KernelCommand::Undo);
        let saved = first.execute(KernelCommand::SaveProject {
            path: path.clone(),
            setup: setup.clone(),
        });
        assert!(matches!(saved, KernelResult::ProjectSaved { setup: own, .. } if own == setup));

        // Its first step has the same number as that of the project it replaces, and the same body.
        let mut second = Modeler::default();
        updated(second.execute(KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::ZERO,
            size: DVec3::splat(5.0),
            color: Vec3::ONE,
        }));
        let open = || KernelCommand::OpenProject { path: path.clone() };
        // What was undone keeps its number, as it can be done again.
        let next = BodyId(LAST.0 + 1);
        let expected = (Some(path.clone()), setup, vec![BLOCK, DRILL], next);
        assert_eq!(opened(second.execute(open())), expected);
        for change in [
            KernelCommand::CheckFit { bodies: vec![] },
            KernelCommand::Redo,
            KernelCommand::Undo,
            KernelCommand::Undo,
            KernelCommand::Undo,
        ] {
            first.execute(change.clone());
            second.execute(change);
            assert_eq!(model(&second), model(&first));
            assert_eq!(second.past(), first.past());
        }

        let empty = opened(second.execute(KernelCommand::NewProject));
        assert_eq!(empty, (None, Setup::default(), vec![], BodyId(0)));
        assert!(second.bodies.is_empty() && second.past() == Past::default());
        assert!(
            updated(second.execute(block())).0 == BLOCK,
            "numbers are free again"
        );
    }

    #[test]
    fn an_example_opens_as_a_project_that_is_in_no_file() {
        let mut modeler = Modeler::default();
        let mut open =
            |name: &str| modeler.execute(KernelCommand::OpenExample { name: name.into() });
        let (path, _, bodies, next) = opened(open("Bookcase"));
        assert_eq!(path, None);
        assert!(!bodies.is_empty() && bodies.iter().all(|&body| body < next));
        assert_refused(open("Nothing"));
    }

    #[test]
    fn a_file_that_is_gone_is_told_apart_from_a_drive_that_is_not_connected() {
        let folder = tempfile::tempdir().expect("a folder");
        let mut modeler = Modeler::default();
        let mut open = |path: PathBuf| modeler.execute(KernelCommand::OpenProject { path });
        for path in [
            folder.path().join("Bench.icad"),
            folder.path().join("nowhere").join("Bench.icad"),
        ] {
            let result = open(path.clone());
            assert!(matches!(result, KernelResult::ProjectGone { path: own } if own == path));
        }
        let mut letters = ('A'..='Z').map(|letter| PathBuf::from(format!("{letter}:/")));
        let unused = letters
            .find(|drive| !drive.exists())
            .expect("a free letter");
        let result = open(unused.join("Bench.icad"));
        assert!(matches!(
            result,
            KernelResult::KernelError { message, .. } if message.contains("not connected")
        ));
        // Something there that is no file is another matter too.
        assert_refused(open(folder.path().to_owned()));
    }

    #[test]
    fn a_project_comes_back_from_the_copy_that_a_crash_left() {
        let folder = tempfile::tempdir().expect("a folder");
        let spare = |command| KernelCommand::Spare(command);
        let setup = Setup {
            sheet: Workspace::default().resized(0, 1200.0),
            ..Setup::default()
        };
        let original = Some(folder.path().join("Bench.icad"));
        let mut crashed = Modeler::new(Some(folder.path().to_owned()));
        for edit in [block(), duplicate(BLOCK, DRILL, 90.0)] {
            updated(crashed.execute(edit));
        }
        let kept = crashed.execute(spare(SpareCommand::Keep {
            original: original.clone(),
            setup: setup.clone(),
        }));
        assert!(matches!(kept, KernelResult::Spare(SpareNews::Kept)));
        let (before, past) = (model(&crashed), crashed.past());
        drop(crashed);

        let mut next = Modeler::new(Some(folder.path().to_owned()));
        let found = next.execute(spare(SpareCommand::Find));
        assert!(matches!(found, KernelResult::Spare(SpareNews::Found(_))));
        assert_eq!(next.past(), Past::default(), "not without being asked to");
        match next.execute(spare(SpareCommand::Recover)) {
            KernelResult::ProjectOpened {
                path,
                is_saved: false,
                setup: own,
                ..
            } => assert_eq!((path, own), (original, setup)),
            other => panic!("not recovered: {other:?}"),
        }
        assert_eq!((model(&next), next.past()), (before, past));
        // The copy is still the only one, and goes once it is no longer needed.
        next.execute(KernelCommand::NewProject);
        next.execute(spare(SpareCommand::Discard));
        drop(next);
        let mut last = Modeler::new(Some(folder.path().to_owned()));
        let found = last.execute(spare(SpareCommand::Find));
        assert!(matches!(found, KernelResult::Spare(SpareNews::NoneFound)));
    }

    #[test]
    fn a_project_that_cannot_be_opened_leaves_the_one_there_alone() {
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Bench.icad");
        std::fs::write(&path, "half a file").expect("written");
        let mut modeler = edited();
        let (before, past) = (model(&modeler), modeler.past());
        assert_refused(modeler.execute(KernelCommand::OpenProject { path }));
        assert_eq!((model(&modeler), modeler.past()), (before, past));
    }

    #[test]
    fn edits_wait_for_a_body_that_is_not_there() {
        let mut modeler = edited();
        assert_eq!(
            rebuilt(switch(&mut modeler, 0, false)),
            (vec![DRILL], vec![BLOCK])
        );
        let states = |modeler: &Modeler| -> Vec<_> {
            let rows = modeler.past().rows.into_iter();
            rows.map(|row| row.state).collect()
        };
        use RowState::{InEffect, Off, Resting};
        let expected = [Off, InEffect, Resting, Resting, Resting, Resting];
        assert_eq!(states(&modeler), expected);
        switch(&mut modeler, 0, true);
        assert_eq!(states(&modeler), [const { InEffect }; 6]);
        // Moved after its deletion was switched off, and then deleted all the same.
        let mut modeler = self::modeler();
        modeler.execute(KernelCommand::DeleteBody { body: BLOCK });
        switch(&mut modeler, 2, false);
        updated(modeler.execute(slide(DVec3::X)));
        switch(&mut modeler, 2, true);
        assert_eq!(states(&modeler)[2..], [InEffect, Resting]);
    }

    #[test]
    fn an_edit_that_is_no_longer_possible_says_why_and_the_rest_still_works() {
        let mut modeler = modeler();
        let bigger = KernelCommand::ScaleBody {
            body: BLOCK,
            factor: 3.0,
        };
        updated(modeler.execute(bigger));
        let edge = modeler.bodies[&BLOCK].mesh.outline[0].edge;
        let round = KernelCommand::FilletEdges {
            body: BLOCK,
            edges: vec![edge],
            radius: 25.0,
        };
        updated(modeler.execute(round));
        updated(modeler.execute(slide(DVec3::X * 5.0)));
        switch(&mut modeler, 2, false);
        let rows = modeler.past().rows;
        let RowState::Failed(reason) = &rows[3].state else {
            panic!("{:?}", rows[3].state);
        };
        assert!(!reason.is_empty());
        assert_eq!(rows[4].state, RowState::InEffect);
        assert_eq!(modeler.bodies[&BLOCK].contact.bounds[0].x, 5.0);
        switch(&mut modeler, 2, true);
        assert_eq!(modeler.past().rows[3].state, RowState::InEffect);
    }

    /// The edge of a block between the sides that look two ways, by name.
    fn edge_between(modeler: &Modeler, ways: [DVec3; 2]) -> EdgeRef {
        let borders = &modeler.bodies[&BLOCK].mesh.borders;
        let looks = |edge: u32| {
            let own = borders.iter().filter(move |border| border.edge == edge);
            own.map(|border| border.look)
        };
        let is_it = |edge: &u32| ways.iter().all(|way| looks(*edge).any(|look| look == *way));
        let edge = borders.iter().map(|border| border.edge).find(is_it);
        blends::ref_to(borders, edge.expect("such an edge")).expect("a straight one")
    }

    fn blend(edges: Vec<EdgeRef>, size: f64) -> KernelCommand {
        let blend = Blend::Round;
        KernelCommand::BlendEdges {
            body: BLOCK,
            blending: Blending { edges, blend, size },
        }
    }

    #[test]
    fn rounded_edges_find_their_places_whatever_is_switched_off_before() {
        use RowState::{InEffect, Off};
        let states = |modeler: &Modeler, from: usize| -> Vec<_> {
            let rows = modeler.past().rows.into_iter().skip(from);
            rows.map(|row| row.state).collect()
        };
        let mut modeler = modeler();
        let resize = KernelCommand::ResizeBody {
            body: BLOCK,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 60.0,
            keeps_raised: true,
        };
        updated(modeler.execute(resize));
        let front = edge_between(&modeler, [DVec3::Z, DVec3::NEG_Y]);
        updated(modeler.execute(blend(vec![front], 3.0)));
        let end = edge_between(&modeler, [DVec3::X, DVec3::Y]);
        updated(modeler.execute(blend(vec![end], 2.0)));
        updated(modeler.execute(slide(DVec3::Y)));
        let faces = |modeler: &Modeler| modeler.bodies[&BLOCK].shape.names.faces.len();
        let before = modeler.bodies[&BLOCK].mesh.indices.len();
        for on in [false, true] {
            switch(&mut modeler, 2, on);
            let resized = if on { InEffect } else { Off };
            let expected = [resized, InEffect, InEffect, InEffect];
            assert_eq!(states(&modeler, 2), expected);
            assert_eq!(faces(&modeler), 8);
        }
        assert_eq!(modeler.bodies[&BLOCK].mesh.indices.len(), before);
        // Without the first of them, the second still knows where it was.
        switch(&mut modeler, 3, false);
        assert_eq!(states(&modeler, 4), [InEffect, InEffect]);
        assert_eq!(faces(&modeler), 7);
    }

    #[test]
    fn a_rounding_that_was_changed_or_taken_away_still_goes_by_its_own_name_in_the_history() {
        let mut modeler = modeler();
        let front = edge_between(&modeler, [DVec3::Z, DVec3::NEG_Y]);
        updated(modeler.execute(blend(vec![front], 3.0)));
        let upright = edge_between(&modeler, [DVec3::X, DVec3::Y]);
        updated(modeler.execute(blend(vec![upright], 2.0)));
        let radii = |modeler: &Modeler| -> Vec<_> {
            let blends = modeler.bodies[&BLOCK].mesh.blends.iter();
            blends.map(|blended| blended.blending.size).collect()
        };
        let second = blends::blend_ref(&modeler.bodies[&BLOCK].mesh.blends, 1);
        let larger = KernelCommand::ReblendEdges {
            body: BLOCK,
            which: second.clone(),
            blend: Blend::Round,
            size: 4.0,
        };
        updated(modeler.execute(larger));
        assert_eq!(radii(&modeler), [3.0, 4.0]);
        // Whether the first is there makes no difference to it.
        switch(&mut modeler, 2, false);
        assert_eq!(radii(&modeler), [4.0]);
        switch(&mut modeler, 2, true);
        // Without the second itself, there is nothing left to change.
        switch(&mut modeler, 3, false);
        assert_eq!(radii(&modeler), [3.0]);
        let RowState::Failed(reason) = modeler.past().rows[4].state.clone() else {
            panic!("it changed something else");
        };
        assert!(reason.contains("no longer there"), "{reason}");
        switch(&mut modeler, 3, true);
        let sharpen = KernelCommand::SharpenEdges {
            body: BLOCK,
            which: second,
        };
        updated(modeler.execute(sharpen));
        assert_eq!(radii(&modeler), [3.0]);
        modeler.execute(KernelCommand::Undo);
        assert_eq!(radii(&modeler), [3.0, 4.0]);
    }

    #[test]
    fn trying_an_edit_shows_what_it_would_make_and_changes_nothing() {
        let mut modeler = modeler();
        let past = modeler.past();
        let edge = edge_between(&modeler, [DVec3::Z, DVec3::X]);
        let mut attempt = |edit: KernelCommand| {
            let result = modeler.execute(KernelCommand::Try(edit.into()));
            assert!(result.bodies().is_empty());
            let KernelResult::Tried(made) = result else {
                panic!("{result:?}");
            };
            assert_eq!(modeler.past(), past);
            assert_eq!(modeler.bodies[&BLOCK].mesh.indices.len(), 36);
            made
        };
        let tried = attempt(blend(vec![edge], 4.0)).expect("possible");
        assert!(tried.mesh.indices.len() > 36 && tried.mesh.sharp.is_some());
        let refused = attempt(blend(vec![edge], 40.0)).expect_err("too large");
        assert!(!refused.is_empty());
        attempt(KernelCommand::DeleteBody { body: BLOCK }).expect_err("nothing left");
    }

    #[test]
    fn a_rounded_rim_is_only_drawn_in_full_once_it_is_kept() {
        let mut modeler = Modeler::default();
        updated(modeler.execute(KernelCommand::CreateCylinder {
            body: BLOCK,
            base: DVec3::ZERO,
            height: DVec3::Z * 25.0,
            radius: 12.5,
            color: Vec3::ONE,
        }));
        let borders = &modeler.bodies[&BLOCK].mesh.borders;
        let rims = borders.iter().map(|border| border.edge);
        let rims = rims.filter_map(|edge| blends::ref_to(borders, edge));
        let edit = blend(rims.collect(), 5.0);
        let tried = match modeler.execute(KernelCommand::Try(edit.clone().into())) {
            KernelResult::Tried(tried) => tried.expect("possible").mesh,
            other => panic!("{other:?}"),
        };
        updated(modeler.execute(edit));
        let kept = &modeler.bodies[&BLOCK].mesh;
        // What it takes goes by how many triangles there are.
        let [quick, full] = [&tried, kept].map(|mesh| mesh.indices.len());
        assert!(quick * 3 < full, "{quick} {full}");
        assert_eq!(tried.reach, kept.reach);
    }

    #[test]
    fn a_body_that_rests_on_a_rounded_edge_is_exactly_on_the_floor() {
        let mut modeler = modeler();
        let edge = edge_between(&modeler, [DVec3::NEG_Z, DVec3::NEG_Y]);
        updated(modeler.execute(blend(vec![edge], 4.0)));
        for degrees in [40.0, -7.0] {
            let rotation = Rotation {
                axis: Axis::X,
                degrees,
                pivot: None,
                held: None,
                lifted: None,
            };
            let turn = KernelCommand::RotateBody {
                body: BLOCK,
                rotation,
            };
            updated(modeler.execute(turn));
            let body = &modeler.bodies[&BLOCK];
            assert_eq!(body.contact.standing, Standing::Touching);
            let round = body
                .shape
                .solid
                .iter_face()
                .filter_map(|face| face.surface());
            let round = round.filter(|surface| surface.kind != cadrum::SurfaceKind::Plane);
            let middles: Vec<_> = round.map(|surface| surface.origin.z).collect();
            assert_eq!(middles.len(), 1);
            assert!((middles[0] - 4.0).abs() < 1e-9, "{middles:?}");
            // A line all along it.
            assert_eq!(body.contact.outline.len(), 1);
            let [from, to] = body.contact.outline[0];
            assert!((from.distance(to) - 20.0).abs() < 1e-6);
            assert_eq!(body.contact.corners.len(), 2);
        }
    }

    #[test]
    fn an_edit_that_fails_at_first_never_enters_the_history() {
        let mut modeler = modeler();
        let before = modeler.past();
        assert_refused(modeler.execute(KernelCommand::FilletEdges {
            body: BLOCK,
            edges: vec![9999],
            radius: 1.0,
        }));
        assert_eq!(modeler.past(), before);
    }

    #[test]
    fn a_body_snapped_to_the_floor_stays_there_whatever_is_switched_off_before() {
        let on_its_side = KernelCommand::CreateCylinder {
            body: BLOCK,
            base: DVec3::new(3.0, 4.0, 55.5),
            height: DVec3::X * 30.0,
            radius: 7.3,
            color: Vec3::ONE,
        };
        for made in [block(), on_its_side] {
            for lift in [40.3, -77.7] {
                let mut modeler = Modeler::default();
                updated(modeler.execute(made.clone()));
                updated(modeler.execute(slide(DVec3::new(6.0, 0.0, lift))));
                let before = modeler.bodies[&BLOCK].contact.bounds[0];
                updated(modeler.execute(KernelCommand::SnapToFloor { body: BLOCK }));
                let is_down = |modeler: &Modeler| {
                    let contact = &modeler.bodies[&BLOCK].contact;
                    assert_eq!(contact.standing, Standing::Touching);
                    assert!(contact.bounds[0].z.abs() < 1e-9, "{}", contact.bounds[0].z);
                    contact.bounds[0].truncate()
                };
                let across = is_down(&modeler);
                assert!(across.abs_diff_eq(before.truncate(), 1e-9));
                switch(&mut modeler, 1, false);
                assert!(is_down(&modeler).abs_diff_eq(across - glam::DVec2::X * 6.0, 1e-9));
            }
        }
    }

    /// One test, because the library keeps the state of its STEP reader and writer globally.
    #[test]
    fn step_files_hold_true_round_surfaces_at_full_size() {
        let mut modeler = modeler();
        updated(modeler.execute(cut()));
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("part.step");
        let export = |bodies, path: &Path| KernelCommand::ExportStep {
            bodies,
            path: path.into(),
        };
        let result = modeler.execute(export(vec![BLOCK], &path));
        assert!(matches!(result, KernelResult::ExportComplete { path: to } if to == path));
        let file = std::fs::read(&path).expect("a file");
        let text = String::from_utf8_lossy(&file);
        assert!(text.contains("CYLINDRICAL_SURFACE"));
        assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
        let read = Solid::read_step(&mut file.as_slice(), Default::default());
        let read = read.expect("a good file");
        let expected = 8000.0 - std::f64::consts::PI * 16.0 * 20.0;
        assert_eq!(read.len(), 1);
        assert!((read[0].volume() - expected).abs() < 1e-6);

        assert_refused(modeler.execute(export(vec![BLOCK], &folder.path().join("no/such.step"))));
        assert_refused(modeler.execute(export(vec![BodyId(77)], &path)));
        assert_refused(modeler.execute(export(vec![], &path)));
    }

    #[test]
    fn stl_files_hold_every_body_asked_for() {
        let mut modeler = modeler();
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("part.stl");
        let mut triangles_in = |bodies| {
            let path = path.clone();
            let result = modeler.execute(KernelCommand::ExportStl { bodies, path });
            assert!(matches!(result, KernelResult::ExportComplete { .. }));
            let file = std::fs::read(folder.path().join("part.stl")).expect("a file");
            let count = u32::from_le_bytes(file[80..84].try_into().expect("four bytes")) as usize;
            assert_eq!(file.len(), 84 + count * 50);
            count
        };
        assert_eq!(triangles_in(vec![BLOCK]), 12);
        assert!(triangles_in(vec![BLOCK, DRILL]) > 100);
    }
}
