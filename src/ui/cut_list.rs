//! The panel that shows how to cut every part from sheets or lengths.

use egui::{
    Align, Area, Button, Color32, FontId, Frame, Galley, Id, Layout, Painter, PointerButton, Pos2,
    Rect, Response, RichText, Role, ScrollArea, Sense, Stroke, StrokeKind, TextWrapMode, Ui, Vec2,
    WidgetInfo, WidgetText, pos2, vec2,
};
use glam::DVec2;
use std::sync::Arc;

use super::icons::{Accent, Icon};
use super::length_box;
use super::move_strip::type_in_next;
use super::{BACKDROP, MARGIN, PANEL_GAP};
use crate::cut_list::kind::{Across, Kind};
use crate::cut_list::layout::{Place, Reason, Size};
use crate::cut_list::parts::{Row, Whereabouts};
use crate::cut_list::planner::{Cut, CutList, Drawing, Plan, Scope, Target};
use crate::cut_list::stock::{
    Cuts, MOST_SHEETS, MOST_TRIM, Pile, SIDE_LIMITS, Supply, THICKEST_BLADE, size_of,
};
use crate::kernel::protocol::BodyId;
use crate::units::LengthUnit;
use crate::viewport::finish::Material;

const PADDING: i8 = 10;
const SPACING: f32 = 16.0;
/// Between the lines over what is trimmed off, from one to the next along an edge.
const HATCH_GAP: f32 = 5.0;
/// Of the parts, and of the sheets beside them. In a narrow window, they are below them instead.
const PARTS_WIDTH: f32 = 252.0;
const SHEET_WIDTH: f32 = 332.0;
const WIDTH: f32 = PARTS_WIDTH + SPACING + SHEET_WIDTH;
pub const FULL_WIDTH: f32 = WIDTH + 2.0 * PADDING as f32;
const TALLEST_SHEET: f32 = 300.0;
/// Of every length, however wide that really is.
const LENGTH_HEIGHT: f32 = 32.0;
const ROW_HEIGHT: f32 = 38.0;
/// More, for a row that has to say why something is left out.
const REASON_HEIGHT: f32 = 16.0;
const SIZE_BOX: Vec2 = Vec2::new(86.0, 22.0);
/// Of a sheet, with how many of them on the same line.
const SIDE_BOX: Vec2 = Vec2::new(78.0, 22.0);
const TRIM_BOX: Vec2 = Vec2::new(62.0, 22.0);
const COUNT_BOX: Vec2 = Vec2::new(40.0, 22.0);
const SMALL_BUTTON: Vec2 = Vec2::splat(20.0);
/// Between a number and the buttons on either side of it.
const COUNTER_GAP: f32 = 4.0;
const COUNTER_WIDTH: f32 = COUNT_BOX.x + 2.0 * (SMALL_BUTTON.x + COUNTER_GAP);
/// For how many of each size are in stock and to buy.
const WIDE_COLUMN: f32 = 110.0;
/// For the stock and for what to buy.
const NARROW_COLUMNS: [f32; 2] = [COUNTER_WIDTH, 44.0];
const STOCK_HEIGHT: f32 = 20.0;
/// To cut a part from the other kind of thing.
const SWITCH_BUTTON: f32 = 18.0;

const HEADING_SIZE: f32 = 13.5;
const NAME_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 12.0;
const PIECE_SIZE: f32 = 11.0;

const BRIGHT: Color32 = Color32::from_rgb(235, 237, 242);
const TRIM_LINES: Color32 = Color32::from_rgb(120, 126, 140);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
const EDGE: Color32 = Color32::from_rgb(70, 74, 86);
const SHEET_FILL: Color32 = Color32::from_rgb(34, 37, 45);
const PIECE_FILL: Color32 = Color32::from_rgb(222, 178, 116);
const PIECE_WORDS: Color32 = Color32::from_rgb(40, 28, 12);
const LIT_FILL: Color32 = Color32::from_rgb(38, 52, 92);
/// The same as what is selected in the view.
const LIT_EDGE: Color32 = Color32::from_rgb(255, 170, 70);
/// Of whatever the user puts somewhere.
const MOVED_EDGE: Color32 = Color32::from_rgb(77, 184, 240);
const GOOD: Color32 = Color32::from_rgb(126, 200, 130);
const BAD: Color32 = Color32::from_rgb(255, 120, 110);

/// How close to the top or bottom of the list something is held for that to scroll, in points, and by
/// how many of those in a second.
const SCROLL_EDGE: f32 = 40.0;
const SCROLL_SPEED: f32 = 500.0;

pub fn panel_id() -> Id {
    Id::unique("cut list")
}

fn row_id(plan: usize, row: usize) -> Id {
    Id::unique(("cut list row", plan, row))
}

/// A part that is being dragged to somewhere else.
#[derive(Clone, Debug)]
struct Held {
    part: Whereabouts,
    name: String,
    /// What it is cut from.
    kind: Kind,
    /// Where it was taken hold of, from its corner.
    grip: Size,
    /// The same on the screen, and how large it is there.
    grip_on_screen: Vec2,
    size_on_screen: Vec2,
}

impl Held {
    fn id() -> Id {
        panel_id().with("held")
    }

    /// Lets go of it if whatever holds it is gone, or if the user would rather not after all.
    fn still(ctx: &egui::Context) -> Option<Self> {
        let is_over = ctx.input(|input| {
            let pointer = &input.pointer;
            let is_held = pointer.primary_down() || pointer.primary_released();
            !is_held || input.key_pressed(egui::Key::Escape)
        });
        if is_over {
            ctx.data_mut(|data| data.remove::<Self>(Self::id()));
        }
        ctx.data(|data| data.get_temp(Self::id()))
    }

    /// Draws it below the pointer, letting what is behind it through.
    fn show(&self, ctx: &egui::Context, at: Pos2) {
        ctx.set_cursor_icon(egui::CursorIcon::Grabbing);
        let layer = egui::LayerId::new(egui::Order::Tooltip, Self::id());
        let space = Rect::from_min_size(at - self.grip_on_screen, self.size_on_screen);
        let edge = Stroke::new(1.0, MOVED_EDGE);
        let fill = PIECE_FILL.gamma_multiply(0.35);
        let painter = ctx.layer_painter(layer);
        painter.rect(space, 0.0, fill, edge, StrokeKind::Inside);
        let font = FontId::proportional(PIECE_SIZE);
        let middle = egui::Align2::CENTER_CENTER;
        painter.text(space.center(), middle, &self.name, font, BRIGHT);
    }

    /// Scrolls whatever is around `ui` while this is held near the top or the bottom of it.
    fn scroll(ui: &Ui, at: Pos2) {
        let shown = ui.clip_rect();
        let above = (shown.top() + SCROLL_EDGE - at.y).clamp(0.0, SCROLL_EDGE);
        let below = (at.y - shown.bottom() + SCROLL_EDGE).clamp(0.0, SCROLL_EDGE);
        let speed = SCROLL_SPEED * (above - below) / SCROLL_EDGE;
        if speed != 0.0 && shown.x_range().contains(at.x) {
            let time = ui.input(|input| input.stable_dt.min(0.1));
            let none = egui::style::ScrollAnimation::none();
            ui.scroll_with_delta_animation(vec2(0.0, speed * time), none);
            ui.ctx().request_repaint();
        }
    }
}

/// What happened on the panel.
#[derive(Debug)]
pub struct Shown {
    /// The space it takes up.
    pub area: Rect,
    /// The parts to pick out in the view.
    pub pointed_at: Vec<Whereabouts>,
}

/// Draws the panel at the right of `room`, in as much of that as it needs, and applies what was
/// typed on it. The parts of the body `seen`, which is pointed at in the view, stand out.
pub fn show(
    ctx: &egui::Context,
    list: &mut CutList,
    cuts: &mut Cuts,
    seen: Option<BodyId>,
    unit: LengthUnit,
    room: Rect,
) -> Shown {
    let mut pointed_at = Vec::new();
    let width = room.width() - 2.0 * f32::from(PADDING);
    let remembered = panel_id().with("pointed at");
    let before: Vec<Whereabouts> = ctx
        .data(|data| data.get_temp(remembered))
        .unwrap_or_default();
    let held = Held::still(ctx);
    let pointer = ctx.input(|input| input.pointer.latest_pos());
    let held_at = held.as_ref().zip(pointer);
    let can_move = list.scope == Scope::All;
    // Before its size is known, it would be moved over to make room for more than it takes.
    let area = Area::new(panel_id()).constrain(false);
    let area = area.fixed_pos(room.min).show(ctx, |ui| {
        let frame = Frame::new().fill(BACKDROP).corner_radius(8);
        frame.inner_margin(PADDING).show(ui, |ui| {
            ui.set_width(width);
            title(ui, &mut list.scope);
            blade_box(ui, &mut cuts.blade, unit);
            if let Some(words) = nothing_to_show(list) {
                ui.label(RichText::new(words).color(FAINT));
                return;
            }
            let height = room.bottom() - ui.cursor().top() - f32::from(PADDING);
            let height = height.max(0.0);
            // Otherwise it would keep to the height that it had with fewer parts.
            let scroll = ScrollArea::vertical().min_scrolled_height(height);
            scroll.max_height(height).show(ui, |ui| {
                // Each in a scope, as otherwise whatever is being typed below loses the keyboard when
                // something is added above it.
                ui.scope(|ui| materials(ui, list.plans(), cuts, unit));
                for (index, plan) in list.plans().iter().enumerate() {
                    let shown = Shower {
                        index,
                        plan,
                        drawings: plan.drawings(&cuts.supply_of(plan.group.kind)),
                        unit,
                        seen,
                        before: &before,
                        held_at,
                        can_move,
                    };
                    ui.scope(|ui| shown.show(ui, cuts, &mut pointed_at));
                }
                if let Some((_, at)) = held_at {
                    Held::scroll(ui, at);
                }
            });
        });
    });
    if let Some((held, at)) = held_at {
        held.show(ctx, at);
        if ctx.input(|input| input.pointer.primary_released()) {
            ctx.data_mut(|data| data.remove::<Held>(Held::id()));
        }
    }
    if pointed_at != before {
        // What goes with it is drawn already.
        ctx.request_repaint();
        ctx.data_mut(|data| data.insert_temp(remembered, pointed_at.clone()));
    }
    Shown {
        area: area.response.rect,
        pointed_at,
    }
}

