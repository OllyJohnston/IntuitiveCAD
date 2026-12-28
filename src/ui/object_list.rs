//! The list of every object, down the right side, with the sizes of the selected one to type over.

use std::collections::HashMap;
use std::fmt::Debug;
use std::hash::Hash;
use std::ops::Range;

use egui::{
    Align, Align2, Area, Color32, FontId, Frame, Id, Key, Label, Margin, Pos2, Rect, Response,
    RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextEdit, TextWrapMode, Ui, Vec2,
    WidgetInfo, WidgetText, pos2,
    text::{CCursor, CCursorRange},
    text_edit::TextEditState,
    vec2,
};
use glam::Vec3;

use super::history_list::capitalised;
use super::swatches::Swatches;
use super::{BACKDROP, MARGIN, PANEL_GAP, length_box, move_strip};
use crate::kernel::protocol::{BodyId, Merged, Names, PartId, PartOf};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{Change, Size};
use crate::viewport::finish::Material;
use crate::viewport::sizes::Listed;

const PADDING: i8 = 8;
/// Without the padding.
const WIDTH: f32 = 224.0;
const FULL_WIDTH: f32 = WIDTH + 2.0 * PADDING as f32;
/// With less room than this below the compass, the list goes beside it.
const LEAST_HEIGHT: f32 = 220.0;
const HEADER: Vec2 = Vec2::new(WIDTH, 42.0);
const ROW_GAP: f32 = 3.0;
const PICTURE: f32 = 28.0;
const PART_HEADER: Vec2 = Vec2::new(WIDTH, 38.0);
const PART_PICTURE: f32 = 20.0;
const NAME_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 12.0;
/// In letters.
const LONGEST_NAME: usize = 40;
const SIZE_BOX: Vec2 = Vec2::new(110.0, 22.0);

const BRIGHT: Color32 = Color32::from_rgb(235, 237, 242);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
const EDGE: Color32 = Color32::from_rgb(70, 74, 86);
const POINTED_AT: Color32 = Color32::from_rgb(200, 204, 214);
const POINTED_FILL: Color32 = Color32::from_rgb(40, 43, 51);
const CHOSEN_FILL: Color32 = Color32::from_rgb(38, 52, 92);
const PART_FILL: Color32 = Color32::from_rgb(27, 36, 64);
/// The same as what is selected in the view.
const CHOSEN: Color32 = Color32::from_rgb(255, 170, 70);

pub fn list_id() -> Id {
    Id::unique("object list")
}

fn row_id(body: BodyId) -> Id {
    Id::unique(("object", body))
}

fn picture_id(body: BodyId) -> Id {
    Id::unique(("object material", body))
}

fn part_id(part: PartId) -> Id {
    Id::unique(("object part", part))
}

/// What there is to say of an object, besides its name.
#[derive(Clone, Copy, Debug)]
pub struct Details {
    pub sizes: [Option<Listed>; 3],
    /// What it is made of, if that is all the same.
    pub material: Option<Material>,
    /// What it looks like where it is made of nothing in particular.
    pub color: Color32,
}

/// What to head an object with: the name that it was given exactly as that was typed, or else its
/// automatic one.
pub fn title_of(names: &Names, body: BodyId, given: Option<&String>) -> String {
    given.cloned().unwrap_or_else(|| {
        let automatic = names.automatic.get(&body);
        capitalised(automatic.map_or("object", String::as_str))
    })
}

/// The objects there are, and which of them are selected.
#[derive(Clone, Copy, Debug)]
pub struct Objects<'a> {
    /// In the order that they were made.
    pub bodies: &'a [BodyId],
    /// What to call them, and those that some of them were merged from.
    pub names: &'a Names,
    pub merged: &'a HashMap<BodyId, Merged>,
    pub selected: &'a [BodyId],
}

impl<'a> Objects<'a> {
    fn title(&self, body: BodyId) -> String {
        title_of(self.names, body, self.names.given.get(&body))
    }

    /// What it was put together from, if that can be changed.
    fn merged_from(&self, body: BodyId) -> Option<&'a Merged> {
        let merged = self.merged.get(&body);
        merged.filter(|merged| !merged.parts.is_empty())
    }

    /// The one with its sizes laid open.
    fn open(&self) -> Option<BodyId> {
        match self.selected {
            [body] => Some(*body),
            _ => None,
        }
    }
}

/// What to do with an object. Places are in points.
#[derive(Clone, Debug, PartialEq)]
pub enum Ask {
    Select,
    /// Select it along with the others, or let go of only this one.
    Toggle,
    OpenMenu(Pos2),
    ChooseMaterial(Pos2),
    Change(Change),
    /// Change only a part of it, as that was before it was merged.
    ChangePart(PartId, Change),
    /// Call it this, or by its automatic name again if that is empty.
    Rename(String),
    /// The same for a part of it.
    RenamePart(PartId, String),
}

/// What happened on the list.
#[derive(Debug)]
pub struct Shown {
    /// The space it takes up.
    pub area: Rect,
    pub pointed_at: Option<BodyId>,
    /// The part of a merged object to pick out, which is pointed at or has its sizes laid open.
    pub part: Option<PartId>,
    pub asked: Option<(BodyId, Ask)>,
}

