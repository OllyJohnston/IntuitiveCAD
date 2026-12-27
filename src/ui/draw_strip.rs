//! The strip above the toolbar while a shape is being drawn on a side of a body.

use egui::{Align, Button, Color32, Id, Layout, Rect, Response, RichText, Ui, Vec2};

use super::join_marks::{green, yellow};
use super::length_box;
use super::move_strip::{takes_typing, type_in_next};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use super::to_color;
use crate::digging::Number;
use crate::sketching::{Behind, Kind, Manner, Sketching};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;

/// Room for the way that it goes, now and once that can be out as well.
const WAY: Vec2 = Vec2::new(66.0, 22.0);

fn strip_id() -> Id {
    Id::unique("draw strip")
}

/// A number, with the least and the most that it can be. All in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Value {
    pub number: Number,
    pub length: f64,
    pub limits: (f64, f64),
}

/// A shape as it is going to be.
#[derive(Clone, Debug, PartialEq)]
pub struct Shown {
    /// What it is drawn on.
    pub body: String,
    /// What else is cut, if anything is.
    pub also: Option<String>,
    /// Whether that is one of several boards.
    pub is_merged: bool,
    pub manner: Manner,
    pub has_shape: bool,
    /// The ways that it is in the middle.
    pub centred: Vec<Axis>,
    pub behind: Behind,
    pub is_wood: bool,
    /// Its sizes and then its distances.
    pub values: Vec<Value>,
    pub depth: f64,
    pub depth_limits: (f64, f64),
    pub can_go_through: bool,
    /// Whether there is an arrow to drag, which there is not as seen from straight ahead.
    pub has_arrow: bool,
    pub refused: Option<String>,
    pub can_keep: bool,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub manner: Option<Manner>,
    pub typed: Option<(Number, f64)>,
    pub depth: Option<f64>,
    pub goes_through: bool,
    pub looks_straight: bool,
    pub is_done: bool,
    pub is_cancelled: bool,
}

impl Entered {
    /// Does what was asked for to what is being drawn.
    pub fn draw(self, drawn: &mut Sketching) {
        if let Some(manner) = self.manner {
            drawn.set_manner(manner);
        }
        if let Some((number, length)) = self.typed {
            drawn.set(number, length);
        }
        if let Some(depth) = self.depth {
            drawn.set_depth(depth);
        }
        if self.goes_through {
            drawn.go_through();
        }
    }
}

/// Draws the strip above `toolbar`, and returns the space it takes up and what was entered. `enter`
/// says to start with typing how deep it goes.
pub fn show(
    ctx: &egui::Context,
    toolbar: Rect,
    shown: &Shown,
    unit: LengthUnit,
    enter: &mut bool,
) -> (Rect, Entered) {
    let failure = shown.refused.as_deref();
    strip::show(ctx, strip_id(), toolbar, failure, |ui, numbers| {
        let mut form = Form {
            shown,
            unit,
            numbers,
            boxes: Vec::new(),
            entered: Entered::default(),
        };
        let is_size = |value: &&Value| !matches!(value.number, Number::Distance(_));
        let sizes = shown.values.iter().filter(is_size).count();
        let (sizes, distances) = shown.values.split_at(sizes);
        ui.vertical(|ui| {
            ui.horizontal(|ui| form.tell(ui));
            ui.horizontal(|ui| {
                form.manner(ui);
                ui.add_space(PART_GAP);
                form.group(ui, sizes);
                ui.add_space(PART_GAP);
                let look = ui.button("Look straight at it");
                let look = look.on_hover_text("Turn the view square to this face.");
                form.entered.looks_straight = look.clicked();
            });
            ui.horizontal(|ui| {
                form.group(ui, distances);
                ui.add_space(PART_GAP);
                form.push(ui, enter);
                form.finish(ui);
            });
        });
        form.entered
    })
}

struct Form<'a> {
    shown: &'a Shown,
    unit: LengthUnit,
    numbers: &'a mut Numbers,
    boxes: Vec<Response>,
    entered: Entered,
}