/// Where on the screen the panel may go: at the right, beside the list at the left if that is open,
/// below the compass or beside it in a low window, and above the `bars` along the bottom.
pub fn room(screen: Rect, compass: Rect, bars: [Rect; 2], list: Option<Rect>) -> Rect {
    let left = list.map_or(screen.left() + MARGIN, |list| list.right() + PANEL_GAP);
    let across = |right: f32| (right - FULL_WIDTH).max(left)..right;
    super::object_list::room_across(screen, compass, bars, across)
}

fn nothing_to_show(list: &CutList) -> Option<&'static str> {
    match (list.is_empty(), list.scope) {
        (true, Scope::All) => Some("Each object you add will be listed here, with how to cut it."),
        (true, Scope::Selected) => Some("Select an object to see how to cut it."),
        (false, _) => list.plans().is_empty().then_some("Working it out…"),
    }
}

fn title(ui: &mut Ui, scope: &mut Scope) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("Cut list").strong().size(14.0));
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            for (which, name) in [
                (Scope::Selected, "Only selected"),
                (Scope::All, "All objects"),
            ] {
                ui.selectable_value(scope, which, name);
            }
        });
    });
}

fn faint(words: impl Into<String>) -> RichText {
    RichText::new(words).color(FAINT).size(DETAIL_SIZE)
}

fn blade_box(ui: &mut Ui, blade: &mut f64, unit: LengthUnit) {
    ui.horizontal(|ui| {
        length_box::outline_boxes(ui);
        ui.spacing_mut().interact_size = SIZE_BOX;
        let name = ui.label(faint("Blade thickness"));
        let (number, typed) = length_box::finished(ui, *blade, THICKEST_BLADE, unit);
        let number = number.labelled_by(name.id);
        number.on_hover_text("How much wood each cut turns into dust");
        *blade = typed.filter(|typed| *typed >= 0.0).unwrap_or(*blade);
    });
    ui.add_space(4.0);
}

/// Every size that there is for all of the parts together: how many it takes, how many of those are
/// in stock, to type over, and how many are to buy.
fn materials(ui: &mut Ui, plans: &[Plan], cuts: &mut Cuts, unit: LengthUnit) {
    let supplies = plans.iter().map(|plan| {
        let supply = cuts.supply_of(plan.group.kind);
        (plan, supply)
    });
    let supplies: Vec<_> = supplies.collect();
    if !supplies.iter().any(|(_, own)| own.sized().next().is_some()) {
        return;
    }
    ui.separator();
    length_box::outline_boxes(ui);
    ui.spacing_mut().interact_size = vec2(COUNT_BOX.x, STOCK_HEIGHT);
    let heading = |ui: &mut Ui, words: &str| {
        ui.label(RichText::new(words).strong().size(HEADING_SIZE));
    };
    materials_line(
        ui,
        |ui| heading(ui, "Materials"),
        |ui| drop(ui.centered_and_justified(|ui| heading(ui, "Stock"))),
        |ui| heading(ui, "To buy"),
    );
    for (plan, supply) in supplies {
        let kind = supply.kind;
        let needed = plan.needed();
        let mut changed = supply.clone();
        for (own, now) in supply.own.iter().zip(&mut changed.own) {
            let Some(size) = size_of(&kind, own) else {
                continue;
            };
            let needed = needed.iter().find(|needed| needed.size == size);
            let (from_stock, bought) =
                needed.map_or((0, 0), |needed| (needed.from_stock, needed.bought));
            let long = if kind.is_length() { " long" } else { "" };
            let (what, size) = (describe(&kind, unit), figures(&kind, size, unit));
            let count = from_stock + bought;
            let what = format!("{count} × {what}, {size} {}{long}", unit.symbol());
            let color = |count: usize, some: Color32| if count == 0 { FAINT } else { some };
            materials_line(
                ui,
                |ui| {
                    let what = RichText::new(what).size(NAME_SIZE);
                    ui.label(what.color(color(count, BRIGHT)));
                },
                |ui| {
                    ui.horizontal(|ui| {
                        ui.add_space((ui.available_width() - COUNTER_WIDTH) / 2.0);
                        let counter = Counter {
                            shown: own.in_stock,
                            fewest: 0,
                            why_no_fewer: "You have none of these",
                            purpose: "How many of these you have already",
                            is_to_type: false,
                        };
                        let (_, changed) = counter.show(ui);
                        now.in_stock = changed.unwrap_or(own.in_stock);
                    });
                },
                |ui| {
                    let bought = RichText::new(bought.to_string()).color(color(bought, GOOD));
                    ui.label(bought.size(NAME_SIZE));
                },
            );
        }
        if changed != supply {
            cuts.change(changed);
        }
    }
}

/// Something to the left of two columns.
fn materials_line(
    ui: &mut Ui,
    what: impl FnOnce(&mut Ui),
    stock: impl FnOnce(&mut Ui),
    to_buy: impl FnOnce(&mut Ui),
) {
    let is_wide = ui.available_width() >= WIDTH - 1.0;
    let columns = if is_wide {
        [WIDE_COLUMN; 2]
    } else {
        NARROW_COLUMNS
    };
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let room = vec2(ui.available_width() - columns[0] - columns[1], STOCK_HEIGHT);
        let to_the_left = Layout::left_to_right(Align::Center).with_main_wrap(true);
        ui.allocate_ui_with_layout(room, to_the_left, |ui| {
            ui.set_width(room.x);
            what(ui);
        });
        let [stock_size, to_buy_size] = columns.map(|column| vec2(column, STOCK_HEIGHT));
        let centred = Layout::centered_and_justified(egui::Direction::LeftToRight);
        ui.allocate_ui_with_layout(stock_size, Layout::top_down(Align::Center), |ui| {
            ui.set_width(stock_size.x);
            stock(ui);
        });
        ui.allocate_ui_with_layout(to_buy_size, centred, to_buy);
    });
}

fn describe(kind: &Kind, unit: LengthUnit) -> String {
    let material = kind.material.map_or("Mixed", Material::name);
    format!("{material}, {}", describe_section(kind, unit))
}

fn describe_section(kind: &Kind, unit: LengthUnit) -> String {
    let thickness = unit.describe(kind.thickness);
    match kind.across {
        None => format!("{thickness} thick"),
        Some(Across::Round) => format!("{thickness} round"),
        Some(Across::Flat(width)) => {
            let [thickness, width] = [kind.thickness, width].map(|own| unit.figure(own));
            format!("{thickness} × {width} {}", unit.symbol())
        }
    }
}

/// The size of something that is laid out, without the unit. Of a length, that is only how long it is.
fn figures(kind: &Kind, size: Size, unit: LengthUnit) -> String {
    let [length, width] = [size.length, size.width].map(|own| unit.figure(own as f64 / 1000.0));
    if kind.is_length() {
        length
    } else {
        format!("{length} × {width}")
    }
}

/// Parts from the same sheets or lengths, and how to cut those.
struct Shower<'a> {
    index: usize,
    plan: &'a Plan,
    drawings: Vec<Drawing<'a>>,
    unit: LengthUnit,
    seen: Option<BodyId>,
    /// What was pointed at on the last frame.
    before: &'a [Whereabouts],
    /// What is being dragged, and where the pointer is.
    held_at: Option<(&'a Held, Pos2)>,
    /// Whether parts can be moved, for which all of them have to be there.
    can_move: bool,
}

