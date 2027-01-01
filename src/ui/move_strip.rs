//! The strip above the toolbar that says where a body being moved is, how big one being resized is,
//! or how far one is being turned, and changes that.

use std::mem;

use egui::{
    Align, Button, Color32, Grid, Id, Layout, Rect, Response, RichText, Ui, UiBuilder, Vec2,
};
use glam::DVec3;

use super::angle_marks::LIT_COLOR;
use super::edge_strip::{self, Blends};
use super::strip::{self, Numbers};
use super::{length_box, mitre_strip, to_color};
use crate::mover::REACH;
use crate::selection::Edit;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::Change;
use crate::viewport::landmarks::Kind;
use crate::viewport::sizes::Listed;
use crate::viewport::wedge::{Steepness, Wedge};

const ROW_GAP: f32 = 6.0;
/// Wide enough for the longest name, so that the boxes line up whatever is selected.
const NAME_WIDTH: f32 = 58.0;

pub fn strip_id() -> Id {
    Id::unique("move strip")
}

/// Where a body is and how big, and how much of that came about while it is being dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Place {
    pub position: DVec3,
    /// What that is the place of, if the body is moved by a point that was chosen.
    pub point: Option<Kind>,
    pub by: DVec3,
    pub sizes: [Option<Listed>; 3],
    /// The triangle that it is, if its slope has an angle to set.
    pub wedge: Option<Wedge>,
    pub scale: f64,
    pub turning: Turning,
    /// What the saw is set to for the end being mitred, in degrees.
    pub cut: f64,
    /// The edges being rounded or bevelled.
    pub blends: Option<Blends>,
}

/// What a body is being turned about, and how far.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Turning {
    pub pivot: DVec3,
    /// Whether that is still the middle of the body.
    pub is_middle: bool,
    pub axis: Axis,
    pub degrees: f64,
}

/// What was typed or clicked.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Entry {
    Change(Change),
    /// So many degrees about an axis.
    Turn(Axis, f64),
    /// Where to turn it about, unless that is the middle.
    Pivot(Option<DVec3>),
    Mitre(mitre_strip::Entered),
    Blend(edge_strip::Entered),
    /// A new angle for the slope of a triangle.
    Slope(Steepness),
    /// Enter was pressed with nothing new typed, to be done with moving, resizing or turning it.
    Done,
}

/// Draws the strip above `toolbar` with only the numbers that `edit` is about, and returns the space
/// it takes up and what was entered. `failure` says why the last change was not possible.
/// `enter_sizes` starts typing a new size, and is cleared once that has happened.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    edit: Edit,
    place: Place,
    unit: LengthUnit,
    failure: Option<&str>,
    enter_sizes: &mut bool,
) -> (Rect, Option<Entry>) {
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let rows = Grid::new("places")
            .spacing([strip::NAME_GAP, ROW_GAP])
            .min_col_width(0.0);
        let rows = rows.show(ui, |ui| match edit {
            Edit::Move => {
                let title = place.point.map_or("Position", Kind::name);
                let to = distances(ui, numbers, title, place.position, unit);
                ui.end_row();
                let by = to + distances(ui, numbers, "Move by", place.by, unit);
                (by != DVec3::ZERO).then_some(Entry::Change(Change::Move(by)))
            }
            Edit::Size => {
                let resized = sizes(ui, numbers, place.sizes, unit, enter_sizes);
                let name = ui.label("Scale");
                if takes_typing(ui, enter_sizes) {
                    type_in_next(ui);
                }
                let (number, factor) = length_box::percentage(ui, place.scale);
                numbers.push(&number.labelled_by(name.id));
                let resized = resized.or(factor.map(Change::Scale)).map(Entry::Change);
                // Last, so that the boxes above are the same ones with it or without.
                ui.end_row();
                let sloped = place
                    .wedge
                    .and_then(|wedge| slope(ui, numbers, &wedge, unit));
                resized.or(sloped.map(Entry::Slope))
            }
            Edit::Rotate => {
                let turned = angles(ui, numbers, place.turning);
                ui.end_row();
                let Turning {
                    pivot, is_middle, ..
                } = place.turning;
                let by = distances(ui, numbers, "Pivot", pivot, unit);
                let to_middle = ui.add_enabled(!is_middle, Button::new("Centre"));
                let to_middle = to_middle.on_hover_text("Put the pivot back in the middle");
                if to_middle.clicked() {
                    return Some(Entry::Pivot(None));
                }
                turned.or((by != DVec3::ZERO).then_some(Entry::Pivot(Some(pivot + by))))
            }
            Edit::Mitre => {
                let takes_typing = |ui: &Ui| takes_typing(ui, enter_sizes);
                mitre_strip::show(ui, numbers, place.cut, takes_typing).map(Entry::Mitre)
            }
            Edit::Blend => {
                let takes_typing = |ui: &Ui| takes_typing(ui, enter_sizes);
                let entered = edge_strip::show(ui, numbers, place.blends?, unit, takes_typing);
                entered.map(Entry::Blend)
            }
            // That has a strip of its own.
            Edit::Hollow | Edit::Cut | Edit::Hole | Edit::Repeat | Edit::Mirror => None,
        });
        // The others have a button for that, which sees to Enter as well.
        let is_plain = matches!(edit, Edit::Move | Edit::Size | Edit::Rotate);
        let is_done = is_plain && numbers.are_entered(ui);
        rows.inner.or(is_done.then_some(Entry::Done))
    })
}

