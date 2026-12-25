//! The panel to choose what a body is made of, by a picture of each material.

use egui::{
    Align2, Button, Color32, FontId, Id, LayerId, Popup, PopupCloseBehavior, PopupKind, Pos2, Rect,
    Response, RichText, Role, Sense, Stroke, StrokeKind, Ui, Vec2, WidgetInfo, pos2,
};

use super::swatches::Swatches;
use crate::viewport::finish::Material;

const PICTURE: f32 = 48.0;
const GAP: f32 = 10.0;
/// How many pictures go side by side.
const COLUMNS: usize = 6;
/// Between the panel and what it is about.
const DISTANCE: f32 = 24.0;
/// Below each picture, for its name.
const NAME_HEIGHT: f32 = 20.0;
const PADDING: f32 = 8.0;
const NAME_SIZE: f32 = 12.0;
const WIDTH: f32 = width_of(COLUMNS);

/// With its padding and frame.
const FULL_WIDTH: f32 = WIDTH + 2.0 * PADDING + 16.0;

const TITLE: Color32 = Color32::from_rgb(235, 237, 242);
const PLAIN: Color32 = Color32::from_rgb(225, 227, 233);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
const EDGE: Color32 = Color32::from_rgb(70, 74, 86);
const POINTED_AT: Color32 = Color32::from_rgb(200, 204, 214);
/// The same as what is selected in the view.
const CHOSEN: Color32 = Color32::from_rgb(255, 170, 70);

const fn width_of(pictures: usize) -> f32 {
    pictures as f32 * (PICTURE + GAP) - GAP
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choice {
    Material(Material),
    /// To have the grain go another way.
    TurnGrain,
}

/// What the panel is about.
#[derive(Clone, Debug, PartialEq)]
pub struct Subject {
    pub name: String,
    /// What it is made of, if that is all the same.
    pub material: Option<Material>,
}

/// What happened on the panel.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Shown {
    /// The material being pointed at, to see what it would look like.
    pub pointed_at: Option<Material>,
    pub chosen: Option<Choice>,
}

#[derive(Debug, Default)]
pub struct MaterialPanel {
    at: Pos2,
}

impl MaterialPanel {
    fn id() -> Id {
        Id::unique("material panel")
    }

    /// Opens the panel at a position in points, but beside the space that its subject takes up if
    /// there is room, so as not to hide what is being tried.
    pub fn open(&mut self, ctx: &egui::Context, at: Pos2, subject: Option<Rect>) {
        let window = ctx.content_rect();
        let x = subject.and_then(|subject| {
            let right = subject.right() + DISTANCE;
            let left = subject.left() - DISTANCE - FULL_WIDTH;
            let fits = |x: f32| x >= window.left() && x + FULL_WIDTH <= window.right();
            [right, left].into_iter().find(|&x| fits(x))
        });
        self.at = pos2(x.unwrap_or(at.x), at.y);
        Popup::open_id(ctx, Self::id());
    }

    pub fn is_open(ctx: &egui::Context) -> bool {
        Popup::is_id_open(ctx, Self::id())
    }

    pub fn close(ctx: &egui::Context) {
        if Self::is_open(ctx) {
            Popup::close_id(ctx, Self::id());
        }
    }

    /// Draws the panel if it is open. It stays so until Escape or a click beside it, for the grain
    /// to be turned or something else to be tried.
    pub fn show(&self, ctx: &egui::Context, subject: &Subject, swatches: &Swatches) -> Shown {
        let shown = Popup::new(Self::id(), ctx.clone(), self.at, LayerId::background())
            .kind(PopupKind::Menu)
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClickOutside)
            .width(WIDTH + 2.0 * PADDING)
            .show(|ui| {
                let margin = egui::Frame::new().inner_margin(PADDING);
                margin.show(ui, |ui| rows(ui, subject, swatches)).inner
            });
        shown.map(|shown| shown.inner).unwrap_or_default()
    }
}

