//! Toolbar along the bottom, for the tools and switches used while working.

use egui::{
    Align2, Atom, Button, CornerRadius, Event, Key, Modifiers, Popup, PopupCloseBehavior, Rect,
    RectAlign, Response, RichText, Sense, Ui, Vec2,
};

use super::history_list::describe_turn;
use super::icons::{Accent, Icon};
use super::open_list::{self, Chosen};
use super::tool_button::{self, Hint, Tool, icon_list, switch, text_list};
use super::{BACKDROP, is_pressed, length_box, notices, owns_keyboard, went_down};
use crate::kernel::protocol::{KernelCommand, Past, Turn};
use crate::project::Wish;
use crate::recent::Entry;
use crate::shape_maker::ShapeKind;
use crate::snap::{STEP_LIMITS, Snap, Step};
use crate::units::LengthUnit;
use crate::viewport::axes::WorkPlane;

const SELECT_KEY: Key = Key::V;
const HISTORY_KEY: Key = Key::H;
const OBJECTS_KEY: Key = Key::O;
const CUT_LIST_KEY: Key = Key::K;
const BOX_KEY: Key = Key::B;
const CYLINDER_KEY: Key = Key::C;
const LOCK_KEY: Key = Key::L;
const SNAP_KEY: Key = Key::N;
const SIZES_KEY: Key = Key::M;
const HEIGHTS_KEY: Key = Key::F;
const PADDING: i8 = 6;
/// Between one button and the next, in points.
const SPACING: f32 = 4.0;
/// The same in a window with hardly room for all of the buttons, and how wide that still is.
const TIGHT_SPACING: f32 = 3.0;
const NARROW: f32 = 900.0;
/// The space taken up by the line between two groups of tools.
const DIVIDER_WIDTH: f32 = 5.0;
const ROW_ICON_SIZE: f32 = 20.0;
const PLANE_LIST_WIDTH: f32 = 170.0;

/// Everything that can be chosen on the toolbar.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tools {
    /// Whether clicks pick whole bodies, which can then be changed. This waits while a shape is
    /// being added.
    pub select: bool,
    pub show_history: bool,
    /// Never at the same time as the cut list.
    pub show_objects: bool,
    pub show_cut_list: bool,
    /// The shape being added, if one is.
    pub shape: Option<ShapeKind>,
    /// The plane to stay on however the view turns. Without one, the plane follows the view.
    pub locked_plane: Option<WorkPlane>,
    pub snap: Snap,
    pub stay_above_floor: bool,
    pub show_sizes: bool,
    /// Which each project has its own choice of.
    pub show_heights: bool,
}

impl Default for Tools {
    fn default() -> Self {
        Self {
            select: false,
            show_history: false,
            show_objects: false,
            show_cut_list: false,
            shape: None,
            locked_plane: None,
            snap: Snap::default(),
            stay_above_floor: false,
            show_sizes: true,
            show_heights: true,
        }
    }
}

impl Tools {
    pub fn is_selecting(&self) -> bool {
        self.select && self.shape.is_none()
    }

    fn toggle_select(&mut self) {
        self.select = !self.is_selecting();
        self.shape = None;
    }

    fn toggle_shape(&mut self, kind: ShapeKind) {
        self.shape = (self.shape != Some(kind)).then_some(kind);
    }

    /// The list and the cut list take each other's place, as there is room for only one.
    fn toggle_objects(&mut self) {
        self.show_objects = !self.show_objects;
        self.show_cut_list = false;
    }

    fn toggle_cut_list(&mut self) {
        self.show_cut_list = !self.show_cut_list;
        self.show_objects = false;
    }

    fn toggle_lock(&mut self, followed: WorkPlane) {
        self.locked_plane = match self.locked_plane {
            Some(_) => None,
            None => Some(followed),
        };
    }
}

pub fn toolbar_id() -> egui::Id {
    egui::Id::unique("toolbar")
}

/// What the toolbar takes up, and what it asks of the kernel.
#[derive(Debug)]
pub struct Bar {
    pub rect: Rect,
    /// Undo or Redo, once for each time.
    pub asked: Vec<KernelCommand>,
    /// What is to happen to the whole project.
    pub wish: Option<Wish>,
    /// Whether to forget the projects that were open before.
    pub clears_recent: bool,
}