/// Draws the strip above `toolbar` with only the reason why the last change was not possible, and
/// returns the space it takes up.
pub fn show_failure(ctx: &egui::Context, toolbar: Rect, reason: &str) -> Rect {
    strip::show(ctx, strip_id(), toolbar, Some(reason), |_, _| ()).0
}

/// Shows a length along each axis, and returns how much was added to each by typing.
fn distances(
    ui: &mut Ui,
    numbers: &mut Numbers,
    title: &str,
    shown: DVec3,
    unit: LengthUnit,
) -> DVec3 {
    ui.label(title);
    let mut added = DVec3::ZERO;
    for axis in Axis::ALL {
        let name = match axis {
            Axis::X | Axis::Y => axis.name(),
            Axis::Z => "Height",
        };
        let name = name_of(ui, name, axis);
        let shown = shown[axis as usize];
        let (number, entered) = length_box::finished(ui, shown, REACH, unit);
        numbers.push(&number.labelled_by(name.id));
        added[axis as usize] = entered.map_or(0.0, |entered| entered - shown);
    }
    added
}

/// Shows how far a body has been turned about each axis, and returns a new angle that was typed.
fn angles(ui: &mut Ui, numbers: &mut Numbers, turning: Turning) -> Option<Entry> {
    ui.label("Turn by");
    let mut turned = None;
    for axis in Axis::ALL {
        let name = name_of(ui, axis.name(), axis);
        let is_turning = axis == turning.axis;
        let shown = if is_turning { turning.degrees } else { 0.0 };
        let (number, entered) = length_box::degrees(ui, shown);
        numbers.push(&number.labelled_by(name.id));
        turned = turned.or(entered.map(|degrees| Entry::Turn(axis, degrees)));
    }
    turned
}

/// Shows every size, and returns a new one that was typed. With `enter`, typing starts in the first
/// that can be changed, if there is one.
fn sizes(
    ui: &mut Ui,
    numbers: &mut Numbers,
    sizes: [Option<Listed>; 3],
    unit: LengthUnit,
    enter: &mut bool,
) -> Option<Change> {
    ui.label("Size");
    let mut change = None;
    for (axis, listed) in Axis::ALL.into_iter().zip(sizes) {
        let Some(listed) = listed else {
            // Nothing under this axis, but the next ones stay in line.
            name_of(ui, "", axis);
            ui.label("");
            continue;
        };
        let name = name_of(ui, listed.size.name(axis), axis);
        let starts = listed.can_change && takes_typing(ui, enter);
        let (number, entered) = size_box(ui, name.id, (axis, listed), unit, starts);
        if listed.can_change {
            numbers.push(&number);
        }
        change = change.or(entered);
    }
    change
}

/// A size to type over, or else with the reason why it cannot be changed, and what was typed. It
/// goes by the name in the label `name`, and `starts` to be typed in at once.
pub(super) fn size_box(
    ui: &mut Ui,
    name: Id,
    (called, listed): (Axis, Listed),
    unit: LengthUnit,
    starts: bool,
) -> (Response, Option<Change>) {
    let Listed {
        size,
        length,
        can_change,
        ..
    } = listed;
    let number = ui.add_enabled_ui(can_change, |ui| {
        if starts {
            type_in_next(ui);
        }
        length_box::finished(ui, length, REACH, unit)
    });
    let (number, entered) = number.inner;
    let number = number.labelled_by(name).on_disabled_hover_text(
        "With round parts, only a flat side that goes straight out can be moved. Scale still works.",
    );
    let entered = entered.map(|length| Change::Resize {
        size,
        called,
        length,
    });
    (number, entered)
}