fn rows(ui: &mut Ui, subject: &Subject, swatches: &Swatches) -> Shown {
    ui.set_width(WIDTH);
    ui.spacing_mut().item_spacing = Vec2::new(GAP, 6.0);
    let title = format!("Material for {}", subject.name);
    let title = RichText::new(title).strong().color(TITLE);
    ui.add(egui::Label::new(title).truncate());
    let mut shown = Shown::default();
    let mut focused = None;
    let mut offer = |ui: &mut Ui, material: Material| {
        let is_chosen = subject.material == Some(material);
        let swatch = swatch(ui, material, is_chosen, swatches);
        if swatch.hovered() {
            shown.pointed_at = Some(material);
        }
        if swatch.has_focus() {
            focused = Some(material);
        }
        if swatch.clicked() {
            shown.chosen = Some(Choice::Material(material));
        }
    };
    let mut group = |ui: &mut Ui, heading: &str, materials: &[Material]| {
        ui.vertical(|ui| {
            ui.set_width(width_of(materials.len()));
            let heading = RichText::new(heading).size(NAME_SIZE).color(FAINT);
            ui.add(egui::Label::new(heading).extend());
            ui.horizontal(|ui| {
                for &material in materials {
                    offer(ui, material);
                }
            });
        });
    };
    let turn = ui.horizontal(|ui| {
        group(ui, "Woods", &Material::WOODS);
        let beside = Vec2::new(width_of(COLUMNS - Material::WOODS.len()), 28.0);
        let turn = Button::new("Turn the grain").min_size(beside);
        ui.add_enabled(subject.material.is_some_and(Material::has_grain), turn)
    });
    ui.horizontal(|ui| {
        group(ui, "Metals", &Material::METALS);
        group(ui, "No material", &[Material::Plain]);
    });
    group(ui, "Plastics", &Material::PLASTICS);
    let why_not = if subject.material.is_none() {
        "Its parts are made of different things."
    } else {
        "Only wood has a grain."
    };
    if turn.inner.on_disabled_hover_text(why_not).clicked() {
        shown.chosen = Some(Choice::TurnGrain);
    }
    // The mouse goes first, as the keys may have been left anywhere.
    shown.pointed_at = shown.pointed_at.or(focused);
    shown
}

/// The picture of a material with its name below.
fn swatch(ui: &mut Ui, material: Material, is_chosen: bool, swatches: &Swatches) -> Response {
    let size = Vec2::new(PICTURE, PICTURE + NAME_HEIGHT);
    let (space, response) = ui.allocate_exact_size(size, Sense::click());
    response
        .widget_info(|| WidgetInfo::selected(Role::RadioButton, true, is_chosen, material.name()));
    let picture = Rect::from_min_size(space.min, Vec2::splat(PICTURE));
    let painter = ui.painter();
    if let Some(texture) = swatches.of(material) {
        let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        painter.image(texture, picture, all, Color32::WHITE);
    }
    let edge = if is_chosen {
        Stroke::new(3.0, CHOSEN)
    } else if response.hovered() || response.has_focus() {
        Stroke::new(2.0, POINTED_AT)
    } else {
        Stroke::new(1.0, EDGE)
    };
    painter.rect_stroke(picture, 0.0, edge, StrokeKind::Outside);
    let below = pos2(picture.center().x, picture.bottom() + 5.0);
    let font = FontId::proportional(NAME_SIZE);
    painter.text(
        below,
        Align2::CENTER_TOP,
        material.short_name(),
        font,
        PLAIN,
    );
    response
}

#[cfg(test)]
mod tests {
    use egui::{Key, vec2};

    use super::*;
    use crate::ui::test_support::Screen;

    struct Rig {
        screen: Screen,
        panel: MaterialPanel,
        subject: Subject,
        last: Shown,
        chosen: Vec<Choice>,
    }

