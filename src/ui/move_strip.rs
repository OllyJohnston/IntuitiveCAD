//! The strip above the toolbar that says where the selected body is, and moves it.

use egui::{Grid, Id, Rect, RichText, Ui};
use glam::DVec3;

use super::strip::{self, Numbers};
use super::{length_box, to_color};
use crate::mover::REACH;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;

const ROW_GAP: f32 = 6.0;

pub fn strip_id() -> Id {
    Id::unique("move strip")
}

/// Where a body is, and how far it has come while it is being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub position: DVec3,
    pub by: DVec3,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and how much further the body
/// is to go. `failure` says why the last move was not possible.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    place: Place,
    unit: LengthUnit,
    failure: Option<&str>,
) -> (Rect, DVec3) {
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let rows = Grid::new("places")
            .spacing([strip::NAME_GAP, ROW_GAP])
            .min_col_width(0.0);
        let rows = rows.show(ui, |ui| {
            let to = row(ui, numbers, "Position", place.position, unit);
            ui.end_row();
            let further = row(ui, numbers, "Move by", place.by, unit);
            to + further
        });
        rows.inner
    })
}

/// Shows a length along each axis, and returns how much was added to each by typing.
fn row(ui: &mut Ui, numbers: &mut Numbers, name: &str, shown: DVec3, unit: LengthUnit) -> DVec3 {
    ui.label(name);
    let mut added = DVec3::ZERO;
    for axis in Axis::ALL {
        let name = match axis {
            Axis::X | Axis::Y => axis.name(),
            Axis::Z => "Height",
        };
        let name = ui.horizontal(|ui| {
            ui.add_space(strip::NUMBER_GAP - strip::NAME_GAP);
            ui.label(RichText::new(name).color(to_color(axis.color())))
        });
        let name = name.inner;
        let shown = shown[axis as usize];
        let (number, entered) = length_box::finished(ui, shown, REACH, unit);
        numbers.push(&number.labelled_by(name.id));
        added[axis as usize] = entered.map_or(0.0, |entered| entered - shown);
    }
    added
}

#[cfg(test)]
mod tests {
    use egui::{Key, Vec2, pos2, vec2};

    use super::*;
    use crate::kernel::protocol::{BodyId, Past};
    use crate::ui::PANEL_GAP;
    use crate::ui::test_support::Screen;
    use crate::ui::test_support::button;
    use crate::ui::toolbar::{self, Tools};
    use crate::viewport::axes::WorkPlane;

    struct Rig {
        screen: Screen,
        body: BodyId,
        /// What to show once a click has been dealt with.
        next_body: Option<BodyId>,
        position: DVec3,
        /// Every move asked for.
        moves: Vec<DVec3>,
        /// The body that each was for.
        moved: Vec<BodyId>,
        dragged_by: DVec3,
        unit: LengthUnit,
        failure: Option<&'static str>,
        places: [Rect; 2],
    }

    impl Rig {
        fn new(position: DVec3) -> Self {
            Self::with_window(position, vec2(1280.0, 800.0))
        }

        fn with_window(position: DVec3, size: Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                body: BodyId(1),
                next_body: None,
                position,
                moves: Vec::new(),
                moved: Vec::new(),
                dragged_by: DVec3::ZERO,
                unit: LengthUnit::Millimetre,
                failure: None,
                places: [Rect::ZERO; 2],
            };
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let (mut tools, past) = (Tools::default(), Past::default());
                let bar = toolbar::show(ctx, &mut tools, &past, WorkPlane::XY, self.unit).rect;
                let place = Place {
                    position: self.position,
                    by: self.dragged_by,
                };
                let (strip, by) = show(ctx, bar, place, self.unit, self.failure);
                if by != DVec3::ZERO {
                    self.moved.push(self.body);
                    self.moves.push(by);
                    self.position += by;
                }
                self.places = [bar, strip];
                self.body = self.next_body.take().unwrap_or(self.body);
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        /// Goes to a number, counting from the first, and types over it.
        fn type_at(&mut self, number: usize, text: &str) {
            for _ in 0..=number {
                self.press(Key::Tab);
            }
            self.with(|screen, ui| screen.type_in(text, ui));
        }
    }

    const START: DVec3 = DVec3::new(20.0, 35.0, 0.0);

