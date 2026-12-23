//! Button in the top right corner that opens the settings for the sheet and its unit.

use egui::{Align2, Key, Vec2};
use glam::DVec2;

use super::{BACKDROP, CORNER_WIDTH, MARGIN, PANEL_GAP, to_color};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::guides::OVERHANG_COLOR;
use crate::workspace::{SIDE_LIMITS, Workspace};

#[derive(Default)]
pub struct WorkspacePanel {
    is_open: bool,
    /// While on, the viewport redraws continuously so the figures stay live.
    pub show_stats: bool,
    /// The size each side's edit began from, while it is being typed or dragged.
    editing: [Option<DVec2>; 2],
}

pub const BUTTON_HEIGHT: f32 = 28.0;
const PADDING: i8 = 10;
const NUMBER_SIZE: Vec2 = Vec2::new(84.0, 20.0);
/// How much of its own length a side changes by for each point dragged.
const DRAG_RATE: f64 = 0.005;

pub fn panel_id() -> egui::Id {
    egui::Id::unique("workspace panel")
}

pub fn button_id() -> egui::Id {
    egui::Id::unique("workspace button")
}

impl WorkspacePanel {
    pub fn new(show_stats: bool) -> Self {
        Self {
            show_stats,
            ..Default::default()
        }
    }

    /// Whether a size is part way through being typed or dragged.
    pub fn is_editing(&self) -> bool {
        self.editing.iter().any(Option::is_some)
    }

    /// Draws the button, and the panel while it is open, applying any changes made there.
    pub fn show(
        &mut self,
        ctx: &egui::Context,
        workspace: &mut Workspace,
        bodies: &[FloorContact],
    ) {
        // Escape first abandons an edit or closes the list of units.
        let escape_is_free = !self.is_editing() && !egui::Popup::is_any_open(ctx);
        let escaped = escape_is_free && ctx.input(|input| input.key_pressed(Key::Escape));
        if self.button(ctx).clicked() || (escaped && self.is_open) {
            self.is_open = !self.is_open;
            // Closing the panel ends any edit there, keeping what was entered.
            self.editing = Default::default();
        }
        if self.is_open {
            egui::Area::new(panel_id())
                .anchor(
                    Align2::RIGHT_TOP,
                    Vec2::new(-MARGIN - CORNER_WIDTH - PANEL_GAP, MARGIN),
                )
                .show(ctx, |ui| {
                    egui::Frame::new()
                        .fill(BACKDROP)
                        .corner_radius(8)
                        .inner_margin(PADDING)
                        .show(ui, |ui| self.controls(ui, workspace, bodies));
                });
        }
    }

    fn button(&self, ctx: &egui::Context) -> egui::Response {
        egui::Area::new(button_id())
            .anchor(Align2::RIGHT_TOP, Vec2::new(-MARGIN, MARGIN))
            .show(ctx, |ui| {
                let button = egui::Button::new("Workspace").selected(self.is_open);
                ui.add_sized(Vec2::new(CORNER_WIDTH, BUTTON_HEIGHT), button)
            })
            .inner
    }

    fn controls(&mut self, ui: &mut egui::Ui, workspace: &mut Workspace, bodies: &[FloorContact]) {
        egui::Grid::new("workspace settings")
            .num_columns(2)
            .spacing([16.0, 8.0])
            .show(ui, |ui| {
                self.side(ui, workspace, Axis::X, "Width X");
                ui.end_row();
                self.side(ui, workspace, Axis::Y, "Depth Y");
                ui.end_row();
                ui.label("Units");
                egui::ComboBox::from_id_salt("unit")
                    .width(NUMBER_SIZE.x)
                    .selected_text(workspace.unit.symbol())
                    .show_ui(ui, |ui| {
                        for unit in LengthUnit::ALL {
                            ui.selectable_value(&mut workspace.unit, unit, unit.symbol());
                        }
                    });
                ui.end_row();
            });
        ui.checkbox(&mut workspace.keep_proportions, "Keep proportions");
        let fit = ui.add_enabled(!bodies.is_empty(), egui::Button::new("Fit to objects"));
        if fit.clicked() {
            *workspace = workspace.fitted(bodies.iter().map(|body| body.bounds));
        }
        ui.checkbox(&mut self.show_stats, "Show frame stats");
        // Last, so that its coming and going never disturbs a number being typed.
        if let Some(warning) = warning(workspace, bodies) {
            ui.colored_label(to_color(OVERHANG_COLOR), warning);
        }
    }

