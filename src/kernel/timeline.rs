//! Every edit in the order it was made, and which of them are in effect.

use std::collections::{HashMap, HashSet};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use super::protocol::{
    BodyId, CutOut, HoleChange, HoleEdit, KernelCommand, Names, Past, Row, RowState, StepId, Turn,
};

/// Why an edit that should be in effect is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A body that it needs is not there.
    Resting,
    /// It is not possible, with the reason in words for the user.
    Failed(String),
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Step {
    pub id: StepId,
    pub command: KernelCommand,
    is_on: bool,
    is_undone: bool,
    /// Found out by carrying them all out.
    #[serde(skip)]
    trouble: Option<Trouble>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
pub struct Timeline {
    steps: Vec<Step>,
    /// Everything done since then, including what has been undone and could be redone.
    turns: Vec<Turn>,
    /// How many of the turns have not been undone.
    here: usize,
    /// Worked out anew for a history from a file.
    #[serde(skip)]
    next: u32,
}

impl Timeline {
    /// Gets a history from a file ready for use, unless that could not have come of any edits.
    pub fn revived(mut self) -> Option<Self> {
        let ids: HashSet<_> = self.steps.iter().map(|step| step.id).collect();
        let is_known = |turn: &Turn| match turn {
            Turn::Edit(step) | Turn::Switch { step, .. } => ids.contains(step),
        };
        let is_possible = |step: &Step| {
            let mut numbers = step.command.numbers();
            let is_whole = match &step.command {
                KernelCommand::ChangeHole(change) => ids.contains(&change.cut),
                _ => true,
            };
            is_whole && step.command.is_an_edit() && numbers.all(|BodyId(number)| number < u32::MAX)
        };
        let is_whole = ids.len() == self.steps.len()
            && self.here <= self.turns.len()
            && self.turns.iter().all(is_known)
            && self.steps.iter().all(is_possible);
        let last = ids.into_iter().map(|StepId(id)| id).max();
        self.next = last.map_or(Some(0), |last| last.checked_add(1))?;
        is_whole.then_some(self)
    }

    /// The first number that no body has had, whatever has become of those that did.
    pub fn next_body(&self) -> BodyId {
        let numbers = self.steps.iter().flat_map(|step| step.command.numbers());
        numbers
            .max()
            .map_or(BodyId(0), |BodyId(last)| BodyId(last + 1))
    }

    /// The number that the next edit gets.
    pub fn next_step(&self) -> StepId {
        StepId(self.next)
    }

    /// Adds an edit, after which nothing that had been undone can be redone.
    pub fn add(&mut self, command: KernelCommand) -> StepId {
        self.insert(command, None)
    }

    /// Adds an edit just ahead of another one, as if it had been made then, or else at the end.
    pub fn insert(&mut self, command: KernelCommand, ahead_of: Option<StepId>) -> StepId {
        self.turns.truncate(self.here);
        self.steps.retain(|step| !step.is_undone);
        let id = self.next_step();
        self.next += 1;
        let mut ids = self.steps.iter().map(|step| Some(step.id));
        let place = ids.position(|step| step == ahead_of);
        let step = Step {
            id,
            command,
            is_on: true,
            is_undone: false,
            trouble: None,
        };
        self.steps.insert(place.unwrap_or(self.steps.len()), step);
        self.take(Turn::Edit(id));
        id
    }

    pub fn undo(&mut self) {
        let Some(turn) = self.last_turn() else {
            return;
        };
        self.here -= 1;
        self.set(turn, false);
    }

    pub fn redo(&mut self) {
        let Some(turn) = self.next_turn() else {
            return;
        };
        self.here += 1;
        self.set(turn, true);
    }

    /// Leaves an edit out or puts it back, which is itself something that can be undone. Whatever
    /// had been undone can still be redone.
    pub fn switch(&mut self, step: StepId, on: bool) {
        let steps = self.steps.iter();
        let mut switchable = steps.filter(|own| !own.is_undone && own.is_on != on);
        if !switchable.any(|own| own.id == step) {
            return;
        }
        // An earlier switch of the same edit that was undone would only do the same again.
        let is_same = |turn: &Turn| matches!(turn, Turn::Switch { step: own, .. } if *own == step);
        let undone = self.turns.split_off(self.here).into_iter();
        let undone: Vec<_> = undone.filter(|turn| !is_same(turn)).collect();
        let turn = Turn::Switch { step, on };
        self.take(turn);
        self.set(turn, true);
        self.turns.extend(undone);
    }

    fn take(&mut self, turn: Turn) {
        self.turns.push(turn);
        self.here += 1;
    }

    fn last_turn(&self) -> Option<Turn> {
        self.turns[..self.here].last().copied()
    }

    fn next_turn(&self) -> Option<Turn> {
        self.turns.get(self.here).copied()
    }

    /// Puts a turn into effect, or takes it back.
    fn set(&mut self, turn: Turn, in_effect: bool) {
        let (Turn::Edit(id) | Turn::Switch { step: id, .. }) = turn;
        let Some(step) = self.steps.iter_mut().find(|step| step.id == id) else {
            return;
        };
        match turn {
            Turn::Edit(_) => step.is_undone = !in_effect,
            Turn::Switch { on, .. } => step.is_on = on == in_effect,
        }
    }

    /// The edits to carry out, in order.
    pub fn wanted(&self) -> impl Iterator<Item = &Step> {
        self.steps.iter().filter(|step| step.is_wanted())
    }

    /// Those of them that could be.
    pub fn in_effect(&self) -> impl Iterator<Item = &Step> {
        self.wanted().filter(|step| step.trouble.is_none())
    }

    /// The later edits of anything that came of what a cut was made in, which may go by how large that is
    /// or by how it balances.
    pub fn since(&self, cut: StepId) -> Vec<&Step> {
        let mut since = Vec::new();
        let mut touched = HashSet::new();
        let later = self.in_effect().skip_while(|step| step.id != cut);
        for step in later {
            let Step { id, command, .. } = step;
            if let Some((of, copies)) = command.copies() {
                if touched.contains(&of) {
                    touched.extend(copies.into_iter().map(|(body, _)| body));
                    since.push(step);
                }
                continue;
            }
            match command {
                KernelCommand::CutWith(own) if *id == cut && own.adds_body() => {
                    touched.insert(own.cutter);
                }
                KernelCommand::CutWith(own) if *id == cut || touched.contains(&own.cutter) => {
                    touched.extend(own.from.iter().map(|site| site.body));
                }
                KernelCommand::RotateBody { body, .. }
                | KernelCommand::MirrorBody { body, .. }
                | KernelCommand::ResizeBody { body, .. }
                | KernelCommand::SnapToFloor { body }
                    if touched.contains(body) =>
                {
                    since.push(step);
                }
                KernelCommand::BooleanOp { body, .. }
                    if command.numbers().any(|used| touched.contains(&used)) =>
                {
                    touched.insert(*body);
                }
                _ => {}
            }
        }
        since
    }

    /// Whether an edit comes after another one, both of them in effect.
    pub fn is_later(&self, step: StepId, than: StepId) -> bool {
        let mut later = self.in_effect().skip_while(|own| own.id != than).skip(1);
        later.any(|own| own.id == step)
    }

    /// Whether what a cut was made with was only drawn, so that there never was a body of that.
    pub fn is_drawn(&self, cut: StepId) -> bool {
        self.cut_made_by(cut).is_some_and(|cut| cut.drawn.is_some())
    }

    /// Whether a cut has something stand out instead of taking anything out.
    pub fn is_raised(&self, cut: StepId) -> bool {
        self.cut_made_by(cut).is_some_and(CutOut::is_raised)
    }

    /// Whether what a cut was made with became a body of its own instead.
    pub fn adds_body(&self, cut: StepId) -> bool {
        self.cut_made_by(cut).is_some_and(CutOut::adds_body)
    }

    fn cut_made_by(&self, step: StepId) -> Option<&CutOut> {
        let step = self.steps.iter().find(|own| own.id == step)?;
        match &step.command {
            KernelCommand::CutWith(cut) => Some(cut),
            _ => None,
        }
    }

    pub fn has(&self, step: StepId) -> bool {
        self.steps.iter().any(|own| own.id == step)
    }

    /// Takes note of which edits could not be carried out.
    pub fn note(&mut self, mut troubles: HashMap<StepId, Trouble>) {
        for step in &mut self.steps {
            step.trouble = troubles.remove(&step.id);
        }
    }

    /// What to show of all this.
    pub fn past(&self) -> Past {
        let names = self.names();
        let mut until_then = Names {
            automatic: names.automatic.clone(),
            given: HashMap::new(),
        };
        let name = |names: &Names, body| names.of(body).unwrap_or_default().to_owned();
        let rows = self.steps.iter().map(|step| {
            let (called, others) =
                if let KernelCommand::RenameBody { body, name: new } = &step.command {
                    let called = name(&until_then, *body);
                    if step.is_wanted() {
                        until_then.give(*body, new);
                    }
                    let automatic = names.automatic.get(body).cloned();
                    (called, automatic.into_iter().collect())
                } else {
                    let body = step.command.body();
                    let used = step.command.tools().iter().copied();
                    let cut = self.cut_by(&step.command);
                    let image = step.command.image();
                    let others = used.chain(step.command.copied()).chain(image).chain(cut);
                    let called = body.map(|body| name(&names, body)).unwrap_or_default();
                    (called, others.map(|body| name(&names, body)).collect())
                };
            let is_raised = matches!(
                &step.command,
                KernelCommand::ChangeHole(change) if self.is_raised(change.cut)
            );
            Row {
                step: step.id,
                command: step.command.clone(),
                name: called,
                others,
                is_raised,
                state: step.state(),
            }
        });
        let mut rows: Vec<_> = rows.collect();
        // A change to a hole is applied with its cut, but reads as having come after that.
        let places: HashMap<_, _> = self.steps.iter().map(|step| step.id).zip(0..).collect();
        rows.sort_by_key(|row| match &row.command {
            KernelCommand::ChangeHole(change) => (places.get(&change.cut).copied(), true),
            _ => (places.get(&row.step).copied(), false),
        });
        Past {
            rows,
            undo: self.last_turn(),
            redo: self.next_turn(),
            names,
            merged: Arc::default(),
        }
    }

    /// The bodies that an edit cuts, or changes a hole in.
    fn cut_by(&self, command: &KernelCommand) -> Vec<BodyId> {
        let KernelCommand::ChangeHole(HoleChange { cut, edit, .. }) = command else {
            return command.cut();
        };
        if let HoleEdit::Remove(sites) = edit {
            let mut bodies: Vec<_> = sites.iter().map(|site| site.body).collect();
            bodies.dedup();
            return bodies;
        }
        if self.adds_body(*cut) {
            // What it was drawn on is not changed at all.
            return Vec::new();
        }
        let cut = self.steps.iter().find(|step| step.id == *cut);
        cut.map_or_else(Vec::new, |step| step.command.cut())
    }

    fn names(&self) -> Names {
        let mut names = Names {
            automatic: self.automatic_names(),
            given: HashMap::new(),
        };
        for step in self.wanted() {
            if let KernelCommand::RenameBody { body, name } = &step.command {
                names.give(*body, name);
            }
        }
        names
    }

    /// Names for all bodies, counting those of each kind in the order they were made.
    fn automatic_names(&self) -> HashMap<BodyId, String> {
        let mut counts = HashMap::new();
        let mut kinds = HashMap::new();
        let made = self.steps.iter().flat_map(|Step { command, .. }| {
            let copied = command.copies();
            let copied = copied.and_then(|(of, _)| kinds.get(&of).copied());
            let kind = command.kind_made().or(copied);
            let made = kind.map(|kind| (kind, command.made()));
            let named = made.into_iter().flat_map(|(kind, made)| {
                let count = counts.entry(kind).or_insert(0);
                kinds.extend(made.iter().map(|body| (*body, kind)));
                let first = *count + 1;
                *count += made.len();
                let named = made.into_iter().zip(first..);
                named.map(move |(body, count)| (body, format!("{kind} {count}")))
            });
            named.collect::<Vec<_>>()
        });
        made.collect()
    }
}

impl Step {
    fn is_wanted(&self) -> bool {
        self.is_on && !self.is_undone
    }

    fn state(&self) -> RowState {
        match &self.trouble {
            _ if self.is_undone => RowState::Undone,
            _ if !self.is_on => RowState::Off,
            Some(Trouble::Resting) => RowState::Resting,
            Some(Trouble::Failed(reason)) => RowState::Failed(reason.clone()),
            None => RowState::InEffect,
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec3};

    use super::super::protocol::Boolean;
    use super::*;
    use crate::kernel::protocol::CutOut;

    const BLOCK: BodyId = BodyId(1);

    fn block(body: u32) -> KernelCommand {
        KernelCommand::CreateBox {
            body: BodyId(body),
            min: DVec3::ZERO,
            size: DVec3::splat(20.0),
            color: Vec3::ONE,
        }
    }

    fn slide(by: f64) -> KernelCommand {
        KernelCommand::MoveBody {
            body: BLOCK,
            by: DVec3::X * by,
        }
    }

    /// A block moved by 1, 2, 3 and so on.
    fn timeline(moves: u32) -> (Timeline, Vec<StepId>) {
        let mut timeline = Timeline::default();
        let steps = (1..=moves).map(|by| timeline.add(slide(by.into())));
        let steps = steps.collect();
        (timeline, steps)
    }

    /// How far the moves in effect add up to.
    fn moved(timeline: &Timeline) -> f64 {
        let moves = timeline.wanted().filter_map(|step| match step.command {
            KernelCommand::MoveBody { by, .. } => Some(by.x),
            _ => None,
        });
        moves.sum()
    }

    fn states(timeline: &Timeline) -> Vec<RowState> {
        let rows = timeline.past().rows.into_iter();
        rows.map(|row| row.state).collect()
    }

    use RowState::{InEffect, Off, Undone};

    #[test]
    fn undo_and_redo_go_one_step_at_a_time_as_far_as_the_start() {
        let (mut timeline, _) = timeline(3);
        assert_eq!(moved(&timeline), 6.0);
        for expected in [3.0, 1.0, 0.0, 0.0] {
            timeline.undo();
            assert_eq!(moved(&timeline), expected);
        }
        assert_eq!(states(&timeline), [Undone, Undone, Undone]);
        for expected in [1.0, 3.0, 6.0, 6.0] {
            timeline.redo();
            assert_eq!(moved(&timeline), expected);
        }
        assert_eq!(states(&timeline), [InEffect, InEffect, InEffect]);
    }

    #[test]
    fn a_new_edit_drops_whatever_had_been_undone() {
        let (mut timeline, _) = timeline(3);
        timeline.undo();
        timeline.undo();
        timeline.add(slide(10.0));
        assert_eq!(moved(&timeline), 11.0);
        assert_eq!(states(&timeline), [InEffect, InEffect]);
        timeline.redo();
        assert_eq!(moved(&timeline), 11.0);
        assert_eq!(timeline.past().redo, None);
    }

    #[test]
    fn a_dropped_edit_never_shares_its_number_with_a_new_one() {
        let (mut timeline, steps) = timeline(2);
        timeline.undo();
        let new = timeline.add(slide(10.0));
        assert!(!steps.contains(&new));
        assert!(timeline.has(new) && timeline.has(steps[0]) && !timeline.has(steps[1]));
    }

    #[test]
    fn switching_one_edit_off_leaves_those_after_it() {
        let (mut timeline, steps) = timeline(3);
        timeline.switch(steps[1], false);
        assert_eq!(moved(&timeline), 4.0);
        assert_eq!(states(&timeline), [InEffect, Off, InEffect]);
        timeline.switch(steps[1], true);
        assert_eq!(moved(&timeline), 6.0);
        assert_eq!(states(&timeline), [InEffect, InEffect, InEffect]);
    }

    #[test]
    fn undo_takes_back_a_switch_before_the_edit_ahead_of_it() {
        let (mut timeline, steps) = timeline(2);
        timeline.switch(steps[0], false);
        let step = steps[0];
        assert_eq!(timeline.past().undo, Some(Turn::Switch { step, on: false }));
        timeline.undo();
        assert_eq!(moved(&timeline), 3.0);
        timeline.undo();
        assert_eq!(moved(&timeline), 1.0);
        timeline.redo();
        assert_eq!(timeline.past().redo, Some(Turn::Switch { step, on: false }));
        timeline.redo();
        assert_eq!(moved(&timeline), 2.0);
    }

    #[test]
    fn switching_after_undoing_loses_nothing_that_could_be_redone() {
        let (mut timeline, steps) = timeline(3);
        timeline.undo();
        timeline.undo();
        timeline.switch(steps[0], false);
        assert_eq!(states(&timeline), [Off, Undone, Undone]);
        timeline.redo();
        timeline.redo();
        assert_eq!(moved(&timeline), 5.0);
        assert_eq!(states(&timeline), [Off, InEffect, InEffect]);
        for expected in [2.0, 0.0, 1.0, 0.0] {
            timeline.undo();
            assert_eq!(moved(&timeline), expected);
        }
    }

    #[test]
    fn a_switch_replaces_one_of_the_same_edit_that_had_been_undone() {
        let (mut timeline, steps) = timeline(2);
        timeline.switch(steps[0], false);
        timeline.undo();
        timeline.switch(steps[0], false);
        assert_eq!(timeline.past().redo, None, "it would do nothing");
        timeline.undo();
        assert_eq!(moved(&timeline), 3.0);
    }

    #[test]
    fn a_switch_that_changes_nothing_is_not_remembered() {
        let (mut timeline, steps) = timeline(2);
        let before = timeline.past();
        timeline.switch(steps[0], true);
        timeline.switch(StepId(99), false);
        assert_eq!(timeline.past(), before);
        // What is undone is not there to switch.
        timeline.undo();
        let before = timeline.past();
        timeline.switch(steps[1], false);
        assert_eq!(timeline.past(), before);
    }

    #[test]
    fn an_edit_that_is_not_possible_says_so_only_while_it_should_be_in_effect() {
        let (mut timeline, steps) = timeline(3);
        let failed = || Trouble::Failed("Too far.".into());
        let troubles = [(steps[1], failed()), (steps[2], Trouble::Resting)];
        timeline.note(troubles.clone().into());
        let troubled = [
            InEffect,
            RowState::Failed("Too far.".into()),
            RowState::Resting,
        ];
        assert_eq!(states(&timeline), troubled);
        timeline.switch(steps[1], false);
        timeline.undo();
        assert_eq!(states(&timeline), troubled);
        timeline.undo();
        assert_eq!(states(&timeline)[2], Undone);
        timeline.note(HashMap::new());
        timeline.redo();
        assert_eq!(states(&timeline), [InEffect, InEffect, InEffect]);
    }

    #[test]
    fn an_edit_names_the_bodies_it_copies_or_uses_up_too() {
        let mut timeline = Timeline::default();
        for body in 1..=3 {
            timeline.add(block(body));
        }
        let copy = |body, of| KernelCommand::DuplicateBody {
            body: BodyId(body),
            of: BodyId(of),
            by: DVec3::X,
        };
        timeline.add(copy(4, 2));
        timeline.add(copy(5, 4));
        let rows = timeline.past().rows.into_iter().skip(3);
        let copies: Vec<_> = rows.map(|row| (row.name, row.others.concat())).collect();
        let expected = [("box 4", "box 2"), ("box 5", "box 4")];
        assert_eq!(
            copies,
            expected.map(|(name, of)| (name.to_owned(), of.to_owned()))
        );
        timeline.add(KernelCommand::BooleanOp {
            body: BodyId(2),
            tools: vec![BodyId(3), BLOCK],
            operation: Boolean::Union,
        });
        let row = timeline.past().rows.pop().expect("a merge");
        assert_eq!(
            (row.name.as_str(), row.others),
            ("box 2", vec!["box 3".to_owned(), "box 1".to_owned()])
        );
    }

    #[test]
    fn bodies_are_named_by_kind_in_the_order_they_were_made() {
        let mut timeline = Timeline::default();
        timeline.add(block(BLOCK.0));
        timeline.add(slide(1.0));
        let round = KernelCommand::CreateCylinder {
            body: BodyId(8),
            base: DVec3::ZERO,
            height: DVec3::Z,
            radius: 1.0,
            color: Vec3::ONE,
        };
        timeline.add(round);
        timeline.add(block(9));
        timeline.add(KernelCommand::DeleteBody { body: BodyId(8) });
        let names = |timeline: &Timeline| -> Vec<_> {
            let rows = timeline.past().rows.into_iter();
            rows.map(|row| row.name).collect()
        };
        let expected = ["box 1", "box 1", "cylinder 1", "box 2", "cylinder 1"];
        assert_eq!(names(&timeline), expected);
        timeline.undo();
        timeline.undo();
        assert_eq!(names(&timeline), expected, "even once undone");
    }

    #[test]
    fn each_body_in_a_row_has_a_name_and_a_number_of_its_own() {
        let mut timeline = Timeline::default();
        timeline.add(block(BLOCK.0));
        timeline.add(KernelCommand::RepeatBody {
            body: BLOCK,
            copies: vec![BodyId(2), BodyId(3)],
            by: DVec3::X * 30.0,
        });
        assert_eq!(timeline.next_body(), BodyId(4));
        timeline.add(block(4));
        let past = timeline.past();
        let names = (1..=4).map(|body| past.names.of(BodyId(body)).unwrap_or_default());
        let expected = ["box 1", "box 2", "box 3", "box 4"];
        assert_eq!(names.collect::<Vec<_>>(), expected);
        assert_eq!(past.rows[1].name, "box 1", "it is about the first");
    }

    #[test]
    fn a_name_of_its_own_goes_for_the_whole_history_until_it_is_taken_back() {
        let mut timeline = Timeline::default();
        timeline.add(block(BLOCK.0));
        let mut rename = |name: &str| {
            timeline.add(KernelCommand::RenameBody {
                body: BLOCK,
                name: name.into(),
            })
        };
        let shelf = rename("top Shelf");
        rename("Rack");
        rename("");
        let called = |timeline: &Timeline| {
            let past = timeline.past();
            past.names.of(BLOCK).expect("a name").to_owned()
        };
        // Each time it was renamed says what from.
        let rows = timeline.past().rows.into_iter();
        let before: Vec<_> = rows.map(|row| row.name).collect();
        assert_eq!(before, ["box 1", "box 1", "top Shelf", "Rack"]);
        assert_eq!(timeline.past().rows[3].others, ["box 1"]);
        assert_eq!(called(&timeline), "box 1");
        timeline.undo();
        assert_eq!(called(&timeline), "Rack");
        timeline.undo();
        assert_eq!(called(&timeline), "top Shelf");
        assert_eq!(timeline.past().rows[0].name, "top Shelf");
        timeline.switch(shelf, false);
        assert_eq!(called(&timeline), "box 1");
    }

    #[test]
    fn a_change_to_a_hole_is_listed_after_its_cut_though_it_is_applied_with_it() {
        let mut timeline = Timeline::default();
        let cut = timeline.add(KernelCommand::CutWith(CutOut {
            cutter: BodyId(1),
            from: Vec::new(),
            clearance: None,
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        }));
        let change = |cut| {
            let edit = HoleEdit::Remove(Vec::new());
            KernelCommand::ChangeHole(HoleChange::new(cut, BodyId(1), edit))
        };
        let first = timeline.insert(change(cut), Some(cut));
        let second = timeline.insert(change(cut), Some(cut));
        let later = timeline.add(block(0));
        let rows: Vec<_> = timeline.past().rows.iter().map(|row| row.step).collect();
        assert_eq!(rows, [cut, first, second, later]);
    }
}