/// Where on the screen the list may go: below the compass, or beside it in a low window, and above
/// whichever of the bars along the bottom reach that far across.
pub fn room(screen: Rect, compass: Rect, bars: [Rect; 2]) -> Rect {
    room_across(screen, compass, bars, |right| right - FULL_WIDTH..right)
}

/// The same for something that goes as far `across` as that says, given where its right side is.
pub fn room_across(
    screen: Rect,
    compass: Rect,
    bars: [Rect; 2],
    across: impl Fn(f32) -> Range<f32>,
) -> Rect {
    let above_bars = |across: Range<f32>, top: f32| {
        let reaching = bars.iter().filter(|bar| bar.right() > across.start);
        let bottom = reaching.fold(screen.bottom() - MARGIN, |bottom, bar| {
            bottom.min(bar.top() - PANEL_GAP)
        });
        Rect::from_min_max(pos2(across.start, top), pos2(across.end, bottom))
    };
    let right = screen.right() - MARGIN;
    let below = above_bars(across(right), compass.bottom() + PANEL_GAP);
    if below.height() >= LEAST_HEIGHT {
        return below;
    }
    let right = compass.left() - PANEL_GAP;
    above_bars(across(right), screen.top() + MARGIN)
}

/// Draws the list in as much of `room` as it needs. Only what is in sight is asked for its
/// `details`, so that many objects cost no more to show than a few.
pub fn show(
    ctx: &egui::Context,
    objects: Objects<'_>,
    details: impl Fn(BodyId) -> Option<Details>,
    swatches: &Swatches,
    unit: LengthUnit,
    room: Rect,
) -> Shown {
    let (mut pointed_at, mut part, mut asked) = (None, None, None);
    // Before its size is known, it would be moved over to make room for more than it takes.
    let area = Area::new(list_id()).constrain(false);
    let area = area.fixed_pos(room.min).show(ctx, |ui| {
        let frame = Frame::new().fill(BACKDROP).corner_radius(8);
        frame.inner_margin(PADDING).show(ui, |ui| {
            ui.set_width(WIDTH);
            title(ui, objects.bodies.len());
            let height = room.bottom() - ui.cursor().top() - f32::from(PADDING);
            let height = height.max(0.0);
            // Otherwise it would keep to the height that it had with fewer objects.
            let list = ScrollArea::vertical().min_scrolled_height(height);
            list.max_height(height).show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = ROW_GAP;
                let open = objects.open();
                let is_new = is_newly(ui, open);
                if is_new {
                    open_part(ui, None);
                }
                let naming = Naming::of(ui.ctx());
                for &body in objects.bodies {
                    let is_open = open == Some(body);
                    let naming = naming.as_ref().filter(|naming| naming.body == body);
                    let place = Rect::from_min_size(ui.cursor().min, HEADER);
                    let details = if is_open || naming.is_some() || ui.is_rect_visible(place) {
                        details(body)
                    } else {
                        None
                    };
                    let Some(details) = details else {
                        ui.allocate_space(HEADER);
                        continue;
                    };
                    let row = Row {
                        body,
                        objects,
                        naming,
                        merged: objects.merged_from(body),
                        details,
                        unit,
                        swatches,
                        is_open,
                        is_selected: objects.selected.contains(&body),
                    };
                    let (space, ask) = row.show(ui, &mut part);
                    if ui.rect_contains_pointer(space) {
                        pointed_at = Some(body);
                    }
                    if asked.is_none() {
                        asked = ask.map(|ask| (body, ask));
                    }
                    let is_new_name = naming.is_some_and(Naming::is_new);
                    if is_open && is_new || is_new_name {
                        ui.scroll_to_rect(space, None::<Align>);
                    }
                }
            });
        });
    });
    Shown {
        area: area.response.rect,
        pointed_at,
        part,
        asked,
    }
}

/// The part with its sizes laid open.
fn opened_part(ui: &Ui) -> Option<PartId> {
    ui.data(|data| data.get_temp(list_id().with("part")).flatten())
}

fn open_part(ui: &Ui, part: Option<PartId>) {
    ui.data_mut(|data| data.insert_temp(list_id().with("part"), part));
}

/// A name that is being typed.
#[derive(Clone, Debug)]
struct Naming {
    body: BodyId,
    /// Which part of that it is for, unless it is for all of it.
    part: Option<PartId>,
    typed: String,
    /// The last pass that it was shown in, once it has been.
    shown_in: Option<u64>,
}

impl Naming {
    fn id() -> Id {
        list_id().with("naming")
    }

    fn is_new(&self) -> bool {
        self.shown_in.is_none()
    }

    fn of(ctx: &egui::Context) -> Option<Self> {
        ctx.data(|data| data.get_temp(Self::id()))
    }

    fn keep(self, ctx: &egui::Context) {
        ctx.data_mut(|data| data.insert_temp(Self::id(), self));
    }

    fn end(ctx: &egui::Context) {
        ctx.data_mut(|data| data.remove::<Self>(Self::id()));
    }

