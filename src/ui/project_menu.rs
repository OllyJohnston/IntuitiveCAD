//! Button in the top left corner that names the project, and opens a menu of what can be done with
//! the whole of it.

use std::path::Path;

use egui::containers::menu::{MenuConfig, SubMenuButton, menu_style};
use egui::{
    Align2, Area, Atom, Button, Color32, Context, Id, IdSalt, Key, Margin, Modifiers, Popup, Rect,
    Response, RichText, Role, Sense, Shape, Stroke, Style, Ui, Vec2, WidgetInfo, vec2,
};

use super::icons::Icon;
use super::name_box::{NameBox, Typing};
use super::recent_list::{self, Chosen};
use super::tool_button::ON_FILL;
use super::toolbar::{icon_space, paint_row_icon};
use super::workspace_panel::BUTTON_HEIGHT;
use super::{
    CORNER_WIDTH, EDGE, GOOD, MARGIN, SHADOW, is_behind, panel, preferences_page, raised_button,
    shortcuts, went_down,
};
use crate::examples;
use crate::export::Format;
use crate::project::Wish;
use crate::recent::Entry;

/// Between the edges of the menu.
const WIDTH: f32 = 252.0;
const ROW_HEIGHT: f32 = 22.0;
const ROW_GAP: f32 = 2.0;
/// Around the words of each row, and around all of the rows.
const ROW_PADDING: f32 = 8.0;
const MENU_MARGIN: Margin = Margin::symmetric(6, 7);
const GAP: f32 = 6.0;
const FILL: Color32 = Color32::from_rgb(14, 15, 18);
const BRIGHT: Color32 = Color32::from_rgb(235, 237, 242);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
const HINT_SIZE: f32 = 12.0;
const DOT_RADIUS: f32 = 3.0;
const UNSAVED: Color32 = Color32::from_rgb(255, 170, 70);
/// What the box for a new name leaves of the button, for the icon and the dot.
const BESIDE_NAME: (f32, f32) = (28.0, 22.0);
const NAME_SIZE: f32 = 13.0;
const LONGEST_NAME: usize = 100;

pub fn button_id() -> Id {
    Id::unique("project button")
}

fn menu_id() -> Id {
    Id::unique("project menu")
}

fn name_id() -> Id {
    Id::unique("project name")
}

/// What the button and the menu have to say.
#[derive(Clone, Copy, Debug)]
pub struct Shown<'a> {
    pub name: &'a str,
    /// The file that the project is in.
    pub path: Option<&'a Path>,
    pub is_unsaved: bool,
    /// The projects that were open before.
    pub recent: &'a [Entry],
    pub exports: Exports,
}

/// How many objects there are to export: those selected, or else all of them.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Exports {
    pub selected: usize,
    pub all: usize,
    /// Whether the last one is still on its way.
    pub is_busy: bool,
}

impl Exports {
    fn is_possible(self) -> bool {
        self.all > 0 && !self.is_busy
    }