impl Shower<'_> {
    fn kind(&self) -> &Kind {
        &self.plan.group.kind
    }

    /// What to call one of those that parts are cut from.
    fn noun(&self) -> &'static str {
        if self.kind().is_length() {
            "length"
        } else {
            "sheet"
        }
    }

    fn show(&self, ui: &mut Ui, cuts: &mut Cuts, pointed_at: &mut Vec<Whereabouts>) {
        ui.separator();
        let heading = describe(self.kind(), self.unit);
        ui.label(RichText::new(heading).strong().size(HEADING_SIZE));
        if ui.available_width() < WIDTH - 1.0 {
            self.parts(ui, cuts, pointed_at);
            ui.add_space(6.0);
            self.sheets(ui, cuts, pointed_at);
            return;
        }
        ui.horizontal_top(|ui| {
            ui.spacing_mut().item_spacing.x = SPACING;
            let column = |ui: &mut Ui, width: f32, draw: &mut dyn FnMut(&mut Ui)| {
                ui.vertical(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.set_width(width);
                    draw(ui);
                });
            };
            column(ui, PARTS_WIDTH, &mut |ui| self.parts(ui, cuts, pointed_at));
            column(ui, SHEET_WIDTH, &mut |ui| self.sheets(ui, cuts, pointed_at));
        });
    }

    fn is_lit(&self, at: Whereabouts) -> bool {
        self.seen == Some(at.body) || self.before.contains(&at)
    }

    fn parts(&self, ui: &mut Ui, cuts: &mut Cuts, pointed_at: &mut Vec<Whereabouts>) {
        self.stock(ui, cuts);
        let rows = &self.plan.group.rows;
        let count: usize = rows.iter().map(|row| row.parts.len()).sum();
        ui.label(faint(format!("Parts ({count})")));
        ui.spacing_mut().item_spacing.y = 2.0;
        for (index, row) in rows.iter().enumerate() {
            self.row(ui, index, row, cuts, pointed_at);
        }
    }

    /// What there is to cut from, to type over.
    fn stock(&self, ui: &mut Ui, cuts: &mut Cuts) {
        let kind = *self.kind();
        let before = cuts.supply_of(kind);
        let mut supply = before.clone();
        // What is being typed belongs to these, wherever they are listed.
        let width = match kind.across {
            Some(Across::Flat(width)) => Some(width.to_bits()),
            Some(Across::Round) | None => None,
        };
        let name = kind.material.map(Material::name);
        let of = (name, kind.thickness.to_bits(), kind.is_length(), width);
        ui.push_id(of, |ui| {
            length_box::outline_boxes(ui);
            ui.label(faint(if kind.is_length() {
                "Lengths to cut from"
            } else {
                "Sheets to cut from"
            }));
            self.own_piles(ui, &mut supply);
            if kind.material.is_some_and(Material::has_grain) {
                let keep = blue_tick(ui, &mut supply.keep_grain, "Keep the grain direction");
                keep.on_hover_text(
                    "Untick this if parts may be turned across the grain to save wood",
                );
            }
        });
        self.summary(ui);
        ui.add_space(4.0);
        if supply != before {
            cuts.change(supply);
        }
    }

    /// The sheets or lengths, each to type over or remove, and a way to add another.
    fn own_piles(&self, ui: &mut Ui, supply: &mut Supply) {
        let added = ui.scope_id().with("added");
        let is_new = ui.data_mut(|data| data.remove_temp::<bool>(added));
        let newest = is_new.and(supply.own.len().checked_sub(1));
        let joined = ui.scope_id().with("joined");
        let to_count: Option<usize> = ui.data_mut(|data| data.remove_temp(joined));
        let mut removed = None;
        for (index, own) in supply.own.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().interact_size = SIDE_BOX;
                if newest == Some(index) {
                    type_in_next(ui);
                }
                self.size_boxes(ui, &mut own.size);
                let remove = Button::new("×").min_size(SMALL_BUTTON);
                let purpose = format!("Remove this {}", self.noun());
                let remove = ui.add(remove).on_hover_text(&purpose);
                remove.widget_info(|| WidgetInfo::labeled(Role::Button, true, &purpose));
                if remove.clicked() {
                    removed = Some(index);
                }
            });
            ui.horizontal_top(|ui| {
                ui.spacing_mut().interact_size.y = COUNT_BOX.y;
                self.number(ui, own, to_count == Some(index));
                self.trim(ui, &mut own.trim);
            });
            ui.add_space(4.0);
        }
        if let Some(index) = removed {
            supply.own.remove(index);
        }
        if let Some(index) = supply.join_alike() {
            ui.data_mut(|data| data.insert_temp(joined, index));
        }
        let words = match (supply.own.is_empty(), self.kind().is_length()) {
            (false, _) => "+ Add another size",
            (true, true) => "+ Add a length",
            (true, false) => "+ Add a sheet or offcut",
        };
        let add = ui.add(Button::new(words).selected(true));
        let add =
            add.on_hover_text("What you have in stock is used first, offcuts before full ones");
        if add.clicked() {
            supply.add_own();
            ui.data_mut(|data| data.insert_temp(added, true));
        }
    }

    /// How many are drawn, which is never less than it takes. Starts typing that if `is_to_count`.
    fn number(&self, ui: &mut Ui, own: &mut Pile, is_to_count: bool) {
        let size = size_of(self.kind(), own);
        let needed = self.plan.needed().into_iter();
        let mut needed = needed.filter(|needed| Some(needed.size) == size);
        let used = needed.next().map_or(0, |own| own.from_stock + own.bought);
        let used = u32::try_from(used).unwrap_or(MOST_SHEETS);
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COUNTER_GAP;
            ui.spacing_mut().interact_size = COUNT_BOX;
            let counter = Counter {
                shown: own.number.max(used),
                fewest: used,
                why_no_fewer: "Every one of these is needed",
                purpose: "How many to lay out. It is never fewer than it takes.",
                is_to_type: is_to_count,
            };
            let name = ui.label("Number").on_hover_text(counter.purpose);
            let (number, changed) = counter.show(ui);
            number.labelled_by(name.id);
            own.number = changed.unwrap_or(own.number);
        });
    }

    fn trim(&self, ui: &mut Ui, trim: &mut f64) {
        let purpose = if self.kind().is_length() {
            "How much to cut off both ends first, if they are rough"
        } else {
            "How much to cut off every edge first, if they are rough"
        };
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = COUNTER_GAP;
            ui.spacing_mut().interact_size = TRIM_BOX;
            let name = ui.label("Trim").on_hover_text(purpose);
            let (number, typed) = length_box::finished(ui, *trim, MOST_TRIM, self.unit);
            number.labelled_by(name.id).on_hover_text(purpose);
            *trim = typed.filter(|typed| *typed >= 0.0).unwrap_or(*trim);
        });
    }

    fn size_boxes(&self, ui: &mut Ui, DVec2 { x, y }: &mut DVec2) {
        let purpose = "Length, which the grain runs along";
        side_box(ui, x, ("Length", purpose), self.unit);
        if self.kind().is_length() {
            return;
        }
        ui.label(faint("×"));
        side_box(ui, y, ("Width", "Width, across the grain"), self.unit);
    }

    fn has_stock(&self) -> bool {
        !self.plan.stock.piles.is_empty()
    }

    /// Whether anything is still without a sheet or a length, and what to do about it.
    fn summary(&self, ui: &mut Ui) {
        if !self.has_stock() {
            return;
        }
        let left_out = &self.plan.layout.left_out;
        let count: usize = left_out.iter().map(|(_, count, _)| count).sum();
        let what = match count {
            0 => return,
            1 => "1 part does not fit".to_owned(),
            _ => format!("{count} parts do not fit"),
        };
        let words = format!("{what}. Add another {}.", self.noun());
        ui.label(RichText::new(words).color(BAD).size(DETAIL_SIZE));
    }

    fn row(
        &self,
        ui: &mut Ui,
        index: usize,
        row: &Row,
        cuts: &mut Cuts,
        pointed_at: &mut Vec<Whereabouts>,
    ) {
        let trouble = self.trouble(index, row);
        let height = trouble
            .as_ref()
            .map_or(ROW_HEIGHT, |_| ROW_HEIGHT + REASON_HEIGHT);
        let (_, space) = ui.allocate_space(vec2(ui.available_width(), height));
        let names = row.names().join(", ");
        // It can be reached with Tab as well, to see where its parts are.
        let id = row_id(self.index, index);
        let shown = ui.interact(space, id, Sense::focusable_noninteractive());
        shown.widget_info(|| WidgetInfo::labeled(Role::ListItem, true, &names));
        if shown.contains_pointer() || shown.has_focus() {
            pointed_at.extend(row.parts.iter().map(|(at, _)| *at));
        }
        if !ui.is_rect_visible(space) {
            return;
        }
        if row.parts.iter().any(|(at, _)| self.is_lit(*at)) {
            let edge = Stroke::new(1.0, LIT_EDGE);
            let inside = StrokeKind::Inside;
            ui.painter().rect(space, 4.0, LIT_FILL, edge, inside);
        }
        let inner = space.shrink2(vec2(8.0, 4.0));
        let count = one_line(ui, &format!("× {}", row.parts.len()), NAME_SIZE, 60.0);
        let corner = inner.right_top() - vec2(SWITCH_BUTTON, 1.0);
        let button = Rect::from_min_size(corner, Vec2::splat(SWITCH_BUTTON));
        if self.switch(ui, button, id.with("switch"), &row.section) {
            cuts.cut_from_lengths(row.section, !self.kind().is_length());
        }
        let right = button.left() - 6.0;
        let left = right - count.size().x - 8.0 - inner.left();
        let name = one_line(ui, &names, NAME_SIZE, left);
        let is_cut_short = name.elided;
        let size = if self.kind().is_length() {
            self.unit.describe(row.length)
        } else {
            self.size_of(row.length, row.width)
        };
        let size = one_line(ui, &size, DETAIL_SIZE, inner.width());
        let painter = ui.painter();
        let at = pos2(right - count.size().x, inner.top());
        painter.galley(at, count, BRIGHT);
        painter.galley(inner.min, name, BRIGHT);
        painter.galley(inner.min + vec2(0.0, 16.0), size, FAINT);
        if let Some(trouble) = &trouble {
            let trouble = one_line(ui, trouble, DETAIL_SIZE, inner.width());
            ui.painter()
                .galley(inner.min + vec2(0.0, 31.0), trouble, BAD);
        }
        if is_cut_short {
            shown.on_hover_text(names);
        }
    }

    /// A button to cut everything with this cross-section from the other kind of thing.
    fn switch(&self, ui: &Ui, space: Rect, id: Id, section: &Kind) -> bool {
        let (icon, other) = if self.kind().is_length() {
            (Icon::CutSheet, "sheets")
        } else {
            (Icon::CutLength, "lengths")
        };
        let button = ui.interact(space, id, Sense::click());
        let is_pointed_at = button.hovered() || button.has_focus();
        if is_pointed_at {
            let edge = Stroke::new(1.0, FAINT);
            let inside = StrokeKind::Inside;
            ui.painter().rect(space, 4.0, EDGE, edge, inside);
        }
        let color = if is_pointed_at { BRIGHT } else { FAINT };
        icon.paint(ui.painter(), space.shrink(2.0), color, Accent::Plain);
        let section = describe_section(section, self.unit);
        let purpose = format!("Cut everything of {section} from {other} instead");
        button.widget_info(|| WidgetInfo::labeled(Role::Button, true, &purpose));
        button.on_hover_text(purpose).clicked()
    }

    /// Two sizes in one line.
    fn size_of(&self, length: f64, width: f64) -> String {
        let [length, width] = [length, width].map(|own| self.unit.figure(own));
        format!("{length} × {width} {}", self.unit.symbol())
    }

    /// Why some of the parts are left out.
    fn trouble(&self, index: usize, row: &Row) -> Option<String> {
        if row.is_against_grain {
            let way = if self.kind().is_length() {
                "across its length"
            } else {
                "through its thickness"
            };
            return Some(format!("The grain runs {way}"));
        }
        let noun = self.noun();
        // With nothing to cut from yet, there is nothing wrong with any of them.
        let left_out = self.plan.left_out(index);
        let (count, reason) = left_out.filter(|_| self.has_stock())?;
        Some(match reason {
            Reason::TooLong => format!("Longer than any of these {noun}s"),
            Reason::TooWide => format!("Wider than any of these {noun}s"),
            Reason::AgainstGrain => "Only fits across the grain".into(),
            Reason::NoRoom if count < row.parts.len() => format!("No room for {count} of them"),
            Reason::NoRoom => format!("No room on the {noun}s you have"),
        })
    }

    fn sheets(&self, ui: &mut Ui, cuts: &mut Cuts, pointed_at: &mut Vec<Whereabouts>) {
        let is_length = self.kind().is_length();
        if self.drawings.is_empty() {
            ui.label(faint(match (self.has_stock(), is_length) {
                (true, true) => "Nothing here can be cut from these lengths.",
                (true, false) => "Nothing here can be cut from these sheets.",
                (false, true) => "Add the lengths this comes in, and any you have in stock. The best cuts and how many to buy are worked out here.",
                (false, false) => "Add the sizes this comes in, and any sheets or offcuts in stock. The best cuts and how many to buy are worked out here.",
            }));
            return;
        }
        self.start_over(ui, cuts);
        // One more is only of interest while there is something to put on it.
        let is_held = self
            .held_at
            .is_some_and(|(held, _)| held.kind == *self.kind());
        let drawings = self.drawings.iter();
        // All to one scale, so that an offcut looks like one.
        let sizes = drawings.clone().filter(|own| !own.is_extra);
        let sizes = sizes.map(|own| own.sheet.size);
        let longest = sizes.clone().map(|own| own.length).max().unwrap_or(1);
        let widest = sizes.map(|own| own.width).max().unwrap_or(1);
        let mut before = 0;
        for drawing in drawings.filter(|own| is_held || !own.is_extra) {
            let Size { length, width } = drawing.sheet.size;
            let along = ui.available_width() / longest.max(length) as f32;
            let across = widest.max(width) as f32;
            let scale = if is_length {
                vec2(along, LENGTH_HEIGHT / across)
            } else {
                Vec2::splat(along.min(TALLEST_SHEET / across))
            };
            self.sheet_heading(ui, drawing, before);
            before += drawing.count;
            self.sheet(ui, drawing, scale, cuts, pointed_at);
            ui.add_space(6.0);
        }
        let has_grain = self.plan.group.rows.iter().any(|row| !row.can_turn);
        if has_grain && !is_length {
            grain_arrow(ui);
        }
    }

    /// A button that takes back whatever the user moved.
    fn start_over(&self, ui: &mut Ui, cuts: &mut Cuts) {
        ui.horizontal(|ui| {
            let button = Button::new("Work out best cuts").selected(true);
            let button = ui.add_enabled(self.plan.is_by_hand(), button);
            let button = button.on_hover_text("Puts every part where it wastes the least again");
            let button = button.on_disabled_hover_text(if self.can_move {
                "These are the best cuts. Drag a part to move it."
            } else {
                "Choose All objects to move parts"
            });
            if button.clicked() {
                let mut supply = cuts.supply_of(*self.kind());
                supply.by_hand = None;
                cuts.change(supply);
            }
            match self.plan.moved.len() {
                0 => {}
                1 => drop(ui.label(faint("1 part moved by hand"))),
                count => drop(ui.label(faint(format!("{count} parts moved by hand")))),
            }
        });
    }

    fn sheet_heading(&self, ui: &mut Ui, drawing: &Drawing<'_>, before: usize) {
        let sheet = &drawing.sheet;
        ui.horizontal(|ui| {
            let size = figures(self.kind(), sheet.size, self.unit);
            let from = match (drawing.is_blank(), sheet.is_bought) {
                // Nothing is bought just to be left blank.
                (true, true) if !drawing.is_extra => "",
                (_, true) => ", to buy",
                (_, false) => ", in stock",
            };
            let which = numbered(self.kind().is_length(), before, drawing.count);
            let which = format!("{which}: {size}{from}");
            ui.label(RichText::new(which).size(DETAIL_SIZE).color(BRIGHT));
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                let used = 100.0 * sheet.used();
                let (words, color) = match (drawing.is_blank(), drawing.is_extra) {
                    (true, true) => ("One more".into(), FAINT),
                    (true, false) => ("Not used".into(), FAINT),
                    (false, _) if used < 1.0 => ("Under 1% used".into(), GOOD),
                    (false, _) => (format!("{used:.0}% used"), GOOD),
                };
                ui.label(RichText::new(words).size(DETAIL_SIZE).color(color));
            });
        });
    }

    /// A sheet or a length drawn to scale, with everything that is cut from it.
    fn sheet(
        &self,
        ui: &mut Ui,
        drawing: &Drawing<'_>,
        scale: Vec2,
        cuts: &mut Cuts,
        pointed_at: &mut Vec<Whereabouts>,
    ) {
        let sheet = &drawing.sheet;
        let to_scale = |size: Size| vec2(size.length as f32, size.width as f32) * scale;
        let (_, space) = ui.allocate_space(to_scale(sheet.size));
        if !ui.is_rect_visible(space) {
            return;
        }
        let painter = ui.painter();
        painter.rect_filled(space, 0.0, SHEET_FILL);
        painter.rect_stroke(space, 0.0, Stroke::new(1.0, EDGE), StrokeKind::Outside);
        // Going by the space, which was rounded, leaves no trace of an edge if nothing is trimmed off.
        let room = space.shrink2(to_scale(sheet.trim).min(space.size() / 2.0));
        hatch_around(painter, space, room);
        let on_screen = |Place { at, size }: Place| {
            Rect::from_min_size(room.min + to_scale(at), to_scale(size)).intersect(space)
        };
        for place in &sheet.left_over {
            let own = on_screen(*place);
            let size = figures(self.kind(), place.size, self.unit);
            write_first_fitting(ui, own, &[&[&format!("Left over {size}")], &[&size]], FAINT);
        }
        if drawing.is_blank() && self.can_move {
            write_first_fitting(
                ui,
                space,
                &[&["Drag parts here"], &["Drag parts", "here"]],
                FAINT,
            );
        }
        for cut in &drawing.cuts {
            self.cut(ui, cut, on_screen(cut.place), pointed_at);
            self.handle(ui, drawing, cut, on_screen(cut.place), scale, cuts);
        }
        if let Some((held, at)) = self.held_at {
            let is_over = space.contains(at) && ui.clip_rect().contains(at);
            let from_corner = (at - room.min) / scale;
            let wish = Size::new(
                from_corner.x as i64 - held.grip.length,
                from_corner.y as i64 - held.grip.width,
            );
            let spot = self.spot_for(held, drawing.target, wish);
            let color = match (&spot, is_over) {
                (Ok(_), _) => MOVED_EDGE,
                (Err(_), true) => BAD,
                (Err(_), false) => EDGE,
            };
            let edge = Stroke::new(1.0, color);
            ui.painter()
                .rect_stroke(space, 0.0, edge, StrokeKind::Outside);
            match spot {
                Ok(place) if is_over => {
                    let edge = Stroke::new(2.0, MOVED_EDGE);
                    let fill = MOVED_EDGE.gamma_multiply(0.15);
                    let own = on_screen(place);
                    ui.painter().rect(own, 0.0, fill, edge, StrokeKind::Inside);
                    if ui.input(|input| input.pointer.primary_released()) {
                        self.move_part(cuts, held.part, drawing.target, place);
                    }
                }
                Err(reason) if is_over => {
                    at_pointer(ui, &format!("{} cannot go here\n{reason}", held.name));
                }
                _ => {}
            }
        }
    }

    /// Where something that is held would go, or why it cannot.
    fn spot_for(&self, held: &Held, target: Target, wish: Size) -> Result<Place, String> {
        if held.kind != *self.kind() {
            let kind = describe(&held.kind, self.unit);
            return Err(format!("It is cut from {kind}"));
        }
        let spot = self.plan.spot_for(held.part, target, wish);
        spot.map_err(|reason| self.objection(reason).into())
    }

    /// Why a part cannot be moved somewhere.
    fn objection(&self, reason: Reason) -> &'static str {
        match (reason, self.kind().is_length()) {
            (Reason::TooLong, false) => "Longer than this sheet",
            (Reason::TooLong, true) => "Longer than this length",
            (Reason::TooWide, _) => "Wider than this sheet",
            (Reason::AgainstGrain, _) => "Only fits across the grain",
            (Reason::NoRoom, _) => "No room",
        }
    }

    fn move_part(&self, cuts: &mut Cuts, part: Whereabouts, target: Target, place: Place) {
        let mut supply = cuts.supply_of(*self.kind());
        supply.by_hand = Some(self.plan.with_moved(part, target, place));
        cuts.change(supply);
    }

    /// Draws a part where it is cut out.
    fn cut(&self, ui: &Ui, cut: &Cut<'_>, own: Rect, pointed_at: &mut Vec<Whereabouts>) {
        let inside = StrokeKind::Inside;
        let held = self.held_at.map(|(held, _)| held.part);
        if cut.parts.len() == 1 && held == Some(cut.parts[0].0) {
            let edge = Stroke::new(1.0, FAINT);
            ui.painter().rect_stroke(own, 0.0, edge, inside);
            return;
        }
        let is_lit = cut.parts.iter().any(|(at, _)| self.is_lit(*at));
        let name = names_of(cut);
        let (fill, edge, color) = match (is_lit, cut.is_moved) {
            (true, _) => (LIT_FILL, Stroke::new(1.5, LIT_EDGE), BRIGHT),
            (_, true) => (PIECE_FILL, Stroke::new(2.0, MOVED_EDGE), PIECE_WORDS),
            _ => (PIECE_FILL, Stroke::new(1.0, SHEET_FILL), PIECE_WORDS),
        };
        ui.painter().rect(own, 0.0, fill, edge, inside);
        let size = figures(self.kind(), cut.place.size, self.unit);
        let both = format!("{name}  {size}");
        let upright = size.replace("× ", "×\n");
        let ways: [&[&str]; 6] = [
            &[&name, &size],
            &[&both],
            &[&name, &upright],
            &[&size],
            &[&upright],
            &[&name],
        ];
        write_first_fitting(ui, own, &ways, color);
        if held.is_none() && ui.rect_contains_pointer(own) {
            pointed_at.extend(cut.parts.iter().map(|(at, _)| *at));
            let Size { length, width } = cut.place.size;
            let [length, width] = [length, width].map(|own| own as f64 / 1000.0);
            let size = if self.kind().is_length() {
                self.unit.describe(length)
            } else {
                self.size_of(length, width)
            };
            at_pointer(ui, &format!("{name}\n{size}"));
        }
    }

    /// Lets a part be dragged to somewhere else, or sent there from a menu. Of several that are cut
    /// alike, that is the first.
    fn handle(
        &self,
        ui: &Ui,
        drawing: &Drawing<'_>,
        cut: &Cut<'_>,
        own: Rect,
        scale: Vec2,
        cuts: &mut Cuts,
    ) {
        let (part, name) = cut.parts[0];
        // There may be hundreds, which nobody wants to go through with Tab.
        let sense = Sense::CLICK | Sense::DRAG;
        let piece = ui.interact(own, panel_id().with(("piece", part)), sense);
        piece.widget_info(|| WidgetInfo::labeled(Role::Button, true, name));
        if self.can_move && piece.drag_started_by(PointerButton::Primary) {
            let from = ui.input(|input| input.pointer.press_origin());
            let grip_on_screen = from.unwrap_or(own.center()) - own.min;
            let grip = grip_on_screen / scale;
            let held = Held {
                part,
                name: name.to_owned(),
                kind: *self.kind(),
                grip: Size::new(grip.x as i64, grip.y as i64),
                grip_on_screen,
                size_on_screen: own.size(),
            };
            ui.data_mut(|data| data.insert_temp(Held::id(), held));
            ui.ctx().request_repaint();
        }
        piece.context_menu(|ui| self.menu(ui, drawing.target, part, cuts));
    }

    /// Every other sheet, whether the part can be moved there or not.
    fn menu(&self, ui: &mut Ui, now: Target, part: Whereabouts, cuts: &mut Cuts) {
        length_box::pad_rows(ui);
        ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
        let mut row = |is_possible: bool, name: &str, aside: &str| {
            let row = Button::selectable(false, name).right_text(RichText::new(aside).weak());
            let is_chosen = ui.add_enabled(is_possible, row).clicked();
            if is_chosen {
                ui.close();
            }
            is_chosen
        };
        let noun = self.noun();
        if !self.can_move {
            let name = format!("Move to another {noun}");
            row(false, &name, "Choose All objects first");
            return;
        }
        let mut before = 0;
        for drawing in &self.drawings {
            let number = before + 1;
            before += drawing.count;
            if drawing.target == now {
                continue;
            }
            let spot = self.plan.spot_for(part, drawing.target, Size::default());
            let sheet = &drawing.sheet;
            let size = figures(self.kind(), sheet.size, self.unit);
            let name = if drawing.is_extra {
                format!("Move to one more {noun}")
            } else {
                format!("Move to {noun} {number}")
            };
            let aside = match spot {
                Err(reason) => self.objection(reason).to_owned(),
                Ok(_) if drawing.is_blank() && sheet.is_bought => format!("{size}, to buy"),
                Ok(_) if drawing.is_blank() => format!("{size}, not used"),
                Ok(_) => size,
            };
            if row(spot.is_ok(), &name, &aside)
                && let Ok(place) = spot
            {
                self.move_part(cuts, part, drawing.target, place);
            }
        }
    }
}

