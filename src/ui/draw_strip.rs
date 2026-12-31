//! The strip above the toolbar while a shape is being drawn on a side of a body, or one that is there
//! already is being changed.

mod outline;

use egui::{Button, Color32, Id, Rect, Response, RichText, Ui};

use super::join_marks::{green, yellow};
use super::length_box;
use super::move_strip::{takes_typing, type_in_next};
use super::polygon_parts::{self, size_named};
use super::strip::{self, BUTTON, Numbers, PART_GAP};
use super::to_color;
use crate::digging::Number;
use crate::shape_maker::SIZE_LIMITS;
use crate::sketching::changing::{Changing, Height};
use crate::sketching::outlining::{Pick, Told as Outlined, Tracing};
use crate::sketching::{Behind, Growth, Kind, Manner, Sketching};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::slot::Slot;

/// How wide the window has to be for everything about the longest sizes to go on one line.
const WIDE: f32 = 1000.0;
/// Between one kind of shape and the next.
const KIND_GAP: f32 = 4.0;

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
    /// What it is, if it is there already and only being changed.
    pub changing: Option<Changing>,
    /// What else is cut or changed, if anything is.
    pub also: Option<String>,
    /// Whether that is one of several boards.
    pub is_merged: bool,
    pub manner: Manner,
    pub has_shape: bool,
    /// All that there is to say of an outline while that is being drawn.
    pub outline: Option<Outlined>,
    /// The slot that it is, if it is one.
    pub slot: Option<Slot>,
    /// The ways that it is in the middle.
    pub centred: Vec<Axis>,
    pub behind: Behind,
    pub is_wood: bool,
    /// Whether it stands out instead of going in.
    pub is_out: bool,
    /// Whether that is a piece of its own.
    pub is_separate: bool,
    /// What becomes of what it is drawn on, if it is not.
    pub growth: Option<Growth>,
    /// Its sizes and then its distances.
    pub values: Vec<Value>,
    pub depth: f64,
    pub depth_limits: (f64, f64),
    pub can_go_through: bool,
    /// Whether there is an arrow to drag, which there is not as seen from straight ahead.
    pub has_arrow: bool,
    pub refused: Option<String>,
    /// What it runs into, which does not keep it from being possible.
    pub clash: Option<String>,
    pub can_keep: bool,
}

/// What was clicked or typed.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Entered {
    pub manner: Option<Manner>,
    pub typed: Option<(Number, f64)>,
    /// The number that is being typed, whether or not it changes.
    pub typing: Option<Number>,
    /// What was typed of the next side of an outline, and whatever else is to be done to that.
    pub laid: Option<Tracing>,
    pub traced: Option<Tracing>,
    pub depth: Option<f64>,
    pub height: Option<f64>,
    pub is_out: Option<bool>,
    pub is_separate: Option<bool>,
    pub goes_through: bool,
    pub looks_straight: bool,
    pub is_done: bool,
    pub is_cancelled: bool,
}