impl Form<'_> {
    fn tell(&self, ui: &mut Ui) {
        let shown = self.shown;
        ui.strong(format!("Draw on {}", shown.body));
        ui.add_space(PART_GAP);
        if let Some(also) = &shown.also {
            ui.label(also);
            ui.add_space(PART_GAP);
        } else if shown.is_merged && shown.behind != Behind::Untouched {
            ui.label(RichText::new("Click another board to cut that too").weak());
            ui.add_space(PART_GAP);
        }
        if let Some(centred) = centred(&shown.centred) {
            ui.colored_label(green(), centred);
            ui.add_space(PART_GAP);
        }
        match told(shown, self.unit) {
            Told::Result(words, color) => ui.colored_label(color, words),
            Told::Next(words) => ui.label(RichText::new(words).weak()),
        };
    }

    fn manner(&mut self, ui: &mut Ui) {
        let manner = self.shown.manner;
        let mut chosen = manner;
        for (kind, name) in [(Kind::Rectangle, "Rectangle"), (Kind::Circle, "Circle")] {
            let button = Button::selectable(manner.kind == kind, name);
            if ui.add(button).clicked() {
                chosen.kind = kind;
            }
        }
        ui.add_space(PART_GAP);
        let is_circle = manner.kind == Kind::Circle;
        for (from_middle, name) in [(false, "From corner"), (true, "From middle")] {
            let is_on = is_circle || manner.from_middle == from_middle;
            let is_on = is_on && (!is_circle || from_middle);
            let button = ui.add_enabled(!is_circle, Button::selectable(is_on, name));
            let button = button.on_hover_text("Hold Ctrl while dragging for the other one.");
            let button = button.on_disabled_hover_text("A circle always starts from its middle.");
            if button.clicked() {
                chosen.from_middle = from_middle;
            }
        }
        self.entered.manner = (chosen != manner).then_some(chosen);
    }

    /// Numbers of one kind, with what they are in front of them.
    fn group(&mut self, ui: &mut Ui, values: &[Value]) {
        let Some(first) = values.first() else {
            return;
        };
        ui.label(self.title_of(first.number));
        for value in values {
            let axis = match value.number {
                Number::Distance(axis) | Number::Size(axis) => Some(axis),
                _ => None,
            };
            let name = axis.map(|axis| ui.colored_label(to_color(axis.color()), axis.name()));
            let hint = self.hint_of(value.number);
            let (length, limits) = (value.length, value.limits);
            let (mut response, typed) = self.number(ui, (length, limits), hint, false);
            if let Some(name) = name {
                response = response.labelled_by(name.id);
            }
            if let Some(length) = typed {
                self.entered.typed = Some((value.number, length));
            }
            self.note(response);
        }
    }

    /// There is nothing to type before there is a shape.
    fn number(
        &self,
        ui: &mut Ui,
        (length, limits): (f64, (f64, f64)),
        hint: &str,
        is_to_type: bool,
    ) -> (Response, Option<f64>) {
        let number = ui.add_enabled_ui(self.shown.has_shape, |ui| {
            if is_to_type {
                type_in_next(ui);
            }
            length_box::live(ui, length, limits, self.unit)
        });
        let (response, typed) = number.inner;
        (response.on_hover_text(hint), typed)
    }

    fn note(&mut self, response: Response) {
        if self.shown.has_shape {
            self.numbers.push(&response);
        }
        self.boxes.push(response);
    }

    /// How far it goes, and which way.
    fn push(&mut self, ui: &mut Ui, enter: &mut bool) {
        let shown = self.shown;
        let layout = Layout::left_to_right(Align::Center);
        let way = ui.allocate_ui_with_layout(WAY, layout, |ui| {
            ui.set_min_size(WAY);
            ui.add(Button::selectable(true, "In"))
        });
        let hint = "How far it goes into the face. The arrow does that too.";
        let way = way.inner.on_hover_text(hint);
        let is_to_type = shown.has_shape && takes_typing(ui, enter);
        let depth = (shown.depth, shown.depth_limits);
        let (response, typed) = self.number(ui, depth, hint, is_to_type);
        self.entered.depth = typed;
        self.note(response.labelled_by(way.id));
        let through = Button::selectable(shown.behind == Behind::Through, "Right through");
        let through = ui.add_enabled(shown.can_go_through, through);
        let hint = "All the way out on the other side, however thick it is.";
        self.entered.goes_through = through.on_hover_text(hint).clicked();
    }

    fn finish(&mut self, ui: &mut Ui) {
        ui.add_space(PART_GAP);
        let boxes: Vec<_> = self.boxes.iter().collect();
        self.entered.is_done = strip::keep(ui, self.shown.can_keep, &boxes);
        let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
        self.entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
    }

    fn is_from_middle(&self) -> bool {
        let manner = self.shown.manner;
        manner.from_middle || manner.kind == Kind::Circle
    }

    fn title_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_from_middle() => "Edge to middle",
            Number::Distance(_) => "Edge to side",
            Number::Diameter => "Ø",
            _ => "Size",
        }
    }

    fn hint_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_from_middle() => {
                "From the edge that the line goes to, to the middle of the shape. Below 0 it is past \
                 that edge."
            }
            Number::Distance(_) => {
                "From the edge that the line goes to, to the near side of the shape. Below 0 that is \
                 past the edge."
            }
            Number::Diameter => "How wide the circle is. Its middle stays where it is.",
            _ if self.is_from_middle() => "How large the shape is. Its middle stays where it is.",
            _ => "How large the shape is. The side nearest the edge stays where it is.",
        }
    }
}

