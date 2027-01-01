//! The end of a list of lengths, where one that is not listed can be typed or dragged.

use std::cell::Cell;
use std::ops::RangeInclusive;

use egui::{CursorIcon, DragValue, Response, Stroke, Ui, Vec2};

use crate::units::{self, LengthUnit};

/// How much of its own length a number changes by for each point dragged.
const DRAG_RATE: f64 = 0.01;
/// Around the words of each row.
const ROW_PADDING: Vec2 = Vec2::new(8.0, 3.0);

/// More times as big than anything can be made.
const MOST_TIMES: f64 = 1e9;
/// More than anybody would type to turn something, though any more turns than one make no sense.
const MOST_DEGREES: f64 = 36_000.0;

/// What was entered in the box.
#[derive(Clone, Copy, Debug)]
pub struct Entered {
    /// In millimetres, unless it is something other than a length.
    pub length: f64,
    /// The number shown is rounded, so seeing it again does not mean a new length.
    pub is_new: bool,
}

/// Gives every row of a list room around its words.
pub fn pad_rows(ui: &mut Ui) {
    ui.spacing_mut().button_padding = ROW_PADDING;
}

/// A number to type or drag, that takes effect as it is typed. Returns a new length in millimetres.
pub fn live(
    ui: &mut Ui,
    shown: f64,
    limits: (f64, f64),
    unit: LengthUnit,
) -> (Response, Option<f64>) {
    let range = limits.0.min(0.0)..=limits.1;
    let (number, entered) = number(ui, shown, range, &In(unit), Edit::Live);
    // Typing 0.5 starts with 0, which is no length at all.
    let is_usable = |entered: &Entered| entered.is_new && entered.length >= limits.0;
    (
        number,
        entered.filter(is_usable).map(|entered| entered.length),
    )
}

/// The same for a length of at least `least`. Anything less is only returned once it is finished, as
/// more may still be to come.
pub fn live_from(
    ui: &mut Ui,
    shown: f64,
    (least, most): (f64, f64),
    unit: LengthUnit,
) -> (Response, Option<f64>) {
    let (number, entered) = number(ui, shown, 0.0..=most, &In(unit), Edit::Live);
    let entered = entered.filter(|entered| entered.is_new);
    let entered = entered.map(|entered| entered.length);
    if number.lost_focus() {
        // The number box only reads its text again on the next frame, when Enter has been and gone.
        let waiting = ui.data_mut(|data| data.remove_temp(number.id));
        return (number, entered.or(waiting));
    }
    let is_enough = |length: &f64| number.dragged() || *length >= least;
    if let Some(length) = entered {
        ui.data_mut(|data| {
            if is_enough(&length) {
                data.remove::<f64>(number.id);
            } else {
                data.insert_temp(number.id, length);
            }
        });
    }
    let entered = entered.filter(is_enough);
    (number, entered)
}

/// A number to type, up to `reach` either way, that takes effect once it is finished. Returns the
/// new length in millimetres.
pub fn finished(ui: &mut Ui, shown: f64, reach: f64, unit: LengthUnit) -> (Response, Option<f64>) {
    typed(ui, shown, -reach..=reach, &In(unit))
}

/// How many times as big to make something, typed as a percentage. It always starts from 100%, and
/// takes effect once it is finished.
pub fn percentage(ui: &mut Ui, shown: f64) -> (Response, Option<f64>) {
    typed(ui, shown, -MOST_TIMES..=MOST_TIMES, &Percentage)
}

/// How far to turn something, in degrees. It takes effect once it is finished.
pub fn degrees(ui: &mut Ui, shown: f64) -> (Response, Option<f64>) {
    typed(ui, shown, -MOST_DEGREES..=MOST_DEGREES, &Degrees)
}

/// How wide a corner of a body is, in degrees, as exactly as its label says. It takes effect once it
/// is finished.
pub fn corner(ui: &mut Ui, shown: f64) -> (Response, Option<f64>) {
    typed(ui, shown, -MOST_DEGREES..=MOST_DEGREES, &Corner)
}

/// What was typed over a number that goes with something else for as long as nothing is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Typed {
    Number(f64),
    /// All of it was erased.
    Nothing,
}

/// How long something is that goes with the pointer until its length is typed.
pub fn following(
    ui: &mut Ui,
    shown: f64,
    limits: (f64, f64),
    unit: LengthUnit,
) -> (Response, Option<Typed>) {
    typed_over(ui, shown, limits, &In(unit))
}

