//! Every edit in the order it was made, and which of them are in effect.

use std::collections::HashMap;

use super::protocol::{BodyId, KernelCommand, Past, Row, RowState, StepId, Turn};

/// Why an edit that should be in effect is not.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Trouble {
    /// A body that it needs is not there.
    Resting,
    /// It is not possible, with the reason in words for the user.
    Failed(String),
}

#[derive(Clone, Debug)]
pub struct Step {
    pub id: StepId,
    pub command: KernelCommand,
    is_on: bool,
    is_undone: bool,
    trouble: Option<Trouble>,
}

/// The first steps make what was there to begin with, which stays out of the history.
#[derive(Clone, Debug, Default)]
pub struct Timeline {
    steps: Vec<Step>,
    /// How many of the steps came before the history.
    opening: usize,
    /// Everything done since then, including what has been undone and could be redone.
    turns: Vec<Turn>,
    /// How many of the turns have not been undone.
    here: usize,
    next: u32,
}

impl Timeline {
    /// Makes everything so far the starting point.
    pub fn start(&mut self) {
        self.opening = self.steps.len();
        self.turns.clear();
        self.here = 0;
    }

    /// Adds an edit, after which nothing that had been undone can be redone.
    pub fn add(&mut self, command: KernelCommand) -> StepId {
        self.turns.truncate(self.here);
        self.steps.retain(|step| !step.is_undone);
        let id = StepId(self.next);
        self.next += 1;
        self.steps.push(Step {
            id,
            command,
            is_on: true,
            is_undone: false,
            trouble: None,
        });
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
        let listed = self.steps.iter().skip(self.opening);
        let mut switchable = listed.filter(|own| !own.is_undone && own.is_on != on);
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
        let steps = self.steps.iter();
        steps.filter(|step| step.is_on && !step.is_undone)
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
        let name = |body: &BodyId| names.get(body).cloned().unwrap_or_default();
        let rows = self.steps.iter().skip(self.opening).map(|step| {
            let body = step.command.body();
            let used = step.command.tools().iter().copied();
            let others = used.chain(step.command.copied());
            Row {
                step: step.id,
                command: step.command.clone(),
                name: body.as_ref().map(name).unwrap_or_default(),
                others: others.map(|body| name(&body)).collect(),
                state: step.state(),
            }
        });
        Past {
            rows: rows.collect(),
            undo: self.last_turn(),
            redo: self.next_turn(),
            names,
        }
    }

    /// What to call each body, counting those of each kind in the order they were made.
    fn names(&self) -> HashMap<BodyId, String> {
        let mut counts = HashMap::new();
        let mut kinds = HashMap::new();
        let made = self.steps.iter().filter_map(|step| {
            let body = step.command.body()?;
            let of = step.command.copied();
            let copied = of.and_then(|of| kinds.get(&of).copied());
            let kind = step.command.kind_made().or(copied)?;
            kinds.insert(body, kind);
            let count = counts.entry(kind).or_insert(0);
            *count += 1;
            Some((body, format!("{kind} {count}")))
        });
        made.collect()
    }
}

impl Step {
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

    /// A block that was there to begin with, moved by 1, 2, 3 and so on.
    fn timeline(moves: u32) -> (Timeline, Vec<StepId>) {
        let mut timeline = Timeline::default();
        timeline.add(block(BLOCK.0));
        timeline.start();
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
            assert!(timeline.wanted().count() > 0, "the block itself stays");
        }
        assert_eq!(states(&timeline), [Undone, Undone, Undone]);
        for expected in [1.0, 3.0, 6.0, 6.0] {
            timeline.redo();
            assert_eq!(moved(&timeline), expected);
        }
        assert_eq!(states(&timeline), [InEffect, InEffect, InEffect]);
    }

    #[test]
    fn only_what_came_after_the_start_is_listed() {
        let (timeline, steps) = timeline(2);
        let past = timeline.past();
        let listed: Vec<_> = past.rows.iter().map(|row| row.step).collect();
        assert_eq!(listed, steps);
        assert_eq!(past.rows[1].command, slide(2.0));
        assert_eq!(past.names[&BLOCK], "box 1", "though made before the start");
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
        // What came before the start is not listed, and what is undone is not there to switch.
        let opening = timeline.wanted().next().expect("a block").id;
        timeline.switch(opening, false);
        assert_eq!(timeline.past(), before);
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
        let (mut timeline, _) = timeline(1);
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
        let expected = ["box 1", "cylinder 1", "box 2", "cylinder 1"];
        assert_eq!(names(&timeline), expected);
        timeline.undo();
        timeline.undo();
        assert_eq!(names(&timeline), expected, "even once undone");
    }
}
