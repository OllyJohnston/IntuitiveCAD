//! What is selected, and how clicks change that.

use std::time::{Duration, Instant};

use glam::DVec2;

use crate::kernel::protocol::BodyId;
use crate::viewport::navigation::Click;
use crate::viewport::picking::Part;

/// How soon, and how close in pixels, a second click makes a double-click.
const DOUBLE_CLICK_TIME: Duration = Duration::from_millis(500);
const DOUBLE_CLICK_REACH: f64 = 5.0;

/// A body or part of one. These numbers last for as long as what they stand for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Selected {
    pub body: BodyId,
    pub part: Part,
}

/// What is being done to the body selected, which decides what there is on it to drag.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Edit {
    Move,
    Size,
    Rotate,
    Mitre,
    /// Its edges are being rounded or bevelled.
    Blend,
    /// It is being hollowed out.
    Hollow,
    /// It is about to cut others.
    Cut,
    /// A hole in it is being moved or given another size.
    Hole,
    /// A row is being made of it.
    Repeat,
    /// Its mirror image is being made.
    Mirror,
}

/// What the last click did, which decides what a second one just after it means.
#[derive(Clone, Copy, Debug)]
enum Did {
    Select(Option<BodyId>),
    Place,
}

#[derive(Debug, Default)]
pub struct Selection {
    /// Whole bodies, unless there is only one of them.
    selected: Vec<Selected>,
    edit: Option<Edit>,
    last: Option<(Instant, DVec2, Did)>,
}

impl Selection {
    /// What is selected, if it is only one thing.
    pub fn get(&self) -> Option<Selected> {
        match *self.selected {
            [selected] => Some(selected),
            _ => None,
        }
    }

    /// Everything that is selected, in the order that it was.
    pub fn all(&self) -> &[Selected] {
        &self.selected
    }

    /// The bodies that are selected together, if there is more than one.
    pub fn several(&self) -> Option<Vec<BodyId>> {
        let bodies = self.selected.iter().map(|selected| selected.body);
        (self.selected.len() > 1).then(|| bodies.collect())
    }

    /// The only body selected, and as a whole.
    pub fn body(&self) -> Option<BodyId> {
        self.get()
            .filter(|selected| selected.part == Part::Whole)
            .map(|selected| selected.body)
    }

    /// The body being moved, resized or turned. Selecting one is not enough to start any of that.
    pub fn edited(&self) -> Option<(BodyId, Edit)> {
        self.body().zip(self.edit)
    }

    /// The body that dragging it anywhere moves.
    pub fn slides(&self) -> Option<BodyId> {
        // While it is being resized or turned, just missing a square or a ring must not move it.
        self.edited()
            .filter(|(_, edit)| *edit == Edit::Move)
            .map(|(body, _)| body)
    }

    /// The body that is being put somewhere else, so that how high it is matters even if it is held up.
    fn lifted(&self) -> Option<BodyId> {
        self.edited()
            .filter(|(_, edit)| matches!(edit, Edit::Move | Edit::Rotate | Edit::Size))
            .map(|(body, _)| body)
    }

    /// The body whose height to tell, given the one that would be told while nothing is being done.
    /// Anything else in hand has marks of its own, which that would be in the way of.
    pub fn told(&self, near: Option<BodyId>) -> Option<BodyId> {
        if self.edited().is_some() {
            self.lifted()
        } else {
            near
        }
    }

    pub fn start_edit(&mut self, body: BodyId, edit: Edit) {
        self.select_body(body);
        self.edit = Some(edit);
    }

    /// Goes back to the body just being selected, and reports whether there was anything to end.
    pub fn end_edit(&mut self) -> bool {
        self.edit.take().is_some()
    }

    pub fn select(&mut self, on: Selected) {
        self.change_to(vec![on]);
    }

    /// Takes a body out of those selected if it is one of them, or else adds all of it.
    pub fn toggle(&mut self, body: BodyId) {
        let others = self.selected.iter().map(|selected| selected.body);
        let mut bodies: Vec<_> = others.filter(|&other| other != body).collect();
        if bodies.len() == self.selected.len() {
            bodies.push(body);
        }
        let part = Part::Whole;
        let selected = bodies.into_iter().map(|body| Selected { body, part });
        self.change_to(selected.collect());
    }