/// Hatches the edges of a sheet that are trimmed off around the `room` that this leaves.
fn hatch_around(painter: &Painter, sheet: Rect, room: Rect) {
    let beside = Rect::from_x_y_ranges(sheet.x_range(), room.y_range());
    let edges = [
        sheet.with_max_y(room.top()),
        sheet.with_min_y(room.bottom()),
        beside.with_max_x(room.left()),
        beside.with_min_x(room.right()),
    ];
    let start = sheet.min.x + sheet.min.y;
    let line = Stroke::new(1.0, TRIM_LINES);
    for edge in edges.into_iter().filter(|edge| edge.is_positive()) {
        // Every line has the same sum of x and y all along, so that those of all edges match up.
        let first = ((edge.min.x + edge.min.y - start) / HATCH_GAP).ceil() as i32;
        let last = ((edge.max.x + edge.max.y - start) / HATCH_GAP).floor() as i32;
        for nth in first..=last {
            let sum = start + nth as f32 * HATCH_GAP;
            let left = edge.left().max(sum - edge.bottom());
            let right = edge.right().min(sum - edge.top());
            let ends = [left, right].map(|x| pos2(x, sum - x));
            painter.line_segment(ends, line);
        }
    }
}

fn names_of(cut: &Cut<'_>) -> String {
    let mut names: Vec<_> = cut.parts.iter().map(|(_, name)| *name).collect();
    names.dedup();
    names.join(", ")
}