/// How wide a corner is, in degrees, that goes with the pointer until that is typed.
pub fn following_corner(ui: &mut Ui, shown: f64) -> (Response, Option<Typed>) {
    typed_over(ui, shown, (0.0, 360.0), &Corner)
}

fn typed_over(
    ui: &mut Ui,
    shown: f64,
    limits: (f64, f64),
    kind: &impl Kind,
) -> (Response, Option<Typed>) {
    let range = limits.0.min(0.0)..=limits.1;
    let (number, entered, edited) = number_read(ui, shown, range, kind, Edit::Live);
    let usable = entered.filter(|entered| entered.length >= limits.0);
    let typed = match edited.filter(|_| number.has_focus()) {
        Some(true) => Some(Typed::Nothing),
        // Typing 0.5 starts with 0, which is no length at all, but no longer goes with anything.
        Some(false) => Some(Typed::Number(
            usable.map_or(shown, |entered| entered.length),
        )),
        None => {
            let new = usable.filter(|entered| entered.is_new);
            new.map(|entered| Typed::Number(entered.length))
        }
    };
    (number, typed)
}

/// The number that a text stands for, with spaces between its digits or a minus sign from a document.
fn read(text: &str) -> Option<f64> {
    let digits = text.chars().filter(|letter| !letter.is_whitespace());
    let plain = digits.map(|letter| if letter == '−' { '-' } else { letter });
    plain.collect::<String>().parse().ok()
}

/// A length that nobody has typed yet, with its `name` in its place. It takes effect once it is
/// finished, and is returned in millimetres.
pub fn unknown(ui: &mut Ui, name: &str, most: f64, unit: LengthUnit) -> (Response, Option<f64>) {
    let kind = Unknown {
        name,
        unit: In(unit),
    };
    typed(ui, 0.0, 0.0..=most, &kind)
}

/// How many there are of something, up to `most`. It takes effect once it is finished.
pub fn count(ui: &mut Ui, shown: u32, most: u32) -> (Response, Option<u32>) {
    let (number, typed) = typed(ui, shown.into(), 0.0..=most.into(), &Count);
    (number, typed.map(|count| count.round() as u32))
}

/// How many there are of something, from `fewest` up to `most`. It takes effect as it is typed.
pub fn live_count(ui: &mut Ui, shown: u32, (fewest, most): (u32, u32)) -> (Response, Option<u32>) {
    let range = 0.0..=most.into();
    let (number, entered) = number(ui, shown.into(), range, &Count, Edit::Live);
    let entered = entered.filter(|entered| entered.is_new);
    let entered = entered.map(|entered| entered.length.round() as u32);
    // What is typed first can be too few until there is no more to come.
    let entered = if number.lost_focus() {
        entered.map(|count| count.max(fewest))
    } else {
        entered.filter(|count| *count >= fewest)
    };
    (number, entered)
}

/// An angle in degrees that takes effect as it is typed.
pub fn live_degrees(ui: &mut Ui, shown: f64) -> (Response, Option<f64>) {
    let range = -MOST_DEGREES..=MOST_DEGREES;
    let (number, entered) = number(ui, shown, range, &Degrees, Edit::Live);
    let entered = entered.filter(|entered| entered.is_new);
    (number, entered.map(|entered| entered.length))
}

fn typed(
    ui: &mut Ui,
    shown: f64,
    range: RangeInclusive<f64>,
    kind: &impl Kind,
) -> (Response, Option<f64>) {
    let (number, entered) = number(ui, shown, range, kind, Edit::Typed);
    if number.hovered() {
        ui.set_cursor_icon(CursorIcon::Text);
    }
    let entered = entered.filter(|entered| entered.is_new);
    (number, entered.map(|entered| entered.length))
}

/// Shows a length, closes the list once it has been edited, and returns whatever was entered in its
/// place. Lengths are in millimetres.
pub fn show(ui: &mut Ui, shown: f64, most: f64, unit: LengthUnit) -> Option<Entered> {
    ui.horizontal(|ui| {
        ui.add_space(ROW_PADDING.x);
        let name = ui.label("Your own");
        outline_boxes(ui);
        // Until it is finished, 0.5 is still 0.
        let (number, entered) = number(ui, shown, 0.0..=most, &In(unit), Edit::Dragged);
        if number.labelled_by(name.id).lost_focus() {
            ui.close();
        }
        entered
    })
    .inner
}