/// Shows how steep the slope of a triangle is, and returns what was typed.
fn slope(ui: &mut Ui, numbers: &mut Numbers, wedge: &Wedge, unit: LengthUnit) -> Option<Steepness> {
    ui.label("Slope");
    let name = colored_name(ui, "Angle", LIT_COLOR);
    let (number, angle) = length_box::corner(ui, wedge.degrees());
    let bottom = unit.describe(wedge.bottom());
    let number = number.labelled_by(name.id).on_hover_text(format!(
        "The corner lit up on the object, between the {bottom} side and the slope. That side keeps its length."
    ));
    numbers.push(&number);
    let name = colored_name(ui, "Cut", ui.visuals().text_color());
    let (number, cut) = length_box::corner(ui, wedge.cut());
    let number = number.labelled_by(name.id);
    let number = number.on_hover_text("What to set the saw to. 0° is a square cut.");
    numbers.push(&number);
    angle.map(Steepness::Angle).or(cut.map(Steepness::Cut))
}

/// Whether to start typing now, which has to wait for a new strip to have been laid out.
pub(super) fn takes_typing(ui: &Ui, enter: &mut bool) -> bool {
    ui.is_visible() && mem::take(enter)
}

/// Starts typing in the number that is about to be drawn, over what it says.
pub(super) fn type_in_next(ui: &Ui) {
    let number = ui.next_auto_id();
    ui.memory_mut(|memory| memory.request_focus(number));
}

/// The name of a number, in the colour of its axis and up against its box.
pub(super) fn name_of(ui: &mut Ui, name: &str, axis: Axis) -> Response {
    colored_name(ui, name, to_color(axis.color()))
}

/// The name of a number up against its box.
fn colored_name(ui: &mut Ui, name: &str, color: Color32) -> Response {
    let space = Vec2::new(NAME_WIDTH, ui.spacing().interact_size.y);
    let name = RichText::new(name).color(color);
    let (_, space) = ui.allocate_space(space);
    let beside_box = Layout::right_to_left(Align::Center);
    let space = UiBuilder::new().max_rect(space).layout(beside_box);
    ui.new_child(space).label(name)
}

#[cfg(test)]
mod tests {
    use egui::{Area, DragValue, Key, Vec2, pos2, vec2};
    use glam::Vec3;

    use super::*;
    use crate::kernel::protocol::{BodyId, Past};
    use crate::ui::test_support::Screen;
    use crate::ui::test_support::button;
    use crate::ui::toolbar::{self, Tools};
    use crate::ui::{PANEL_GAP, SMALLEST_WINDOW};
    use crate::viewport::axes::WorkPlane;
    use crate::viewport::blends::Blend;
    use crate::viewport::changes::{End, Size};
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::mesh::Mesh;
    use crate::viewport::sizes::Sizes;
    use crate::viewport::test_scene::profiled;

    struct Rig {
        screen: Screen,
        edit: Edit,
        body: BodyId,
        /// What to show once a click has been dealt with.
        next_body: Option<BodyId>,
        next_sizes: Option<Sizes>,
        position: DVec3,
        point: Option<Kind>,
        sizes: Sizes,
        scale: f64,
        enter_sizes: bool,
        /// Every new size and scale asked for.
        resized: Vec<Change>,
        /// Every angle asked for for a slope, and for which body.
        slopes: Vec<(BodyId, Steepness)>,
        /// Every move asked for.
        moves: Vec<DVec3>,
        /// The body that each was for.
        moved: Vec<BodyId>,
        dragged_by: DVec3,
        turning: Turning,
        cut: f64,
        blends: Blends,
        /// How many times it was said to keep one of those.
        kept: usize,
        /// How many times it was said to be done with moving, resizing or turning.
        done: usize,
        /// Every angle and pivot asked for.
        turns: Vec<Entry>,
        unit: LengthUnit,
        failure: Option<&'static str>,
        places: [Rect; 2],
        /// A number to type that is not on the strip, and comes before it.
        elsewhere: Option<f64>,
    }

    impl Rig {
        fn new(position: DVec3) -> Self {
            Self::with_window(position, vec2(1280.0, 800.0))
        }