/// Says something next to the pointer.
fn at_pointer(ui: &Ui, words: &str) {
    let (id, pointer) = (panel_id().with("piece"), egui::PopupAnchor::Pointer);
    egui::Tooltip::always_open(ui.ctx().clone(), ui.layer_id(), id, pointer)
        .gap(12.0)
        .show(|ui| ui.label(words));
}

/// A number to type over, with a button on either side to make it one less or one more.
struct Counter {
    shown: u32,
    /// What the button stops at. A smaller number can still be typed.
    fewest: u32,
    why_no_fewer: &'static str,
    purpose: &'static str,
    /// Whether to start typing it.
    is_to_type: bool,
}

impl Counter {
    /// Returns the box with the number in it, and what the user changes it to.
    fn show(&self, ui: &mut Ui) -> (Response, Option<u32>) {
        let shown = self.shown;
        ui.spacing_mut().item_spacing.x = COUNTER_GAP;
        // Leaves the buttons as wide as they are high.
        ui.spacing_mut().button_padding.x = COUNTER_GAP / 2.0;
        let fewer = blue_button(ui, "−", "One fewer", shown > self.fewest);
        let fewer = fewer.on_disabled_hover_text(self.why_no_fewer);
        if self.is_to_type {
            type_in_next(ui);
        }
        let (number, typed) = length_box::count(ui, shown, MOST_SHEETS);
        let more = blue_button(ui, "+", "One more", shown < MOST_SHEETS);
        let stepped = match (fewer.clicked(), more.clicked()) {
            (true, _) => Some(shown.saturating_sub(1)),
            (_, true) => Some(shown + 1),
            _ => None,
        };
        (number.on_hover_text(self.purpose), stepped.or(typed))
    }
}

/// A button with a sign on it that only its `purpose` explains, in the same blue as what is chosen at
/// the top.
fn blue_button(ui: &mut Ui, sign: &str, purpose: &str, is_enabled: bool) -> Response {
    let button = Button::new(sign).min_size(SMALL_BUTTON).selected(true);
    let button = ui.add_enabled(is_enabled, button).on_hover_text(purpose);
    button.widget_info(|| WidgetInfo::labeled(Role::Button, is_enabled, purpose));
    button
}

/// A box to tick that is in that blue as well while it is.
fn blue_tick(ui: &mut Ui, is_ticked: &mut bool, words: &str) -> Response {
    let tick = |ui: &mut Ui| {
        if *is_ticked {
            let visuals = ui.visuals_mut();
            let blue = visuals.selection.bg_fill;
            let widgets = &mut visuals.widgets;
            for look in [
                &mut widgets.inactive,
                &mut widgets.hovered,
                &mut widgets.active,
            ] {
                look.bg_fill = blue;
            }
        }
        ui.checkbox(is_ticked, words)
    };
    ui.scope(tick).inner
}

fn side_box(ui: &mut Ui, side: &mut f64, (name, purpose): (&str, &str), unit: LengthUnit) {
    let most = SIDE_LIMITS.1;
    let (number, typed) = if *side == 0.0 {
        length_box::unknown(ui, name, most, unit)
    } else {
        length_box::finished(ui, *side, most, unit)
    };
    let typed = typed.filter(|typed| *typed >= SIDE_LIMITS.0);
    *side = typed.unwrap_or(*side);
    number.on_hover_text(purpose);
}

/// Which ones a drawing is of, given how many there were before it.
fn numbered(is_length: bool, before: usize, count: usize) -> String {
    let noun = if is_length { "Length" } else { "Sheet" };
    let (first, last) = (before + 1, before + count);
    match count {
        1 => format!("{noun} {first}"),
        2 => format!("{noun}s {first} and {last}"),
        _ => format!("{noun}s {first} to {last}"),
    }
}

/// Words cut short to fit.
fn one_line(ui: &Ui, words: &str, size: f32, width: f32) -> Arc<Galley> {
    let words = WidgetText::from(RichText::new(words));
    let font = FontId::proportional(size);
    words.into_galley(ui, Some(TextWrapMode::Truncate), width.max(0.0), font)
}

/// Writes the first of several ways to say something that has room in the middle of a space, where
/// each way is one or more lines. If none has, there is nothing written.
fn write_first_fitting(ui: &Ui, space: Rect, ways: &[&[&str]], color: Color32) {
    let font = FontId::proportional(PIECE_SIZE);
    let room = space.size() - vec2(6.0, 2.0);
    let galleys = ways.iter().map(|lines| {
        let words = lines.join("\n");
        let mut job = egui::text::LayoutJob::simple(words, font.clone(), color, f32::INFINITY);
        job.halign = Align::Center;
        ui.painter().layout_job(job)
    });
    let fits = |galley: &Arc<Galley>| galley.size().x <= room.x && galley.size().y <= room.y;
    if let Some(galley) = galleys.into_iter().find(fits) {
        let top = space.center() - vec2(0.0, galley.size().y / 2.0);
        ui.painter().galley(top, galley, color);
    }
}