    /// A box to type it in, which Escape leaves as it was. Returns what to call something that has
    /// another title now, which was given to it or is automatic.
    fn show(&self, ui: &mut Ui, space: Rect, (title, is_given): (&str, bool)) -> Option<String> {
        let mut typed = self.typed.clone();
        let space = Rect::from_center_size(space.center(), vec2(space.width() - 12.0, 24.0));
        let edit = TextEdit::singleline(&mut typed)
            .id(name_id(self.body, self.part))
            .font(FontId::proportional(NAME_SIZE))
            .char_limit(LONGEST_NAME)
            .align(Align2::LEFT_CENTER);
        let shown = ui.scope(|ui| {
            length_box::outline_boxes(ui);
            ui.put(space, edit)
        });
        let edit = shown.inner;
        let pass = ui.ctx().cumulative_pass_nr();
        if self.is_new() {
            // All of the old name is selected, to be typed over.
            let end = CCursor::new(typed.chars().count());
            let mut state = TextEditState::load(ui.ctx(), edit.id).unwrap_or_default();
            let all = CCursorRange::two(CCursor::new(0), end);
            state.cursor.set_char_range(Some(all));
            state.store(ui.ctx(), edit.id);
            edit.request_focus();
        }
        if self.is_new() || edit.has_focus() {
            Naming {
                typed,
                shown_in: Some(pass),
                ..self.clone()
            }
            .keep(ui.ctx());
            return None;
        }
        Naming::end(ui.ctx());
        let is_left = ui.input(|input| input.key_pressed(Key::Escape));
        // Something clicked further down takes the focus once this has been drawn, which would never
        // be told as losing it. What was typed before the list was closed is not wanted any more.
        let was_typed_in = self.shown_in.is_some_and(|last| last + 1 == pass);
        if !was_typed_in || is_left {
            return None;
        }
        let name = typed.trim();
        let is_same = name == title || name.is_empty() && !is_given;
        (!is_same).then(|| name.to_owned())
    }
}

fn name_id(body: BodyId, part: Option<PartId>) -> Id {
    Id::unique(("object name", body, part))
}

/// Lets a new name for an object be typed over the one that it has, on its row of the list.
pub fn start_naming(ctx: &egui::Context, body: BodyId, names: &Names) {
    Naming {
        body,
        part: None,
        typed: title_of(names, body, names.given.get(&body)),
        shown_in: None,
    }
    .keep(ctx);
}

fn title(ui: &mut Ui, count: usize) {
    if count == 0 {
        ui.label(RichText::new("Objects").strong().size(14.0));
        let purpose = "Each object you add will be listed here.";
        ui.label(RichText::new(purpose).color(FAINT));
        return;
    }
    let title = format!("Objects ({count})");
    ui.label(RichText::new(title).strong().size(14.0));
}

/// Whether the object laid open is a different one from the last time.
fn is_newly(ui: &Ui, open: Option<BodyId>) -> bool {
    let before = ui.data_mut(|data| {
        let last: &mut Option<BodyId> = data.get_temp_mut_or(list_id(), None);
        std::mem::replace(last, open)
    });
    before != open
}

struct Row<'a> {
    body: BodyId,
    objects: Objects<'a>,
    /// The new name that is being typed for it, if there is one.
    naming: Option<&'a Naming>,
    /// What it was put together from, if it was.
    merged: Option<&'a Merged>,
    details: Details,
    unit: LengthUnit,
    swatches: &'a Swatches,
    is_open: bool,
    is_selected: bool,
}