        fn with_window(position: DVec3, size: Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                edit: Edit::Move,
                body: BodyId(1),
                next_body: None,
                next_sizes: None,
                position,
                point: None,
                sizes: Sizes::of_box([DVec3::ZERO, DVec3::new(30.0, 25.0, 17.0)]),
                scale: 1.0,
                enter_sizes: false,
                resized: Vec::new(),
                slopes: Vec::new(),
                moves: Vec::new(),
                moved: Vec::new(),
                dragged_by: DVec3::ZERO,
                turning: Turning {
                    pivot: PIVOT,
                    is_middle: true,
                    axis: Axis::X,
                    degrees: 0.0,
                },
                cut: 45.0,
                blends: Blends {
                    blend: Blend::Round,
                    size: 8.0,
                    count: 2,
                    most: 19.9,
                },
                kept: 0,
                done: 0,
                turns: Vec::new(),
                unit: LengthUnit::Millimetre,
                failure: None,
                places: [Rect::ZERO; 2],
                elsewhere: None,
            };
            rig.settle();
            rig
        }

        fn resizing() -> Self {
            let mut rig = Self::new(START);
            rig.change_to(Edit::Size);
            rig
        }

        fn change_to(&mut self, edit: Edit) {
            self.edit = edit;
            self.settle();
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                if let Some(number) = &mut self.elsewhere {
                    let beside = Area::new(Id::unique("elsewhere")).fixed_pos(pos2(300.0, 300.0));
                    beside.show(ctx, |ui| ui.add(DragValue::new(number)));
                }
                let (mut tools, past) = (Tools::default(), Past::default());
                let bar = toolbar::show(ctx, &mut tools, &past, WorkPlane::XY, self.unit).rect;
                let place = Place {
                    position: self.position,
                    point: self.point,
                    by: self.dragged_by,
                    sizes: self.sizes.listed(),
                    wedge: self.sizes.wedge,
                    scale: self.scale,
                    turning: self.turning,
                    cut: self.cut,
                    blends: Some(self.blends),
                };
                let enter = &mut self.enter_sizes;
                let (strip, change) =
                    show(ctx, bar, self.edit, place, self.unit, self.failure, enter);
                match change {
                    Some(Entry::Change(Change::Move(by))) => {
                        self.moved.push(self.body);
                        self.moves.push(by);
                        self.position += by;
                    }
                    Some(Entry::Mitre(entered)) => {
                        self.cut = entered.cut.unwrap_or(self.cut);
                        self.kept += usize::from(entered.is_done);
                    }
                    Some(Entry::Blend(entered)) => {
                        self.blends.blend = entered.blend.unwrap_or(self.blends.blend);
                        self.blends.size = entered.size.unwrap_or(self.blends.size);
                        self.kept += usize::from(entered.is_done);
                    }
                    Some(Entry::Slope(to)) => self.slopes.push((self.body, to)),
                    Some(Entry::Done) => self.done += 1,
                    Some(turn @ (Entry::Turn(..) | Entry::Pivot(_))) => self.turns.push(turn),
                    Some(Entry::Change(change)) => {
                        self.resized.push(change);
                        let after = change.own_box(self.sizes.own, DVec3::ZERO);
                        self.sizes = Sizes::of_box(after.bounds());
                    }
                    None => {}
                }
                self.places = [bar, strip];
                self.body = self.next_body.take().unwrap_or(self.body);
                if let Some(sizes) = self.next_sizes.take() {
                    self.sizes = sizes;
                }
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
    const PIVOT: DVec3 = DVec3::new(12.0, 34.0, 56.0);

    fn turning() -> Rig {
        let mut rig = Rig::new(START);
        rig.change_to(Edit::Rotate);
        rig
    }

    #[test]
    fn the_strip_says_where_the_point_is_that_the_body_is_moved_by() {
        let mut rig = Rig::new(START);
        assert!(rig.screen.shows("Position") && !rig.screen.shows("Corner"));
        rig.point = Some(Kind::Corner);
        rig.settle();
        assert!(rig.screen.shows("Corner") && !rig.screen.shows("Position"));
        rig.type_at(0, "50");
        rig.press(Key::Enter);
        rig.settle();
        assert_eq!(rig.moves, [DVec3::X * (50.0 - START.x)]);
    }

    #[test]
    fn an_angle_or_pivot_is_typed_and_takes_effect_once() {
        for (number, text, expected) in [
            (0, "22.5", Entry::Turn(Axis::X, 22.5)),
            (1, "-45", Entry::Turn(Axis::Y, -45.0)),
            (2, "90", Entry::Turn(Axis::Z, 90.0)),
            (3, "-300", Entry::Pivot(Some(PIVOT.with_x(-300.0)))),
            (5, "0", Entry::Pivot(Some(PIVOT.with_z(0.0)))),
        ] {
            let mut rig = turning();
            rig.type_at(number, text);
            assert_eq!(rig.turns, [], "not until it is finished");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.turns, [expected]);
            assert_eq!((&rig.moves[..], &rig.resized[..]), (&[][..], &[][..]));
        }
    }