fn grain_arrow(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(faint("Grain runs this way"));
        let (_, space) = ui.allocate_space(vec2(56.0, 12.0));
        let line = Stroke::new(1.5, FAINT);
        let tip: Pos2 = space.right_center();
        let painter = ui.painter();
        painter.line_segment([space.left_center(), tip], line);
        for side in [-4.0, 4.0] {
            painter.line_segment([tip, tip + vec2(-5.0, side)], line);
        }
    });
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use crossbeam_channel::Receiver;
    use egui::{Event, Key};
    use glam::DVec3;

    use super::*;
    use crate::cut_list::parts::Part;
    use crate::ui::test_support::{Screen, button};
    use crate::viewport::axes::Axis;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const OAK: Option<(Material, Axis)> = Some((Material::Oak, Axis::X));

    type Named<'a> = (&'a str, [f64; 3], Option<(Material, Axis)>);

    const SHEETS: Kind = Kind {
        material: Some(Material::Oak),
        thickness: 18.0,
        across: None,
    };
    const MIXED: Kind = Kind {
        material: None,
        thickness: 6.0,
        across: None,
    };

    const BOOKCASE: [Named; 4] = [
        ("Side", [1800.0, 300.0, 18.0], OAK),
        ("Shelf", [764.0, 280.0, 18.0], OAK),
        ("Shelf", [764.0, 280.0, 18.0], OAK),
        ("Base", [60.0, 40.0, 6.0], None),
    ];

    struct Rig {
        screen: Screen,
        list: CutList,
        woken: Receiver<()>,
        cuts: Cuts,
        parts: Vec<Part>,
        seen: Option<BodyId>,
        pointed_at: Vec<BodyId>,
        room: Rect,
    }

    impl Rig {
        /// With an object for each name, size, and what it is made of.
        fn new(parts: &[Named]) -> Self {
            Self::with_sheets(parts, &[[2440.0, 1220.0]])
        }

        /// With one oak sheet of each size, as thick as most of the parts.
        fn with_sheets(parts: &[Named], sizes: &[[f64; 2]]) -> Self {
            let mut cuts = Cuts::default();
            let mut sheets = cuts.supply_of(SHEETS);
            sheets.own.extend(sizes.iter().map(|size| Pile {
                size: DVec2::from(*size),
                in_stock: 1,
                number: 1,
                trim: 0.0,
            }));
            cuts.change(sheets);
            let (wake, woken) = crossbeam_channel::unbounded();
            let parts = parts.iter().enumerate();
            let parts = parts.map(|(index, (name, size, made_of))| Part {
                at: Whereabouts {
                    body: BodyId(index as u32),
                    board: None,
                },
                name: (*name).into(),
                size: DVec3::from(*size),
                round_about: None,
                made_of: *made_of,
            });
            let corner = pos2(100.0, 20.0);
            let mut rig = Self {
                screen: Screen::new(vec2(840.0, 700.0)),
                list: CutList::new(move || wake.send(()).expect("still there")),
                woken,
                cuts,
                parts: parts.collect(),
                seen: None,
                pointed_at: Vec::new(),
                room: Rect::from_min_size(corner, vec2(FULL_WIDTH, 600.0)),
            };
            // Until it is there for good, it is still a little transparent.
            for _ in 0..4 {
                rig.settle();
            }
            rig
        }

        fn bookcase() -> Self {
            Self::new(&BOOKCASE)
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let bodies: Vec<_> = self.parts.iter().map(|part| part.at.body).collect();
                let parts = &self.parts;
                self.list.follow(&bodies, &self.cuts, |_| parts.clone());
                let (list, cuts) = (&mut self.list, &mut self.cuts);
                let shown = show(ctx, list, cuts, self.seen, UNIT, self.room);
                assert!(self.room.expand(0.5).contains_rect(shown.area), "{shown:?}");
                self.pointed_at = shown.pointed_at.iter().map(|at| at.body).collect();
            });
        }

        /// Waits for the cut list to be worked out as well.
        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
            while self.woken.recv_timeout(Duration::from_millis(100)).is_ok() {
                self.list.take();
                self.with(|screen, ui| screen.settle(ui));
            }
        }

        fn point_at(&mut self, at: Pos2) {
            let there = vec![Event::PointerMoved(at)];
            self.with(|screen, ui| screen.frame(there, ui));
            self.settle();
        }

        /// Types over what is in a box, and presses Enter.
        fn enter(&mut self, over: &str, text: &str) {
            self.with(|screen, ui| screen.click(over, 0, ui));
            self.with(|screen, ui| {
                screen.type_in(text, ui);
                screen.press(Key::Enter, ui);
            });
            self.settle();
        }

        /// Does the same with how many of the first size to draw.
        fn enter_number(&mut self, text: &str) {
            let fewer = self.beside("Number", "−");
            let number = fewer.center() + vec2((SMALL_BUTTON.x + COUNT_BOX.x) / 2.0 + 4.0, 0.0);
            self.enter_at(number, text);
        }

        /// How many of the first size are said to be drawn.
        fn number(&self) -> String {
            let [fewer, more] = ["−", "+"].map(|sign| self.beside("Number", sign));
            let mut words = self.screen.words.iter();
            let between = words.find(|(_, space)| {
                let at = space.center();
                fewer.right() < at.x && at.x < more.left() && (at.y - more.center().y).abs() < 4.0
            });
            between.expect("a number").0.clone()
        }

        fn step_number(&mut self, sign: &str) {
            let button = self.beside("Number", sign).center();
            self.with(|screen, ui| screen.click_at(button, ui));
        }

        fn step_stock(&mut self, sign: &str) {
            let button = self.beside("1 × ", sign).center();
            self.with(|screen, ui| screen.click_at(button, ui));
        }

        /// The button with this sign on the first line that starts with these words.
        fn beside(&self, words: &str, sign: &str) -> Rect {
            let all = &self.screen.words;
            let line = all.iter().find(|(own, _)| own.starts_with(words));
            let line = line.expect("a line").1.center().y;
            let mut buttons = all.iter().filter(|(own, _)| own == sign);
            let button = buttons.find(|(_, space)| (space.center().y - line).abs() < 4.0);
            button.expect("a button").1
        }

        /// Does the same with how much to trim off the first size.
        fn enter_trim(&mut self, text: &str) {
            let name = self.screen.space_of("Trim", 0);
            self.enter_at(name.right_center() + vec2(20.0, 0.0), text);
        }

        /// Does the same with how many of the first size are in stock.
        fn enter_stock(&mut self, text: &str) {
            let stock = self.below("Stock").1.center();
            self.enter_at(stock, text);
        }

        fn enter_at(&mut self, at: Pos2, text: &str) {
            self.with(|screen, ui| screen.click_at(at, ui));
            self.with(|screen, ui| {
                screen.type_in(text, ui);
                screen.press(Key::Enter, ui);
            });
            self.settle();
        }

        /// What is below "Stock" and "To buy" at the top, for the first size.
        fn needed(&self) -> [&str; 2] {
            ["Stock", "To buy"].map(|heading| self.below(heading).0.as_str())
        }

        fn below(&self, heading: &str) -> &(String, Rect) {
            let heading = self.screen.space_of(heading, 0);
            let below = self.screen.words.iter().filter(|(_, space)| {
                let aside = (space.center().x - heading.center().x).abs();
                aside < 1.5 && space.top() > heading.top() + 1.0
            });
            let first = below.min_by(|a, b| a.1.top().total_cmp(&b.1.top()));
            first.expect("a number")
        }

        fn sheets(&self) -> Supply {
            self.cuts.supply_of(SHEETS)
        }
    }

    #[test]
    fn every_part_is_listed_and_drawn_on_a_sheet() {
        let rig = Rig::bookcase();
        for words in [
            "Oak, 18 mm thick",
            "Mixed, 6 mm thick",
            "Parts (3)",
            "Side",
            "× 2",
            "764 × 280 mm",
            "Sheet 1: 2440 × 1220, in stock",
            "1 × Oak, 18 mm thick, 2440 × 1220 mm",
            "33% used",
            "Side\n1800 × 300",
            "Shelf\n764 × 280",
            "Grain runs this way",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        let has_left_over = rig.screen.words.iter();
        let mut has_left_over = has_left_over.filter(|(words, _)| words.starts_with("Left over"));
        assert!(has_left_over.next().is_some());
        let empty = Rig::new(&[]);
        assert!(
            empty
                .screen
                .shows("Each object you add will be listed here, with how to cut it.")
        );
    }

    #[test]
    fn there_are_no_sheets_until_the_user_adds_them() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[]);
        let has = |rig: &Rig, words: &str| {
            let mut shown = rig.screen.words.iter();
            shown.any(|(shown, _)| shown.contains(words))
        };
        assert!(has(&rig, "Add the sizes this comes in"));
        for words in ["Sheet 1", "2440", "used", "fit", "To buy"] {
            assert!(!has(&rig, words), "{words}: {:?}", rig.screen.words);
        }
        // Oak comes first, and has the first of the buttons.
        rig.with(|screen, ui| screen.click("+ Add a sheet or offcut", 0, ui));
        rig.settle();
        // The length is ready to be typed.
        rig.with(|screen, ui| {
            screen.type_in("800", ui);
            screen.press(Key::Enter, ui);
        });
        rig.settle();
        assert!(!has(&rig, "Sheet 1"), "it has no width yet");
        rig.enter("Width", "600");
        let own = &rig.sheets().own[..];
        let size = DVec2::new(800.0, 600.0);
        let mut pile = Pile {
            size,
            in_stock: 0,
            number: 1,
            trim: 0.0,
        };
        assert_eq!(own, [pile]);
        for words in [
            "1 × Oak, 18 mm thick, 800 × 600 mm",
            "Sheet 1: 800 × 600, to buy",
            "1 part does not fit. Add another sheet.",
            "Longer than any of these sheets",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        assert_eq!(rig.needed(), ["0", "1"]);
        let other = rig.cuts.supply_of(MIXED);
        assert!(other.own.is_empty(), "left alone");

        // It was there all along.
        rig.enter_stock("1");
        pile.in_stock = 1;
        assert_eq!(rig.sheets().own, [pile]);
        assert!(rig.screen.shows("Sheet 1: 800 × 600, in stock"));
        assert_eq!(rig.needed(), ["1", "0"]);
    }

    #[test]
    fn whatever_is_not_in_stock_is_to_buy() {
        // Four of these go on a sheet.
        let shelf = ("Shelf", [1200.0, 600.0, 18.0], OAK);
        let mut rig = Rig::with_sheets(&[shelf; 10], &[[2440.0, 1220.0]]);
        assert!(rig.screen.shows("3 × Oak, 18 mm thick, 2440 × 1220 mm"));
        assert_eq!(rig.needed(), ["1", "2"]);
        for (in_stock, to_buy) in [("0", "3"), ("5", "0"), ("2", "1")] {
            rig.enter_stock(in_stock);
            assert_eq!(rig.needed(), [in_stock, to_buy]);
        }
    }

    #[test]
    fn the_buttons_are_as_blue_as_what_is_chosen_at_the_top() {
        let mut rig = Rig::bookcase();
        rig.step_number("+");
        rig.settle();
        let fill = |words: &str| {
            let (_, space) = rig.screen.box_around(words);
            let mut fills = rig.screen.shapes.iter().filter_map(|shape| match shape {
                egui::Shape::Rect(shape) if shape.rect == space => Some(shape.fill),
                _ => None,
            });
            fills.next_back().expect("a box")
        };
        let blue = fill("All objects");
        for words in ["−", "+", "+ Add another size"] {
            assert_eq!(fill(words), blue, "{words}");
        }
        assert_ne!(
            fill("Work out best cuts"),
            blue,
            "there is nothing to do yet"
        );
    }

    #[test]
    fn stock_goes_up_and_down_by_one() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2440.0, 1220.0]]);
        rig.enter_stock("0");
        for (sign, stock, to_buy) in [
            ("−", "0", "1"),
            ("+", "1", "0"),
            ("+", "2", "0"),
            ("−", "1", "0"),
            ("−", "0", "1"),
        ] {
            rig.step_stock(sign);
            rig.settle();
            assert_eq!(rig.needed(), [stock, to_buy], "{sign}");
        }
        assert_eq!(rig.sheets().own[0].number, 1, "that is something else");
    }

    #[test]
    fn the_headings_at_the_top_are_level() {
        let rig = Rig::bookcase();
        let level = ["Materials", "Stock", "To buy"].map(|own| rig.screen.space_of(own, 0).top());
        assert!((level[1] - level[0]).abs() < 0.6, "{level:?}");
        assert!((level[2] - level[0]).abs() < 0.6, "{level:?}");
    }

    #[test]
    fn no_fewer_are_drawn_than_it_takes() {
        // It takes two.
        let mut rig = Rig::with_sheets(&[BOOKCASE[0]; 6], &[[2440.0, 1220.0]]);
        let numbered = |rig: &Rig| {
            let shown = |number| rig.screen.shows(&format!("Sheet {number}: 2440 × 1220"));
            (rig.number(), shown(3))
        };
        assert_eq!(numbered(&rig), ("2".into(), false));
        for (sign, expected) in [("+", ("3", true)), ("−", ("2", false)), ("−", ("2", false))] {
            rig.step_number(sign);
            rig.settle();
            let (number, has_blank) = numbered(&rig);
            assert_eq!((number.as_str(), has_blank), expected);
        }
        rig.enter_number("1");
        assert_eq!(numbered(&rig), ("2".into(), false));
        rig.enter_number("3");
        assert_eq!(numbered(&rig), ("3".into(), true));
        assert_eq!(rig.needed(), ["1", "1"], "a blank one is not bought");
    }

    #[test]
    fn a_size_that_is_there_already_is_counted_there() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2440.0, 1220.0]]);
        rig.with(|screen, ui| screen.click("+ Add another size", 0, ui));
        rig.settle();
        for side in ["2440", "1220"] {
            rig.with(|screen, ui| {
                screen.type_in(side, ui);
                screen.press(Key::Tab, ui);
            });
            rig.settle();
        }
        assert_eq!(rig.sheets().own.len(), 1);
        // The number of them is ready to be typed.
        rig.with(|screen, ui| {
            screen.type_in("4", ui);
            screen.press(Key::Enter, ui);
        });
        rig.settle();
        let [own] = rig.sheets().own[..] else {
            panic!("one size: {:?}", rig.sheets());
        };
        assert_eq!((own.in_stock, own.number), (1, 4));
    }

    #[test]
    fn the_keyboard_keeps_its_place_when_there_is_something_to_buy() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[]);
        rig.with(|screen, ui| screen.click("+ Add a sheet or offcut", 0, ui));
        rig.settle();
        for side in ["2440", "1220"] {
            rig.with(|screen, ui| {
                screen.type_in(side, ui);
                screen.press(Key::Tab, ui);
            });
            rig.settle();
        }
        assert!(rig.screen.shows("To buy"));
        // Past the button that removes it, as there is nothing to take away yet, and the number.
        rig.with(|screen, ui| {
            for _ in 0..2 {
                screen.press(Key::Tab, ui);
            }
            screen.press(Key::Space, ui);
        });
        rig.settle();
        assert_eq!(rig.sheets().own.len(), 1);
        assert_eq!(rig.sheets().own[0].number, 2, "that was the plus");
    }

    #[test]
    fn sheets_and_the_blade_are_typed_over_and_sheets_can_be_removed() {
        let mut rig = Rig::bookcase();
        rig.enter("2440", "1000");
        rig.enter("3", "2.5");
        rig.enter_number("2");
        let size = DVec2::new(1000.0, 1220.0);
        let pile = Pile {
            size,
            in_stock: 1,
            number: 2,
            trim: 0.0,
        };
        assert_eq!(rig.sheets().own, [pile]);
        assert_eq!(rig.cuts.blade, 2.5);
        rig.enter("1000", "0");
        assert_eq!(rig.sheets().own, [pile], "that is no sheet");

        // The others are between a length and a width.
        let crosses = rig.screen.words.iter().filter(|(words, _)| words == "×");
        let crosses = crosses.map(|(_, space)| space.center());
        let remove = crosses
            .max_by(|a, b| a.x.total_cmp(&b.x))
            .expect("a button");
        rig.with(|screen, ui| screen.click_at(remove, ui));
        rig.settle();
        assert!(rig.sheets().own.is_empty());
    }

    #[test]
    fn a_part_that_no_sheet_can_give_says_why() {
        let rig = Rig::new(&[
            ("Wide", [900.0, 1500.0, 18.0], OAK),
            ("End", [18.0, 300.0, 400.0], OAK),
        ]);
        for words in [
            "Only fits across the grain",
            "The grain runs through its thickness",
            "Nothing here can be cut from these sheets.",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
    }

    #[test]
    fn parts_may_be_turned_once_the_grain_does_not_matter() {
        let mut rig = Rig::new(&[
            ("Wide", [900.0, 1500.0, 18.0], OAK),
            ("End", [18.0, 300.0, 400.0], OAK),
            ("Lid", [60.0, 40.0, 6.0], None),
        ]);
        assert!(!rig.screen.shows("Grain runs this way"));
        let keep = "Keep the grain direction";
        let boxes = rig.screen.words.iter().filter(|(words, _)| words == keep);
        assert_eq!(boxes.count(), 1, "only wood has a grain");
        rig.with(|screen, ui| screen.click(keep, 0, ui));
        rig.settle();
        assert!(!rig.sheets().keep_grain);
        assert!(rig.screen.shows("1500 × 900 mm"));
        for words in [
            "Only fits across the grain",
            "The grain runs through its thickness",
            "Grain runs this way",
        ] {
            assert!(!rig.screen.shows(words), "{words}");
        }
        rig.with(|screen, ui| screen.click(keep, 0, ui));
        rig.settle();
        assert!(rig.screen.shows("Only fits across the grain"));
    }

    #[test]
    fn an_upright_piece_still_says_its_size() {
        let parts = [
            ("Side", [1800.0, 300.0, 18.0], OAK),
            ("Top", [800.0, 280.0, 18.0], OAK),
        ];
        let mut rig = Rig::with_sheets(&parts, &[[620.0, 1250.0], [2440.0, 310.0]]);
        rig.with(|screen, ui| screen.click("Keep the grain direction", 0, ui));
        rig.settle();
        let shown = &rig.screen.words;
        assert!(rig.screen.shows("Top\n280 ×\n800"), "{shown:?}");
    }

    /// A frame of oak, 45 by 95 mm.
    fn frame() -> Rig {
        let rail = |name, length| (name, [length, 95.0, 45.0], OAK);
        Rig::with_sheets(
            &[
                rail("Rail 1", 1400.0),
                rail("Rail 2", 1400.0),
                rail("Leg", 850.0),
                rail("Leg", 850.0),
            ],
            &[],
        )
    }

    #[test]
    fn rough_edges_are_trimmed_off_all_round() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2000.0, 1000.0]]);
        let side = |rig: &Rig| rig.screen.box_around("Side\n1800 × 300").1.min;
        let before = side(&rig);
        let [number, trim] = ["Number", "Trim"].map(|name| rig.screen.space_of(name, 0).center().y);
        assert!((number - trim).abs() < 0.6, "on one line: {number} {trim}");
        rig.enter_trim("50");
        assert_eq!(rig.sheets().own[0].trim, 50.0);
        // To the same scale as before, as the sheet itself is no smaller.
        let scale = SHEET_WIDTH / 2000.0;
        let moved = side(&rig) - before;
        assert!(
            (moved - Vec2::splat(50.0 * scale)).length() < 0.1,
            "{moved:?}"
        );
        assert!(rig.screen.shows("Sheet 1: 2000 × 1000, in stock"));
        // With this much, it no longer fits.
        rig.enter_trim("150");
        assert!(rig.screen.shows("Longer than any of these sheets"));
        for (typed, trim) in [("-5", 150.0), ("0", 0.0)] {
            rig.enter_trim(typed);
            assert_eq!(rig.sheets().own[0].trim, trim, "{typed}");
        }
        assert_eq!(side(&rig), before);
    }

    #[test]
    fn only_what_is_trimmed_off_is_hatched() {
        let sizes = [[2500.0, 1800.0], [1500.0, 1000.0], [1100.0, 700.0]];
        let mut rig = Rig::with_sheets(&BOOKCASE, &sizes);
        let lines = |rig: &Rig| {
            let is_line = |shape: &&egui::Shape| matches!(shape, egui::Shape::LineSegment { stroke, .. } if stroke.color == TRIM_LINES);
            rig.screen.shapes.iter().filter(is_line).count()
        };
        assert_eq!(lines(&rig), 0);
        rig.enter_trim("10");
        assert!(lines(&rig) > 0);
    }

    #[test]
    fn a_part_lands_where_it_is_dropped_on_a_trimmed_sheet() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2000.0, 1000.0]]);
        rig.enter_trim("50");
        rig.step_number("+");
        rig.settle();
        let name = "Shelf\n764 × 280";
        let from = rig.screen.find(name, 0);
        let blank = around(&rig, "Drag parts here");
        drag(&mut rig, from, blank.center());
        let_go(&mut rig, blank.center());
        let corner = around_last(&rig, name).min - blank.min;
        let expected = Vec2::splat(50.0 * SHEET_WIDTH / 2000.0);
        assert!(
            (corner - expected).length() < 1.1,
            "{corner:?} {expected:?}"
        );
    }

    #[test]
    fn long_parts_are_drawn_along_the_lengths_they_are_cut_from() {
        let mut rig = frame();
        assert!(rig.screen.shows("Oak, 45 × 95 mm"));
        assert!(rig.screen.shows("Lengths to cut from"));
        rig.with(|screen, ui| screen.click("+ Add a length", 0, ui));
        rig.settle();
        assert!(!rig.screen.shows("Width"), "that goes without saying");
        rig.with(|screen, ui| {
            screen.type_in("2400", ui);
            screen.press(Key::Enter, ui);
        });
        rig.settle();
        for words in [
            "2 × Oak, 45 × 95 mm, 2400 mm long",
            "1400 mm",
            "Lengths 1 and 2: 2400, to buy",
            "94% used",
            "Rail 1, Rail 2\n1400",
            "Leg\n850",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        assert!(!rig.screen.shows("Grain runs this way"), "it always does");
        let leg = rig.screen.find("Leg\n850", 0);
        rig.point_at(leg);
        assert_eq!(rig.pointed_at.len(), 2, "one on each of them");

        rig.enter("2400", "1000");
        for words in [
            "2 parts do not fit. Add another length.",
            "Longer than any of these lengths",
            "Lengths 1 and 2: 1000, to buy",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
    }

    #[test]
    fn a_button_moves_parts_between_sheets_and_lengths() {
        let mut rig = frame();
        for (heading, other) in [
            ("Oak, 45 mm thick", "Oak, 45 × 95 mm"),
            ("Oak, 45 × 95 mm", "Oak, 45 mm thick"),
        ] {
            let count = rig.screen.space_of("× 2", 0);
            let button = count.right_center() + vec2(6.0 + SWITCH_BUTTON / 2.0, 0.0);
            rig.with(|screen, ui| screen.click_at(button, ui));
            rig.settle();
            assert!(rig.screen.shows(heading), "{:?}", rig.screen.words);
            assert!(!rig.screen.shows(other));
        }
    }

    #[test]
    fn a_row_or_a_piece_that_is_pointed_at_is_picked_out_everywhere() {
        let mut rig = Rig::bookcase();
        let lit = |rig: &Rig| {
            let shapes = rig.screen.shapes.iter();
            let is_lit = |shape: &&egui::Shape| matches!(shape, egui::Shape::Rect(rect) if rect.fill == LIT_FILL);
            shapes.filter(is_lit).count()
        };
        assert_eq!(lit(&rig), 0);
        let row = rig.screen.find("764 × 280 mm", 0);
        rig.point_at(row);
        assert_eq!(rig.pointed_at, [BodyId(1), BodyId(2)]);
        assert_eq!(lit(&rig), 3, "the row and both pieces");
        let piece = rig.screen.find("Shelf\n764 × 280", 1);
        rig.point_at(piece);
        let [body] = rig.pointed_at[..] else {
            panic!("one piece: {:?}", rig.pointed_at);
        };
        assert!([BodyId(1), BodyId(2)].contains(&body));
        assert_eq!(lit(&rig), 2, "the row and that piece");
        rig.point_at(pos2(5.0, 5.0));
        assert_eq!((rig.pointed_at.len(), lit(&rig)), (0, 0));
        // The other way round, from the view.
        rig.seen = Some(BodyId(0));
        rig.settle();
        assert_eq!((rig.pointed_at.len(), lit(&rig)), (0, 2));
    }

    #[test]
    fn only_what_is_selected_can_be_listed_instead() {
        let mut rig = Rig::bookcase();
        rig.with(|screen, ui| screen.click("Only selected", 0, ui));
        assert_eq!(rig.list.scope, Scope::Selected);
        rig.parts.clear();
        rig.list.outdate();
        rig.settle();
        assert!(rig.screen.shows("Select an object to see how to cut it."));
    }

    #[test]
    fn it_keeps_to_the_room_there_is() {
        let screen = Rect::from_min_size(Pos2::ZERO, crate::ui::SMALLEST_WINDOW);
        let bar = Rect::from_min_max(pos2(20.0, 352.0), pos2(820.0, 400.0));
        let compass = Rect::from_min_max(pos2(632.0, 50.0), pos2(828.0, 290.0));
        let list = Rect::from_min_max(pos2(12.0, 12.0), pos2(260.0, 340.0));
        for list in [None, Some(list)] {
            let room = room(screen, compass, [bar, bar], list);
            assert!(
                screen.contains_rect(room) && room.width() > 280.0,
                "{room:?}"
            );
            assert!(!room.intersects(compass) && !room.intersects(bar));
            assert!(list.is_none_or(|list| !room.intersects(list)));
            let mut rig = Rig::bookcase();
            rig.screen.size = screen.size();
            rig.room = room;
            rig.settle();
            assert!(rig.screen.shows("Oak, 18 mm thick"));
            let row = rig.screen.space_of("Side", 0);
            assert!(room.contains_rect(row), "{row:?} {room:?}");
        }
    }

    /// How large a drawing is on the screen that holds some words.
    fn around(rig: &Rig, words: &str) -> Rect {
        rig.screen.box_around(words).1
    }

    /// Drags from one place to another a little at a time, and lets go there.
    fn drag(rig: &mut Rig, from: Pos2, to: Pos2) {
        rig.with(|screen, ui| screen.frame(vec![Event::PointerMoved(from)], ui));
        rig.with(|screen, ui| screen.frame(vec![button(from, true)], ui));
        for step in 1..=8 {
            let at = from.lerp(to, step as f32 / 8.0);
            rig.with(|screen, ui| screen.frame(vec![Event::PointerMoved(at)], ui));
        }
    }

    fn let_go(rig: &mut Rig, at: Pos2) {
        rig.with(|screen, ui| screen.frame(vec![button(at, false)], ui));
        rig.settle();
    }

    #[test]
    fn a_part_is_dragged_to_a_blank_sheet_and_back() {
        let mut rig = Rig::bookcase();
        assert!(!rig.screen.shows("Sheet 2: 2440 × 1220"));
        rig.step_number("+");
        rig.settle();
        for words in ["Sheet 2: 2440 × 1220", "Not used", "Drag parts here"] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        assert_eq!(rig.needed(), ["1", "0"], "only what is cut into");
        let name = "Shelf\n764 × 280";
        let from = rig.screen.find(name, 0);
        let blank = around(&rig, "Drag parts here");
        drag(&mut rig, from, blank.center());
        assert!(rig.sheets().by_hand.is_none(), "not until it is dropped");
        assert!(!rig.screen.shows("One more"), "there is one already");
        let_go(&mut rig, blank.center());
        assert!(!rig.screen.shows("Drag parts here"));
        assert!(rig.screen.shows("1 part moved by hand"));
        assert_eq!(rig.needed(), ["1", "1"]);
        let moved = around_last(&rig, name);
        assert!(
            blank.expand(1.0).contains_rect(moved),
            "{moved:?} {blank:?}"
        );
        assert!((moved.min - blank.min).length() < 2.0, "in the corner");

        rig.with(|screen, ui| screen.click("Work out best cuts", 0, ui));
        rig.settle();
        assert!(rig.sheets().by_hand.is_none());
        assert_eq!(rig.needed(), ["1", "0"]);
        assert!(rig.screen.shows("Drag parts here"));
        // There is nothing to take back.
        rig.with(|screen, ui| screen.click("Work out best cuts", 0, ui));
        assert!(!rig.screen.shows("1 part moved by hand"));
    }

    fn around_last(rig: &Rig, words: &str) -> Rect {
        rig.screen.box_around_last(words).1
    }

    #[test]
    fn a_part_can_be_dropped_on_a_sheet_that_was_out_of_sight() {
        let mut rig = Rig::bookcase();
        rig.room.max.y = rig.room.min.y + 330.0;
        rig.step_number("+");
        rig.settle();
        assert!(!rig.screen.shows("Drag parts here"));
        let from = rig.screen.find("Shelf\n764 × 280", 0);
        let edge = pos2(from.x, rig.room.bottom() - 25.0);
        drag(&mut rig, from, edge);
        for _ in 0..200 {
            rig.with(|screen, ui| screen.frame(vec![Event::PointerMoved(edge)], ui));
        }
        assert!(
            rig.screen.shows("Drag parts here"),
            "{:?}",
            rig.screen.words
        );
        let blank = rig.screen.find("Drag parts here", 0);
        rig.with(|screen, ui| screen.frame(vec![Event::PointerMoved(blank)], ui));
        let_go(&mut rig, blank);
        assert_eq!(rig.list.plans()[0].layout.sheets.len(), 2);
    }

    #[test]
    fn a_part_that_is_held_stays_if_it_does_not_fit_or_is_let_go_of_elsewhere() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2440.0, 1220.0], [500.0, 400.0]]);
        let from = rig.screen.find("Shelf\n764 × 280", 0);
        let small = around(&rig, "Drag parts\nhere").center();
        drag(&mut rig, from, small);
        let why = "Shelf cannot go here\nLonger than this sheet";
        rig.with(|screen, ui| screen.settle(ui));
        assert!(rig.screen.shows(why), "{:?}", rig.screen.words);
        assert!(rig.screen.shows("One more"), "to buy, while it is held");
        let_go(&mut rig, small);
        assert!(!rig.screen.shows("One more"));
        assert!(rig.sheets().by_hand.is_none());
        let outside = pos2(20.0, 400.0);
        drag(&mut rig, from, outside);
        let_go(&mut rig, outside);
        assert!(rig.sheets().by_hand.is_none());
        // Escape puts it back.
        let sheet = around(&rig, "Drag parts\nhere").center();
        drag(&mut rig, from, from + vec2(0.0, 60.0));
        rig.with(|screen, ui| screen.press(Key::Escape, ui));
        let_go(&mut rig, sheet);
        assert!(rig.sheets().by_hand.is_none());
    }

    #[test]
    fn a_menu_moves_a_part_as_well() {
        let mut rig = Rig::with_sheets(&BOOKCASE, &[[2440.0, 1220.0], [500.0, 400.0]]);
        let ask = |rig: &mut Rig| {
            let at = rig.screen.find("Shelf\n764 × 280", 0);
            rig.with(|screen, ui| screen.right_click_at(at, ui));
        };
        ask(&mut rig);
        assert!(rig.screen.shows("Longer than this sheet"));
        rig.with(|screen, ui| screen.click("Move to sheet 2", 0, ui));
        rig.settle();
        assert!(rig.sheets().by_hand.is_none(), "it is too small");
        ask(&mut rig);
        assert!(rig.screen.shows("2440 × 1220, to buy"));
        rig.with(|screen, ui| screen.click("Move to one more sheet", 0, ui));
        rig.settle();
        assert_eq!(rig.needed(), ["1", "1"]);

        rig.with(|screen, ui| screen.click("Only selected", 0, ui));
        rig.settle();
        assert!(!rig.screen.shows("1 part moved by hand"));
        ask(&mut rig);
        assert!(rig.screen.shows("Choose All objects first"));
    }

    #[test]
    fn a_part_moves_between_lengths() {
        let mut rig = frame();
        rig.with(|screen, ui| screen.click("+ Add a length", 0, ui));
        rig.settle();
        rig.with(|screen, ui| {
            screen.type_in("2400", ui);
            screen.press(Key::Enter, ui);
        });
        rig.settle();
        rig.step_number("+");
        rig.settle();
        assert!(rig.screen.shows("Lengths 1 and 2: 2400, to buy"));
        let from = rig.screen.find("Leg\n850", 0);
        let blank = around(&rig, "Drag parts here").center();
        drag(&mut rig, from, blank);
        let_go(&mut rig, blank);
        for words in ["Length 1: 2400, to buy", "Length 3: 2400, to buy"] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        assert_eq!(rig.needed(), ["0", "3"]);
    }
}
