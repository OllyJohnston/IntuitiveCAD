//! The strip above the toolbar while a hole is being moved or given another size.

use egui::{Button, Id, Rect, Response, RichText, Sense, Ui, Vec2};

use super::draw_strip::ends_of;
use super::join_marks::green;
use super::length_box;
use super::move_strip::{name_of, takes_typing, type_in_next};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use crate::digging::Number;
use crate::units::LengthUnit;
use crate::viewport::slot::Slot;

const DOT: f32 = 8.0;
/// About as much room as a number with its axis takes up, the title of some of them, and the buttons
/// with all that is around.
const NUMBER: f32 = 100.0;
const TITLE: f32 = 85.0;
const REST: f32 = 230.0;

fn strip_id() -> Id {
    Id::unique("hole strip")
}

/// A number, with the least and the most that it can be. All in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub number: Number,
    pub length: f64,
    pub limits: (f64, f64),
}

/// A hole as it is going to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// What it is in.
    pub body: String,
    /// What else changes with it, if anything does.
    pub also: Option<String>,
    pub is_round: bool,
    /// The slot that it is, if it is one.
    pub slot: Option<Slot>,
    pub is_through: bool,
    pub is_slanted: bool,
    pub values: Vec<Value>,
    pub refused: Option<String>,
    /// Whether it can be kept, as that reason may be about what was asked for before.
    pub can_keep: bool,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub typed: Option<(Number, f64)>,
    pub is_done: bool,
    pub is_cancelled: bool,
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered. `enter`
/// says to start with typing the first number.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> (Rect, Entered) {
    let failure = shown.refused.as_deref();
    let width = ctx.content_rect().width();
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let mut form = Form {
            shown,
            unit,
            enter,
            numbers,
            boxes: Vec::new(),
            entered: Entered::default(),
        };
        let is_distance = |value: &&Value| matches!(value.number, Number::Distance(_));
        let distances = shown.values.iter().filter(is_distance).count();
        let (distances, others) = shown.values.split_at(distances);
        ui.vertical(|ui| {
            ui.horizontal(|ui| tell(ui, shown));
            if let Some(slot) = shown.slot {
                ui.label(RichText::new(ends_of(slot, unit)).weak());
            }
            if room_for(&shown.values, shown.is_round) < width {
                ui.horizontal(|ui| {
                    form.show(ui, &shown.values);
                    form.finish(ui);
                });
            } else {
                ui.horizontal(|ui| form.show(ui, distances));
                ui.horizontal(|ui| {
                    form.show(ui, others);
                    form.finish(ui);
                });
            }
        });
        form.entered
    })
}

/// About how wide a row with all of these is.
fn room_for(values: &[Value], is_round: bool) -> f32 {
    let mut titles: Vec<_> = values
        .iter()
        .map(|value| title_of(value.number, is_round))
        .collect();
    let numbers = titles.len() as f32 * NUMBER;
    titles.dedup();
    numbers + titles.len() as f32 * TITLE + REST
}

fn tell(ui: &mut Ui, shown: &Shown) {
    ui.strong(format!("Hole in {}", shown.body));
    if shown.is_through {
        ui.add_space(PART_GAP);
        let (dot, _) = ui.allocate_exact_size(Vec2::splat(DOT), Sense::hover());
        ui.painter().circle_filled(dot.center(), DOT / 2.0, green());
        ui.colored_label(green(), "Right through");
    }
    ui.add_space(PART_GAP);
    if let Some(also) = &shown.also {
        ui.label(also);
        ui.add_space(PART_GAP);
    }
    let hint = if shown.is_slanted {
        "It lies at an angle, so there is no edge to measure from. Drag it to move it."
    } else {
        "Drag it to move it"
    };
    ui.label(RichText::new(hint).weak());
}

/// The numbers and the buttons, on one row or two.
struct Form<'a> {
    shown: &'a Shown,
    unit: LengthUnit,
    enter: &'a mut bool,
    numbers: &'a mut Numbers,
    boxes: Vec<Response>,
    entered: Entered,
}

