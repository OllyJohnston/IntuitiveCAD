//! The strip above the toolbar while a hole is being moved or given another size.

use egui::{Button, Id, Rect, Response, RichText, Sense, Ui, Vec2};

use super::draw_strip::ends_of;
use super::join_marks::green;
use super::length_box;
use super::move_strip::{name_of, takes_typing, type_in_next};
use super::polygon_parts::{self, size_named};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use crate::digging::Number;
use crate::units::LengthUnit;
use crate::viewport::polygon::Polygon;
use crate::viewport::slot::Slot;

const DOT: f32 = 8.0;
/// About as much room as a number with its axis takes up, the title of some of them, and the buttons
/// with all that is around.
const NUMBER: f32 = 100.0;
const TITLE: f32 = 85.0;
const REST: f32 = 230.0;
/// The same for how many sides a polygon has and the button to turn it.
const LIE: f32 = 210.0;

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
    /// The slot or the polygon that it is, if it is one of those.
    pub slot: Option<Slot>,
    pub polygon: Option<Polygon>,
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
    /// What a polygon is to be like.
    pub polygon: Option<Polygon>,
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
            if room_for(shown) < width {
                ui.horizontal(|ui| {
                    form.show(ui, distances);
                    form.lie(ui);
                    if !form.boxes.is_empty() {
                        ui.add_space(PART_GAP);
                    }
                    form.show(ui, others);
                    form.finish(ui);
                });
            } else {
                ui.horizontal(|ui| {
                    form.show(ui, distances);
                    form.lie(ui);
                });
                ui.horizontal(|ui| {
                    form.show(ui, others);
                    form.finish(ui);
                });
            }
        });
        form.entered
    })
}

/// About how wide a row with all that there is to say is.
fn room_for(shown: &Shown) -> f32 {
    let values = shown.values.iter();
    let mut titles: Vec<_> = values.map(|value| shown.title_of(value.number)).collect();
    let numbers = titles.len() as f32 * NUMBER;
    titles.dedup();
    let lie = shown.polygon.map_or(0.0, |_| LIE);
    numbers + titles.len() as f32 * TITLE + lie + REST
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
    /// What a polygon is like, ahead of its sizes.
    fn lie(&mut self, ui: &mut Ui) {
        let Some(polygon) = self.shown.polygon else {
            return;
        };
        if !self.boxes.is_empty() {
            ui.add_space(PART_GAP);
        }
        let (response, changed) = polygon_parts::show(ui, polygon);
        self.entered.polygon = changed;
        self.numbers.push(&response);
        self.boxes.push(response);
    }

    fn show(&mut self, ui: &mut Ui, values: &[Value]) {
        let mut group = None;
        for &value in values {
            let title = self.shown.title_of(value.number);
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
            Number::Diameter
            | Number::Across
            | Number::Side
            | Number::Depth(_)
            | Number::Clearance => None,
        };
        let name = axis.map(|axis| name_of(ui, axis.name(), axis));
        if takes_typing(ui, self.enter) {
            type_in_next(ui);
        }
        let (mut response, typed) = length_box::live(ui, length, limits, self.unit);
        if let Some(name) = name {
            response = response.labelled_by(name.id);
        }
        let response = response.on_hover_text(self.shown.hint_of(number));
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

impl Shown {
    /// What one of its two sizes is called, and what there is to know of it.
    fn polygon_size(&self, number: Number) -> [&'static str; 2] {
        let named = self.polygon.map(|polygon| size_named(number, polygon));
        named.unwrap_or_default()
    }

    fn hint_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_round => {
                "From the edge that the line goes to, to the middle of the hole."
            }
            Number::Distance(_) => {
                "From the edge that the line goes to, to the near side of the hole."
            }
            Number::Across | Number::Side => self.polygon_size(number)[1],
            Number::Diameter => "How wide the hole is.",
            Number::Size(_) => "How wide the hole is. The side nearest the edge stays where it is.",
            Number::Depth(_) => "How deep the hole is.",
            Number::Clearance => "How much room there is on each side of what stays in the hole.",
        }
    }

    fn title_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_round => "Edge to middle",
            Number::Distance(_) => "Edge to hole",
            Number::Across | Number::Side => self.polygon_size(number)[0],
            Number::Diameter => "Ø",
            Number::Size(_) => "Size",
            Number::Depth(_) => "Depth",
            Number::Clearance => "Clearance",
        }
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
            polygon: None,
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

    #[test]
    fn a_polygon_can_have_other_sides_and_be_turned() {
        let value = |number, length| Value {
            number,
            length,
            limits: (0.0, 5000.0),
        };
        let mut shown = Shown {
            is_round: true,
            slot: None,
            polygon: Some(Polygon {
                sides: 6,
                across: 1234.56,
                has_point_down: false,
            }),
            values: vec![
                value(Number::Distance(Axis::X), 1234.56),
                value(Number::Distance(Axis::Y), 1234.56),
                value(Number::Across, 1234.56),
                value(Number::Side, 1234.56),
                value(Number::Depth(Axis::Z), 1234.56),
            ],
            ..shown()
        };
        // Just wide enough for all of it on one line, there is room for that.
        let wide = egui::vec2(room_for(&shown) + 1.0, SMALLEST_WINDOW.y);
        let mut space = Rect::ZERO;
        Screen::new(wide).settle(&mut |ctx| {
            let foot = ctx.content_rect().bottom();
            let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
            (space, _) = super::show(ctx, bar, &shown, LengthUnit::Millimetre, &mut false);
        });
        assert!(space.left() >= 0.0 && space.right() <= wide.x, "{space}");

        let mut screen = Screen::new(SMALLEST_WINDOW);
        let mut ui = |ctx: &egui::Context| {
            let foot = ctx.content_rect().bottom();
            let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
            let entered;
            (space, entered) = super::show(ctx, bar, &shown, LengthUnit::Millimetre, &mut false);
            shown.polygon = entered.polygon.or(shown.polygon);
        };
        screen.settle(&mut ui);
        for words in ["Edge to middle", "Sides", "Flat to flat", "Side", "Depth"] {
            assert!(screen.shows(words), "{words}");
        }
        screen.click("−", 0, &mut ui);
        assert!(screen.shows("Flat to point"));
        // There, back and there again.
        for _ in 0..3 {
            screen.click("Turn", 0, &mut ui);
        }
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(space), "{space}");
        let polygon = Polygon {
            sides: 5,
            across: 1234.56,
            has_point_down: true,
        };
        assert_eq!(shown.polygon, Some(polygon));
    }
}