/// Makes numbers look like boxes to fill in, where nothing else has an outline.
pub fn outline_boxes(ui: &mut Ui) {
    let widgets = &mut ui.visuals_mut().widgets;
    let outline = Stroke::new(1.0, widgets.inactive.fg_stroke.color.gamma_multiply(0.5));
    widgets.inactive.bg_stroke = outline;
}

/// How a number is changed, other than by typing a new one and pressing Enter.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Edit {
    /// Dragging changes it, and each letter typed takes effect at once.
    Live,
    /// Dragging changes it.
    Dragged,
    Typed,
}

/// What a number stands for, and how to write it.
trait Kind {
    /// What a 1 in the box stands for.
    fn one(&self) -> f64;
    /// The number as shown in the box.
    fn figure(&self, value: f64) -> String;
    fn suffix(&self) -> String;
}

/// A length in some unit.
struct In(LengthUnit);

impl Kind for In {
    fn one(&self) -> f64 {
        self.0.millimetres()
    }

    fn figure(&self, length: f64) -> String {
        self.0.figure(length)
    }

    fn suffix(&self) -> String {
        format!(" {}", self.0.symbol())
    }
}

struct Unknown<'a> {
    name: &'a str,
    unit: In,
}

impl Kind for Unknown<'_> {
    fn one(&self) -> f64 {
        self.unit.one()
    }

    fn figure(&self, length: f64) -> String {
        if length == 0.0 {
            self.name.to_owned()
        } else {
            self.unit.figure(length)
        }
    }

    fn suffix(&self) -> String {
        String::new()
    }
}

struct Count;

impl Kind for Count {
    fn one(&self) -> f64 {
        1.0
    }

    fn figure(&self, count: f64) -> String {
        format!("{count:.0}")
    }

    fn suffix(&self) -> String {
        String::new()
    }
}

struct Percentage;

impl Kind for Percentage {
    fn one(&self) -> f64 {
        0.01
    }

    fn figure(&self, factor: f64) -> String {
        units::percentage(factor)
    }

    fn suffix(&self) -> String {
        "%".into()
    }
}

struct Degrees;

impl Kind for Degrees {
    fn one(&self) -> f64 {
        1.0
    }

    fn figure(&self, angle: f64) -> String {
        units::degrees(angle)
    }

    fn suffix(&self) -> String {
        "°".into()
    }
}

struct Corner;

impl Kind for Corner {
    fn one(&self) -> f64 {
        1.0
    }

    fn figure(&self, angle: f64) -> String {
        units::corner_figure(angle)
    }

    fn suffix(&self) -> String {
        Degrees.suffix()
    }
}

fn number(
    ui: &mut Ui,
    shown: f64,
    range: RangeInclusive<f64>,
    kind: &impl Kind,
    edit: Edit,
) -> (Response, Option<Entered>) {
    let (number, entered, _) = number_read(ui, shown, range, kind, edit);
    (number, entered)
}

/// The same, and whether what the box says was read again, and if so whether that is nothing.
fn number_read(
    ui: &mut Ui,
    shown: f64,
    range: RangeInclusive<f64>,
    kind: &impl Kind,
    edit: Edit,
) -> (Response, Option<Entered>, Option<bool>) {
    let edited = Cell::new(None);
    let scale = kind.one();
    let drag_rate = if edit == Edit::Typed { 0.0 } else { DRAG_RATE };
    let mut entered = None;
    let number = DragValue::from_get_set(|number| {
        if let Some(length) = number.map(|number| number * scale) {
            let is_new = kind.figure(length) != kind.figure(shown);
            entered = Some(Entered { length, is_new });
        }
        // The number box enters its text again on the next frame if it is still given what this
        // says. A move is no longer shown by then, and must not be made twice.
        let entered = entered.filter(|_| edit == Edit::Typed);
        entered.map_or(shown, |entered| entered.length) / scale
    })
    .speed(shown.abs() / scale * drag_rate)
    .range(range.start() / scale..=range.end() / scale)
    .clamp_existing_to_range(false)
    .custom_formatter(|value, _| kind.figure(value * scale))
    .custom_parser(|text| {
        edited.set(Some(text.trim().is_empty()));
        read(text)
    })
    .suffix(kind.suffix())
    .update_while_editing(edit == Edit::Live);
    let response = ui.add(number);
    (response, entered, edited.get())
}