enum Told {
    Result(String, Color32),
    /// What to do next.
    Next(&'static str),
}

/// What there is to say of the shape as it is.
fn told(shown: &Shown, unit: LengthUnit) -> Told {
    match shown.behind {
        _ if !shown.has_shape => Told::Next(match shown.manner {
            Manner {
                kind: Kind::Circle, ..
            } => "Drag on the face, from the middle of the circle outwards",
            Manner {
                from_middle: true, ..
            } => "Drag on the face, from the middle of the rectangle outwards",
            _ => "Drag on the face, from one corner to the other",
        }),
        Behind::Untouched if !shown.can_go_through => Told::Next("There is nothing behind it"),
        Behind::Untouched if shown.has_arrow => Told::Next("Drag the arrow in, or type how deep"),
        Behind::Untouched => Told::Next("Type how deep, or turn the view for the arrow"),
        Behind::Leaves(left) => {
            let of = if shown.is_wood { " of wood" } else { "" };
            let left = format!("Leaves {}{of} behind it", unit.describe(left));
            Told::Result(left, Color32::WHITE)
        }
        Behind::ThroughInPlaces => Told::Result("Through, but not everywhere".into(), yellow()),
        Behind::Through => Told::Result("Right through".into(), green()),
    }
}

fn centred(ways: &[Axis]) -> Option<String> {
    match ways {
        [] => None,
        [way] => Some(format!("Centred along {}", way.name())),
        _ => Some("Centred on the face".into()),
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};

    use super::*;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;

    /// The most that there ever is to show.
    fn shown() -> Shown {
        let value = |number, length| Value {
            number,
            length,
            limits: (-500.0, 5000.0),
        };
        Shown {
            body: "Left side".into(),
            is_merged: true,
            also: Some("Cuts Middle shelf as well".into()),
            manner: Manner::default(),
            has_shape: true,
            centred: vec![Axis::Y, Axis::Z],
            behind: Behind::Leaves(6.0),
            is_wood: true,
            values: vec![
                value(Number::Size(Axis::Y), 1234.56),
                value(Number::Size(Axis::Z), 1234.56),
                value(Number::Distance(Axis::Y), 1234.56),
                value(Number::Distance(Axis::Z), 1234.56),
            ],
            depth: 12.0,
            depth_limits: (0.001, 18.0),
            can_go_through: true,
            has_arrow: true,
            refused: None,
            can_keep: true,
        }
    }

    struct Rig {
        screen: Screen,
        shown: Shown,
        enter: bool,
        space: Rect,
        entered: Vec<Entered>,
    }

    impl Rig {
        fn new(shown: Shown) -> Self {
            let mut rig = Self {
                screen: Screen::new(SMALLEST_WINDOW),
                shown,
                enter: true,
                space: Rect::ZERO,
                entered: Vec::new(),
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let foot = ctx.content_rect().bottom();
                let bar = Rect::from_min_max(pos2(100.0, foot - 40.0), pos2(500.0, foot));
                let unit = LengthUnit::Millimetre;
                let entered;
                (self.space, entered) = show(ctx, bar, &self.shown, unit, &mut self.enter);
                if let Some(depth) = entered.depth {
                    self.shown.depth = depth;
                }
                if let Some(manner) = entered.manner {
                    self.shown.manner = manner;
                }
                if entered != Entered::default() {
                    self.entered.push(entered);
                }
            });
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }
    }

    #[test]
    fn it_fits_the_smallest_window_and_typing_starts_with_the_depth() {
        let mut rig = Rig::new(shown());
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        // As it is before there is any depth, seen from straight ahead.
        let flat = Shown {
            body: "Middle shelf divider".into(),
            also: None,
            behind: Behind::Untouched,
            has_arrow: false,
            ..shown()
        };
        let space = Rig::new(flat).space;
        assert!(window.contains_rect(space), "{space}");
        for words in [
            "Draw on Left side",
            "Centred on the face",
            "Leaves 6 mm of wood behind it",
            "Edge to side",
            "In",
        ] {
            assert!(rig.screen.shows(words), "{words}");
        }
        rig.with(|screen, ui| screen.frame(vec![Event::Text("9".into())], ui));
        assert_eq!(rig.shown.depth, 9.0);
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(
            rig.entered.iter().filter(|entered| entered.is_done).count(),
            1
        );
    }

    #[test]
    fn a_circle_has_no_corner_to_start_from() {
        let mut rig = Rig::new(shown());
        rig.click("From middle");
        assert!(rig.shown.manner.from_middle && rig.screen.shows("Edge to middle"));
        rig.click("From corner");
        assert!(!rig.shown.manner.from_middle);
        rig.click("Circle");
        rig.click("From middle");
        assert!(!rig.shown.manner.from_middle, "it is greyed out");
        assert!(rig.screen.shows("Edge to middle"));
        rig.click("Look straight at it");
        rig.click("Right through");
        let last = rig.entered.split_off(rig.entered.len() - 2);
        assert!(last[0].looks_straight && last[1].goes_through);
    }

    #[test]
    fn before_there_is_a_shape_it_says_what_to_do_and_nothing_can_be_typed() {
        let shown = Shown {
            has_shape: false,
            centred: Vec::new(),
            can_go_through: false,
            can_keep: false,
            behind: Behind::Untouched,
            ..shown()
        };
        let mut rig = Rig::new(shown);
        assert!(
            rig.screen
                .shows("Drag on the face, from one corner to the other")
        );
        assert!(rig.enter, "typing waits for it");
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        rig.click("Keep");
        rig.click("Right through");
        assert_eq!(rig.entered, []);
    }
}
