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

/// What the last click did, which decides what a second one just after it means.
#[derive(Clone, Copy, Debug)]
enum Did {
    Select(Option<BodyId>),
    Place,
}

#[derive(Debug, Default)]
pub struct Selection {
    selected: Option<Selected>,
    last: Option<(Instant, DVec2, Did)>,
}

impl Selection {
    pub fn get(&self) -> Option<Selected> {
        self.selected
    }

    /// The body selected as a whole.
    pub fn body(&self) -> Option<BodyId> {
        self.selected
            .filter(|selected| selected.part == Part::Whole)
            .map(|selected| selected.body)
    }

    pub fn select(&mut self, on: Selected) {
        self.selected = Some(on);
    }

    pub fn select_body(&mut self, body: BodyId) {
        let part = Part::Whole;
        self.select(Selected { body, part });
    }

    pub fn clear(&mut self) {
        self.selected = None;
    }

    /// Selects what was clicked on, or the whole of its body for a double-click.
    pub fn click(&mut self, click: Click, on: Option<Selected>) {
        let body = on.map(|on| on.body);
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
            _ => self.selected = on,
        }
        self.last = Some((click.at, click.cursor, Did::Select(body)));
    }

    /// Takes note of a click that put a shape in place.
    pub fn note_placing(&mut self, click: Click) {
        self.last = Some((click.at, click.cursor, Did::Place));
    }

    /// Lets go of something that is no longer there.
    pub fn keep_if(&mut self, is_there: impl FnOnce(Selected) -> bool) {
        self.selected = self.selected.filter(|&selected| is_there(selected));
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
        }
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
    fn what_is_gone_is_no_longer_selected() {
        let mut selection = Selection::default();
        selection.select_body(BodyId(1));
        selection.keep_if(|selected| selected.body == BodyId(1));
        assert_eq!(selection.body(), Some(BodyId(1)));
        selection.keep_if(|_| false);
        assert_eq!(selection.get(), None);
    }
}