    /// A number to type or drag for one side.
    fn side(&mut self, ui: &mut egui::Ui, workspace: &mut Workspace, axis: Axis, name: &str) {
        let index = axis as usize;
        let (unit, scale) = (workspace.unit, workspace.unit.millimetres());
        // Typing 300 passes through 3 and 30, so every change is worked out from the start.
        let start = Workspace {
            size: self.editing[index].unwrap_or(workspace.size),
            ..*workspace
        };
        let mut length = |entered: Option<f64>| {
            if let Some(length) = entered.map(|entered| entered * scale)
                && length.is_finite()
            {
                // The number shown is rounded, so seeing it again does not mean a new size.
                let unchanged = unit.figure(length) == unit.figure(start.size[index]);
                workspace.size = if unchanged {
                    start.size
                } else {
                    start.resized(index, length).size
                };
            }
            workspace.size[index] / scale
        };
        let speed = length(None) * DRAG_RATE;

        let name = ui.colored_label(to_color(axis.color()), name);
        let response = ui
            .add(
                egui::DragValue::from_get_set(length)
                    .speed(speed)
                    .range(SIDE_LIMITS.0 / scale..=SIDE_LIMITS.1 / scale)
                    .clamp_existing_to_range(false)
                    .custom_formatter(|value, _| unit.figure(value * scale))
                    .min_size(NUMBER_SIZE),
            )
            .labelled_by(name.id);

        let is_active = response.has_focus() || response.dragged();
        let was_active = self.editing[index].is_some();
        if was_active && !is_active && ui.input(|input| input.key_pressed(Key::Escape)) {
            workspace.size = start.size;
        }
        self.editing[index] = is_active.then_some(start.size);
    }
}

fn warning(workspace: &Workspace, bodies: &[FloorContact]) -> Option<String> {
    let count = bodies
        .iter()
        .filter(|body| workspace.overhang(body.bounds).is_some())
        .count();
    match count {
        0 => None,
        1 => Some("1 object hangs over the edge".to_owned()),
        _ => Some(format!("{count} objects hang over the edge")),
    }
}

#[cfg(test)]
mod tests {
    use egui::{Event, Modifiers, PointerButton, Pos2, RawInput, Rect, Shape, pos2, vec2};
    use glam::Vec3;

    use super::*;
    use crate::ui::{owns_keyboard, owns_pointer};
    use crate::viewport::mesh::Mesh;

    /// An open panel on a screen of its own, worked by finding the words on it.
    struct Rig {
        ctx: egui::Context,
        panel: WorkspacePanel,
        workspace: Workspace,
        bodies: Vec<FloorContact>,
        screen: Vec2,
        words: Vec<(String, Rect)>,
    }

    impl Rig {
        fn new(workspace: Workspace) -> Self {
            let mut rig = Self {
                ctx: egui::Context::default(),
                panel: WorkspacePanel::default(),
                workspace,
                bodies: Vec::new(),
                screen: vec2(1280.0, 800.0),
                words: Vec::new(),
            };
            rig.settle();
            rig.click("Workspace", 0);
            rig
        }

        /// Whether the panel is open, judging by what can be seen.
        fn is_open(&self) -> bool {
            self.shows("Units")
        }

        fn area(&self, id: egui::Id) -> Rect {
            self.ctx
                .memory(|memory| memory.area_rect(id))
                .expect("shown")
        }

        fn sized(x: f64, y: f64, unit: LengthUnit, keep_proportions: bool) -> Self {
            Self::new(Workspace {
                size: DVec2::new(x, y),
                unit,
                keep_proportions,
            })
        }