impl Row<'_> {
    /// Draws it, and returns the space it takes up and what was asked for on it. Takes note of the
    /// part to pick out, if there is one.
    fn show(&self, ui: &mut Ui, part: &mut Option<PartId>) -> (Rect, Option<Ask>) {
        let behind = ui.painter().add(egui::Shape::Noop);
        let shown = ui.vertical(|ui| {
            let asked = self.header(ui);
            if !self.is_open {
                return asked;
            }
            let below = match self.merged {
                Some(merged) if !merged.is_resized => self.parts(ui, merged, part),
                merged => {
                    if merged.is_some() {
                        self.note(ui, "All of it was resized, so its parts cannot be changed.");
                    }
                    size_boxes(ui, self.body, self.details.sizes, self.unit).map(Ask::Change)
                }
            };
            ui.add_space(4.0);
            asked.or(below)
        });
        let space = shown.response.rect;
        let fill = if self.is_selected {
            CHOSEN_FILL
        } else if ui.rect_contains_pointer(space) {
            POINTED_FILL
        } else {
            Color32::TRANSPARENT
        };
        let has_focus = ui.memory(|memory| memory.has_focus(row_id(self.body)));
        let edge = if has_focus {
            Stroke::new(1.0, POINTED_AT)
        } else if self.is_selected {
            Stroke::new(1.0, CHOSEN)
        } else {
            Stroke::NONE
        };
        let background = egui::epaint::RectShape::new(space, 4.0, fill, edge, StrokeKind::Inside);
        ui.painter().set(behind, background);
        (space, shown.inner)
    }

    fn header(&self, ui: &mut Ui) -> Option<Ask> {
        let (_, space) = ui.allocate_space(HEADER);
        let row = ui.interact(space, row_id(self.body), Sense::click());
        let name = self.objects.title(self.body);
        row.widget_info(|| {
            WidgetInfo::selected(Role::ListBoxOption, true, self.is_selected, &name)
        });
        let middle = pos2(space.left() + 7.0 + PICTURE / 2.0, space.center().y);
        let picture = Rect::from_center_size(middle, Vec2::splat(PICTURE));
        let picture = self.picture(ui, picture);
        if let Some(naming) = self.naming_of(None) {
            let space = space.with_min_x(picture.rect.right() + 8.0);
            let is_given = self.objects.names.given.contains_key(&self.body);
            return naming.show(ui, space, (&name, is_given)).map(Ask::Rename);
        }
        let below = match self.merged {
            Some(merged) => format!("Merged, {} parts", merged.parts.len()),
            None if self.is_open => String::new(),
            None => describe(self.details.sizes, self.unit),
        };
        let words = Words {
            name,
            below,
            material: self.details.material,
        };
        words.write(ui, space.with_min_x(picture.rect.right() + 8.0));
        if picture.clicked() {
            return Some(Ask::ChooseMaterial(space.left_top()));
        }
        let is_plain = ui.input(|input| input.modifiers.is_none());
        if row.double_clicked() && is_plain {
            start_naming(ui.ctx(), self.body, self.objects.names);
            return None;
        }
        let at = row.interact_pointer_pos().unwrap_or(space.center());
        if row.secondary_clicked() || picture.secondary_clicked() {
            Some(Ask::OpenMenu(at))
        } else if row.clicked() && ui.input(|input| input.modifiers.command) {
            Some(Ask::Toggle)
        } else {
            row.clicked().then_some(Ask::Select)
        }
    }

    /// The new name that is being typed for it or for a part of it.
    fn naming_of(&self, part: Option<PartId>) -> Option<&Naming> {
        self.naming.filter(|naming| naming.part == part)
    }

    /// What it is made of, to click for something else.
    fn picture(&self, ui: &Ui, space: Rect) -> Response {
        let picture = ui.interact(space, picture_id(self.body), Sense::click());
        picture.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Material"));
        let Details {
            material, color, ..
        } = self.details;
        paint_material(ui, space, material, color, self.swatches);
        let edge = if picture.hovered() || picture.has_focus() {
            Stroke::new(2.0, POINTED_AT)
        } else {
            Stroke::new(1.0, EDGE)
        };
        let painter = ui.painter();
        painter.rect_stroke(space, 0.0, edge, StrokeKind::Outside);
        picture.on_hover_text("Choose what it is made of")
    }

    /// Every part of a merged object, of which one can be open to change its sizes.
    fn parts(&self, ui: &mut Ui, merged: &Merged, picked: &mut Option<PartId>) -> Option<Ask> {
        let open = opened_part(ui);
        let mut asked = None;
        let mut pointed_at = None;
        for part in &merged.parts {
            let is_open = open == Some(part.id);
            let (space, ask) = self.part(ui, part, is_open);
            if ui.rect_contains_pointer(space) {
                pointed_at = Some(part.id);
            }
            asked = asked.or(ask);
        }
        let is_here = |id: &PartId| merged.parts.iter().any(|part| part.id == *id);
        *picked = pointed_at.or(open.filter(is_here));
        let overall = describe(self.details.sizes, self.unit);
        self.note(ui, &format!("Overall {overall}"));
        asked
    }

    fn part(&self, ui: &mut Ui, part: &PartOf, is_open: bool) -> (Rect, Option<Ask>) {
        let behind = ui.painter().add(egui::Shape::Noop);
        let shown = ui.vertical(|ui| {
            let (_, space) = ui.allocate_space(PART_HEADER);
            let row = ui.interact(space, part_id(part.id), Sense::click());
            let name = title_of(self.objects.names, part.id.body, part.given.as_ref());
            row.widget_info(|| WidgetInfo::selected(Role::ListBoxOption, true, is_open, &name));
            let middle = pos2(space.left() + 22.0, space.center().y);
            let picture = Rect::from_center_size(middle, Vec2::splat(PART_PICTURE));
            let color = part.color.map_or(EDGE, to_shown);
            paint_material(ui, picture, part.material, color, self.swatches);
            let beside = space.with_min_x(picture.right() + 8.0);
            let renamed = if let Some(naming) = self.naming_of(Some(part.id)) {
                naming.show(ui, beside, (&name, part.given.is_some()))
            } else {
                let below = if is_open {
                    String::new()
                } else {
                    describe(part.sizes, self.unit)
                };
                let words = Words {
                    name: name.clone(),
                    below,
                    material: part.material,
                };
                words.write(ui, beside);
                None
            };
            if row.clicked() {
                open_part(ui, (!is_open).then_some(part.id));
            }
            if row.double_clicked() {
                Naming {
                    body: self.body,
                    part: Some(part.id),
                    typed: name,
                    shown_in: None,
                }
                .keep(ui.ctx());
            }
            let row = row.on_hover_text("Double-click to give it another name.");
            let change = is_open.then(|| size_boxes(ui, part.id, part.sizes, self.unit));
            if is_open {
                ui.add_space(4.0);
            }
            let change = change.flatten();
            let change = change.map(|change| Ask::ChangePart(part.id, change));
            let renamed = renamed.map(|name| Ask::RenamePart(part.id, name));
            (row.has_focus(), change.or(renamed))
        });
        let (has_focus, ask) = shown.inner;
        let space = shown.response.rect;
        let is_pointed_at = ui.rect_contains_pointer(space);
        let edge = match (has_focus || is_pointed_at, is_open) {
            (true, _) => Stroke::new(1.0, POINTED_AT),
            (false, true) => Stroke::new(1.0, CHOSEN),
            (false, false) => Stroke::NONE,
        };
        let inner = space.shrink2(Vec2::new(6.0, 0.0));
        let background =
            egui::epaint::RectShape::new(inner, 4.0, PART_FILL, edge, StrokeKind::Inside);
        ui.painter().set(behind, background);
        (space, ask)
    }

    /// Something to know about the object, in small letters.
    fn note(&self, ui: &mut Ui, words: &str) {
        let margin = Margin {
            left: 12,
            ..Margin::ZERO
        };
        Frame::new().inner_margin(margin).show(ui, |ui| {
            let words = RichText::new(words).size(DETAIL_SIZE).color(FAINT);
            ui.add(Label::new(words).selectable(false).wrap());
        });
    }
}