    #[test]
    fn the_angle_follows_a_drag() {
        let mut rig = turning();
        for words in ["Turn by", "Pivot", "0", "°", "12"] {
            assert!(rig.screen.shows(words), "{words} in {:?}", rig.screen.words);
        }
        rig.turning.axis = Axis::Z;
        rig.turning.degrees = -37.5;
        rig.settle();
        let [z, angle] = ["Z", "-37.5"].map(|words| rig.screen.space_of(words, 0));
        assert!((z.center().y - angle.center().y).abs() < 2.0 && z.right() < angle.left());
        assert_eq!(rig.turns, []);
    }

    #[test]
    fn one_click_puts_a_pivot_back_in_the_middle() {
        for (is_middle, expected) in [(false, &[Entry::Pivot(None)][..]), (true, &[])] {
            let mut rig = turning();
            rig.turning.is_middle = is_middle;
            rig.settle();
            rig.with(|screen, ui| screen.click("Centre", 0, ui));
            assert_eq!(rig.turns, expected);
        }
    }

    const PLAIN: [Edit; 3] = [Edit::Move, Edit::Size, Edit::Rotate];

    #[test]
    fn enter_with_nothing_typed_is_done_with_the_edit() {
        for edit in PLAIN {
            for is_in_box in [false, true] {
                let mut rig = Rig::new(START);
                rig.enter_sizes = is_in_box && edit == Edit::Size;
                rig.change_to(edit);
                if is_in_box && edit != Edit::Size {
                    rig.press(Key::Tab);
                }
                assert_eq!(rig.done, 0);
                rig.press(Key::Enter);
                rig.settle();
                assert_eq!(rig.done, 1, "{edit:?} {is_in_box}");
                assert_eq!((&rig.moves[..], &rig.resized[..]), (&[][..], &[][..]));
                assert_eq!(rig.turns, []);
            }
        }
    }