impl Entered {
    /// Does what was asked for to what is being drawn, and returns whether that is to be kept now.
    pub fn draw(self, drawn: &mut Sketching) -> bool {
        if let Some(manner) = self.manner {
            drawn.set_manner(manner);
        }
        drawn.note_typing(self.typing);
        if let Some((number, length)) = self.typed {
            drawn.set(number, length);
        }
        for asked in [self.laid, self.traced].into_iter().flatten() {
            drawn.trace(asked);
        }
        if let Some(depth) = self.depth {
            drawn.set_depth(depth);
        }
        if let Some(height) = self.height {
            drawn.set_height(height);
        }
        if let Some(is_out) = self.is_out {
            drawn.set_out(is_out);
        }
        if let Some(is_separate) = self.is_separate {
            drawn.is_separate = is_separate;
        }
        if self.goes_through {
            drawn.go_through();
        }
        // What was typed right before may not be possible.
        self.is_done && !(self.typed.is_some() && drawn.told().is_some_and(|told| told.is_refused))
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
    let failure = shown.refused.as_deref().or(shown.clash.as_deref());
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
        let is_wide = ui.ctx().content_rect().width() > WIDE;
        let open = shown.outline.as_ref().filter(|outline| !outline.is_closed);
        ui.vertical(|ui| {
            ui.horizontal(|ui| form.tell(ui));
            ui.horizontal(|ui| {
                form.manner(ui);
                ui.add_space(PART_GAP);
                match (open, &shown.outline) {
                    (Some(open), _) => form.next_side(ui, open, enter),
                    (None, Some(closed)) => {
                        form.group(ui, sizes, enter);
                        form.picked(ui, closed);
                    }
                    (None, None) => form.group(ui, sizes, enter),
                }
                if is_wide {
                    ui.add_space(PART_GAP);
                    form.look(ui);
                }
            });
            if shown.slot.is_some() || !is_wide {
                ui.horizontal(|ui| {
                    if !is_wide {
                        form.look(ui);
                        ui.add_space(PART_GAP);
                        if let Some(open) = open {
                            outline::tell_pulls(ui, open);
                        }
                    }
                    if let Some(slot) = shown.slot {
                        ui.label(RichText::new(ends_of(slot, unit)).weak());
                    }
                });
            }
            ui.horizontal(|ui| {
                if let Some(open) = open {
                    form.go_on(ui, open, enter);
                    form.cancel(ui);
                    return;
                }
                form.group(ui, distances, enter);
                ui.add_space(PART_GAP);
                match shown.changing {
                    Some(Changing::Shape(height) | Changing::Piece(height)) => {
                        form.stand(ui, enter);
                        ui.add_space(PART_GAP);
                        form.height(ui, height);
                    }
                    Some(Changing::Hole) | None => form.push(ui, enter),
                }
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
    fn look(&mut self, ui: &mut Ui) {
        let look = ui.button("Look straight at it");
        let look = look.on_hover_text("Turn the view square to this face.");
        self.entered.looks_straight = look.clicked();
    }

    fn tell(&mut self, ui: &mut Ui) {
        let shown = self.shown;
        ui.strong(match shown.changing {
            Some(Changing::Hole) => format!("Change hole in {}", shown.body),
            Some(Changing::Shape(_)) => format!("Change shape on {}", shown.body),
            Some(Changing::Piece(_)) => format!("Change shape of {}", shown.body),
            None => format!("Draw on {}", shown.body),
        });
        ui.add_space(PART_GAP);
        if let Some(also) = &shown.also {
            ui.label(also);
            ui.add_space(PART_GAP);
        } else if shown.is_merged && shown.behind != Behind::Untouched {
            ui.label(RichText::new("Click another board to cut that too").weak());
            ui.add_space(PART_GAP);
        }
        if let Some(outline) = &shown.outline
            && outline::tell(ui, outline)
        {
            return;
        }
        match told(shown, self.unit) {
            Told::Result(words, color) => ui.colored_label(color, words),
            Told::Next(words) => ui.label(RichText::new(words).weak()),
        };
        if let Some(outline) = &shown.outline {
            ui.add_space(PART_GAP);
            ui.label(RichText::new(outline::sides_of(outline)).weak());
        }
        if shown.has_shape && shown.is_out && shown.changing.is_none() {
            ui.add_space(PART_GAP);
            self.piece(ui);
        }
        if let Some(growth) = shown.growth {
            ui.add_space(PART_GAP);
            let grown = becomes(growth, self.unit);
            ui.label(grown).on_hover_text("As it is in the cut list.");
        }
        // The lines on the face show that as well, for when there is no room to say it.
        let is_long = matches!(shown.growth, Some(Growth::Sizes(_)));
        if let Some(centred) = centred(&shown.centred, shown.is_out).filter(|_| !is_long) {
            ui.add_space(PART_GAP);
            ui.colored_label(green(), centred);
        }
    }

    /// Whether what stands out is part of the same piece.
    fn piece(&mut self, ui: &mut Ui) {
        for (is_separate, name, hint) in [
            (
                false,
                "Same piece",
                "Part of what it is drawn on, like a tenon. That is cut from a larger piece.",
            ),
            (
                true,
                "Separate piece",
                "An object of its own that stands against this one. Merge them to fix it on.",
            ),
        ] {
            let is_it = self.shown.is_separate == is_separate;
            let button = ui.add(Button::selectable(is_it, name)).on_hover_text(hint);
            if button.clicked() && !is_it {
                self.entered.is_separate = Some(is_separate);
            }
        }
    }

    fn manner(&mut self, ui: &mut Ui) {
        let manner = self.shown.manner;
        let mut chosen = manner;
        if self.shown.changing.is_none() {
            for (kind, name, hint) in [
                (Kind::Rectangle, "Rectangle", "With square corners."),
                (Kind::Circle, "Circle", "For a hole or a peg."),
                (
                    Kind::Slot,
                    "Slot",
                    "Round at both ends of its longer side, as a router bit leaves it.",
                ),
                (
                    Kind::Polygon,
                    "Polygon",
                    "With equal sides, such as for the head of a bolt.",
                ),
                (
                    Kind::Outline,
                    "Outline",
                    "Corner by corner, with straight sides between them.",
                ),
            ] {
                let button = Button::selectable(manner.kind == kind, name);
                if ui.add(button).on_hover_text(hint).clicked() {
                    chosen.kind = kind;
                }
                // They belong together.
                ui.add_space(KIND_GAP - ui.spacing().item_spacing.x);
            }
            ui.add_space(PART_GAP);
        }
        if manner.kind == Kind::Polygon {
            let (response, changed) = polygon_parts::show(ui, manner.polygon(0.0));
            if let Some(polygon) = changed {
                chosen.sides = polygon.sides;
                chosen.has_point_down = polygon.has_point_down;
            }
            self.numbers.push(&response);
            self.boxes.push(response);
        } else if manner.kind != Kind::Outline {
            chosen.from_middle = self.start(ui);
        }
        self.entered.manner = (chosen != manner).then_some(chosen);
    }

    /// Where a shape starts that is dragged, and whether that is to be its middle.
    fn start(&self, ui: &mut Ui) -> bool {
        let manner = self.shown.manner;
        let is_circle = manner.is_round_about();
        let mut chosen = manner.from_middle;
        for (from_middle, name) in [(false, "From corner"), (true, "From middle")] {
            let is_on = manner.is_from_middle() == from_middle;
            let button = ui.add_enabled(!is_circle, Button::selectable(is_on, name));
            let button = button.on_hover_text("Hold Ctrl while dragging for the other one.");
            let button = button.on_disabled_hover_text("A circle always starts from its middle.");
            if button.clicked() {
                chosen = from_middle;
            }
        }
        chosen
    }

    /// Numbers with what they are in front of each kind.
    fn group(&mut self, ui: &mut Ui, values: &[Value], enter: &mut bool) {
        let mut group = None;
        let picked = self
            .shown
            .outline
            .as_ref()
            .and_then(|outline| outline.picked);
        for value in values {
            let title = self.title_of(value.number);
            if group != Some(title) {
                if group.is_some() {
                    ui.add_space(PART_GAP);
                }
                ui.label(title);
                group = Some(title);
            }
            let axis = match value.number {
                Number::Distance(axis) | Number::Size(axis) => Some(axis),
                _ => None,
            };
            let name = axis.map(|axis| ui.colored_label(to_color(axis.color()), axis.name()));
            let hint = self.hint_of(value.number);
            let (length, limits) = (value.length, value.limits);
            // Typing starts with what was chosen of an outline.
            let is_first = match picked {
                Some(Pick::Side(_)) => value.number == Number::Side,
                Some(Pick::Corner(_)) => axis.is_some(),
                None => false,
            };
            let is_to_type = is_first && takes_typing(ui, enter);
            let (mut response, typed) = self.number(ui, (length, limits), hint, is_to_type);
            if let Some(name) = name {
                response = response.labelled_by(name.id);
            }
            if let Some(length) = typed {
                self.entered.typed = Some((value.number, length));
            }
            if response.has_focus() || response.lost_focus() {
                self.entered.typing = Some(value.number);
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

    /// How far it stands out, which is all that there is to say of one that does already.
    fn stand(&mut self, ui: &mut Ui, enter: &mut bool) {
        let (name, hint) = match self.shown.changing {
            Some(Changing::Piece(_)) => {
                ("Thick", "How thick the piece is. The arrow does that too.")
            }
            _ => (
                "Out",
                "How far it stands out of the face. The arrow does that too.",
            ),
        };
        let name = ui.label(name).on_hover_text(hint);
        let depth = (self.shown.depth, self.shown.depth_limits);
        let is_to_type = takes_typing(ui, enter);
        let (response, typed) = self.number(ui, depth, hint, is_to_type);
        self.entered.depth = typed;
        self.note(response.labelled_by(name.id));
    }

    /// How high up it is, which slides it on the face.
    fn height(&mut self, ui: &mut Ui, height: Height) {
        let hint = "From the floor to the lowest point of the shape. Another height slides it along the \
                    face.";
        let level = "This face is level, so the shape is just as high wherever it goes on it.";
        let name = ui.label("Above floor").on_hover_text(hint);
        let limits = (-SIZE_LIMITS.1, SIZE_LIMITS.1);
        let number = ui.add_enabled_ui(height.can_change, |ui| {
            length_box::live(ui, height.above_floor, limits, self.unit)
        });
        let (response, typed) = number.inner;
        let response = response.on_hover_text(hint).on_disabled_hover_text(level);
        self.entered.height = typed;
        let response = response.labelled_by(name.id);
        if height.can_change {
            self.numbers.push(&response);
        }
        self.boxes.push(response);
    }

    /// How far it goes, and which way.
    fn push(&mut self, ui: &mut Ui, enter: &mut bool) {
        let shown = self.shown;
        let hint = if shown.is_out {
            "How far it stands out of the face. The arrow does that too."
        } else {
            "How far it goes into the face. The arrow does that too."
        };
        let mut name = None;
        let ways = [
            (false, "In", "Into the face, to cut a pocket or a hole."),
            (true, "Out", "Out of the face, to add a tenon or a tab."),
        ];
        // A hole that is there already stays one.
        let is_new = shown.changing.is_none();
        if !is_new {
            name = Some(ui.label("In").on_hover_text(hint).id);
        }
        for (is_out, way, hint) in ways.into_iter().filter(|_| is_new) {
            let is_it = shown.is_out == is_out;
            let button = ui.add_enabled(shown.has_shape, Button::selectable(is_it, way));
            let button = button.on_hover_text(hint);
            if button.clicked() && !is_it {
                self.entered.is_out = Some(is_out);
            }
            name = name.or(is_it.then_some(button.id));
        }
        let is_to_type = shown.has_shape && takes_typing(ui, enter);
        let depth = (shown.depth, shown.depth_limits);
        let (response, typed) = self.number(ui, depth, hint, is_to_type);
        self.entered.depth = typed;
        // Next comes how far. A click on something else would end typing that at once.
        *enter |= self.entered.is_out.is_some();
        self.note(match name {
            Some(name) => response.labelled_by(name),
            None => response,
        });
        let through = Button::selectable(shown.behind == Behind::Through, "Right through");
        let through = ui.add_enabled(shown.can_go_through, through);
        let hint = "All the way out on the other side, however thick it is.";
        let through = through.on_hover_text(hint);
        let through = through.on_disabled_hover_text(if shown.is_out {
            "It can only go through the way in."
        } else {
            "There is nothing behind it to go through."
        });
        self.entered.goes_through = through.clicked();
    }

    fn finish(&mut self, ui: &mut Ui) {
        ui.add_space(PART_GAP);
        let boxes: Vec<_> = self.boxes.iter().collect();
        let is_typing = boxes
            .iter()
            .any(|number| number.has_focus() || number.lost_focus());
        let outline = self.shown.outline.as_ref();
        // Whoever typed something that is not possible would not have it left out without a word.
        let is_refused = is_typing && outline.is_some_and(|outline| outline.is_refused);
        self.entered.is_done = strip::keep(ui, self.shown.can_keep && !is_refused, &boxes);
        self.cancel(ui);
    }

    fn cancel(&mut self, ui: &mut Ui) {
        let cancel = ui.add(Button::new("Cancel").min_size(BUTTON));
        self.entered.is_cancelled = cancel.on_hover_text("Escape does too.").clicked();
    }

    fn is_from_middle(&self) -> bool {
        self.shown.manner.is_from_middle()
    }

    fn is_outline(&self) -> bool {
        self.shown.manner.kind == Kind::Outline
    }

    /// Whether distances are those of a corner of an outline.
    fn is_corner(&self) -> bool {
        let outline = self.shown.outline.as_ref();
        outline.is_some_and(|outline| matches!(outline.picked, Some(Pick::Corner(_))))
    }

    fn title_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_from_middle() => "Edge to middle",
            Number::Distance(_) if self.is_corner() => "Edge to corner",
            Number::Distance(_) => "Edge to side",
            Number::Side if self.is_outline() => "This side",
            Number::Diameter => "Ø",
            Number::Across | Number::Side => size_named(number, self.shown.manner.polygon(0.0))[0],
            _ => "Size",
        }
    }

    fn hint_of(&self, number: Number) -> &'static str {
        match number {
            Number::Distance(_) if self.is_from_middle() => {
                "From the edge that the line goes to, to the middle of the shape. Below 0 it is past \
                 that edge."
            }
            Number::Distance(_) if self.is_corner() => {
                "From the edge that the line goes to, to the corner that is chosen. Below 0 that is past \
                 the edge."
            }
            Number::Side if self.is_outline() => {
                "How long the side is that is chosen. The end marked Held stays where it is, and no side \
                 turns."
            }
            Number::Distance(_) => {
                "From the edge that the line goes to, to the near side of the shape. Below 0 that is \
                 past the edge."
            }
            Number::Diameter => "How wide the circle is. Its middle stays where it is.",
            Number::Across | Number::Side => size_named(number, self.shown.manner.polygon(0.0))[1],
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
                kind: Kind::Polygon,
                ..
            } => "Drag on the face, from the middle of the polygon outwards",
            Manner {
                kind: Kind::Slot,
                from_middle: true,
                ..
            } => "Drag on the face, from the middle of the slot outwards",
            Manner {
                from_middle: true, ..
            } => "Drag on the face, from the middle of the rectangle outwards",
            _ => "Drag on the face, from one corner to the other",
        }),
        _ if shown.is_out && shown.depth > 0.0 => {
            let depth = unit.describe(shown.depth);
            let out = match shown.changing {
                Some(Changing::Piece(_)) => format!("{depth} thick"),
                _ => format!("Stands {depth} out"),
            };
            Told::Result(out, Color32::WHITE)
        }
        Behind::Untouched if shown.is_out && shown.has_arrow => {
            Told::Next("Drag the arrow out, or type how far")
        }
        Behind::Untouched if shown.is_out => {
            Told::Next("Type how far, or turn the view for the arrow")
        }
        Behind::Untouched if !shown.can_go_through => Told::Next("There is nothing behind it"),
        Behind::Untouched if shown.has_arrow => {
            Told::Next("Drag the arrow in or out, or type how far")
        }
        Behind::Untouched => Told::Next("Type how far, or turn the view for the arrow"),
        Behind::Leaves(left) => {
            let of = if shown.is_wood { " of wood" } else { "" };
            let left = format!("Leaves {}{of} behind it", unit.describe(left));
            Told::Result(left, Color32::WHITE)
        }
        Behind::ThroughInPlaces => Told::Result("Through, but not everywhere".into(), yellow()),
        Behind::Through => Told::Result("Right through".into(), green()),
    }
}

/// How far apart the middles of the round ends of a slot are, which is what to mark on the wood.
pub fn ends_of(slot: Slot, unit: LengthUnit) -> String {
    if slot.is_circle() {
        return "Same length and width, so this is a circle".into();
    }
    let apart = unit.describe(slot.between());
    format!("Ends {apart} apart, middle to middle")
}

/// What becomes of the size of what it is drawn on.
fn becomes(growth: Growth, unit: LengthUnit) -> String {
    match growth {
        Growth::None => "Keeps its size".to_owned(),
        Growth::Length(length) => format!("Becomes {} long", unit.describe(length)),
        Growth::Width(length) => format!("Becomes {} wide", unit.describe(length)),
        Growth::Thickness(length) => format!("Becomes {} thick", unit.describe(length)),
        Growth::Sizes(sizes) => {
            let sizes = sizes.map(|size| unit.figure(size)).join(" × ");
            format!("Becomes {sizes} {}", unit.symbol())
        }
    }
}

fn centred(ways: &[Axis], is_short: bool) -> Option<String> {
    match ways {
        [] => None,
        [way] => Some(format!("Centred along {}", way.name())),
        _ if is_short => Some("Centred".into()),
        _ => Some("Centred on the face".into()),
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, Key, pos2};
    use glam::DVec2;

    use super::*;
    use crate::ui::SMALLEST_WINDOW;
    use crate::ui::test_support::Screen;

    pub(super) const CLASH: &str = "Overlaps A slat with a long name, another part of A side with a \
        long name and 12 others. You can still keep it.";

    /// The most that there ever is to show.
    pub(super) fn shown() -> Shown {
        let value = |number, length| Value {
            number,
            length,
            limits: (-500.0, 5000.0),
        };
        Shown {
            body: "Left side".into(),
            changing: None,
            is_merged: true,
            also: Some("Cuts Middle shelf as well".into()),
            manner: Manner::default(),
            has_shape: true,
            outline: None,
            slot: None,
            centred: vec![Axis::Y, Axis::Z],
            behind: Behind::Leaves(6.0),
            is_wood: true,
            is_out: false,
            is_separate: false,
            growth: None,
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
            clash: None,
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
            Self::with_window(shown, SMALLEST_WINDOW)
        }

        fn with_window(shown: Shown, size: egui::Vec2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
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
        let out = Shown {
            body: "Middle shelf divider".into(),
            also: None,
            behind: Behind::Untouched,
            is_out: true,
            clash: Some(CLASH.into()),
            ..shown()
        };
        let growths = [
            Growth::Sizes([1234.56; 3]),
            Growth::Thickness(1234.56),
            Growth::None,
        ];
        let growths = growths.map(Some).into_iter().chain([None]);
        for (growth, depth) in growths.flat_map(|growth| [(growth, 1234.56), (None, 0.0)]) {
            let out = Shown {
                growth,
                depth,
                has_arrow: false,
                ..out.clone()
            };
            for centred in [vec![Axis::Z], out.centred.clone()] {
                let out = Shown {
                    centred,
                    ..out.clone()
                };
                let space = Rig::new(out).space;
                assert!(window.contains_rect(space), "{growth:?}, {depth}: {space}");
            }
        }
        // A slot has one more line, below those that are as wide as they get.
        let slot = Slot::of(DVec2::new(1234.56, 12.34));
        let slotted = |shown: Shown| Shown {
            slot: Some(slot),
            manner: Manner {
                kind: Kind::Slot,
                from_middle: true,
                ..Manner::default()
            },
            ..shown
        };
        let long = Some(Growth::Sizes([1234.56; 3]));
        for shown in [
            shown(),
            Shown {
                growth: long,
                ..out
            },
        ] {
            let slot = Rig::new(slotted(shown));
            assert!(window.contains_rect(slot.space), "{}", slot.space);
            assert!(slot.screen.shows("Ends 1222.22 mm apart, middle to middle"));
        }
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
        // Being in the way of something is said while typing goes on, and does not keep it from being kept.
        rig.shown.clash = Some("Overlaps Fence. You can still keep it.".into());
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows("Overlaps Fence. You can still keep it."));
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(
            rig.entered.iter().filter(|entered| entered.is_done).count(),
            1
        );
    }

    #[test]
    fn a_polygon_has_sides_to_count_and_can_be_turned() {
        let value = |number, length| Value {
            number,
            length,
            limits: (0.001, 5000.0),
        };
        let [.., x, y] = shown().values[..] else {
            panic!("no distances");
        };
        let polygon = Shown {
            manner: Manner {
                kind: Kind::Polygon,
                sides: 12,
                ..Manner::default()
            },
            values: vec![
                value(Number::Across, 1234.56),
                value(Number::Side, 1234.56),
                x,
                y,
            ],
            ..shown()
        };
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        let long = Shown {
            is_out: true,
            growth: Some(Growth::Sizes([1234.56; 3])),
            also: None,
            behind: Behind::Untouched,
            ..polygon.clone()
        };
        let changed = Shown {
            changing: Some(Changing::Shape(Height {
                above_floor: 1234.56,
                can_change: true,
            })),
            ..long.clone()
        };
        for shown in [&long, &changed, &polygon] {
            let space = Rig::new(shown.clone()).space;
            assert!(window.contains_rect(space), "{space}");
            // All on fewer lines as soon as the window is that wide.
            let wide = egui::vec2(WIDE + 1.0, SMALLEST_WINDOW.y);
            let lower = Rig::with_window(shown.clone(), wide).space;
            let window = Rect::from_min_size(pos2(0.0, 0.0), wide);
            assert!(window.contains_rect(lower), "{lower}");
            assert!(lower.height() < space.height());
        }
        let mut rig = Rig::new(polygon);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in ["Sides", "Flat to flat", "Side", "Edge to middle"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        assert!(!rig.screen.shows("From middle"));
        rig.click("+");
        assert_eq!(rig.shown.manner.sides, 12, "that is the most");
        rig.click("−");
        assert_eq!(rig.shown.manner.sides, 11);
        assert!(rig.screen.shows("Flat to point"));
        rig.click("Turn");
        assert!(rig.shown.manner.has_point_down);
        rig.click("Circle");
        assert_eq!(rig.shown.manner.kind, Kind::Circle);
        assert!(!rig.screen.shows("Sides"));

        let nothing = Shown {
            has_shape: false,
            manner: Manner {
                kind: Kind::Polygon,
                ..Manner::default()
            },
            ..shown()
        };
        let mut rig = Rig::new(nothing);
        let start = "Drag on the face, from the middle of the polygon outwards";
        assert!(rig.screen.shows(start));
        rig.click("−");
        assert_eq!(rig.shown.manner.sides, 5, "that can come first");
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
        rig.click("Slot");
        assert_eq!(rig.shown.manner.kind, Kind::Slot);
        rig.click("From middle");
        assert!(rig.shown.manner.from_middle, "a slot does have corners");
        rig.click("Look straight at it");
        rig.click("Right through");
        let last = rig.entered.split_off(rig.entered.len() - 2);
        assert!(last[0].looks_straight && last[1].goes_through);
    }

    #[test]
    fn it_can_stand_out_as_part_of_the_piece_or_as_one_of_its_own() {
        let mut rig = Rig::new(shown());
        assert!(!rig.screen.shows("Same piece"));
        rig.click("In");
        rig.click("Out");
        let is_out = Entered {
            is_out: Some(true),
            ..Entered::default()
        };
        assert_eq!(rig.entered, [is_out]);
        // Then the number can be typed right away.
        rig.with(|screen, ui| screen.frame(vec![Event::Text("9".into())], ui));
        assert_eq!(rig.shown.depth, 9.0);
        let out = Shown {
            is_out: true,
            growth: Some(Growth::Length(1050.0)),
            also: None,
            behind: Behind::Untouched,
            can_go_through: false,
            depth: 30.0,
            depth_limits: (0.001, 5000.0),
            ..shown()
        };
        let mut rig = Rig::new(out);
        for words in ["Stands 30 mm out", "Becomes 1050 mm long"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        rig.click("Right through");
        rig.click("Same piece");
        assert_eq!(rig.entered, [], "as it is already");
        rig.click("Separate piece");
        assert_eq!(rig.entered[0].is_separate, Some(true));
    }

    #[test]
    fn one_that_stands_out_already_has_only_its_numbers_to_change() {
        let height = Height {
            above_floor: 1234.56,
            can_change: true,
        };
        let shown = Shown {
            body: "Middle shelf divider".into(),
            changing: Some(Changing::Shape(height)),
            also: Some("Changes all 10 shapes, in Left side as well".into()),
            is_out: true,
            behind: Behind::Untouched,
            depth: 1234.56,
            ..shown()
        };
        let mut rig = Rig::new(shown.clone());
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in [
            "Change shape on Middle shelf divider",
            "Stands 1234.56 mm out",
            "Above floor",
            "Edge to side",
            "From middle",
        ] {
            assert!(rig.screen.shows(words), "{words}");
        }
        for words in ["Rectangle", "Circle", "In", "Same piece", "Right through"] {
            assert!(!rig.screen.shows(words), "{words}");
        }
        rig.with(|screen, ui| screen.frame(vec![Event::Text("9".into())], ui));
        assert_eq!(rig.shown.depth, 9.0);
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        rig.with(|screen, ui| screen.frame(vec![Event::Text("7".into())], ui));
        assert_eq!(rig.entered.pop().expect("typed").height, Some(7.0));

        // On a level face there is no other height to go to.
        let level = Height {
            can_change: false,
            ..height
        };
        let mut rig = Rig::new(Shown {
            changing: Some(Changing::Shape(level)),
            ..shown
        });
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        rig.with(|screen, ui| screen.frame(vec![Event::Text("7".into())], ui));
        assert!(rig.entered.iter().all(|entered| entered.height.is_none()));
    }

    #[test]
    fn a_piece_is_changed_by_its_own_name_and_thickness() {
        let height = Height {
            above_floor: 1234.56,
            can_change: true,
        };
        let rig = Rig::new(Shown {
            body: "Middle shelf divider, on Left side".into(),
            changing: Some(Changing::Piece(height)),
            also: Some("Changes Middle shelf divider 2 as well".into()),
            is_out: true,
            is_separate: true,
            behind: Behind::Untouched,
            depth: 1234.56,
            ..shown()
        });
        let window = Rect::from_min_size(pos2(0.0, 0.0), SMALLEST_WINDOW);
        assert!(window.contains_rect(rig.space), "{}", rig.space);
        for words in [
            "Change shape of Middle shelf divider, on Left side",
            "1234.56 mm thick",
            "Thick",
            "Above floor",
        ] {
            assert!(rig.screen.shows(words), "{words}");
        }
        for words in ["Same piece", "Separate piece", "Out", "In"] {
            assert!(!rig.screen.shows(words), "{words}");
        }
    }

    #[test]
    fn a_hole_that_is_there_stays_one_and_can_still_go_right_through() {
        let mut rig = Rig::new(Shown {
            changing: Some(Changing::Hole),
            also: Some("Changes all 3 holes".into()),
            ..shown()
        });
        for words in ["Change hole in Left side", "Changes all 3 holes", "In"] {
            assert!(rig.screen.shows(words), "{words}");
        }
        for words in ["Rectangle", "Outline", "Out", "Same piece", "Above floor"] {
            assert!(!rig.screen.shows(words), "{words}");
        }
        rig.with(|screen, ui| screen.frame(vec![Event::Text("9".into())], ui));
        assert_eq!(rig.shown.depth, 9.0);
        rig.click("Right through");
        assert!(rig.entered.pop().expect("asked for").goes_through);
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