/// What a row says.
struct Words {
    name: String,
    /// Smaller, below the name, which without it is in the middle.
    below: String,
    material: Option<Material>,
}

impl Words {
    fn write(self, ui: &Ui, space: Rect) {
        let space = space.shrink2(Vec2::new(0.0, 5.0));
        let space = space.with_max_x(space.right() - 10.0);
        let write = |words: String, size: f32, color: Color32, width: f32| {
            let words = WidgetText::from(RichText::new(words).color(color));
            let font = FontId::proportional(size);
            words.into_galley(ui, Some(TextWrapMode::Truncate), width, font)
        };
        let material = self.material.map_or("Mixed", Material::name);
        let material = write(material.into(), DETAIL_SIZE, FAINT, space.width());
        let left = space.width() - material.size().x - 8.0;
        let name = write(self.name, NAME_SIZE, BRIGHT, left.max(0.0));
        let line = if self.below.is_empty() {
            space
        } else {
            space.with_max_y(space.center().y)
        };
        let painter = ui.painter();
        let at = Align2::RIGHT_CENTER.align_size_within_rect(material.size(), line);
        painter.galley(at.min, material, FAINT);
        let at = Align2::LEFT_CENTER.align_size_within_rect(name.size(), line);
        painter.galley(at.min, name, BRIGHT);
        if !self.below.is_empty() {
            let line = space.with_min_y(space.center().y);
            let below = write(self.below, DETAIL_SIZE, FAINT, space.width());
            let at = Align2::LEFT_CENTER.align_size_within_rect(below.size(), line);
            painter.galley(at.min, below, FAINT);
        }
    }
}

/// A picture of a material, or the `color` of something made of nothing in particular.
fn paint_material(
    ui: &Ui,
    space: Rect,
    material: Option<Material>,
    color: Color32,
    swatches: &Swatches,
) {
    let made_of = material.filter(|material| *material != Material::Plain);
    if let Some(texture) = made_of.and_then(|material| swatches.of(material)) {
        let all = Rect::from_min_max(Pos2::ZERO, pos2(1.0, 1.0));
        ui.painter().image(texture, space, all, Color32::WHITE);
    } else if material.is_some() {
        ui.painter().rect_filled(space, 0.0, color);
    }
}

/// A colour in linear light, as the screen has it.
pub fn to_shown(color: Vec3) -> Color32 {
    let [r, g, b] = color.to_array();
    egui::Rgba::from_rgb(r, g, b).into()
}

/// A box for each size of something, and what was typed in one.
fn size_boxes(
    ui: &mut Ui,
    of: impl Hash + Debug,
    sizes: [Option<Listed>; 3],
    unit: LengthUnit,
) -> Option<Change> {
    // Another object must not go on with what is being typed for this one.
    let sizes = ui.push_id(of, |ui| {
        length_box::outline_boxes(ui);
        ui.spacing_mut().interact_size = SIZE_BOX;
        let mut change = None;
        for (axis, listed) in Axis::ALL.into_iter().zip(sizes) {
            let Some(listed) = listed else {
                continue;
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                ui.add_space(13.0 + PICTURE);
                let name = move_strip::name_of(ui, listed.size.name(axis), axis);
                ui.add_space(6.0);
                let (_, entered) = move_strip::size_box(ui, name.id, (axis, listed), unit, false);
                change = change.or(entered);
            });
        }
        change
    });
    sizes.inner
}