    fn change_to(&mut self, on: Vec<Selected>) {
        if self.selected != on {
            self.edit = None;
        }
        self.selected = on;
    }

    pub fn select_body(&mut self, body: BodyId) {
        let part = Part::Whole;
        self.select(Selected { body, part });
    }

    pub fn clear(&mut self) {
        self.change_to(Vec::new());
    }

    /// Selects what was clicked on, or the whole of its body for a double-click. With Ctrl, that
    /// adds to what is selected already.
    pub fn click(&mut self, click: Click, on: Option<Selected>) {
        let body = on.map(|on| on.body);
        if click.with_ctrl {
            // A near miss must not cost everything selected so far.
            if let Some(body) = body {
                self.toggle(body);
            }
            self.last = None;
            return;
        }
        let before = self.last.filter(|(at, place, _)| {
            click.at.duration_since(*at) <= DOUBLE_CLICK_TIME
                && click.cursor.distance(*place) <= DOUBLE_CLICK_REACH
        });
        match (before, body) {
            // Two quick clicks to place a shape must not leave something else selected.
            (Some((_, _, Did::Place)), _) => return,
            (Some((_, _, Did::Select(last))), Some(body)) if last == Some(body) => {
                self.select_body(body);
            }
            _ => self.change_to(on.into_iter().collect()),
        }
        self.last = Some((click.at, click.cursor, Did::Select(body)));
    }

    /// Takes note of a click that put a shape in place.
    pub fn note_placing(&mut self, click: Click) {
        self.last = Some((click.at, click.cursor, Did::Place));
    }

    /// Lets go of something that is no longer there.
    pub fn keep_if(&mut self, is_there: impl Fn(Selected) -> bool) {
        let selected = self.selected.iter().copied();
        self.change_to(selected.filter(|&selected| is_there(selected)).collect());
    }
}

#[cfg(test)]
mod tests {
    use winit::event::MouseButton;

    use super::*;

    const FACE: Option<Selected> = part(1, Part::Face(3));
    const EDGE: Option<Selected> = part(1, Part::Edge(7));
    const OTHER: Option<Selected> = part(2, Part::Face(3));

    const fn part(body: u32, part: Part) -> Option<Selected> {
        let body = BodyId(body);
        Some(Selected { body, part })
    }

    /// Clicks, each so many milliseconds after the one before and so many pixels to its right.
    fn after(clicks: &[(u64, f64, Option<Selected>)]) -> Option<Selected> {
        let mut selection = Selection::default();
        click_all(&mut selection, clicks);
        selection.get()
    }

    fn click_all(selection: &mut Selection, clicks: &[(u64, f64, Option<Selected>)]) {
        let mut click = first();
        for &(wait, aside, on) in clicks {
            click.at += Duration::from_millis(wait);
            click.cursor.x += aside;
            selection.click(click, on);
        }
    }

    fn first() -> Click {
        Click {
            button: MouseButton::Left,
            at: Instant::now(),
            cursor: DVec2::new(300.0, 200.0),
            with_ctrl: false,
        }
    }

    /// What is selected after clicking one thing after another with Ctrl held, as quickly as may be.
    fn with_ctrl(selection: &mut Selection, clicks: &[Option<Selected>]) -> Vec<u32> {
        let click = Click {
            with_ctrl: true,
            ..first()
        };
        clicks.iter().for_each(|&on| selection.click(click, on));
        selection.all().iter().map(|on| on.body.0).collect()
    }

    #[test]
    fn whatever_is_being_put_elsewhere_has_its_height_told_before_all_else() {
        let mut selection = Selection::default();
        let near = Some(BodyId(2));
        assert_eq!(selection.told(near), near);
        for edit in [Edit::Move, Edit::Rotate, Edit::Size] {
            selection.start_edit(BodyId(1), edit);
            for near in [None, near] {
                assert_eq!(selection.told(near), Some(BodyId(1)), "{edit:?}");
            }
        }
        for edit in [Edit::Cut, Edit::Hole, Edit::Repeat] {
            selection.start_edit(BodyId(1), edit);
            assert_eq!(selection.told(near), None, "{edit:?}");
        }
        selection.end_edit();
        assert_eq!(selection.told(near), near);
    }