/// Draws the toolbar and applies any changes made with it. `recent` is what the Open button offers.
/// `followed` is the plane that suits the
/// view, for when none is locked.
pub fn show(
    ctx: &egui::Context,
    tools: &mut Tools,
    past: &Past,
    recent: &[Entry],
    followed: WorkPlane,
    unit: LengthUnit,
) -> Bar {
    let mut asked = turn_keys(ctx);
    let mut clears_recent = false;
    let mut wish = file_keys(ctx);
    if is_pressed(ctx, HISTORY_KEY) {
        tools.show_history = !tools.show_history;
    }
    if is_pressed(ctx, OBJECTS_KEY) {
        tools.toggle_objects();
    }
    if is_pressed(ctx, CUT_LIST_KEY) {
        tools.toggle_cut_list();
    }
    if is_pressed(ctx, SELECT_KEY) {
        tools.toggle_select();
    }
    for (key, kind) in [
        (BOX_KEY, ShapeKind::Box),
        (CYLINDER_KEY, ShapeKind::Cylinder),
    ] {
        if is_pressed(ctx, key) {
            tools.toggle_shape(kind);
        }
    }
    if is_pressed(ctx, LOCK_KEY) {
        tools.toggle_lock(followed);
    }
    if is_pressed(ctx, SNAP_KEY) {
        tools.snap.is_on = !tools.snap.is_on;
    }
    if is_pressed(ctx, SIZES_KEY) {
        tools.show_sizes = !tools.show_sizes;
    }
    if is_pressed(ctx, HEIGHTS_KEY) {
        tools.show_heights = !tools.show_heights;
    }
    let is_narrow = ctx.content_rect().width() < NARROW;
    let spacing = if is_narrow { TIGHT_SPACING } else { SPACING };
    let corners = CornerRadius {
        nw: 8,
        ne: 8,
        ..CornerRadius::ZERO
    };
    let shown = egui::Area::new(toolbar_id())
        .anchor(Align2::CENTER_BOTTOM, Vec2::ZERO)
        .show(ctx, |ui| {
            egui::Frame::new()
                .fill(BACKDROP)
                .corner_radius(corners)
                .inner_margin(PADDING)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.spacing_mut().item_spacing.x = spacing;
                        match file_tools(ui, recent) {
                            Some(FileAsk::Wish(asked)) => wish = Some(asked),
                            Some(FileAsk::ClearRecent) => clears_recent = true,
                            None => {}
                        }
                        divider(ui);
                        select_tool(ui, tools);
                        divider(ui);
                        asked.extend(history_tools(ui, tools, past, unit));
                        divider(ui);
                        shape_tools(ui, tools);
                        divider(ui);
                        plane_tools(ui, tools, followed);
                        divider(ui);
                        snap_tools(ui, &mut tools.snap, unit);
                        divider(ui);
                        view_tools(ui, tools);
                    });
                });
        });
    Bar {
        rect: shown.response.rect,
        asked,
        wish,
        clears_recent,
    }
}

enum FileAsk {
    Wish(Wish),
    ClearRecent,
}

fn file_tools(ui: &mut Ui, recent: &[Entry]) -> Option<FileAsk> {
    let new = Hint {
        name: "New",
        key: Some("Ctrl+N"),
        purpose: "Starts a project with an empty sheet.",
    };
    let open = Hint {
        name: "Open",
        key: Some("Ctrl+O"),
        purpose: if recent.is_empty() {
            "Opens a project from its file."
        } else {
            "Lists your latest projects. The key goes straight to choosing a file."
        },
    };
    let save = Hint {
        name: "Save",
        key: Some("Ctrl+S"),
        purpose: "Keeps the project in its file. Ctrl+Shift+S keeps it under a new name.",
    };
    let mut button = |tool, icon, hint| tool_button::action(ui, tool, icon, true, hint);
    let [new, open, save] = [
        button(Tool::New, Icon::Paper, &new),
        button(Tool::Open, Icon::Folder, &open),
        button(Tool::Save, Icon::Disk, &save),
    ];
    if new.clicked() {
        return Some(FileAsk::Wish(Wish::New));
    }
    if save.clicked() {
        return Some(FileAsk::Wish(Wish::Save));
    }
    if recent.is_empty() {
        return open.clicked().then_some(FileAsk::Wish(Wish::Open));
    }
    let shown = list(&open, PopupCloseBehavior::CloseOnClick)
        .width(open_list::WIDTH)
        .show(|ui| open_list::rows(ui, recent));
    Some(match shown?.inner? {
        Chosen::Browse => FileAsk::Wish(Wish::Open),
        Chosen::Project(path) => FileAsk::Wish(Wish::OpenFile(path)),
        Chosen::Clear => FileAsk::ClearRecent,
    })
}

/// The keys for the same, which mean nothing to a text box, so typing does not stop them.
fn file_keys(ctx: &egui::Context) -> Option<Wish> {
    if notices::is_open(ctx) {
        return None;
    }
    let with_shift = |modifiers: &Modifiers| modifiers.command && modifiers.shift && !modifiers.alt;
    let keys = [
        (Key::N, Wish::New),
        (Key::O, Wish::Open),
        (Key::S, Wish::Save),
    ];
    let mut pressed = keys
        .into_iter()
        .filter(|&(key, _)| went_down(ctx, key, Modifiers::command_only));
    let is_renaming = went_down(ctx, Key::S, with_shift);
    let wish = pressed.next().map(|(_, wish)| wish);
    wish.or(is_renaming.then_some(Wish::SaveAs))
}

fn history_tools(
    ui: &mut Ui,
    tools: &mut Tools,
    past: &Past,
    unit: LengthUnit,
) -> Option<KernelCommand> {
    let mut asked = None;
    let mut turn_button = |tool, icon, hint: Hint<'_>, turn: Option<Turn>, command| {
        let says = turn.map(|turn| describe_turn(past, turn, command == KernelCommand::Undo, unit));
        let purpose = says.as_deref().unwrap_or(hint.purpose);
        let hint = Hint { purpose, ..hint };
        if tool_button::action(ui, tool, icon, turn.is_some(), &hint).clicked() {
            asked = turn.map(|_| command);
        }
    };
    let hint = Hint {
        name: "Undo",
        key: Some("Ctrl+Z"),
        purpose: "There is nothing to undo.",
    };
    turn_button(Tool::Undo, Icon::Undo, hint, past.undo, KernelCommand::Undo);
    let hint = Hint {
        name: "Redo",
        key: Some("Ctrl+Y"),
        purpose: "There is nothing to redo.",
    };
    turn_button(Tool::Redo, Icon::Redo, hint, past.redo, KernelCommand::Redo);
    let hint = Hint {
        name: "History",
        key: Some("H"),
        purpose: "Lists every change, to switch any one of them off.",
    };
    let is_on = tools.show_history;
    if switch(ui, Tool::History, Icon::Clock, is_on, &hint).clicked() {
        tools.show_history = !is_on;
    }
    let hint = Hint {
        name: "Objects",
        key: Some("O"),
        purpose: "Lists every object, to select one or type its sizes.",
    };
    let is_on = tools.show_objects;
    if switch(ui, Tool::Objects, Icon::List, is_on, &hint).clicked() {
        tools.toggle_objects();
    }
    let hint = Hint {
        name: "Cut list",
        key: Some("K"),
        purpose: "Shows how to cut every part from sheets with the least waste.",
    };
    let is_on = tools.show_cut_list;
    if switch(ui, Tool::CutList, Icon::CutSheet, is_on, &hint).clicked() {
        tools.toggle_cut_list();
    }
    asked
}