    fn described(self) -> String {
        match self {
            Self { all: 0, .. } => "Nothing to export yet".into(),
            Self { is_busy: true, .. } => "Still saving the last export".into(),
            Self { selected: 1, .. } => "Export the selected object".into(),
            Self {
                selected: 0,
                all: 1,
                ..
            } => "Export the object".into(),
            Self {
                selected: 0, all, ..
            } => format!("Export all {all} objects"),
            Self { selected, .. } => format!("Export the {selected} selected objects"),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Ask {
    Wish(Wish),
    Export(Format),
    /// To forget the projects that were open before.
    ClearRecent,
}

/// Draws the button, and the menu while that is open. Returns the space that the button takes up,
/// and what was asked for there or with the keys.
pub fn show(ctx: &Context, project: Shown<'_>) -> (Rect, Option<Ask>) {
    let area = Area::new(button_id()).anchor(Align2::LEFT_TOP, Vec2::splat(MARGIN));
    let shown = area.show(ctx, |ui| {
        let naming = ctx.data(|data| data.get_temp::<NameBox>(name_id()));
        let button = button(ui, project, naming.is_some());
        let renamed = naming.and_then(|naming| rename(ui, button.rect, &naming));
        let menu = Popup::menu(&button).id(menu_id()).gap(GAP).style(look);
        let menu = menu.show(|ui| rows(ui, project));
        renamed.or(menu.and_then(|menu| menu.inner))
    });
    let pressed = pressed(ctx).map(Ask::Wish);
    (shown.response.rect, shown.inner.or(pressed))
}

/// Says how an export is going, beside the button.
pub fn tell(ctx: &Context, button: Rect, words: &str) {
    let room = ctx.content_rect().width() - 2.0 * (button.right() + GAP);
    let area = Area::new(Id::unique("export message")).interactable(false);
    let area = area.fixed_pos(button.right_top() + vec2(GAP, 0.0));
    area.show(ctx, |ui| {
        ui.set_max_width(room);
        panel()
            .inner_margin(Margin::symmetric(8, 5))
            .show(ui, |ui| {
                let words = RichText::new(words).color(GOOD);
                ui.add(egui::Label::new(words).truncate());
            });
    });
}

/// Dark, with rows that are as blue as whatever is switched on.
fn look(style: &mut Style) {
    menu_style(style);
    let spacing = &mut style.spacing;
    spacing.button_padding.x = ROW_PADDING;
    spacing.interact_size.y = ROW_HEIGHT;
    spacing.item_spacing.y = ROW_GAP;
    spacing.menu_margin = MENU_MARGIN;
    let visuals = &mut style.visuals;
    visuals.window_fill = FILL;
    visuals.window_stroke = EDGE;
    visuals.popup_shadow = SHADOW;
    visuals.menu_corner_radius = 8.into();
    visuals.weak_text_color = Some(FAINT);
    let widgets = &mut visuals.widgets;
    widgets.inactive.fg_stroke.color = BRIGHT;
    for pointed_at in [&mut widgets.hovered, &mut widgets.active, &mut widgets.open] {
        pointed_at.fg_stroke.color = BRIGHT;
        pointed_at.weak_bg_fill = ON_FILL;
        pointed_at.expansion = 0.0;
    }
}

fn button(ui: &mut Ui, project: Shown<'_>, is_renaming: bool) -> Response {
    let is_open = Popup::is_id_open(ui.ctx(), menu_id());
    let name = if is_renaming { "" } else { project.name };
    let mut button = Button::new((icon_space(), name))
        .right_text(Atom::custom(
            IdSalt::new("dot"),
            Vec2::splat(2.0 * DOT_RADIUS),
        ))
        .truncate();
    if is_open {
        button = button.fill(ON_FILL);
    }
    let size = Vec2::new(CORNER_WIDTH, BUTTON_HEIGHT);
    let response = raised_button(ui, size, button);
    paint_row_icon(ui, &response, Icon::Menu);
    if project.is_unsaved {
        let inwards = ui.spacing().button_padding.x + DOT_RADIUS;
        let middle = response.rect.right_center() - Vec2::new(inwards, 0.0);
        ui.painter().circle_filled(middle, DOT_RADIUS, UNSAVED);
    }
    response.widget_info(|| {
        let name = format!("Project menu, {}", project.name);
        WidgetInfo::labeled(Role::Button, true, name)
    });
    response.on_hover_ui(|ui| {
        let place = project.path.map(Path::to_string_lossy);
        ui.label(place.as_deref().unwrap_or("Not saved in a file yet."));
        if project.is_unsaved {
            ui.label("It has changes that are not saved.");
        }
    })
}

/// The box for the new name on the button.
fn rename(ui: &mut Ui, button: Rect, naming: &NameBox) -> Option<Ask> {
    let mut space = button.shrink2(vec2(0.0, 3.0));
    space.min.x += BESIDE_NAME.0;
    space.max.x -= BESIDE_NAME.1;
    let typed = naming.show(ui, space, name_id(), (NAME_SIZE, LONGEST_NAME));
    let (naming, name) = match typed {
        Typing::GoesOn(naming) => (Some(naming), None),
        Typing::Left => (None, None),
        Typing::Done(name) => (None, Some(name)),
    };
    ui.data_mut(|data| {
        if let Some(naming) = naming {
            data.insert_temp(name_id(), naming);
        } else {
            data.remove::<NameBox>(name_id());
        }
    });
    name.map(|name| Ask::Wish(Wish::Rename(name)))
}

fn rows(ui: &mut Ui, project: Shown<'_>) -> Option<Ask> {
    ui.set_width(WIDTH - MENU_MARGIN.sum().x - 2.0 * EDGE.width);
    let mut asked = None;
    if row(ui, true, "Rename project…", "") {
        let naming = NameBox::new(project.name.to_owned());
        ui.data_mut(|data| data.insert_temp(name_id(), naming));
    }
    ui.separator();
    let mut wish = |ui: &mut Ui, name, key, wish| {
        if row(ui, true, name, key) {
            asked = Some(Ask::Wish(wish));
        }
    };
    wish(ui, "New project", "Ctrl+N", Wish::New);
    wish(ui, "Open…", "Ctrl+O", Wish::Open);
    let recent = recent_projects(ui, project.recent);
    let example = all_examples(ui);
    ui.separator();
    wish(ui, "Save", "Ctrl+S", Wish::Save);
    wish(ui, "Save as…", "Ctrl+Shift+S", Wish::SaveAs);
    ui.separator();
    heading(ui, &project.exports.described());
    for (name, purpose, format) in [
        ("STEP…", "for other CAD", Format::Step),
        ("STL…", "for 3D printing", Format::Stl),
        ("Cut list as PDF…", "", Format::CutList),
    ] {
        if row(ui, project.exports.is_possible(), name, purpose) {
            asked = Some(Ask::Export(format));
        }
    }
    ui.separator();
    if row(ui, true, "Preferences…", "Ctrl+,") {
        preferences_page::open(ui.ctx());
    }
    if row(ui, true, "Keyboard shortcuts", "F1") {
        shortcuts::open(ui.ctx());
    }
    asked.or(recent).or(example)
}

/// Returns whether it was chosen.
fn row(ui: &mut Ui, is_possible: bool, name: &str, hint: &str) -> bool {
    let hint = RichText::new(hint).size(HINT_SIZE);
    let button = Button::new(name).shortcut_text(hint);
    let is_chosen = ui.add_enabled(is_possible, button).clicked();
    if is_chosen {
        // The menu closes by itself for the mouse, but not for the keyboard.
        ui.close();
    }
    is_chosen
}

/// Words that are no row to choose.
fn heading(ui: &mut Ui, words: &str) {
    let size = vec2(ui.available_width(), ROW_HEIGHT);
    let (space, heading) = ui.allocate_exact_size(size, Sense::hover());
    let words = RichText::new(words).size(HINT_SIZE).color(FAINT);
    heading.widget_info(|| WidgetInfo::labeled(Role::Label, true, words.text()));
    let words = egui::Label::new(words).selectable(false);
    ui.put(space.shrink2(vec2(ROW_PADDING, 0.0)), |ui: &mut Ui| {
        ui.with_layout(egui::Layout::left_to_right(egui::Align::Center), |ui| {
            ui.add(words)
        })
        .inner
    });
}

fn recent_projects(ui: &mut Ui, recent: &[Entry]) -> Option<Ask> {
    const NAME: &str = "Recent projects";
    if recent.is_empty() {
        row(ui, false, NAME, "None yet");
        return None;
    }
    let chosen = to_the_side(ui, NAME, |ui| recent_list::rows(ui, recent))?;
    Some(match chosen {
        Chosen::Project(path) => Ask::Wish(Wish::OpenFile(path)),
        Chosen::Clear => Ask::ClearRecent,
    })
}

fn all_examples(ui: &mut Ui) -> Option<Ask> {
    let chosen = to_the_side(ui, "Examples", |ui| {
        heading(ui, "Each opens as a copy");
        recent_list::fixed_rows(ui, examples::names())
    });
    chosen.map(|name| Ask::Wish(Wish::OpenExample(name.into())))
}

/// A row that opens a list beside the menu. Returns what was chosen there.
fn to_the_side<T>(ui: &mut Ui, name: &str, rows: impl FnOnce(&mut Ui) -> Option<T>) -> Option<T> {
    let arrow = Atom::custom(IdSalt::new("arrow"), Vec2::splat(HINT_SIZE));
    let button = SubMenuButton::from_button(Button::new(name).right_text(arrow));
    let config = MenuConfig::new().style(look);
    let (row, list) = button.config(config).ui(ui, |ui| {
        ui.set_width(recent_list::WIDTH);
        rows(ui)
    });
    let tip = row.rect.right_center() - vec2(ROW_PADDING + 2.0, 0.0);
    let line = [-4.0_f32, 0.0, 4.0].map(|down| tip + vec2(-down.abs(), down));
    let line = Shape::line(line.into(), Stroke::new(1.4, BRIGHT));
    ui.painter().add(line);
    list?.inner
}

/// What the keys ask for. They mean nothing to a text box, so typing does not stop them.
fn pressed(ctx: &Context) -> Option<Wish> {
    if is_behind(ctx) {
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

#[cfg(test)]
mod tests {
    use egui::Pos2;

    use super::*;
    use crate::project::Notice;
    use crate::ui::test_support::{Screen, key_event};
    use crate::ui::{SMALLEST_WINDOW, notices, owns_keyboard};

    const PATH: &str = "C:/Work/Bookcase.icad";

    /// The button on a screen of its own, for a project that was saved.
    struct Rig {
        screen: Screen,
        name: String,
        path: Option<&'static str>,
        is_unsaved: bool,
        recent: Vec<Entry>,
        exports: Exports,
        /// In a text box somewhere else.
        is_typing: bool,
        asked: Vec<Ask>,
    }

    impl Rig {
        fn new(recent: &[&str]) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(1280.0, 800.0)),
                name: "Bookcase".into(),
                path: Some(PATH),
                is_unsaved: false,
                recent: recent.iter().map(|name| entry(name, "Work")).collect(),
                exports: Exports {
                    all: 6,
                    ..Exports::default()
                },
                is_typing: false,
                asked: Vec::new(),
            };
            rig.settle();
            rig
        }

        /// With the menu open.
        fn open(recent: &[&str]) -> Self {
            let mut rig = Self::new(recent);
            rig.click("Bookcase");
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&Context))) {
            act(&mut self.screen, &mut |ctx| {
                let project = Shown {
                    name: &self.name,
                    path: self.path.map(Path::new),
                    is_unsaved: self.is_unsaved,
                    recent: &self.recent,
                    exports: self.exports,
                };
                self.asked.extend(show(ctx, project).1);
                if self.is_typing {
                    egui::Window::new("Typing").show(ctx, |ui| {
                        ui.text_edit_singleline(&mut String::new()).request_focus();
                    });
                }
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn press(&mut self, key: Key) {
            self.with(|screen, ui| screen.press(key, ui));
        }

        /// Steps down to a row, counting from the top without those that are out of use.
        fn go_to(&mut self, row: usize) {
            for _ in 0..row {
                self.press(Key::ArrowDown);
                self.settle();
            }
        }

        fn type_and_press(&mut self, text: &str, key: Key) {
            self.with(|screen, ui| screen.type_in(text, ui));
            self.press(key);
            self.settle();
        }

        fn is_open(&self) -> bool {
            self.screen.shows("New project")
        }

        fn button(&self) -> Rect {
            self.screen.area(button_id())
        }

        fn has_dot(&mut self) -> bool {
            self.settle();
            let is_dot = |shape: &Shape| matches!(shape, Shape::Circle(dot) if dot.fill == UNSAVED);
            self.screen.shapes.iter().any(is_dot)
        }

        /// Everything the tooltip says.
        fn tip(&mut self) -> String {
            self.with(|screen, ui| screen.hover(Pos2::new(700.0, 700.0), ui));
            let at = self.button().center();
            let before = self.screen.words.len();
            self.with(|screen, ui| screen.hover(at, ui));
            let words = self.screen.words.split_off(before).into_iter();
            words.map(|(words, _)| words).collect()
        }
    }

    fn entry(name: &str, folder: &str) -> Entry {
        Entry {
            name: name.into(),
            folder: folder.into(),
            path: format!("C:/{folder}/{name}.icad").into(),
        }
    }

    #[test]
    fn each_row_asks_for_what_it_says_and_closes_the_menu() {
        for (words, expected) in [
            ("New project", Ask::Wish(Wish::New)),
            ("Open…", Ask::Wish(Wish::Open)),
            ("Save", Ask::Wish(Wish::Save)),
            ("Save as…", Ask::Wish(Wish::SaveAs)),
            ("STEP…", Ask::Export(Format::Step)),
            ("STL…", Ask::Export(Format::Stl)),
            ("Cut list as PDF…", Ask::Export(Format::CutList)),
        ] {
            let mut rig = Rig::open(&[]);
            assert!(rig.is_open() && rig.asked.is_empty());
            let key = rig.screen.space_of("Ctrl+N", 0);
            assert!(key.right() > rig.button().right(), "{key:?}");
            rig.click(words);
            assert_eq!(rig.asked, [expected]);
            rig.settle();
            assert!(!rig.is_open(), "after {words}");
        }
    }

    #[test]
    fn the_menu_opens_again_after_something_was_chosen() {
        let mut rig = Rig::new(&["Bench"]);
        let bench = Wish::OpenFile("C:/Work/Bench.icad".into());
        let mut expected = Vec::new();
        let twice = [("Open…", Wish::Open), ("Bench\nWork", bench)];
        for (words, wish) in twice.iter().chain(&twice).cloned() {
            rig.click("Bookcase");
            assert!(rig.is_open(), "{expected:?}");
            rig.click("Recent projects");
            rig.click(words);
            expected.push(Ask::Wish(wish));
            assert_eq!(rig.asked, expected);
        }
        rig.click("Bookcase");
        rig.click("Recent projects");
        rig.with(|screen, ui| screen.click_at(Pos2::new(900.0, 600.0), ui));
        assert!(!rig.is_open() && !rig.screen.shows("Clear this list"));
        assert_eq!(rig.asked, expected, "a click elsewhere only closes it");
    }

    #[test]
    fn the_button_and_escape_close_the_menu_without_asking_for_anything() {
        let mut rig = Rig::open(&["Bench"]);
        let button = rig.button().center();
        rig.with(|screen, ui| screen.click_at(button, ui));
        assert!(!rig.is_open());
        rig.with(|screen, ui| screen.click_at(button, ui));
        assert!(rig.is_open());
        rig.press(Key::Escape);
        rig.settle();
        assert!(!rig.is_open());
        assert_eq!(rig.asked, []);
    }

    #[test]
    fn the_usual_keys_work_without_the_menu_and_while_typing() {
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
            let mut rig = Rig::new(&["Bench"]);
            rig.is_typing = true;
            rig.settle();
            assert!(owns_keyboard(&rig.screen.ctx));
            let press = vec![key_event(key, true, modifiers)];
            rig.with(|screen, ui| screen.frame(press, ui));
            let expected = Vec::from_iter(expected.map(Ask::Wish));
            assert_eq!(rig.asked, expected, "{key:?}");
        }
    }

    #[test]
    fn recent_projects_open_to_the_side() {
        let chair = Ask::Wish(Wish::OpenFile("C:/Work/Chair.icad".into()));
        for (words, expected) in [
            ("Chair\nWork", chair.clone()),
            ("Clear this list", Ask::ClearRecent),
        ] {
            let mut rig = Rig::open(&["Bench", "Chair"]);
            assert!(!rig.screen.shows("Bench\nWork"));
            rig.click("Recent projects");
            assert!(rig.is_open() && rig.asked.is_empty());
            let beside = rig.screen.space_of("Bench\nWork", 0).left();
            assert!(beside > rig.screen.space_of("Ctrl+N", 0).right());
            rig.click(words);
            assert_eq!(rig.asked, [expected]);
            rig.settle();
            assert!(!rig.is_open() && !rig.screen.shows("Clear this list"));
        }
        // Pointing at one tells all of where it is.
        let mut rig = Rig::open(&["Bench", "Chair"]);
        rig.click("Recent projects");
        let row = rig.screen.find("Chair\nWork", 0);
        rig.with(|screen, ui| screen.hover(row, ui));
        assert!(rig.screen.shows("C:/Work/Chair.icad"));
    }

    #[test]
    fn a_row_chosen_with_the_keys_closes_the_menu_too() {
        let mut rig = Rig::open(&[]);
        rig.go_to(2);
        rig.press(Key::Enter);
        assert_eq!(rig.asked, [Ask::Wish(Wish::New)]);
        rig.settle();
        assert!(!rig.is_open());
    }

    #[test]
    fn the_keys_wait_while_there_is_something_to_answer() {
        let mut screen = Screen::new(vec2(1280.0, 800.0));
        let mut asked = Vec::new();
        let mut ui = |ctx: &Context| {
            let project = Shown {
                name: "Bookcase",
                path: None,
                is_unsaved: true,
                recent: &[],
                exports: Exports::default(),
            };
            asked.extend(show(ctx, project).1);
            notices::show(ctx, &Notice::Unsaved("Bookcase".into()));
        };
        screen.settle(&mut ui);
        let save = key_event(Key::S, true, Modifiers::COMMAND);
        screen.frame(vec![save], &mut ui);
        assert_eq!(asked, []);
    }

    #[test]
    fn a_recent_project_can_be_opened_with_the_keys_alone() {
        let mut rig = Rig::open(&["Bench", "Chair"]);
        rig.go_to(4);
        rig.press(Key::Enter);
        rig.settle();
        rig.press(Key::ArrowDown);
        rig.press(Key::Enter);
        let chair = Wish::OpenFile("C:/Work/Chair.icad".into());
        assert_eq!(rig.asked, [Ask::Wish(chair)]);
        rig.settle();
        assert!(!rig.is_open());
    }

    #[test]
    fn without_recent_projects_their_row_says_so() {
        let mut rig = Rig::open(&[]);
        assert!(rig.screen.shows("None yet"));
        rig.click("Recent projects");
        assert!(!rig.screen.shows("Clear this list") && rig.asked.is_empty());
    }

    /// As in the picture that was agreed on.
    #[test]
    fn the_rows_are_in_order() {
        let mut rig = Rig::open(&["Bench"]);
        rig.settle();
        let menu = rig.screen.area(menu_id());
        assert_eq!(menu.width(), WIDTH);
        let inside = rig.screen.words.iter();
        let inside = inside.filter(|(_, at)| menu.contains_rect(*at));
        let mut rows: Vec<_> = inside.cloned().collect();
        rows.sort_by(|(_, a), (_, b)| {
            let down = a.center().y - b.center().y;
            let across = a.left().total_cmp(&b.left());
            if down.abs() < 4.0 {
                across
            } else {
                down.total_cmp(&0.0)
            }
        });
        let rows: Vec<_> = rows.iter().map(|(words, _)| words.as_str()).collect();
        assert_eq!(
            rows.join(" | "),
            "Rename project… | New project | Ctrl+N | Open… | Ctrl+O | Recent projects | Examples \
             | Save | Ctrl+S | Save as… | Ctrl+Shift+S \
             | Export all 6 objects | STEP… | for other CAD | STL… | for 3D printing \
             | Cut list as PDF… | Preferences… | Ctrl+, | Keyboard shortcuts | F1"
        );
    }

    #[test]
    fn a_new_name_is_typed_over_the_old_one_on_the_button() {
        let start = || {
            let mut rig = Rig::open(&[]);
            rig.click("Rename project…");
            assert!(!rig.is_open() && rig.asked.is_empty());
            let space = rig.screen.widget(name_id());
            assert!(rig.button().contains_rect(space), "{space:?}");
            rig
        };
        let mut rig = start();
        rig.type_and_press("Tool rack", Key::Enter);
        let renamed = Ask::Wish(Wish::Rename("Tool rack".into()));
        assert_eq!(rig.asked, [renamed]);
        assert!(!owns_keyboard(&rig.screen.ctx));
        rig.name = "Tool rack".into();
        rig.settle();
        assert!(rig.screen.shows("Tool rack"));

        let mut rig = start();
        rig.type_and_press("Tool rack", Key::Escape);
        assert_eq!(rig.asked, []);
        assert!(rig.screen.shows("Bookcase") && !rig.screen.shows("Tool rack"));
    }

    /// It would also finish whatever is being done to an object.
    #[test]
    fn the_enter_that_ends_a_name_is_for_nothing_else() {
        for key in [Key::Enter, Key::Escape] {
            let mut rig = Rig::open(&[]);
            rig.click("Rename project…");
            let mut others = 0;
            rig.with(|screen, ui| {
                screen.press(key, &mut |ctx| {
                    ui(ctx);
                    others += usize::from(crate::ui::is_pressed(ctx, key));
                });
            });
            assert_eq!(others, 0, "{key:?}");
        }
    }

    #[test]
    fn an_export_is_told_of_beside_the_button() {
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            let mut screen = Screen::new(size);
            let button = Rect::from_min_size(Pos2::new(MARGIN, MARGIN), vec2(CORNER_WIDTH, 28.0));
            let words = "Saved as Bookcase.step";
            screen.settle(&mut |ctx| tell(ctx, button, words));
            let corner = size.x - MARGIN - CORNER_WIDTH;
            let at = screen.space_of(words, 0);
            assert!(at.left() > button.right() && at.right() < corner, "{at:?}");
            let long = "Saved as ".to_owned() + &"a long name ".repeat(40);
            screen.settle(&mut |ctx| tell(ctx, button, &long));
            let at = screen.area(Id::unique("export message"));
            assert!(at.right() < corner, "{at:?}");
        }
    }

    #[test]
    fn examples_open_to_the_side() {
        let mut rig = Rig::open(&[]);
        rig.click("Examples");
        assert!(rig.screen.shows("Each opens as a copy"));
        for name in examples::names() {
            assert!(rig.screen.shows(name), "{name}");
        }
        rig.click("Slatted bench");
        let bench = Ask::Wish(Wish::OpenExample("Slatted bench".into()));
        assert_eq!(rig.asked, [bench]);
        rig.settle();
        assert!(!rig.is_open() && !rig.screen.shows("Slatted bench"));
    }

    #[test]
    fn the_heading_says_what_would_be_exported() {
        let exports = |selected, all, is_busy| Exports {
            selected,
            all,
            is_busy,
        };
        for (exports, expected) in [
            (exports(0, 6, false), "Export all 6 objects"),
            (exports(0, 1, false), "Export the object"),
            (exports(1, 6, false), "Export the selected object"),
            (exports(2, 6, false), "Export the 2 selected objects"),
            (exports(0, 0, false), "Nothing to export yet"),
            (exports(1, 6, true), "Still saving the last export"),
        ] {
            let mut rig = Rig::open(&[]);
            rig.exports = exports;
            rig.settle();
            assert!(rig.screen.shows(expected), "{expected}");
            rig.click("STEP…");
            assert_eq!(rig.asked.len(), usize::from(exports.is_possible()));
        }
    }

    #[test]
    fn the_page_of_keys_opens_from_the_menu() {
        let mut rig = Rig::open(&[]);
        rig.click("Keyboard shortcuts");
        assert!(shortcuts::is_open(&rig.screen.ctx) && !rig.is_open());

        let mut rig = Rig::open(&[]);
        rig.click("Preferences…");
        assert!(preferences_page::is_open(&rig.screen.ctx) && !rig.is_open());
        let save = vec![key_event(Key::S, true, Modifiers::COMMAND)];
        rig.with(|screen, ui| screen.frame(save, ui));
        assert_eq!(rig.asked, []);
    }

    #[test]
    fn everything_fits_in_every_window() {
        let long = "A very long name for a project, as some people like to have";
        let folder = r"D:\Somewhere\deep\down\in\a\great\many\folders\of\folders\Timber";
        for size in [SMALLEST_WINDOW, vec2(1280.0, 800.0)] {
            let mut rig = Rig::new(&[]);
            rig.name = long.into();
            rig.recent = (0..8).map(|_| entry(long, folder)).collect();
            rig.screen.size = size;
            rig.settle();
            let button = rig.button();
            assert_eq!(button.size(), vec2(CORNER_WIDTH, BUTTON_HEIGHT));
            rig.with(|screen, ui| screen.click_at(button.center(), ui));
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            for row in ["Rename project…", "Keyboard shortcuts"] {
                let row = rig.screen.space_of(row, 0);
                assert!(screen.contains_rect(row), "{size:?}: {row:?}");
            }
            rig.click("Recent projects");
            let last = rig.screen.space_of("Clear this list", 0);
            assert!(screen.contains_rect(last), "{size:?}: {last:?}");
            let is_listed = |(words, _): &&(String, Rect)| words.contains("Timber");
            let mut rows = rig.screen.words.iter().filter(is_listed);
            let (words, row) = rows.next().expect("a project");
            assert!(words.starts_with("A very long") && words.contains("…\n…"));
            assert!(screen.contains_rect(*row), "{size:?}: {row:?}");
            assert!(size.y < 500.0 || rows.count() == 7);

            let mut rig = Rig::new(&[]);
            rig.screen.size = size;
            rig.settle();
            rig.click("Bookcase");
            rig.go_to(4);
            rig.press(Key::Enter);
            rig.settle();
            // The keys bring whatever they get to into sight.
            rig.go_to(examples::names().len() - 1);
            let last = rig.screen.space_of("Workbench", 0);
            assert!(screen.contains_rect(last), "{size:?}: {last:?}");
            rig.press(Key::Enter);
            rig.settle();
            let asked = format!("{:?}", rig.asked);
            assert!(asked.contains("Workbench"), "{asked}");
        }
    }

    #[test]
    fn a_dot_marks_changes_that_are_not_saved() {
        let mut rig = Rig::new(&[]);
        // By then, the button has faded in.
        assert_eq!(rig.tip(), PATH);
        assert!(!rig.has_dot());
        rig.is_unsaved = true;
        assert!(rig.has_dot());
        assert_eq!(
            rig.tip(),
            format!("{PATH}It has changes that are not saved.")
        );
        rig.path = None;
        assert!(rig.tip().starts_with("Not saved in a file yet."));
    }
}