/// All the sizes on one line, from the longest to the shortest whichever way the object stands. What is
/// round starts with how far across it is.
pub(super) fn describe(sizes: [Option<Listed>; 3], unit: LengthUnit) -> String {
    let mut sizes: Vec<_> = sizes.into_iter().flatten().collect();
    sizes.sort_by(|a, b| {
        let is_across = |own: &Listed| matches!(own.size, Size::Diameter(_));
        let across_first = is_across(b).cmp(&is_across(a));
        across_first.then(b.length.total_cmp(&a.length))
    });
    let sizes = sizes.into_iter().map(|listed| {
        let figure = unit.figure(listed.length);
        match listed.size {
            Size::Diameter(_) => format!("Ø {figure}"),
            _ => figure,
        }
    });
    let sizes: Vec<_> = sizes.collect();
    format!("{} {}", sizes.join(" × "), unit.symbol())
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;

    use egui::{Event, Key, Modifiers, PointerButton, vec2};

    use super::*;
    use crate::kernel::protocol::StepId;
    use crate::ui::strip;
    use crate::ui::test_support::{Screen, button};
    use crate::viewport::changes::{End, Kept};

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const ROOM: Rect = Rect::from_min_max(pos2(100.0, 12.0), pos2(340.0, 400.0));
    const BOX: BodyId = BodyId(1);
    const ROD: BodyId = BodyId(2);
    /// Merged into another.
    const OTHER: BodyId = BodyId(9);

    fn details(body: BodyId) -> Option<Details> {
        let listed = |size, length| Listed {
            size,
            length,
            can_change: true,
            kept: Kept::default(),
        };
        let along = |axis, length| Some(listed(Size::Along(axis, End::Max), length));
        let sizes = if body == ROD {
            let across = Some(listed(Size::Diameter(Axis::Z), 25.0));
            [across, None, along(Axis::Z, 40.0)]
        } else {
            let mut sizes = [(Axis::X, 60.0), (Axis::Y, 45.0), (Axis::Z, 30.5)]
                .map(|(axis, length)| along(axis, length));
            sizes[2].as_mut().expect("a height").can_change = false;
            sizes
        };
        Some(Details {
            sizes,
            material: (body == ROD).then_some(Material::Oak),
            color: Color32::GRAY,
        })
    }

    struct Rig {
        screen: Screen,
        bodies: Vec<BodyId>,
        names: Names,
        merged: HashMap<BodyId, Merged>,
        part: Option<PartId>,
        selected: Vec<BodyId>,
        asked: Vec<(BodyId, Ask)>,
        pointed_at: Option<BodyId>,
        looked_up: RefCell<Vec<BodyId>>,
        /// Whether to show one above the toolbar at the same time.
        has_strip: bool,
    }

    impl Rig {
        fn new() -> Self {
            Self::with_named(vec![(BOX, "box 1".into()), (ROD, "cylinder 1".into())])
        }

        fn with_named(named: Vec<(BodyId, String)>) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(640.0, 480.0)),
                bodies: named.iter().map(|(body, _)| *body).collect(),
                names: Names {
                    automatic: named.into_iter().collect(),
                    given: HashMap::new(),
                },
                merged: HashMap::new(),
                part: None,
                selected: Vec::new(),
                asked: Vec::new(),
                pointed_at: None,
                looked_up: RefCell::default(),
                has_strip: false,
            };
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            let objects = Objects {
                bodies: &self.bodies,
                names: &self.names,
                merged: &self.merged,
                selected: &self.selected,
            };
            act(&mut self.screen, &mut |ctx| {
                self.looked_up.borrow_mut().clear();
                if self.has_strip {
                    let toolbar = Rect::from_min_size(pos2(400.0, 440.0), vec2(200.0, 40.0));
                    strip::show(ctx, Id::unique("a strip"), toolbar, None, |ui, numbers| {
                        let (number, _) = length_box::finished(ui, 7.0, 100.0, UNIT);
                        numbers.push(&number);
                    });
                }
                let look_up = |body| {
                    self.looked_up.borrow_mut().push(body);
                    details(body)
                };
                let shown = show(ctx, objects, look_up, &Swatches::default(), UNIT, ROOM);
                assert!(ROOM.expand(0.5).contains_rect(shown.area), "{shown:?}");
                self.pointed_at = shown.pointed_at;
                self.part = shown.part;
                self.asked.extend(shown.asked);
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn select(&mut self, body: BodyId) {
            self.selected = vec![body];
            self.settle();
        }

        fn click(&mut self, words: &str) {
            self.with(|screen, ui| screen.click(words, 0, ui));
        }

        fn type_and_press(&mut self, text: &str, key: Key) {
            self.with(|screen, ui| {
                screen.type_in(text, ui);
                screen.press(key, ui);
                screen.settle(ui);
            });
        }
    }

    fn resized(size: Size, called: Axis, length: f64) -> Ask {
        Ask::Change(Change::Resize {
            size,
            called,
            length,
        })
    }

    #[test]
    fn each_object_has_its_name_sizes_and_material() {
        let rig = Rig::new();
        for words in [
            "Objects (2)",
            "Box 1",
            "60 × 45 × 30.5 mm",
            "Mixed",
            "Cylinder 1",
            "Ø 25 × 40 mm",
            "Oak",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        let empty = Rig::with_named(Vec::new());
        assert!(
            empty
                .screen
                .shows("Each object you add will be listed here.")
        );
    }

    #[test]
    fn a_click_selects_and_a_right_click_opens_the_menu() {
        let mut rig = Rig::new();
        rig.click("Cylinder 1");
        assert_eq!(rig.pointed_at, Some(ROD), "to light it up in the view");
        let mut hold = |modifiers| {
            let held = vec![Event::ModifiersChanged(modifiers)];
            rig.with(|screen, ui| screen.frame(held, ui));
            rig.click("Box 1");
        };
        hold(Modifiers::COMMAND);
        hold(Modifiers::NONE);
        let picture = rig.screen.widget(picture_id(ROD)).center();
        rig.with(|screen, ui| screen.click_at(picture, ui));
        let clicked = [(ROD, Ask::Select), (BOX, Ask::Toggle), (BOX, Ask::Select)];
        assert_eq!(rig.asked[..3], clicked);
        assert!(matches!(rig.asked[3..], [(ROD, Ask::ChooseMaterial(_))]));

        rig.asked.clear();
        let at = rig.screen.find("Box 1", 0);
        rig.with(|screen, ui| {
            for pressed in [true, false] {
                let mut event = button(at, pressed);
                if let Event::PointerButton { button, .. } = &mut event {
                    *button = PointerButton::Secondary;
                }
                screen.frame(vec![Event::PointerMoved(at), event], ui);
            }
        });
        assert_eq!(rig.asked, [(BOX, Ask::OpenMenu(at))]);
    }

    #[test]
    fn only_the_selected_object_has_boxes_which_take_a_new_size_once() {
        let mut rig = Rig::new();
        assert!(!rig.screen.shows("60"));
        rig.select(BOX);
        assert!(rig.screen.shows("Width") && !rig.screen.shows("60 × 45 × 30.5 mm"));
        assert!(rig.screen.shows("Ø 25 × 40 mm"), "the other stays closed");
        rig.click("60");
        rig.type_and_press("80", Key::Tab);
        rig.type_and_press("20", Key::Enter);
        let along = |axis| Size::Along(axis, End::Max);
        let expected = [
            (BOX, resized(along(Axis::X), Axis::X, 80.0)),
            (BOX, resized(along(Axis::Y), Axis::Y, 20.0)),
        ];
        assert_eq!(rig.asked, expected);

        rig.asked.clear();
        rig.click("45");
        rig.type_and_press("70", Key::Escape);
        rig.click("30.5");
        rig.type_and_press("70", Key::Enter);
        assert_eq!(rig.asked, [], "left alone, and not possible");
        // With several there is no telling which one is meant.
        rig.selected = vec![BOX, ROD];
        rig.settle();
        assert!(!rig.screen.shows("Width"));
    }

    #[test]
    fn tab_stays_on_the_list_while_a_strip_has_numbers_too() {
        let mut rig = Rig::new();
        rig.selected = vec![BOX];
        rig.has_strip = true;
        rig.settle();
        rig.click("60");
        rig.type_and_press("80", Key::Tab);
        rig.type_and_press("20", Key::Enter);
        let changed = rig.asked.iter().map(|(_, ask)| match ask {
            Ask::Change(Change::Resize { called, length, .. }) => (*called, *length),
            other => panic!("{other:?}"),
        });
        let changed: Vec<_> = changed.collect();
        assert_eq!(changed, [(Axis::X, 80.0), (Axis::Y, 20.0)]);
    }

    /// The box, which was merged from itself and a taller one, by the number of each.
    fn merged(is_resized: bool) -> Merged {
        let part = |body, height: f64| {
            let along = |axis, length| {
                Some(Listed {
                    size: Size::Along(axis, End::Max),
                    length,
                    can_change: true,
                    kept: Kept::default(),
                })
            };
            PartOf {
                id: PartId {
                    merge: StepId(2),
                    body,
                },
                given: None,
                sizes: [
                    along(Axis::X, 20.0),
                    along(Axis::Y, 80.0),
                    along(Axis::Z, height),
                ],
                material: Some(Material::Pine),
                color: None,
                outline: Vec::new(),
            }
        };
        Merged {
            parts: vec![part(BOX, 25.0), part(OTHER, 41.0)],
            is_resized,
            boards: Vec::new(),
        }
    }

    #[test]
    fn a_double_click_lets_a_name_be_typed() {
        let mut rig = Rig::new();
        let start = |rig: &mut Rig, words: &str| {
            // Any sooner after the last click it would be a third one.
            rig.with(|screen, ui| (0..60).for_each(|_| screen.frame(vec![], ui)));
            for _ in 0..2 {
                rig.click(words);
            }
            rig.settle();
            assert!(Naming::of(&rig.screen.ctx).is_some(), "{words}");
            rig.asked.clear();
        };
        // All of the old one is selected, to be typed over.
        start(&mut rig, "Box 1");
        rig.type_and_press("  top Shelf ", Key::Enter);
        let named = |name: &str| (BOX, Ask::Rename(name.into()));
        assert_eq!(rig.asked, [named("top Shelf")]);
        rig.names.give(BOX, "top Shelf");
        rig.settle();
        assert!(rig.screen.shows("top Shelf") && !rig.screen.shows("Box 1"));

        start(&mut rig, "top Shelf");
        rig.type_and_press("Rack", Key::Escape);
        assert_eq!(rig.asked, [], "left as it was");
        assert!(rig.screen.shows("top Shelf") && !rig.screen.shows("Rack"));

        start(&mut rig, "top Shelf");
        rig.type_and_press("top Shelf", Key::Enter);
        assert_eq!(rig.asked, [], "the same again");

        start(&mut rig, "top Shelf");
        rig.type_and_press(" ", Key::Enter);
        assert_eq!(rig.asked, [named("")], "back to the automatic one");
        rig.names.give(BOX, "");
        rig.settle();
        start(&mut rig, "Box 1");
        rig.type_and_press(" ", Key::Enter);
        assert_eq!(rig.asked, [], "it has that already");

        // Going on to something else keeps what was typed.
        start(&mut rig, "Box 1");
        rig.with(|screen, ui| screen.type_in("Rack", ui));
        rig.click("Cylinder 1");
        rig.settle();
        assert!(rig.asked.contains(&named("Rack")), "{:?}", rig.asked);
    }

    #[test]
    fn a_name_can_be_typed_for_an_object_that_was_out_of_sight() {
        let named = (0..500).map(|body| (BodyId(body), format!("box {body}")));
        let mut rig = Rig::with_named(named.collect());
        let body = BodyId(400);
        start_naming(&rig.screen.ctx, body, &rig.names);
        rig.with(|screen, ui| {
            for _ in 0..60 {
                screen.frame(vec![], ui);
            }
        });
        let space = rig.screen.widget(name_id(body, None));
        assert!(ROOM.contains_rect(space), "{space:?}");
        rig.type_and_press("Shelf", Key::Enter);
        assert_eq!(rig.asked, [(body, Ask::Rename("Shelf".into()))]);
    }

    #[test]
    fn a_merged_object_lists_its_parts_to_change_one_of_them() {
        let mut rig = Rig::new();
        rig.names.automatic.insert(OTHER, "box 2".into());
        rig.merged.insert(BOX, merged(false));
        rig.settle();
        assert!(rig.screen.shows("Merged, 2 parts"));
        assert!(
            !rig.screen.shows("60 × 45 × 30.5 mm"),
            "none of it is that big"
        );
        rig.select(BOX);
        assert!(rig.screen.shows("80 × 25 × 20 mm") && rig.screen.shows("80 × 41 × 20 mm"));
        assert!(rig.screen.shows("Overall 60 × 45 × 30.5 mm"));
        assert!(!rig.screen.shows("Height"), "none is open yet");
        assert_eq!(rig.part, None);
        rig.click("Box 2");
        rig.click("41");
        rig.type_and_press("50", Key::Enter);
        let part = PartId {
            merge: StepId(2),
            body: OTHER,
        };
        let Ask::Change(change) = resized(Size::Along(Axis::Z, End::Max), Axis::Z, 50.0) else {
            unreachable!("it is a change");
        };
        assert_eq!(rig.asked, [(BOX, Ask::ChangePart(part, change))]);
        assert_eq!(rig.part, Some(part), "to pick it out in the view");
        // It is for another object now.
        rig.with(|screen, ui| screen.frame(vec![Event::PointerGone], ui));
        rig.select(ROD);
        rig.select(BOX);
        assert_eq!(rig.part, None);
    }

    #[test]
    fn a_part_can_be_renamed_like_a_whole_object() {
        let mut rig = Rig::new();
        rig.names.automatic.insert(OTHER, "box 2".into());
        let own = merged(false);
        let part = own.parts[1].id;
        rig.merged.insert(BOX, own);
        rig.select(BOX);
        let at = rig.screen.find("Box 2", 0);
        for _ in 0..2 {
            rig.with(|screen, ui| screen.click_at(at, ui));
        }
        rig.settle();
        rig.type_and_press("Bracket", Key::Enter);
        let named = Ask::RenamePart(part, "Bracket".into());
        assert_eq!(rig.asked, [(BOX, named)]);
        assert!(rig.screen.shows("Box 1"), "only that one is typed over");
    }

    #[test]
    fn a_merged_object_that_was_resized_has_only_sizes_of_its_own() {
        let mut rig = Rig::new();
        rig.merged.insert(BOX, merged(true));
        rig.select(BOX);
        assert!(
            rig.screen
                .shows("All of it was resized, so its parts cannot be changed.")
        );
        assert!(rig.screen.shows("Width") && !rig.screen.shows("80 × 25 × 20 mm"));
        rig.click("60");
        rig.type_and_press("80", Key::Enter);
        assert!(matches!(rig.asked[..], [(BOX, Ask::Change(_))]));
    }

    #[test]
    fn a_long_list_looks_up_only_what_is_in_sight_and_goes_to_what_is_selected() {
        let named = (0..500).map(|body| (BodyId(body), format!("box {body}")));
        let mut rig = Rig::with_named(named.collect());
        assert!(rig.looked_up.borrow().len() < 12);
        rig.select(BodyId(400));
        rig.with(|screen, ui| {
            for _ in 0..60 {
                screen.frame(vec![], ui);
            }
        });
        let height = rig.screen.space_of("Height", 0);
        assert!(ROOM.contains_rect(height), "{height:?}");
        assert!(rig.looked_up.borrow().len() < 12);
    }

    #[test]
    fn it_goes_below_the_compass_or_beside_it_in_a_low_window() {
        let compass = |screen: Rect| {
            let corner = pos2(screen.right() - MARGIN, 290.0);
            Rect::from_min_max(corner - vec2(196.0, 240.0), corner)
        };
        for size in [vec2(1280.0, 800.0), crate::ui::SMALLEST_WINDOW] {
            let screen = Rect::from_min_size(Pos2::ZERO, size);
            let middle = pos2(size.x / 2.0, size.y - 24.0);
            let toolbar = Rect::from_center_size(middle, vec2(740.0, 48.0));
            let strip = toolbar.translate(vec2(0.0, -52.0));
            let room = room(screen, compass(screen), [toolbar, strip]);
            assert!(screen.contains_rect(room) && room.height() >= 200.0);
            for other in [toolbar, strip, compass(screen)] {
                assert!(!room.intersects(other), "{room:?} {other:?}");
            }
        }
    }
}