/// The presses of the keys for Undo and Redo, which are for the text while something is typed.
fn turn_keys(ctx: &egui::Context) -> Vec<KernelCommand> {
    if owns_keyboard(ctx) {
        return Vec::new();
    }
    let asked = |event: &Event| {
        let Event::Key {
            key,
            pressed: true,
            modifiers,
            ..
        } = event
        else {
            return None;
        };
        match key {
            _ if !modifiers.command || modifiers.alt => None,
            Key::Z if !modifiers.shift => Some(KernelCommand::Undo),
            Key::Z | Key::Y => Some(KernelCommand::Redo),
            _ => None,
        }
    };
    ctx.input(|input| input.events.iter().filter_map(asked).collect())
}

fn divider(ui: &mut Ui) {
    let size = Vec2::new(DIVIDER_WIDTH, tool_button::SIZE);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let line = ui.visuals().widgets.noninteractive.bg_stroke;
    ui.painter()
        .vline(rect.center().x, rect.shrink(6.0).y_range(), line);
}

fn select_tool(ui: &mut Ui, tools: &mut Tools) {
    let hint = Hint {
        name: "Select",
        key: Some("V"),
        purpose: "Picks whole objects. Right-click one to move it or change its size.",
    };
    let is_on = tools.is_selecting();
    if switch(ui, Tool::Select, Icon::Pointer, is_on, &hint).clicked() {
        tools.toggle_select();
    }
}

fn shape_tools(ui: &mut Ui, tools: &mut Tools) {
    let boxes = Hint {
        name: "Box",
        key: Some("B"),
        purpose: "Adds a box to the work plane.",
    };
    let cylinders = Hint {
        name: "Cylinder",
        key: Some("C"),
        purpose: "Adds a cylinder to the work plane.",
    };
    for (kind, icon, hint) in [
        (ShapeKind::Box, Icon::Box, boxes),
        (ShapeKind::Cylinder, Icon::Cylinder, cylinders),
    ] {
        let is_on = tools.shape == Some(kind);
        if switch(ui, Tool::Shape(kind), icon, is_on, &hint).clicked() {
            tools.toggle_shape(kind);
        }
    }
}

fn plane_tools(ui: &mut Ui, tools: &mut Tools, followed: WorkPlane) {
    let plane = tools.locked_plane.unwrap_or(followed);
    let hint = Hint {
        name: &format!("Work plane: {}", plane.title()),
        key: None,
        purpose: "Chooses the sheet to work on.",
    };
    let button = icon_list(ui, Tool::Plane, Icon::Plane(plane), &hint);
    list(&button, PopupCloseBehavior::CloseOnClick)
        .width(PLANE_LIST_WIDTH)
        .show(|ui| plane_rows(ui, &mut tools.locked_plane));

    let is_locked = tools.locked_plane.is_some();
    let icon = if is_locked {
        Icon::ClosedPadlock
    } else {
        Icon::OpenPadlock
    };
    let hint = Hint {
        name: "Lock the plane",
        key: Some("L"),
        purpose: "Keeps the same sheet however you turn the view.",
    };
    if switch(ui, Tool::Lock, icon, is_locked, &hint).clicked() {
        tools.toggle_lock(followed);
    }
}

fn snap_tools(ui: &mut Ui, snap: &mut Snap, unit: LengthUnit) {
    let hint = Hint {
        name: "Snap",
        key: Some("N"),
        purpose: "Keeps to whole steps, and pulls objects together when you move them.",
    };
    if switch(ui, Tool::Snap, Icon::Magnet, snap.is_on, &hint).clicked() {
        snap.is_on = !snap.is_on;
    }
    let hint = Hint {
        name: "Snap step",
        key: None,
        purpose: "Sets how far apart the steps are.",
    };
    let step = snap.step.describe(unit);
    let button = text_list(ui, Tool::Step, &step, snap.is_on, &hint);
    // The list has a number to type in, which takes more than one click.
    list(&button, PopupCloseBehavior::CloseOnClickOutside).show(|ui| step_rows(ui, snap, unit));
}

fn view_tools(ui: &mut Ui, tools: &mut Tools) {
    let hint = Hint {
        name: "Stay above floor",
        key: Some("G"),
        purpose: "Stops the view going below the floor.",
    };
    let is_on = tools.stay_above_floor;
    if switch(ui, Tool::StayAboveFloor, Icon::EyeAboveFloor, is_on, &hint).clicked() {
        tools.stay_above_floor = !is_on;
    }
    let hint = Hint {
        name: "Show sizes",
        key: Some("M"),
        purpose: "Measures the object you are close to.",
    };
    let is_on = tools.show_sizes;
    if switch(ui, Tool::Sizes, Icon::Dimension, is_on, &hint).clicked() {
        tools.show_sizes = !is_on;
    }
    let hint = Hint {
        name: "Floor heights",
        key: Some("F"),
        purpose: "Says how far above the floor the object you are close to is, and any part of it that \
                  sticks out.",
    };
    let is_on = tools.show_heights;
    if switch(ui, Tool::Heights, Icon::HeightAboveFloor, is_on, &hint).clicked() {
        tools.show_heights = !is_on;
    }
}