    #[test]
    fn a_position_is_typed_and_takes_effect_once_when_it_is_finished() {
        for (number, expected) in [
            (0, DVec3::new(-12.5, 35.0, 0.0)),
            (1, DVec3::new(20.0, -12.5, 0.0)),
            (2, DVec3::new(20.0, 35.0, -12.5)),
        ] {
            let mut rig = Rig::new(START);
            rig.type_at(number, "-12.5");
            assert_eq!(rig.moves, [], "not until it is finished");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.position, expected);
            assert_eq!(rig.moves.len(), 1);
        }
    }

    #[test]
    fn what_was_typed_for_one_body_never_moves_the_next_one_clicked() {
        for (number, together) in [(5, false), (5, true), (2, false), (2, true)] {
            let mut rig = Rig::new(START);
            rig.type_at(number, "15");
            let at = pos2(200.0, 200.0);
            let events = [button(at, true), button(at, false)];
            rig.next_body = Some(BodyId(2));
            if together {
                rig.with(|screen, ui| screen.frame(events.to_vec(), ui));
            } else {
                rig.next_body = None;
                rig.with(|screen, ui| screen.frame(vec![events[0].clone()], ui));
                rig.next_body = Some(BodyId(2));
                rig.with(|screen, ui| screen.frame(vec![events[1].clone()], ui));
            }
            rig.settle();
            assert_eq!(rig.body, BodyId(2));
            assert_eq!(rig.moved, [BodyId(1)], "{number} {together}");
            assert_eq!(rig.moves, [DVec3::Z * 15.0]);
        }
    }

    #[test]
    fn a_distance_to_move_by_is_added_and_then_goes_back_to_nothing() {
        let mut rig = Rig::new(START);
        for turn in 1..=2 {
            rig.type_at(5, "15");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.moves.len(), turn);
            assert_eq!(rig.position, START + DVec3::Z * 15.0 * turn as f64);
            assert!(!rig.screen.shows("15") || turn == 1, "only as the height");
        }
    }

    #[test]
    fn escape_and_retyping_the_same_number_move_nothing() {
        let mut rig = Rig::new(START);
        rig.type_at(0, "77");
        rig.press(Key::Escape);
        rig.settle();
        assert_eq!(rig.moves, []);
        let mut rig = Rig::new(START);
        rig.type_at(0, "20");
        rig.press(Key::Enter);
        assert_eq!(rig.moves, []);
    }

    #[test]
    fn looking_at_a_place_never_moves_it() {
        for unit in LengthUnit::ALL {
            let mut rig = Rig::new(DVec3::new(1.0 / 3.0, -25.4, 77_777.777_7));
            rig.unit = unit;
            rig.settle();
            for _ in 0..8 {
                rig.press(Key::Tab);
                rig.settle();
            }
            assert_eq!(rig.moves, [], "{unit:?}");
        }
    }

    #[test]
    fn places_below_nothing_can_be_typed_in_every_unit() {
        for unit in LengthUnit::ALL {
            let mut rig = Rig::new(START);
            rig.unit = unit;
            rig.settle();
            rig.type_at(2, "-3");
            rig.press(Key::Enter);
            let expected = -3.0 * unit.millimetres();
            assert!((rig.position.z - expected).abs() < 1e-9, "{unit:?}");
        }
    }

    #[test]
    fn the_strip_follows_a_drag_and_fits_the_smallest_window() {
        for size in [vec2(640.0, 400.0), vec2(1280.0, 800.0)] {
            let mut rig = Rig::with_window(DVec3::new(-120.125, 35.0, 15.0), size);
            rig.dragged_by = DVec3::new(0.0, -7.0, 0.0);
            rig.failure = Some("That is too far away.");
            rig.settle();
            for words in [
                "Position",
                "Move by",
                "X",
                "Y",
                "Height",
                "-120.125",
                "35",
                "15",
                "-7",
                "That is too far away.",
            ] {
                assert!(rig.screen.shows(words), "{words}");
            }
            let [bar, strip] = rig.places;
            assert!(strip.width() < 440.0, "{strip}");
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            assert!(window.contains_rect(strip) && window.contains_rect(bar));
            assert!((bar.top() - strip.bottom() - PANEL_GAP).abs() < 1.0);
            let (text, around) = rig.screen.box_around("35");
            assert!(around.height() < 30.0, "no box of its own: {around}");
            assert!((text.center().y - around.center().y).abs() < 1.5);
        }
    }
}