impl Form<'_> {
    fn show(&mut self, ui: &mut Ui, values: &[Value]) {
        let mut group = None;
        for &value in values {
            let title = title_of(value.number, self.shown.is_round);
            if group != Some(title) {
                if group.is_some() {
                    ui.add_space(PART_GAP);
                }
                ui.label(title);
                group = Some(title);
            }
            self.number(ui, value);
        }
    }

    fn number(&mut self, ui: &mut Ui, value: Value) {
        let Value {
            number,
            length,
            limits,
        } = value;
        let axis = match number {
            Number::Distance(axis) | Number::Size(axis) => Some(axis),
            Number::Diameter | Number::Depth(_) | Number::Clearance => None,
        };
        let name = axis.map(|axis| name_of(ui, axis.name(), axis));
        if takes_typing(ui, self.enter) {
            type_in_next(ui);
        }
        let (mut response, typed) = length_box::live(ui, length, limits, self.unit);
        if let Some(name) = name {
            response = response.labelled_by(name.id);
        }
        let response = response.on_hover_text(hint_of(number, self.shown.is_round));
        if let Some(length) = typed {
            self.entered.typed = Some((number, length));
        }
        self.numbers.push(&response);
        self.boxes.push(response);
    }

    fn finish(&mut self, ui: &mut Ui) {
        ui.add_space(PART_GAP);
        let boxes: Vec<_> = self.boxes.iter().collect();
        self.entered.is_done = strip::keep(ui, self.shown.can_keep, &boxes);
        let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
        self.entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
    }
}

fn hint_of(number: Number, is_round: bool) -> &'static str {
    match number {
        Number::Distance(_) if is_round => {
            "From the edge that the line goes to, to the middle of the hole."
        }
        Number::Distance(_) => "From the edge that the line goes to, to the near side of the hole.",
        Number::Diameter => "How wide the hole is.",
        Number::Size(_) => "How wide the hole is. The side nearest the edge stays where it is.",
        Number::Depth(_) => "How deep the hole is.",
        Number::Clearance => "How much room there is on each side of what stays in the hole.",
    }
}

fn title_of(number: Number, is_round: bool) -> &'static str {
    match number {
        Number::Distance(_) if is_round => "Edge to middle",
        Number::Distance(_) => "Edge to hole",
        Number::Diameter => "Ø",
        Number::Size(_) => "Size",
        Number::Depth(_) => "Depth",
        Number::Clearance => "Clearance",
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};
    use glam::DVec2;

    use super::*;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;
    use crate::viewport::axes::Axis;

    /// The most that there ever is to show.
    fn shown() -> Shown {
        let value = |number, length| Value {
            number,
            length,
            limits: (0.0, 500.0),
        };
        Shown {
            body: "Top".into(),
            also: Some("Changes Bottom as well".into()),
            is_round: false,
            slot: Some(Slot::of(DVec2::new(20.0, 40.0))),
            is_through: false,
            is_slanted: false,
            values: vec![
                value(Number::Distance(Axis::X), 30.0),
                value(Number::Distance(Axis::Y), 25.0),
                value(Number::Size(Axis::X), 20.0),
                value(Number::Size(Axis::Y), 40.0),
                value(Number::Depth(Axis::Z), 6.0),
                value(Number::Clearance, 0.5),
            ],
            refused: None,
            can_keep: true,
        }
    }

    #[test]
    fn typing_starts_with_the_first_distance_and_enter_keeps_it() {
        let mut screen = Screen::new(SMALLEST_WINDOW);
        let (mut enter, mut shown) = (true, shown());
        let (mut typed, mut kept, mut space) = (Vec::new(), 0, Rect::ZERO);
        let mut ui = |ctx: &egui::Context| {
            let foot = ctx.content_rect().bottom();
            let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
            let entered;
            (space, entered) = super::show(ctx, bar, &shown, LengthUnit::Millimetre, &mut enter);
            if let Some((number, length)) = entered.typed {
                typed.push(number);
                let mut values = shown.values.iter_mut();
                let value = values.find(|value| value.number == number);
                value.expect("shown").length = length;
            }
            kept += usize::from(entered.is_done);
        };
        screen.settle(&mut ui);
        screen.frame(vec![Event::Text("45".into())], &mut ui);
        screen.press(Key::Tab, &mut ui);
        screen.frame(vec![Event::Text("7".into())], &mut ui);
        screen.press(Key::Enter, &mut ui);
        assert_eq!(shown.values[0].length, 45.0);
        assert_eq!(shown.values[1].length, 7.0);
        assert!(!typed.contains(&Number::Size(Axis::X)));
        assert_eq!(kept, 1);
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(space), "{space}");
        assert!(screen.shows("Ends 20 mm apart, middle to middle"));
    }
}