    #[test]
    fn enter_enters_what_was_typed_first_and_is_done_the_next_time() {
        for edit in PLAIN {
            let mut rig = Rig::new(START);
            rig.change_to(edit);
            rig.type_at(0, "45");
            rig.press(Key::Enter);
            rig.settle();
            let entered = rig.moves.len() + rig.resized.len() + rig.turns.len();
            assert_eq!((entered, rig.done), (1, 0), "{edit:?}");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.done, 1, "{edit:?}");
        }
    }

    #[test]
    fn enter_for_a_box_somewhere_else_is_not_done_with_the_edit() {
        let mut rig = Rig::resizing();
        let mut elsewhere = 5.0;
        for is_typing in [true, false] {
            rig.elsewhere = Some(elsewhere);
            rig.settle();
            if is_typing {
                rig.with(|screen, ui| screen.click("5", 0, ui));
                rig.with(|screen, ui| screen.type_in("8", ui));
            }
            rig.press(Key::Enter);
            rig.settle();
            elsewhere = rig.elsewhere.expect("still there");
            assert_eq!((elsewhere, rig.done), (8.0, usize::from(!is_typing)));
        }
    }

    fn mitring() -> Rig {
        let mut rig = Rig::new(START);
        rig.enter_sizes = true;
        rig.change_to(Edit::Mitre);
        rig
    }

    #[test]
    fn the_cut_and_the_corner_go_together_as_they_are_typed() {
        let mut rig = mitring();
        for words in ["Mitre end", "Cut", "45", "Corner", "90", "Keep"] {
            assert!(rig.screen.shows(words), "{words} in {:?}", rig.screen.words);
        }
        // Typing goes to the first at once.
        rig.with(|screen, ui| screen.type_in("30", ui));
        rig.settle();
        assert_eq!((rig.cut, rig.kept), (30.0, 0));
        assert!(rig.screen.shows("120"), "{:?}", rig.screen.words);
        rig.press(Key::Tab);
        rig.with(|screen, ui| screen.type_in("135", ui));
        rig.settle();
        assert_eq!((rig.cut, rig.kept), (22.5, 0));
        assert!(rig.screen.shows("22.5"), "{:?}", rig.screen.words);
    }

    #[test]
    fn a_reason_that_comes_and_goes_does_not_interrupt_typing() {
        let mut rig = mitring();
        rig.press(Key::Tab);
        for (text, cut, failure) in [
            // On its own this is far too sharp a corner.
            ("1", 89.5, Some("The object is too short for that.")),
            ("2", 84.0, Some("The object is too short for that.")),
            ("0", 30.0, None),
        ] {
            rig.with(|screen, ui| screen.type_in(text, ui));
            assert_eq!(rig.cut, cut, "{text}");
            rig.failure = failure;
            rig.settle();
        }
        rig.press(Key::Enter);
        rig.settle();
        assert_eq!((rig.cut, rig.kept), (30.0, 1));
    }

    #[test]
    fn enter_or_the_button_keeps_a_mitre_once() {
        for is_typing in [true, false] {
            let mut rig = mitring();
            if is_typing {
                rig.with(|screen, ui| screen.type_in("30", ui));
            } else {
                rig.press(Key::Escape);
            }
            rig.press(Key::Enter);
            rig.settle();
            let expected = if is_typing { 30.0 } else { 45.0 };
            assert_eq!((rig.cut, rig.kept), (expected, 1), "{is_typing}");
        }
        let mut rig = mitring();
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        rig.settle();
        assert_eq!((rig.cut, rig.kept), (45.0, 1));
    }

    fn blending() -> Rig {
        let mut rig = Rig::new(START);
        rig.enter_sizes = true;
        rig.change_to(Edit::Blend);
        rig
    }

    #[test]
    fn edges_can_be_rounded_or_bevelled_by_a_size_typed_at_once() {
        let mut rig = blending();
        for words in ["Round", "Bevel", "8", "Keep", "2 edges, up to 19.9 mm"] {
            assert!(rig.screen.shows(words), "{words} in {:?}", rig.screen.words);
        }
        rig.with(|screen, ui| screen.type_in("4.5", ui));
        rig.settle();
        assert_eq!((rig.blends.size, rig.kept), (4.5, 0));
        rig.press(Key::Enter);
        rig.settle();
        assert_eq!((rig.blends.size, rig.kept), (4.5, 1));
        for (words, blend) in [("Bevel", Blend::Bevel), ("Round", Blend::Round)] {
            rig.with(|screen, ui| screen.click(words, 0, ui));
            rig.settle();
            assert_eq!((rig.blends.blend, rig.kept), (blend, 1));
        }
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert_eq!(rig.kept, 2);
    }

    #[test]
    fn without_any_edges_there_is_nothing_to_keep() {
        let mut rig = blending();
        rig.blends.count = 0;
        rig.settle();
        assert!(rig.screen.shows("Click an edge of the object"));
        rig.press(Key::Enter);
        rig.with(|screen, ui| screen.click("Keep", 0, ui));
        assert_eq!(rig.kept, 0);
        rig.blends.count = 1;
        rig.settle();
        assert!(rig.screen.shows("1 edge, up to 19.9 mm"));
    }

    #[test]
    fn escape_while_typing_does_not_keep_a_mitre() {
        let mut rig = mitring();
        rig.press(Key::Escape);
        rig.settle();
        assert_eq!((rig.cut, rig.kept), (45.0, 0));
    }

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
            for edit in [Edit::Move, Edit::Size, Edit::Rotate] {
                rig.change_to(edit);
                for _ in 0..12 {
                    rig.press(Key::Tab);
                    rig.settle();
                }
            }
            assert_eq!(rig.moves, [], "{unit:?}");
            assert_eq!(rig.resized, [], "{unit:?}");
            assert_eq!(rig.turns, [], "{unit:?}");
        }
    }

    /// A box given a new size of 45 mm.
    fn resized(axis: Axis) -> Change {
        Change::Resize {
            size: Size::Along(axis, End::Max),
            called: axis,
            length: 45.0,
        }
    }

    #[test]
    fn a_size_or_scale_is_typed_and_takes_effect_once() {
        for (number, expected) in [
            (0, resized(Axis::X)),
            (1, resized(Axis::Y)),
            (2, resized(Axis::Z)),
            (3, Change::Scale(0.45)),
        ] {
            let mut rig = Rig::resizing();
            rig.type_at(number, "45");
            assert_eq!(rig.resized, [], "not until it is finished");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.resized, [expected]);
            assert_eq!(rig.moves, []);
            assert!(rig.screen.shows("100"), "back to where it starts from");
        }
    }

    #[test]
    fn nothing_and_less_than_nothing_are_passed_on_to_be_turned_down() {
        for text in ["0", "-3"] {
            for number in [0, 3] {
                let mut rig = Rig::resizing();
                rig.type_at(number, text);
                rig.press(Key::Enter);
                let typed: f64 = text.parse().expect("a number");
                let asked = match rig.resized[..] {
                    [Change::Resize { length, .. }] => length,
                    [Change::Scale(factor)] => factor * 100.0,
                    _ => panic!("{:?}", rig.resized),
                };
                assert!((asked - typed).abs() < 1e-9, "{asked}");
            }
        }
    }

    #[test]
    fn every_name_is_in_line_with_its_box() {
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            let mut rig = Rig::with_window(DVec3::new(-120.5, 35.0, 15.0), size);
            let places = [("X", "-120.5"), ("Y", "35"), ("Height", "15")];
            let sizes = [
                ("Width", "30"),
                ("Depth", "25"),
                ("Height", "17"),
                ("Scale", "100"),
            ];
            for (edit, title, numbers) in [
                (Edit::Move, "Position", &places[..]),
                (Edit::Size, "Size", &sizes),
            ] {
                rig.change_to(edit);
                let title = rig.screen.space_of(title, 0);
                for (name, number) in numbers {
                    let name = rig.screen.space_of(name, 0);
                    let (_, number) = rig.screen.box_around(number);
                    let gap = number.left() - name.right();
                    assert!((2.0..12.0).contains(&gap), "{gap} at {name}");
                    for beside in [name, title] {
                        assert!((beside.center().y - number.center().y).abs() < 2.0);
                    }
                }
            }
        }
    }

    #[test]
    fn moving_shows_no_sizes_and_resizing_shows_no_places() {
        let mut rig = Rig::new(START);
        let places = ["Position", "Move by", "X", "Y"];
        let sizes = ["Size", "Width", "Depth", "Scale"];
        for (edit, there, elsewhere) in [(Edit::Move, places, sizes), (Edit::Size, sizes, places)] {
            rig.change_to(edit);
            assert!(there.iter().all(|words| rig.screen.shows(words)));
            assert!(!elsewhere.iter().any(|words| rig.screen.shows(words)));
        }
    }

    #[test]
    fn typing_the_same_size_again_changes_nothing() {
        for (number, text) in [(0, "30"), (3, "100")] {
            let mut rig = Rig::resizing();
            rig.type_at(number, text);
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.resized, []);
        }
    }

    fn sizes_of(mesh: &Mesh) -> Sizes {
        Sizes::of(mesh, &FloorContact::of(mesh).expect("not empty"))
    }

    #[test]
    fn a_cylinder_has_a_diameter_and_no_empty_box() {
        let mut rig = Rig::resizing();
        let rod = Mesh::rod([DVec3::ZERO, DVec3::Z * 25.0], 4.0, Vec3::ONE);
        rig.sizes = sizes_of(&rod);
        rig.settle();
        assert!(rig.screen.shows("Diameter") && !rig.screen.shows("Width"));
        rig.type_at(1, "45");
        rig.press(Key::Enter);
        assert_eq!(rig.resized, [resized(Axis::Z)]);
    }

    /// One with sizes that nothing else has.
    fn ramp() -> Mesh {
        profiled([[0.0, 0.0], [40.0, 0.0], [40.0, 33.0]], [0.0, 21.0])
    }

    #[test]
    fn a_size_with_a_slope_can_be_typed() {
        let mut rig = Rig::resizing();
        rig.sizes = sizes_of(&ramp());
        rig.settle();
        rig.type_at(2, "45");
        rig.press(Key::Enter);
        let higher = Change::Resize {
            size: Size::Stretched(Axis::Z, End::Max),
            called: Axis::Z,
            length: 45.0,
        };
        assert_eq!(rig.resized, [higher]);
    }

    fn resizing_a_ramp() -> Rig {
        let mut rig = Rig::resizing();
        rig.sizes = sizes_of(&ramp());
        rig.settle();
        rig
    }

    #[test]
    fn a_triangle_has_its_angle_and_cut_to_type() {
        for (number, typed, expected) in [
            (4, "45", Steepness::Angle(45.0)),
            (5, "30", Steepness::Cut(30.0)),
            // Whether that makes sense is not for the box to say, which would only change it.
            (5, "50", Steepness::Cut(50.0)),
            (4, "-5", Steepness::Angle(-5.0)),
        ] {
            let mut rig = resizing_a_ramp();
            // One decimal fewer than an angle that is typed.
            for words in ["Angle", "39.52", "Cut", "°"] {
                assert!(rig.screen.shows(words), "{words} in {:?}", rig.screen.words);
            }
            rig.type_at(number, typed);
            assert_eq!(rig.slopes, [], "not until it is finished");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.slopes, [(BodyId(1), expected)]);
            assert_eq!(rig.resized, []);
        }
    }

    #[test]
    fn every_other_box_still_works_beside_an_angle() {
        for (number, text, expected) in
            [(0, "45", resized(Axis::X)), (3, "150", Change::Scale(1.5))]
        {
            let mut rig = resizing_a_ramp();
            rig.type_at(number, text);
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.resized, [expected], "{:?}", rig.slopes);
        }
    }

    #[test]
    fn typing_the_same_angle_again_changes_nothing() {
        for number in [4, 5] {
            let mut rig = resizing_a_ramp();
            rig.type_at(number, "39.52");
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.slopes, []);
        }
    }

    #[test]
    fn only_a_triangle_being_resized_has_an_angle_to_type() {
        let mut rig = resizing_a_ramp();
        rig.change_to(Edit::Move);
        assert!(!rig.screen.shows("Angle"));
        let rig = Rig::resizing();
        assert!(!rig.screen.shows("Angle") && !rig.screen.shows("Cut"));
    }

    #[test]
    fn what_was_typed_for_a_triangle_never_goes_to_the_next_body_nor_the_other_way() {
        let block = || Sizes::of_box([DVec3::ZERO, DVec3::new(30.0, 25.0, 17.0)]);
        let at = pos2(200.0, 200.0);
        let click = [button(at, true), button(at, false)];
        let mut rig = resizing_a_ramp();
        rig.type_at(4, "50");
        (rig.next_body, rig.next_sizes) = (Some(BodyId(2)), Some(block()));
        rig.with(|screen, ui| screen.frame(click.to_vec(), ui));
        rig.settle();
        assert_eq!(rig.slopes, [(BodyId(1), Steepness::Angle(50.0))]);
        assert_eq!((rig.body, &rig.resized[..]), (BodyId(2), &[][..]));

        let mut rig = Rig::resizing();
        rig.type_at(3, "150");
        (rig.next_body, rig.next_sizes) = (Some(BodyId(2)), Some(sizes_of(&ramp())));
        rig.with(|screen, ui| screen.frame(click.to_vec(), ui));
        rig.settle();
        assert_eq!(rig.resized, [Change::Scale(1.5)]);
        assert_eq!((rig.body, &rig.slopes[..]), (BodyId(2), &[][..]));
    }

    #[test]
    fn a_size_with_a_slope_and_a_round_part_cannot_be_typed() {
        let mut rig = Rig::resizing();
        let mut body = ramp();
        // The side at the lower end of X is lit as if it bulged.
        let bulging = body
            .vertices
            .iter_mut()
            .find(|vertex| vertex.position.x == 0.0);
        bulging.expect("a corner there").normal = Vec3::new(0.0, -0.8, 0.6);
        rig.sizes = sizes_of(&body);
        rig.settle();
        assert!(rig.screen.shows("40") && rig.screen.shows("33"));
        let at = rig.screen.find("40", 0);
        rig.with(|screen, ui| screen.hover(at, ui));
        let reason = "With round parts, only a flat side that goes straight out can be moved. Scale still works.";
        assert!(rig.screen.shows(reason));
        // Tab goes straight on to the scale.
        rig.type_at(1, "45");
        rig.press(Key::Enter);
        assert_eq!(rig.resized, [Change::Scale(0.45)]);
        assert!(!rig.screen.shows("Angle"), "as the height cannot change");
    }

    #[test]
    fn choosing_to_change_the_size_starts_typing_the_first_one() {
        for is_new in [false, true] {
            let mut rig = Rig::resizing();
            if is_new {
                // The strip has not been there before.
                rig.screen = Screen::new(rig.screen.size);
            }
            rig.enter_sizes = true;
            rig.settle();
            rig.with(|screen, ui| screen.type_in("45", ui));
            rig.press(Key::Enter);
            rig.settle();
            assert_eq!(rig.resized, [resized(Axis::X)]);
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
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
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
            assert!(strip.width() < 600.0, "{strip}");
            let window = Rect::from_min_size(pos2(0.0, 0.0), size);
            assert!(window.contains_rect(strip) && window.contains_rect(bar));
            assert!((bar.top() - strip.bottom() - PANEL_GAP).abs() < 1.0);
            let (text, around) = rig.screen.box_around("35");
            assert!(around.height() < 30.0, "no box of its own: {around}");
            assert!((text.center().y - around.center().y).abs() < 1.5);
        }
    }
}