/// A list that opens above a button when it is pressed.
fn list(button: &Response, close_behavior: PopupCloseBehavior) -> Popup<'static> {
    Popup::menu(button)
        .align(RectAlign::TOP_START)
        .close_behavior(close_behavior)
}

fn plane_rows(ui: &mut Ui, locked: &mut Option<WorkPlane>) {
    let mut row = |plane: Option<WorkPlane>, icon: Icon, name: &str, axes: &str| {
        let button = Button::selectable(*locked == plane, (icon_space(), name))
            .right_text(RichText::new(axes).weak());
        let button = ui.add(button);
        paint_row_icon(ui, &button, icon);
        if button.clicked() {
            *locked = plane;
            // The list closes by itself for the mouse, but not for the keyboard.
            ui.close();
        }
    };
    row(None, Icon::Eye, "Follow the view", "");
    for plane in WorkPlane::ALL {
        row(
            Some(plane),
            Icon::Plane(plane),
            plane.title(),
            plane.axis_names(),
        );
    }
}

/// Room at the start of a row for its icon.
pub fn icon_space() -> Atom<'static> {
    Atom::custom(egui::IdSalt::new("icon"), Vec2::splat(ROW_ICON_SIZE))
}

/// Draws the icon of a row in the room that there is for it.
pub fn paint_row_icon(ui: &Ui, row: &Response, icon: Icon) {
    let middle = ui.spacing().button_padding.x + ROW_ICON_SIZE / 2.0;
    let middle = row.rect.left_center() + Vec2::new(middle, 0.0);
    let square = Rect::from_center_size(middle, Vec2::splat(ROW_ICON_SIZE));
    let color = ui.visuals().text_color();
    icon.paint(ui.painter(), square, color, Accent::Plain);
}

fn step_rows(ui: &mut Ui, snap: &mut Snap, unit: LengthUnit) {
    let before = snap.step;
    length_box::pad_rows(ui);
    for index in 0..unit.snap_steps().len() {
        let step = Step::Preset(index);
        let row = Button::selectable(snap.step == step, step.describe(unit));
        if ui.add(row).clicked() {
            snap.step = step;
            snap.is_on = true;
            ui.close();
        }
    }
    let shown = snap.step.millimetres(unit);
    let entered = length_box::show(ui, shown, STEP_LIMITS.1, unit);
    let entered = entered.filter(|entered| entered.is_new);
    if let Some(step) = entered.and_then(|entered| Step::typed(entered.length)) {
        snap.step = step;
    }
    if snap.step != before {
        snap.is_on = true;
    }
}

#[cfg(test)]
mod tests {
    use egui::{Shape, vec2};

    use super::*;
    use crate::kernel::protocol::{BodyId, Row, RowState, StepId};
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::{SMALLEST_WINDOW, finish_typing, owns_pointer, to_color};

    /// A toolbar on a screen of its own, in a view that suits the front plane.
    struct Rig {
        screen: Screen,
        tools: Tools,
        unit: LengthUnit,
        past: Past,
        asked: Vec<KernelCommand>,
        wishes: Vec<Wish>,
        recent: Vec<Entry>,
        clears: usize,
    }

    impl Rig {
        fn new() -> Self {
            Self::in_unit(LengthUnit::Millimetre)
        }