        fn frame(&mut self, events: Vec<Event>) {
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, self.screen)),
                events,
                ..Default::default()
            };
            let mut output = self.ctx.run_pass(input, |ctx| {
                self.panel.show(ctx, &mut self.workspace, &self.bodies);
            });
            output.textures_delta.clear();
            self.words = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Text(text) => {
                        Some((text.galley.text().to_owned(), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
        }

        fn settle(&mut self) {
            for _ in 0..3 {
                self.frame(vec![]);
            }
        }

        fn shows(&self, words: &str) -> bool {
            self.words.iter().any(|(shown, _)| shown == words)
        }

        /// Where some words are, counting from the top if they appear more than once.
        fn find(&self, words: &str, index: usize) -> Pos2 {
            let mut found: Vec<_> = self
                .words
                .iter()
                .filter(|(shown, _)| shown == words)
                .map(|(_, rect)| rect.center())
                .collect();
            found.sort_by(|a, b| a.y.total_cmp(&b.y));
            *found
                .get(index)
                .unwrap_or_else(|| panic!("no {words:?} in {:?}", self.words))
        }

        fn button(at: Pos2, pressed: bool) -> Event {
            Event::PointerButton {
                pos: at,
                button: PointerButton::Primary,
                pressed,
                modifiers: Modifiers::NONE,
            }
        }

        fn click_at(&mut self, at: Pos2) {
            self.frame(vec![Event::PointerMoved(at)]);
            self.frame(vec![Self::button(at, true)]);
            self.frame(vec![Self::button(at, false)]);
            self.settle();
        }

        fn click(&mut self, words: &str, index: usize) {
            self.click_at(self.find(words, index));
        }

        fn press(&mut self, key: Key) {
            for pressed in [true, false] {
                self.frame(vec![Event::Key {
                    key,
                    physical_key: None,
                    pressed,
                    repeat: false,
                    modifiers: Modifiers::NONE,
                }]);
            }
        }

        fn type_in(&mut self, text: &str) {
            for letter in text.chars() {
                self.frame(vec![Event::Text(letter.to_string())]);
            }
        }
    }

    #[test]
    fn a_typed_size_shows_as_it_is_typed_and_enter_finishes() {
        let mut rig = Rig::new(Workspace::default());
        rig.click("250", 1);
        assert!(rig.panel.is_editing());
        assert!(owns_keyboard(&rig.ctx), "3 must not mean the front view");
        let mut seen = Vec::new();
        for letter in ["3", "0", "0"] {
            rig.type_in(letter);
            seen.push(rig.workspace.size.y);
        }
        assert_eq!(seen, [3.0, 30.0, 300.0]);
        rig.press(Key::Enter);
        rig.settle();
        assert_eq!(rig.workspace.size, DVec2::new(250.0, 300.0));
        assert!(!rig.panel.is_editing());
        assert!(!owns_keyboard(&rig.ctx), "keys move the camera again");
    }

    #[test]
    fn proportions_survive_the_sizes_passed_through_while_typing() {
        let mut rig = Rig::sized(300.0, 200.0, LengthUnit::Millimetre, true);
        rig.click("300", 0);
        rig.type_in("600");
        rig.press(Key::Enter);
        rig.settle();
        assert!(
            rig.workspace
                .size
                .abs_diff_eq(DVec2::new(600.0, 400.0), 1e-9)
        );
    }

    #[test]
    fn escape_puts_the_size_back() {
        let mut rig = Rig::sized(300.0, 200.0, LengthUnit::Inch, true);
        let before = rig.workspace;
        rig.click("11.811", 0);
        rig.type_in("9");
        assert_ne!(rig.workspace, before);
        rig.press(Key::Escape);
        rig.settle();
        assert_eq!(rig.workspace, before);
    }

    #[test]
    fn visiting_the_boxes_changes_nothing() {
        for unit in LengthUnit::ALL {
            let mut rig = Rig::sized(250.0, 101.123456, unit, true);
            let before = rig.workspace;
            for _ in 0..8 {
                rig.press(Key::Tab);
                rig.settle();
                assert_eq!(rig.workspace, before, "{unit:?}");
            }
            rig.click(&unit.figure(250.0), 0);
            rig.click_at(pos2(600.0, 200.0));
            assert_eq!(rig.workspace, before, "{unit:?}");
        }
    }

    #[test]
    fn fractions_can_be_typed_in_large_units() {
        for (unit, typed, expected) in [
            (LengthUnit::Metre, "0.5", 500.0),
            (LengthUnit::Inch, "9.05", 229.87),
        ] {
            let mut rig = Rig::sized(300.0, 200.0, unit, false);
            rig.click(&unit.figure(300.0), 0);
            rig.type_in(typed);
            assert!(rig.shows(typed), "{:?}", rig.words);
            rig.press(Key::Enter);
            rig.settle();
            assert!((rig.workspace.size.x - expected).abs() < 1e-9);
        }
    }

    #[test]
    fn nonsense_and_extremes_leave_a_usable_size() {
        for typed in ["-5", "0", "1e99", "nan", "inf", "abc", "."] {
            let mut rig = Rig::new(Workspace::default());
            rig.click("250", 0);
            rig.type_in(typed);
            rig.press(Key::Enter);
            rig.settle();
            let x = rig.workspace.size.x;
            assert!((SIDE_LIMITS.0..=SIDE_LIMITS.1).contains(&x), "{typed}: {x}");
        }
    }

    #[test]
    fn dragging_a_number_resizes_and_stays_off_the_viewport() {
        let mut rig = Rig::new(Workspace::default());
        let from = rig.find("250", 0);
        rig.frame(vec![Event::PointerMoved(from)]);
        rig.frame(vec![Rig::button(from, true)]);
        for step in 1..=20 {
            let at = from + vec2(5.0 * step as f32, -4.0 * step as f32);
            rig.frame(vec![Event::PointerMoved(at)]);
            assert!(owns_pointer(&rig.ctx, at));
        }
        assert!(rig.workspace.size.x > 300.0, "{}", rig.workspace.size);
        assert!(rig.panel.is_editing());
        let at = from + vec2(100.0, -80.0);
        rig.frame(vec![Rig::button(at, false)]);
        rig.settle();
        assert!(!rig.panel.is_editing());
        assert_eq!(rig.workspace.size.y, 250.0);
    }

    #[test]
    fn choosing_units_never_changes_the_size() {
        let mut rig = Rig::sized(250.0, 101.123456, LengthUnit::Millimetre, false);
        let size = rig.workspace.size;
        for (from, to) in [("mm", "in"), ("in", "m"), ("m", "cm"), ("cm", "mm")] {
            rig.click(from, 0);
            // The menu lists the unit in use as well as showing it.
            assert!(owns_pointer(&rig.ctx, rig.find(to, 0)));
            rig.click(to, 0);
            assert_eq!(rig.workspace.unit.symbol(), to);
            assert!(!rig.shows(from), "choosing closes the list");
            assert_eq!(rig.workspace.size, size);
        }
    }

    fn block(min: [f32; 3], max: [f32; 3]) -> FloorContact {
        let mut mesh = Mesh::default();
        mesh.push_box(min.into(), max.into(), Vec3::ONE);
        FloorContact::of(&mesh).unwrap()
    }

    #[test]
    fn bodies_over_the_edge_are_counted_until_the_sheet_fits_them() {
        let mut rig = Rig::new(Workspace::default());
        rig.bodies = vec![
            block([0.0; 3], [150.0, 9.0, 9.0]),
            block([0.0; 3], [9.0; 3]),
        ];
        rig.settle();
        assert!(rig.shows("1 object hangs over the edge"), "{:?}", rig.words);
        rig.bodies.push(block([0.0; 3], [9.0, 130.0, 260.0]));
        rig.settle();
        assert!(rig.shows("2 objects hang over the edge"));
        rig.click("Fit to objects", 0);
        assert_eq!(rig.workspace.size, DVec2::new(300.0, 260.0));
        assert!(
            !rig.words
                .iter()
                .any(|(words, _)| words.contains("over the edge"))
        );
    }

    #[test]
    fn typing_is_not_interrupted_by_a_warning_appearing() {
        let mut rig = Rig::new(Workspace::default());
        rig.bodies = vec![block([0.0; 3], [50.0, 9.0, 9.0])];
        rig.settle();
        rig.click("250", 0);
        rig.type_in("90"); // the body reaches 50 mm from the middle
        assert!(rig.shows("1 object hangs over the edge"));
        rig.type_in("0");
        assert_eq!(rig.workspace.size.x, 900.0);
    }

    #[test]
    fn a_warning_never_moves_the_box_being_typed_in() {
        let mut rig = Rig::new(Workspace::default());
        let box_at = rig.find("250", 0);
        rig.bodies = vec![block([0.0; 3], [150.0, 9.0, 9.0])];
        rig.settle();
        assert!(rig.shows("1 object hangs over the edge"));
        assert_eq!(rig.find("250", 0), box_at);
    }

    #[test]
    fn the_button_opens_and_closes_the_panel() {
        let mut rig = Rig::new(Workspace::default());
        assert!(rig.is_open());
        rig.click("Workspace", 0);
        assert!(!rig.is_open());
        rig.click("Workspace", 0);
        assert!(rig.is_open());
        rig.click_at(pos2(300.0, 500.0));
        assert!(rig.is_open(), "working on the model leaves it open");
    }

    #[test]
    fn escape_abandons_an_edit_before_it_closes_the_panel() {
        let mut rig = Rig::new(Workspace::default());
        rig.click("250", 0);
        rig.type_in("9");
        rig.press(Key::Escape);
        rig.settle();
        assert!(rig.is_open());
        assert_eq!(rig.workspace, Workspace::default());
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.is_open());
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.is_open(), "escape never opens it");
    }

    #[test]
    fn escape_closes_the_list_of_units_before_the_panel() {
        let mut rig = Rig::new(Workspace::default());
        rig.click("mm", 0);
        assert!(rig.shows("cm"));
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.shows("cm") && rig.is_open());
    }

    #[test]
    fn closing_the_panel_keeps_a_size_that_was_being_typed() {
        let mut rig = Rig::new(Workspace::default());
        rig.click("250", 0);
        rig.type_in("90");
        rig.click("Workspace", 0);
        assert!(!rig.is_open() && !rig.panel.is_editing());
        assert!(!owns_keyboard(&rig.ctx), "keys move the camera again");
        assert_eq!(rig.workspace.size, DVec2::new(90.0, 250.0));
        rig.click("Workspace", 0);
        assert!(rig.shows("90") && !rig.panel.is_editing());
    }

    #[test]
    fn keeping_proportions_is_a_labelled_switch() {
        let mut rig = Rig::new(Workspace::default());
        rig.click("Keep proportions", 0);
        assert!(rig.workspace.keep_proportions);
    }

    #[test]
    fn panels_keep_clear_of_each_other_in_the_smallest_window() {
        use crate::ui::{compass, toolbar};
        use crate::viewport::axes::WorkPlane;
        use crate::viewport::camera::Camera;
        let camera = Camera::close_up();
        for unit in LengthUnit::ALL {
            let mut rig = Rig::sized(12345.678, 12345.678, unit, true);
            rig.screen = vec2(640.0, 400.0);
            rig.bodies = vec![block([0.0; 3], [9000.0, 9.0, 9.0])];
            rig.settle();
            let screen = Rect::from_min_size(Pos2::ZERO, rig.screen);
            for _ in 0..3 {
                let input = RawInput {
                    screen_rect: Some(screen),
                    ..Default::default()
                };
                let show = |ctx: &egui::Context| {
                    rig.panel.show(ctx, &mut rig.workspace, &rig.bodies);
                    toolbar::show(ctx, &mut false, &mut false);
                    let status = compass::ViewStatus {
                        orientation: camera.orientation(),
                        plane: WorkPlane::XY,
                        view: None,
                        projection: camera.projection(),
                        beneath_floor: false,
                        grid_spacing: 5000.0,
                        unit,
                    };
                    compass::show(ctx, status);
                };
                rig.ctx.run_pass(input, show).textures_delta.clear();
            }
            let ids = [
                button_id(),
                panel_id(),
                compass::compass_id(),
                toolbar::toolbar_id(),
            ];
            let areas = ids.map(|id| rig.area(id));
            for (index, area) in areas.iter().enumerate() {
                assert!(screen.contains_rect(*area), "{unit:?}: {areas:?}");
                for other in &areas[..index] {
                    assert!(!area.intersects(*other), "{unit:?}: {areas:?}");
                }
            }
        }
    }
}