    #[test]
    fn ctrl_click_adds_whole_bodies_and_takes_them_out_again() {
        let third = part(3, Part::Edge(2));
        let mut selection = Selection::default();
        assert_eq!(with_ctrl(&mut selection, &[FACE]), [1]);
        assert_eq!(selection.body(), Some(BodyId(1)));
        assert_eq!(selection.several(), None);
        assert_eq!(with_ctrl(&mut selection, &[OTHER, third]), [1, 2, 3]);
        assert!(selection.all().iter().all(|on| on.part == Part::Whole));
        let all = vec![BodyId(1), BodyId(2), BodyId(3)];
        assert_eq!(selection.several(), Some(all));
        // Nothing meant for one body alone may touch any of them.
        assert_eq!((selection.get(), selection.body()), (None, None));
        assert_eq!(with_ctrl(&mut selection, &[FACE]), [2, 3]);
        assert_eq!(with_ctrl(&mut selection, &[None]), [2, 3], "a near miss");
        assert_eq!(with_ctrl(&mut selection, &[OTHER]), [3]);
        assert_eq!(selection.body(), Some(BodyId(3)));
        assert!(with_ctrl(&mut selection, &[third]).is_empty());
    }

    #[test]
    fn adding_to_a_face_selects_all_of_its_body_too() {
        let mut selection = Selection::default();
        click_all(&mut selection, &[(0, 0.0, FACE)]);
        assert_eq!(with_ctrl(&mut selection, &[OTHER]), [1, 2]);
        assert!(selection.all().iter().all(|on| on.part == Part::Whole));
    }

    #[test]
    fn a_plain_click_goes_back_to_one_thing() {
        for on in [FACE, OTHER, None] {
            let mut selection = Selection::default();
            with_ctrl(&mut selection, &[FACE, OTHER]);
            // However soon it comes, it is not the second half of a double-click.
            click_all(&mut selection, &[(0, 0.0, on)]);
            assert_eq!(selection.get(), on);
            assert_eq!(selection.several(), None);
        }
    }

    #[test]
    fn selecting_a_second_body_ends_moving_or_resizing_the_first() {
        let mut selection = Selection::default();
        selection.start_edit(BodyId(1), Edit::Move);
        with_ctrl(&mut selection, &[OTHER]);
        assert_eq!(selection.edited(), None);
    }

    #[test]
    fn the_body_left_of_several_stays_selected() {
        let mut selection = Selection::default();
        with_ctrl(&mut selection, &[FACE, OTHER]);
        selection.keep_if(|on| on.body == BodyId(1));
        assert_eq!(selection.body(), Some(BodyId(1)));
    }

    #[test]
    fn one_click_selects_a_part_and_the_next_replaces_it() {
        assert_eq!(after(&[(0, 0.0, FACE)]), FACE);
        assert_eq!(after(&[(0, 0.0, FACE), (900, 0.0, EDGE)]), EDGE);
        assert_eq!(after(&[(0, 0.0, FACE), (100, 40.0, EDGE)]), EDGE);
        assert_eq!(after(&[(0, 0.0, FACE), (100, 2.0, OTHER)]), OTHER);
        assert_eq!(after(&[(0, 0.0, FACE), (900, 0.0, None)]), None);
    }

    #[test]
    fn a_double_click_selects_the_whole_body() {
        let whole = part(1, Part::Whole);
        assert_eq!(after(&[(0, 0.0, FACE), (150, 1.0, FACE)]), whole);
        assert_eq!(after(&[(0, 0.0, EDGE), (150, 1.0, FACE)]), whole);
        // One too many changes nothing.
        let thrice = [(0, 0.0, FACE), (150, 0.0, FACE), (150, 0.0, FACE)];
        assert_eq!(after(&thrice), whole);
        assert_eq!(after(&[(0, 0.0, None), (150, 0.0, None)]), None);
    }