        fn in_unit(unit: LengthUnit) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                tools: Tools::default(),
                unit,
                past: Past::default(),
                asked: Vec::new(),
                wishes: Vec::new(),
                recent: Vec::new(),
                clears: 0,
            };
            rig.with(|screen, ui| screen.settle(ui));
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let bar = show(
                    ctx,
                    &mut self.tools,
                    &self.past,
                    &self.recent,
                    WorkPlane::XZ,
                    self.unit,
                );
                self.clears += usize::from(bar.clears_recent);
                self.asked.extend(bar.asked);
                self.wishes.extend(bar.wish);
            });
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn tap(&mut self, tool: Tool) {
            let at = self.screen.widget(tool.id()).center();
            self.with(|screen, ui| screen.click_at(at, ui));
        }

        /// Everything the tooltip says.
        fn tip(&mut self, tool: Tool) -> Vec<String> {
            let at = self.screen.widget(tool.id()).center();
            self.with(|screen, ui| screen.hover(egui::pos2(9.0, 9.0), ui));
            let before = self.screen.words.len();
            self.with(|screen, ui| screen.hover(at, ui));
            let words = self.screen.words.split_off(before);
            words.into_iter().map(|(text, _)| text).collect()
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        fn type_in(&mut self, text: &str) {
            self.with(|screen, ui| screen.type_in(text, ui));
        }
    }

    #[test]
    fn choosing_a_plane_locks_it_even_when_it_already_suits_the_view() {
        for (words, plane) in [
            ("Floor", WorkPlane::XY),
            ("Front", WorkPlane::XZ),
            ("Side", WorkPlane::YZ),
        ] {
            let mut rig = Rig::new();
            assert_eq!(rig.tools.locked_plane, None);
            rig.tap(Tool::Plane);
            assert!(rig.screen.shows("XY") && rig.screen.shows("YZ"));
            rig.click(words);
            assert_eq!(rig.tools.locked_plane, Some(plane));
            assert!(!rig.screen.shows("Follow the view"), "the list stays open");
        }
    }

    #[test]
    fn choosing_a_plane_with_the_keyboard_closes_the_list_too() {
        let mut rig = Rig::new();
        rig.tap(Tool::Plane);
        rig.press(Key::ArrowDown);
        rig.press(Key::Enter);
        rig.with(|screen, ui| screen.settle(ui));
        assert!(!rig.screen.shows("Follow the view"), "the list stays open");
    }

    #[test]
    fn following_the_view_again_unlocks_the_plane() {
        let mut rig = Rig::new();
        rig.tools.locked_plane = Some(WorkPlane::YZ);
        rig.with(|screen, ui| screen.settle(ui));
        rig.tap(Tool::Plane);
        rig.click("Follow the view");
        assert_eq!(rig.tools.locked_plane, None);
    }

    #[test]
    fn the_lock_holds_the_plane_that_suits_the_view() {
        for use_key in [false, true] {
            let mut rig = Rig::new();
            let switch = |rig: &mut Rig| {
                if use_key {
                    rig.press(LOCK_KEY);
                } else {
                    rig.tap(Tool::Lock);
                }
            };
            switch(&mut rig);
            assert_eq!(rig.tools.locked_plane, Some(WorkPlane::XZ));
            switch(&mut rig);
            assert_eq!(rig.tools.locked_plane, None);
        }
    }

    #[test]
    fn snapping_is_switched_by_its_button_or_its_key() {
        let mut rig = Rig::new();
        assert!(rig.tools.snap.is_on);
        rig.tap(Tool::Snap);
        assert!(!rig.tools.snap.is_on);
        rig.press(SNAP_KEY);
        assert!(rig.tools.snap.is_on);
    }

    #[test]
    fn the_object_list_is_switched_by_its_button_or_its_key() {
        let mut rig = Rig::new();
        rig.tap(Tool::Objects);
        assert!(rig.tools.show_objects);
        rig.press(OBJECTS_KEY);
        assert!(!rig.tools.show_objects);
        let open = key_event(Key::O, true, Modifiers::COMMAND);
        rig.with(|screen, ui| screen.frame(vec![open], ui));
        assert!(!rig.tools.show_objects, "that opens a project");
    }

    #[test]
    fn the_cut_list_is_switched_by_its_button_or_its_key_and_replaces_the_object_list() {
        let mut rig = Rig::new();
        rig.tap(Tool::Objects);
        rig.tap(Tool::CutList);
        assert!(rig.tools.show_cut_list && !rig.tools.show_objects);
        rig.press(OBJECTS_KEY);
        assert!(!rig.tools.show_cut_list && rig.tools.show_objects);
        for is_shown in [true, false] {
            rig.press(CUT_LIST_KEY);
            assert_eq!(rig.tools.show_cut_list, is_shown);
        }
    }

    #[test]
    fn select_is_switched_by_its_button_or_its_key_and_waits_for_a_shape() {
        let mut rig = Rig::new();
        rig.tap(Tool::Select);
        assert!(rig.tools.is_selecting());
        rig.press(BOX_KEY);
        assert!(!rig.tools.is_selecting() && rig.tools.shape.is_some());
        rig.tools.shape = None;
        assert!(
            rig.tools.is_selecting(),
            "back to it once the shape is placed"
        );
        rig.press(SELECT_KEY);
        assert!(!rig.tools.is_selecting());
        // In the middle of a shape, it means to stop adding that.
        rig.press(CYLINDER_KEY);
        rig.press(SELECT_KEY);
        assert!(rig.tools.is_selecting() && rig.tools.shape.is_none());
    }

    /// A box that was added, and a move of it that was undone.
    fn past() -> Past {
        let row = |step, command, state| Row {
            step: StepId(step),
            command,
            name: "box 1".into(),
            others: Vec::new(),
            is_raised: false,
            state,
        };
        let body = BodyId(6);
        let by = glam::DVec3::X * 40.0;
        let rows = vec![
            row(0, KernelCommand::SnapToFloor { body }, RowState::InEffect),
            row(1, KernelCommand::MoveBody { body, by }, RowState::Undone),
        ];
        Past {
            rows,
            undo: Some(Turn::Edit(StepId(0))),
            redo: Some(Turn::Edit(StepId(1))),
            ..Past::default()
        }
    }

    #[test]
    fn the_project_has_three_buttons_and_the_usual_keys() {
        let mut rig = Rig::new();
        for tool in [Tool::New, Tool::Open, Tool::Save] {
            rig.tap(tool);
        }
        assert_eq!(rig.wishes, [Wish::New, Wish::Open, Wish::Save]);
        let ctrl = Modifiers::COMMAND;
        for (key, modifiers, expected) in [
            (Key::N, ctrl, Some(Wish::New)),
            (Key::O, ctrl, Some(Wish::Open)),
            (Key::S, ctrl, Some(Wish::Save)),
            (Key::S, ctrl | Modifiers::SHIFT, Some(Wish::SaveAs)),
            (Key::S, ctrl | Modifiers::ALT, None),
            (Key::S, Modifiers::NONE, None),
            (Key::O, Modifiers::NONE, None),
        ] {
            let mut rig = Rig::new();
            rig.with(|screen, ui| screen.frame(vec![press(key, modifiers)], ui));
            assert_eq!(rig.wishes, Vec::from_iter(expected), "{key:?}");
            assert!(rig.tools.snap.is_on, "Ctrl+N is not N");
        }
    }

    fn entry(name: &str, folder: &str) -> Entry {
        Entry {
            name: name.into(),
            folder: folder.into(),
            path: format!("C:/{folder}/{name}.icad").into(),
        }
    }

    /// With two projects to choose from, and the list open.
    fn listed() -> Rig {
        let mut rig = Rig::new();
        rig.recent = vec![entry("Bench", "Work"), entry("Chair", "Work")];
        rig.with(|screen, ui| screen.settle(ui));
        rig.tap(Tool::Open);
        rig.with(|screen, ui| screen.settle(ui));
        rig
    }

    #[test]
    fn open_lists_the_latest_projects_once_there_are_any() {
        let chair = Wish::OpenFile("C:/Work/Chair.icad".into());
        for (words, wishes, clears) in [
            ("Chair\nWork", vec![chair.clone()], 0),
            ("Browse…", vec![Wish::Open], 0),
            ("Clear this list", vec![], 1),
        ] {
            let mut rig = listed();
            assert_eq!(rig.wishes, [], "nothing is chosen yet");
            rig.click(words);
            assert_eq!((rig.wishes.clone(), rig.clears), (wishes, clears));
            rig.with(|screen, ui| screen.settle(ui));
            assert!(!rig.screen.shows("Browse…"), "the list stays open");
        }
        // Pointing at one tells all of where it is.
        let mut rig = listed();
        let row = rig.screen.find("Chair\nWork", 0);
        rig.with(|screen, ui| screen.hover(row, ui));
        assert!(rig.screen.shows("C:/Work/Chair.icad"));
        // The keys work as well, and Ctrl+O never needs the list.
        let mut rig = listed();
        (0..3).for_each(|_| rig.press(Key::ArrowDown));
        rig.press(Key::Enter);
        assert_eq!(rig.wishes, [chair]);
        let mut rig = listed();
        rig.press(Key::Escape);
        rig.with(|screen, ui| screen.settle(ui));
        assert!(!rig.screen.shows("Browse…"));
        let open = press(Key::O, Modifiers::COMMAND);
        rig.with(|screen, ui| screen.frame(vec![open], ui));
        assert_eq!(rig.wishes, [Wish::Open]);
    }

    #[test]
    fn the_list_of_projects_fits_every_window() {
        let long = "A very long name for a project, as some people like to have";
        let folder = r"D:\Somewhere\deep\down\in\a\great\many\folders\of\folders\Timber";
        let mut rig = Rig::new();
        rig.recent = (0..8).map(|_| entry(long, folder)).collect();
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            rig.screen.size = size;
            rig.with(|screen, ui| screen.settle(ui));
            rig.tap(Tool::Open);
            rig.with(|screen, ui| screen.settle(ui));
            let first = rig.screen.space_of("Browse…", 0);
            let last = rig.screen.space_of("Clear this list", 0);
            let bar = rig.screen.area(toolbar_id());
            assert!(first.top() > 0.0 && last.bottom() < bar.top(), "{size:?}");
            let rows = rig.screen.words.iter();
            let mut rows = rows.filter(|(words, _)| words.contains("Timber"));
            let (words, row) = rows.next().expect("a project").clone();
            assert!(
                words.starts_with("A very long") && words.contains("…\n…"),
                "{words}"
            );
            assert!(row.width() < open_list::WIDTH, "{row:?}");
            let shown = rig.screen.words.iter();
            let shown = shown.filter(|(words, _)| words.contains("Timber")).count();
            assert!(size.y < 500.0 || shown == 8);
            rig.press(Key::Escape);
        }
    }

    #[test]
    fn a_project_can_be_saved_in_the_middle_of_typing() {
        let mut rig = Rig::new();
        rig.tap(Tool::Step);
        let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
        rig.with(|screen, ui| screen.click_at(own, ui));
        assert!(owns_keyboard(&rig.screen.ctx));
        let save = press(Key::S, Modifiers::COMMAND);
        rig.with(|screen, ui| screen.frame(vec![save], ui));
        assert_eq!(rig.wishes, [Wish::Save]);
        // What was typed so far has to be entered first.
        rig.type_in("0.5");
        assert!(finish_typing(&rig.screen.ctx));
        rig.with(|screen, ui| screen.frame(vec![], ui));
        assert_eq!(rig.tools.snap.step, Step::Own(0.5));
        assert!(!finish_typing(&rig.screen.ctx));
    }

    #[test]
    fn undo_and_redo_are_asked_for_with_a_button_while_there_is_something_to_do() {
        let mut rig = Rig::new();
        rig.tap(Tool::Undo);
        rig.tap(Tool::Redo);
        assert_eq!(rig.asked, []);
        rig.past = past();
        rig.tap(Tool::Undo);
        assert_eq!(rig.asked, [KernelCommand::Undo]);
        rig.tap(Tool::Redo);
        assert_eq!(rig.asked, [KernelCommand::Undo, KernelCommand::Redo]);
    }

    #[test]
    fn undo_and_redo_have_the_usual_keys_and_count_each_press() {
        use KernelCommand::{Redo, Undo};
        let both = Modifiers::COMMAND | Modifiers::SHIFT;
        let ctrl = Modifiers::COMMAND;
        for (keys, expected) in [
            (vec![(Key::Z, ctrl)], vec![Undo]),
            (vec![(Key::Y, ctrl)], vec![Redo]),
            (vec![(Key::Z, both)], vec![Redo]),
            (
                vec![(Key::Z, ctrl), (Key::Z, ctrl), (Key::Y, ctrl)],
                vec![Undo, Undo, Redo],
            ),
            (
                vec![(Key::Z, Modifiers::NONE), (Key::Y, Modifiers::NONE)],
                vec![],
            ),
            (vec![(Key::Z, ctrl | Modifiers::ALT)], vec![]),
        ] {
            let mut rig = Rig::new();
            rig.past = past();
            let events = keys.iter().map(|&(key, modifiers)| press(key, modifiers));
            let events = events.collect();
            rig.with(|screen, ui| screen.frame(events, ui));
            assert_eq!(rig.asked, expected, "{keys:?}");
        }
    }

    #[test]
    fn a_text_box_keeps_its_own_undo() {
        let mut rig = Rig::new();
        rig.past = past();
        rig.tap(Tool::Step);
        let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
        rig.with(|screen, ui| screen.click_at(own, ui));
        let undo = press(Key::Z, Modifiers::COMMAND);
        rig.with(|screen, ui| screen.frame(vec![undo], ui));
        assert_eq!(rig.asked, []);
    }

    #[test]
    fn undo_and_redo_say_what_they_are_about_to_do() {
        let mut rig = Rig::new();
        assert!(
            rig.tip(Tool::Undo)
                .contains(&"There is nothing to undo.".to_owned())
        );
        assert!(
            rig.tip(Tool::Redo)
                .contains(&"There is nothing to redo.".to_owned())
        );
        rig.past = past();
        let tip = rig.tip(Tool::Undo);
        assert_eq!(tip, ["Undo", "Ctrl+Z", "Takes back: Snap box 1 to floor."]);
        let tip = rig.tip(Tool::Redo);
        assert_eq!(tip, ["Redo", "Ctrl+Y", "Does again: Move box 1, X +40 mm."]);
    }

    #[test]
    fn the_history_is_opened_and_closed_by_its_button_or_its_key() {
        let mut rig = Rig::new();
        assert!(!rig.tools.show_history);
        rig.tap(Tool::History);
        assert!(rig.tools.show_history);
        rig.press(HISTORY_KEY);
        assert!(!rig.tools.show_history);
    }

    #[test]
    fn a_step_is_chosen_from_the_list() {
        let mut rig = Rig::new();
        rig.tap(Tool::Step);
        rig.click("5 mm");
        assert_eq!(rig.tools.snap.step, Step::Preset(2));
        assert!(rig.screen.shows("5 mm") && !rig.screen.shows("10 mm"));
        let mut inches = Rig::in_unit(LengthUnit::Inch);
        inches.tap(Tool::Step);
        inches.click("1/4 in");
        assert_eq!(inches.tools.snap.step, Step::Preset(2));
    }

    #[test]
    fn choosing_a_step_turns_snapping_back_on() {
        let mut rig = Rig::new();
        rig.press(SNAP_KEY);
        rig.tap(Tool::Step);
        rig.click("10 mm");
        assert!(rig.tools.snap.is_on);
    }

    #[test]
    fn a_step_can_be_typed() {
        for (unit, typed, expected) in [
            (LengthUnit::Millimetre, "0.5", 0.5),
            (LengthUnit::Inch, "0.3", 7.62),
        ] {
            let mut rig = Rig::in_unit(unit);
            rig.tap(Tool::Step);
            let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
            rig.with(|screen, ui| screen.click_at(own, ui));
            assert!(owns_keyboard(&rig.screen.ctx), "1 must not mean the top");
            rig.type_in(typed);
            assert_eq!(rig.tools.snap.step, Step::Preset(1), "not finished yet");
            rig.press(Key::Enter);
            rig.with(|screen, ui| screen.settle(ui));
            let step = rig.tools.snap.step.millimetres(unit);
            assert!((step - expected).abs() < 1e-9, "{step}");
            assert!(!rig.screen.shows("Your own"), "the list stays open");
            assert!(
                !owns_keyboard(&rig.screen.ctx),
                "keys move the camera again"
            );
            let shown = format!("{typed} {}", unit.symbol());
            assert!(rig.screen.shows(&shown), "{:?}", rig.screen.words);
        }
    }

    #[test]
    fn escape_or_an_unusable_number_keeps_the_step() {
        for (typed, finish) in [("7", Key::Escape), ("0", Key::Enter), ("x", Key::Enter)] {
            let mut rig = Rig::new();
            rig.tap(Tool::Step);
            let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
            rig.with(|screen, ui| screen.click_at(own, ui));
            rig.type_in(typed);
            rig.press(finish);
            rig.with(|screen, ui| screen.settle(ui));
            assert_eq!(rig.tools.snap.step, Step::Preset(1), "after {typed}");
            assert!(!rig.screen.shows("Your own"), "the list stays open");
            assert!(
                !owns_keyboard(&rig.screen.ctx),
                "keys move the camera again"
            );
        }
    }

    #[test]
    fn clicking_away_keeps_what_was_typed() {
        let mut rig = Rig::new();
        rig.tap(Tool::Step);
        let own = rig.screen.find("Your own", 0) + vec2(70.0, 0.0);
        rig.with(|screen, ui| screen.click_at(own, ui));
        rig.type_in("7");
        rig.with(|screen, ui| screen.click_at(egui::pos2(300.0, 200.0), ui));
        assert_eq!(rig.tools.snap.step, Step::Own(7.0));
        assert!(!rig.screen.shows("Your own"));
        assert!(
            !owns_keyboard(&rig.screen.ctx),
            "keys move the camera again"
        );
    }

    #[test]
    fn an_open_list_keeps_the_pointer_from_the_viewport() {
        let mut rig = Rig::new();
        rig.tap(Tool::Plane);
        let row = rig.screen.find("Side", 0);
        assert!(owns_pointer(&rig.screen.ctx, row));
    }

    #[test]
    fn planes_are_pictured_in_the_colours_of_their_sheets() {
        let mut rig = Rig::new();
        rig.tap(Tool::Plane);
        // New panels and lists fade in.
        for _ in 0..5 {
            rig.with(|screen, ui| screen.settle(ui));
        }
        let button = rig.screen.widget(Tool::Plane.id());
        let row = |words| {
            let at = rig.screen.find(words, 0);
            Rect::from_center_size(at, vec2(150.0, 16.0))
        };
        for (place, plane) in [
            (button, WorkPlane::XZ),
            (row("Floor"), WorkPlane::XY),
            (row("Front"), WorkPlane::XZ),
            (row("Side"), WorkPlane::YZ),
        ] {
            let colors: Vec<_> = rig
                .screen
                .shapes
                .iter()
                .filter_map(|shape| match shape {
                    Shape::Circle(end) if place.contains(end.center) => Some(end.fill),
                    _ => None,
                })
                .collect();
            assert!(!colors.is_empty(), "{plane:?} has no picture");
            let expected = to_color(plane.normal().color());
            assert!(colors.iter().all(|&color| color == expected), "{plane:?}");
        }
    }

    #[test]
    fn a_tooltip_gives_the_name_the_key_and_the_state() {
        let mut rig = Rig::new();
        for (tool, name, key, state) in [
            (Tool::Plane, "Work plane: Front", None, None),
            (Tool::Lock, "Lock the plane", Some("L"), Some("Now off.")),
            (Tool::Snap, "Snap", Some("N"), Some("Now on.")),
            (Tool::Step, "Snap step", None, None),
            (
                Tool::StayAboveFloor,
                "Stay above floor",
                Some("G"),
                Some("Now off."),
            ),
            (Tool::Sizes, "Show sizes", Some("M"), Some("Now on.")),
            (Tool::Heights, "Floor heights", Some("F"), Some("Now on.")),
        ] {
            let tip = rig.tip(tool);
            let says = |words: &str| tip.iter().any(|shown| shown == words);
            assert!(says(name), "{tool:?}: {tip:?}");
            assert!(key.is_none_or(says), "{tool:?}: {tip:?}");
            assert_eq!(tip.len(), 2 + usize::from(key.is_some()), "{tip:?}");
            let purpose = &tip[tip.len() - 1];
            assert!(purpose.len() > 20 && state.is_none_or(|state| purpose.ends_with(state)));
        }
    }

    #[test]
    fn a_tooltip_waits_for_the_pointer_to_rest_and_makes_way_for_a_list() {
        let mut rig = Rig::new();
        let at = rig.screen.widget(Tool::Step.id()).center();
        rig.with(|screen, ui| screen.frame(vec![Event::PointerMoved(at)], ui));
        rig.with(|screen, ui| screen.settle(ui));
        assert!(!rig.screen.shows("Snap step"), "too soon");
        rig.tap(Tool::Step);
        rig.with(|screen, ui| screen.hover(at, ui));
        assert!(rig.screen.shows("Your own") && !rig.screen.shows("Snap step"));
    }

    #[test]
    fn a_switch_looks_different_when_it_is_on() {
        let mut rig = Rig::new();
        let button = rig.screen.widget(Tool::Lock.id());
        let look = |rig: &mut Rig| -> Vec<Shape> {
            rig.with(|screen, ui| screen.settle(ui));
            let shapes = rig.screen.shapes.iter();
            let within = |shape: &&Shape| button.contains_rect(shape.visual_bounding_rect());
            shapes.filter(within).cloned().collect()
        };
        let off = look(&mut rig);
        rig.press(LOCK_KEY);
        assert_ne!(look(&mut rig), off);
    }

    #[test]
    fn the_toolbar_sits_on_the_bottom_edge_of_every_window() {
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            let mut rig = Rig::in_unit(LengthUnit::Metre);
            rig.tools.snap.step = Step::Own(1234.567);
            rig.screen.size = size;
            rig.with(|screen, ui| screen.settle(ui));
            let area = rig.screen.area(toolbar_id());
            assert_eq!(area.bottom(), size.y);
            assert!(area.left() > 0.0 && area.height() < 60.0, "{area:?}");
            assert!((area.center().x - size.x / 2.0).abs() < 1.0);
        }
    }

    #[test]
    fn heights_are_switched_by_the_button_and_the_key_apart_from_sizes() {
        let mut rig = Rig::new();
        assert!(rig.tools.show_heights, "to begin with");
        rig.tap(Tool::Heights);
        assert!(!rig.tools.show_heights && rig.tools.show_sizes);
        rig.press(HEIGHTS_KEY);
        assert!(rig.tools.show_heights && rig.tools.show_sizes);
        rig.tap(Tool::Sizes);
        assert!(rig.tools.show_heights && !rig.tools.show_sizes);
    }

    /// Whether sizes are shown after some key presses, starting from when they are.
    fn shown_after(events: Vec<Event>, while_typing: bool) -> bool {
        let mut screen = Screen::new(vec2(1280.0, 800.0));
        let (mut tools, mut text) = (Tools::default(), String::new());
        for events in [vec![], vec![], events] {
            screen.frame(events, &mut |ctx| {
                let unit = LengthUnit::Millimetre;
                show(ctx, &mut tools, &Past::default(), &[], WorkPlane::XY, unit);
                if while_typing {
                    egui::Window::new("Rename").show(ctx, |ui| {
                        ui.text_edit_singleline(&mut text).request_focus();
                    });
                }
            });
        }
        tools.show_sizes
    }

    fn press(key: Key, modifiers: Modifiers) -> Event {
        key_event(key, true, modifiers)
    }

    #[test]
    fn m_switches_sizes_once_for_each_press() {
        let press = press(Key::M, Modifiers::NONE);
        let release = key_event(Key::M, false, Modifiers::NONE);
        let held = vec![press.clone(), press.clone(), press.clone()];
        let twice = vec![press.clone(), release, press.clone()];
        assert!(!shown_after(vec![press], false));
        assert!(!shown_after(held, false));
        assert!(shown_after(twice, false));
    }

    #[test]
    fn other_uses_of_the_keyboard_leave_sizes_alone() {
        assert!(shown_after(vec![], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::CTRL)], false));
        assert!(shown_after(vec![press(Key::G, Modifiers::NONE)], false));
        assert!(shown_after(vec![press(Key::M, Modifiers::NONE)], true));
    }
}