    impl Rig {
        fn opened_at(at: Pos2, material: Option<Material>) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(760.0, 400.0)),
                panel: MaterialPanel::default(),
                subject: Subject {
                    name: "box 1".into(),
                    material,
                },
                last: Shown::default(),
                chosen: Vec::new(),
            };
            rig.settle();
            rig.panel.open(&rig.screen.ctx, at, None);
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                self.last = self.panel.show(ctx, &self.subject, &Swatches::default());
                self.chosen.extend(self.last.chosen);
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        /// The middle of the picture above some words.
        fn picture(&self, name: &str) -> Pos2 {
            self.screen.find(name, 0) - vec2(0.0, 40.0)
        }
    }

    const AT: Pos2 = pos2(200.0, 60.0);

    #[test]
    fn pointing_at_a_picture_tries_it_and_clicking_chooses_it() {
        let mut rig = Rig::opened_at(AT, Some(Material::Plain));
        assert!(rig.screen.shows("Material for box 1"));
        for material in Material::all() {
            let at = rig.picture(material.short_name());
            rig.with(|screen, ui| screen.hover(at, ui));
            assert_eq!(rig.last.pointed_at, Some(material));
            assert_eq!(rig.chosen, [], "nothing is chosen yet");
        }
        rig.with(|screen, ui| screen.hover(pos2(5.0, 5.0), ui));
        assert_eq!(rig.last.pointed_at, None);
        let at = rig.picture("Pine");
        rig.with(|screen, ui| screen.click_at(at, ui));
        assert_eq!(rig.chosen, [Choice::Material(Material::Pine)]);
        // It stays, for the grain to be turned.
        assert!(rig.screen.shows("Woods"));
        assert_eq!(Material::RedPlastic.short_name(), "Red");
    }

    #[test]
    fn escape_and_a_click_beside_the_panel_close_it_and_choose_nothing() {
        for beside in [false, true] {
            let mut rig = Rig::opened_at(AT, Some(Material::Oak));
            let at = rig.picture("Beech");
            rig.with(|screen, ui| screen.hover(at, ui));
            if beside {
                rig.with(|screen, ui| screen.click_at(pos2(5.0, 5.0), ui));
            } else {
                rig.with(|screen, ui| screen.press(Key::Escape, ui));
            }
            rig.settle();
            assert!(!rig.screen.shows("Woods"), "{beside}");
            assert_eq!((rig.last, rig.chosen.len()), (Shown::default(), 0));
        }
    }

    #[test]
    fn the_keys_try_and_choose_as_well() {
        let mut rig = Rig::opened_at(AT, Some(Material::Plain));
        for material in [Material::Pine, Material::Oak] {
            rig.with(|screen, ui| screen.press(Key::Tab, ui));
            rig.settle();
            assert_eq!(rig.last.pointed_at, Some(material));
        }
        rig.with(|screen, ui| screen.press(Key::Enter, ui));
        assert_eq!(rig.chosen, [Choice::Material(Material::Oak)]);
    }

    #[test]
    fn only_one_wood_all_over_can_have_its_grain_turned() {
        for (material, can_turn) in [
            (Some(Material::Beech), true),
            (Some(Material::Plain), false),
            (Some(Material::Steel), false),
            (Some(Material::RedPlastic), false),
            (None, false),
        ] {
            let mut rig = Rig::opened_at(AT, material);
            rig.with(|screen, ui| screen.click("Turn the grain", 0, ui));
            let expected = [Choice::TurnGrain];
            let expected = if can_turn { &expected[..] } else { &[] };
            assert_eq!(rig.chosen, expected, "{material:?}");
            assert!(rig.screen.shows("Woods"));
        }
    }

    #[test]
    fn it_opens_beside_the_object_if_there_is_room() {
        let across = |from: f32, to: f32| Rect::from_x_y_ranges(from..=to, 50.0..=300.0);
        for (object, is_clear) in [
            (across(100.0, 300.0), true),
            (across(400.0, 700.0), true),
            (across(150.0, 650.0), false),
        ] {
            let mut rig = Rig::opened_at(AT, Some(Material::Oak));
            let at = object.center();
            rig.panel.open(&rig.screen.ctx, at, Some(object));
            rig.settle();
            let panel = rig.screen.area(MaterialPanel::id());
            assert_eq!(!panel.intersects(object), is_clear, "{object}: {panel}");
            // Otherwise it starts where the pointer is, to whichever side of that has room.
            let is_at_pointer = [panel.left(), panel.right()].contains(&at.x);
            assert_eq!(is_at_pointer, !is_clear, "{object}: {panel}");
        }
    }

    #[test]
    fn all_of_it_fits_wherever_it_is_opened() {
        for at in [pos2(1.0, 1.0), pos2(759.0, 399.0), pos2(400.0, 200.0)] {
            let mut rig = Rig::opened_at(at, Some(Material::Oak));
            rig.subject.name = "a very long name for something so small as this".into();
            rig.settle();
            let window = Rect::from_min_size(Pos2::ZERO, rig.screen.size);
            let names = Material::all().map(Material::short_name);
            let others = [
                "Woods",
                "Metals",
                "No material",
                "Plastics",
                "Turn the grain",
            ];
            let spaces = names.chain(others).map(|name| rig.screen.space_of(name, 0));
            let spaces: Vec<_> = spaces.collect();
            for (index, space) in spaces.iter().enumerate() {
                assert!(window.contains_rect(*space), "{index} at {at}: {space}");
                let is_clear = |other: &Rect| !other.intersects(*space);
                assert!(spaces[index + 1..].iter().all(is_clear), "{index}: {space}");
            }
        }
    }
}