    #[test]
    fn a_second_quick_click_after_placing_a_shape_leaves_it_selected() {
        let placing = first();
        for on in [None, OTHER, FACE] {
            let mut selection = Selection::default();
            selection.note_placing(placing);
            selection.select_body(BodyId(1));
            let again = Click {
                at: placing.at + Duration::from_millis(200),
                ..placing
            };
            selection.click(again, on);
            assert_eq!(selection.body(), Some(BodyId(1)));
            let later = Click {
                at: placing.at + Duration::from_millis(900),
                ..placing
            };
            selection.click(later, on);
            assert_eq!(selection.get(), on);
        }
    }

    #[test]
    fn only_a_whole_body_counts_as_one() {
        let mut selection = Selection::default();
        click_all(&mut selection, &[(0, 0.0, FACE)]);
        assert_eq!(selection.body(), None);
        click_all(&mut selection, &[(0, 0.0, FACE)]);
        selection.select_body(BodyId(1));
        assert_eq!(selection.body(), Some(BodyId(1)));
    }

    #[test]
    fn selecting_a_body_does_not_start_to_move_or_resize_it() {
        let whole = part(1, Part::Whole);
        for clicks in [
            &[(0, 0.0, whole)][..],
            &[(0, 0.0, FACE), (150, 0.0, FACE)],
            &[(0, 0.0, whole), (900, 0.0, whole)],
        ] {
            let mut selection = Selection::default();
            click_all(&mut selection, clicks);
            assert_eq!(selection.body(), Some(BodyId(1)));
            assert_eq!(selection.edited(), None);
            assert_eq!(selection.slides(), None, "dragging it turns the view");
        }
    }

    #[test]
    fn dragging_a_body_moves_it_only_once_moving_was_chosen() {
        let mut selection = Selection::default();
        selection.start_edit(BodyId(1), Edit::Move);
        assert_eq!(selection.slides(), Some(BodyId(1)));
        selection.end_edit();
        assert_eq!(selection.slides(), None);
        for edit in [Edit::Size, Edit::Rotate] {
            selection.start_edit(BodyId(1), edit);
            assert_eq!(selection.slides(), None);
        }
        // As a merge or a new shape leaves it.
        selection.select_body(BodyId(2));
        assert_eq!(selection.slides(), None);
        with_ctrl(&mut selection, &[FACE]);
        selection.keep_if(|on| on.body == BodyId(2));
        assert_eq!(
            (selection.body(), selection.slides()),
            (Some(BodyId(2)), None)
        );
    }

    #[test]
    fn moving_or_resizing_lasts_until_it_is_ended_or_something_else_is_selected() {
        let whole = part(1, Part::Whole);
        for edit in [Edit::Move, Edit::Size, Edit::Rotate] {
            let started = || {
                let mut selection = Selection::default();
                selection.start_edit(BodyId(1), edit);
                assert_eq!(selection.body(), Some(BodyId(1)));
                assert_eq!(selection.edited(), Some((BodyId(1), edit)));
                selection
            };
            // A click on the same body may only have missed what was to be dragged.
            let mut selection = started();
            click_all(&mut selection, &[(0, 0.0, whole)]);
            assert_eq!(selection.edited(), Some((BodyId(1), edit)));
            for on in [None, OTHER, FACE, part(2, Part::Whole)] {
                let mut selection = started();
                click_all(&mut selection, &[(0, 0.0, on)]);
                assert_eq!(selection.edited(), None);
                // Nor does it start again by itself.
                click_all(&mut selection, &[(0, 0.0, whole)]);
                assert_eq!(selection.edited(), None);
            }
            let mut selection = started();
            assert!(selection.end_edit() && !selection.end_edit());
            assert_eq!(selection.body(), Some(BodyId(1)));
            let mut selection = started();
            selection.clear();
            assert_eq!(selection.edited(), None);
            let mut selection = started();
            selection.keep_if(|_| false);
            assert_eq!(selection.edited(), None);
        }
    }

    #[test]
    fn what_is_gone_is_no_longer_selected() {
        let mut selection = Selection::default();
        selection.select_body(BodyId(1));
        selection.keep_if(|selected| selected.body == BodyId(1));
        assert_eq!(selection.body(), Some(BodyId(1)));
        selection.keep_if(|_| false);
        assert_eq!(selection.get(), None);
    }
}
