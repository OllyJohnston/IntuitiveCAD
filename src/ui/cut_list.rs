//! The panel that shows how to cut every part from sheets.

use egui::{
    Align, Area, Button, Color32, FontId, Frame, Galley, Id, Layout, Pos2, Rect, RichText, Role,
    ScrollArea, Sense, Stroke, StrokeKind, TextWrapMode, Ui, Vec2, WidgetInfo, WidgetText, pos2,
    vec2,
};
use glam::DVec2;
use std::sync::Arc;

use super::length_box;
use super::move_strip::type_in_next;
use super::{BACKDROP, MARGIN, PANEL_GAP};
use crate::cut_list::layout::{Place, Reason, Sheet, Size};
use crate::cut_list::parts::{Row, Whereabouts};
use crate::cut_list::planner::{Cut, CutList, Plan, Scope};
use crate::cut_list::stock::{Cuts, MOST_SHEETS, Pile, SIDE_LIMITS, Sheets, THICKEST_BLADE};
use crate::kernel::protocol::BodyId;
use crate::units::LengthUnit;
use crate::viewport::finish::Material;

const PADDING: i8 = 10;
const SPACING: f32 = 16.0;
/// Of the parts, and of the sheets beside them. In a narrow window, they are below them instead.
const PARTS_WIDTH: f32 = 252.0;
const SHEET_WIDTH: f32 = 332.0;
const WIDTH: f32 = PARTS_WIDTH + SPACING + SHEET_WIDTH;
pub const FULL_WIDTH: f32 = WIDTH + 2.0 * PADDING as f32;
const TALLEST_SHEET: f32 = 300.0;
const ROW_HEIGHT: f32 = 38.0;
/// More, for a row that has to say why something is left out.
const REASON_HEIGHT: f32 = 16.0;
const SIZE_BOX: Vec2 = Vec2::new(86.0, 22.0);
/// Of a sheet, with how many of them on the same line.
const SIDE_BOX: Vec2 = Vec2::new(78.0, 22.0);
const COUNT_BOX: Vec2 = Vec2::new(40.0, 22.0);
const REMOVE_BUTTON: Vec2 = Vec2::splat(20.0);

const HEADING_SIZE: f32 = 13.5;
const NAME_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 12.0;
const PIECE_SIZE: f32 = 11.0;

const BRIGHT: Color32 = Color32::from_rgb(235, 237, 242);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
const EDGE: Color32 = Color32::from_rgb(70, 74, 86);
const SHEET_FILL: Color32 = Color32::from_rgb(34, 37, 45);
const PIECE_FILL: Color32 = Color32::from_rgb(222, 178, 116);
const PIECE_WORDS: Color32 = Color32::from_rgb(40, 28, 12);
const LIT_FILL: Color32 = Color32::from_rgb(38, 52, 92);
/// The same as what is selected in the view.
const LIT_EDGE: Color32 = Color32::from_rgb(255, 170, 70);
const GOOD: Color32 = Color32::from_rgb(126, 200, 130);
const BAD: Color32 = Color32::from_rgb(255, 120, 110);

pub fn panel_id() -> Id {
    Id::unique("cut list")
}

fn row_id(plan: usize, row: usize) -> Id {
    Id::unique(("cut list row", plan, row))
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
                ui.scope(|ui| purchases(ui, list.plans(), unit));
                for (index, plan) in list.plans().iter().enumerate() {
                    let shown = Shower {
                        index,
                        plan,
                        cuts: plan.cuts(),
                        unit,
                        seen,
                        before: &before,
                    };
                    ui.scope(|ui| shown.show(ui, cuts, &mut pointed_at));
                }
            });
        });
    });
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

/// Everything to buy for all of the parts together.
fn purchases(ui: &mut Ui, plans: &[Plan], unit: LengthUnit) {
    let all = plans.iter().flat_map(|plan| {
        let purchases = plan.purchases().into_iter();
        purchases.map(|(size, count)| {
            let (what, size) = (sort_of(plan, unit), figures(size, unit));
            format!("{count} × {what}, {size} {}", unit.symbol())
        })
    });
    let all: Vec<_> = all.collect();
    if all.is_empty() {
        return;
    }
    ui.separator();
    ui.label(RichText::new("To buy").strong().size(HEADING_SIZE));
    for line in all {
        ui.label(RichText::new(line).size(NAME_SIZE).color(BRIGHT));
    }
    ui.add_space(4.0);
}

/// The material and thickness of the sheets that parts are cut from.
fn sort_of(plan: &Plan, unit: LengthUnit) -> String {
    let material = plan.group.material.map_or("Mixed", Material::name);
    format!("{material}, {} thick", unit.describe(plan.group.thickness))
}

/// The sides of a sheet or a piece, without their unit.
fn figures(size: Size, unit: LengthUnit) -> String {
    let [length, width] = [size.length, size.width].map(|own| unit.figure(own as f64 / 1000.0));
    format!("{length} × {width}")
}

/// Parts from the same sheets, and how to cut those.
struct Shower<'a> {
    index: usize,
    plan: &'a Plan,
    /// What is on each sheet.
    cuts: Vec<Vec<Cut<'a>>>,
    unit: LengthUnit,
    seen: Option<BodyId>,
    /// What was pointed at on the last frame.
    before: &'a [Whereabouts],
}

impl Shower<'_> {
    fn show(&self, ui: &mut Ui, cuts: &mut Cuts, pointed_at: &mut Vec<Whereabouts>) {
        ui.separator();
        let heading = sort_of(self.plan, self.unit);
        ui.label(RichText::new(heading).strong().size(HEADING_SIZE));
        if ui.available_width() < WIDTH - 1.0 {
            self.parts(ui, cuts, pointed_at);
            ui.add_space(6.0);
            self.sheets(ui, pointed_at);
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
            column(ui, SHEET_WIDTH, &mut |ui| self.sheets(ui, pointed_at));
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
            self.row(ui, index, row, pointed_at);
        }
    }

    /// What there is to cut from, to type over.
    fn stock(&self, ui: &mut Ui, cuts: &mut Cuts) {
        let group = &self.plan.group;
        let before = cuts.sheets_for(group.material, group.thickness);
        let mut sheets = before.clone();
        // What is being typed belongs to this material and thickness, wherever that is listed.
        let thickness = group.thickness.to_bits();
        let of = (group.material.map(Material::name), thickness);
        ui.push_id(of, |ui| {
            length_box::outline_boxes(ui);
            ui.label(faint("Sheets to cut from"));
            self.own_sheets(ui, &mut sheets);
            if group.material.is_some_and(Material::has_grain) {
                let keep = ui.checkbox(&mut sheets.keep_grain, "Keep the grain direction");
                keep.on_hover_text(
                    "Untick this if parts may be turned across the grain to save wood",
                );
            }
        });
        self.summary(ui);
        ui.add_space(4.0);
        if sheets != before {
            cuts.change(sheets);
        }
    }

    /// The sheets and offcuts, each to type over or remove, and a way to add another.
    fn own_sheets(&self, ui: &mut Ui, sheets: &mut Sheets) {
        let added = ui.scope_id().with("added");
        let is_new = ui.data_mut(|data| data.remove_temp::<bool>(added));
        let newest = is_new.and(sheets.own.len().checked_sub(1));
        let mut removed = None;
        for (index, own) in sheets.own.iter_mut().enumerate() {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 4.0;
                ui.spacing_mut().interact_size = SIDE_BOX;
                if newest == Some(index) {
                    type_in_next(ui);
                }
                self.size_boxes(ui, &mut own.size);
                let remove = Button::new("×").min_size(REMOVE_BUTTON);
                let remove = ui.add(remove).on_hover_text("Remove this sheet");
                remove.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Remove this sheet"));
                if remove.clicked() {
                    removed = Some(index);
                }
            });
            ui.horizontal(|ui| self.supply(ui, own));
            ui.add_space(4.0);
        }
        if let Some(index) = removed {
            sheets.own.remove(index);
        }
        let add = ui.button("+ Add a sheet or offcut");
        let add =
            add.on_hover_text("What you have in stock is used first, offcuts before full sheets");
        if add.clicked() {
            sheets.add_own();
            ui.data_mut(|data| data.insert_temp(added, true));
        }
    }

    /// Whether sheets are there already and how many, or else how many to buy.
    fn supply(&self, ui: &mut Ui, own: &mut Pile) {
        ui.spacing_mut().interact_size = COUNT_BOX;
        let mut is_in_stock = !own.to_buy;
        let tick = ui.checkbox(&mut is_in_stock, "In stock");
        tick.on_hover_text("Tick this if you have it already. Otherwise it is to be bought.");
        own.to_buy = !is_in_stock;
        if is_in_stock {
            let (number, typed) = length_box::count(ui, own.count, MOST_SHEETS);
            number.on_hover_text("How many you have of this size");
            own.count = typed.filter(|typed| *typed > 0).unwrap_or(own.count);
        } else if let Some(count) = self.plan.needed(own) {
            let (words, color) = match count {
                0 => ("None needed".to_owned(), FAINT),
                _ => (format!("Buy {count}"), GOOD),
            };
            ui.label(RichText::new(words).color(color).size(DETAIL_SIZE));
        }
    }

    fn size_boxes(&self, ui: &mut Ui, DVec2 { x, y }: &mut DVec2) {
        side_box(
            ui,
            x,
            ("Length", "Length, which the grain runs along"),
            self.unit,
        );
        ui.label(faint("×"));
        side_box(ui, y, ("Width", "Width, across the grain"), self.unit);
    }

    fn has_sheets(&self) -> bool {
        !self.plan.stock.piles.is_empty()
    }

    /// How many of the sheets in stock this takes, and whether anything is still without one.
    fn summary(&self, ui: &mut Ui) {
        if !self.has_sheets() {
            return;
        }
        let Plan { stock, layout, .. } = self.plan;
        let used = layout.sheets.iter().filter(|sheet| !sheet.is_bought);
        let (used, count) = (used.count(), stock.count());
        let line = |ui: &mut Ui, words: String, color: Color32| {
            ui.label(RichText::new(words).color(color).size(DETAIL_SIZE));
        };
        if count > 0 {
            line(ui, format!("Uses {used} of the {count} in stock"), GOOD);
        }
        let left_out: usize = layout.left_out.iter().map(|(_, count, _)| count).sum();
        let left_out = match left_out {
            0 => return,
            1 => "1 part does not fit. Add another sheet.".to_owned(),
            _ => format!("{left_out} parts do not fit. Add another sheet."),
        };
        line(ui, left_out, BAD);
    }

    fn row(&self, ui: &mut Ui, index: usize, row: &Row, pointed_at: &mut Vec<Whereabouts>) {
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
        let left = inner.width() - count.size().x - 8.0;
        let name = one_line(ui, &names, NAME_SIZE, left);
        let is_cut_short = name.elided;
        let size = self.size_of(row.length, row.width);
        let size = one_line(ui, &size, DETAIL_SIZE, inner.width());
        let painter = ui.painter();
        let at = pos2(inner.right() - count.size().x, inner.top());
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

    /// Two sizes in one line.
    fn size_of(&self, length: f64, width: f64) -> String {
        let [length, width] = [length, width].map(|own| self.unit.figure(own));
        format!("{length} × {width} {}", self.unit.symbol())
    }

    /// Why some of the parts are on no sheet.
    fn trouble(&self, index: usize, row: &Row) -> Option<String> {
        if row.is_end_grain {
            return Some("The grain runs through its thickness".into());
        }
        // With no sheets to cut from yet, there is nothing wrong with any of them.
        let left_out = self.plan.left_out(index);
        let (count, reason) = left_out.filter(|_| self.has_sheets())?;
        let reason = match reason {
            Reason::TooLong => "Longer than any of these sheets",
            Reason::TooWide => "Wider than any of these sheets",
            Reason::AgainstGrain => "Only fits across the grain",
            Reason::NoRoom if count < row.parts.len() => {
                return Some(format!("No room for {count} of them"));
            }
            Reason::NoRoom => "No room on the sheets you have",
        };
        Some(reason.into())
    }

    fn sheets(&self, ui: &mut Ui, pointed_at: &mut Vec<Whereabouts>) {
        let sheets = &self.plan.layout.sheets;
        if sheets.is_empty() {
            ui.label(faint(if self.has_sheets() {
                "Nothing here can be cut from these sheets."
            } else {
                "Add the sizes this comes in, and any sheets or offcuts in stock. The best cuts and how many to buy are worked out here."
            }));
        }
        // All to one scale, so that an offcut looks like one.
        let sides = |side: fn(&Size) -> i64| sheets.iter().map(|sheet| side(&sheet.size)).max();
        let longest = sides(|size| size.length).unwrap_or(1) as f32;
        let widest = sides(|size| size.width).unwrap_or(1) as f32;
        let scale = (ui.available_width() / longest).min(TALLEST_SHEET / widest);
        for (index, (sheet, cuts)) in sheets.iter().zip(&self.cuts).enumerate() {
            ui.horizontal(|ui| {
                let size = figures(sheet.size, self.unit);
                let (number, count) = (index + 1, sheets.len());
                let from = if sheet.is_bought {
                    "to buy"
                } else {
                    "in stock"
                };
                let which = format!("Sheet {number} of {count}: {size}, {from}");
                ui.label(RichText::new(which).size(DETAIL_SIZE).color(BRIGHT));
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let used = 100.0 * sheet.used();
                    let used = if used < 1.0 {
                        "Under 1% used".into()
                    } else {
                        format!("{used:.0}% used")
                    };
                    ui.label(RichText::new(used).size(DETAIL_SIZE).color(GOOD));
                });
            });
            self.sheet(ui, (sheet, scale), cuts, pointed_at);
            ui.add_space(6.0);
        }
        let has_grain = self.plan.group.rows.iter().any(|row| !row.can_turn);
        if has_grain && !sheets.is_empty() {
            grain_arrow(ui);
        }
    }

    /// A sheet drawn to scale, with everything that is cut from it.
    fn sheet(
        &self,
        ui: &mut Ui,
        (sheet, scale): (&Sheet, f32),
        cuts: &[Cut<'_>],
        pointed_at: &mut Vec<Whereabouts>,
    ) {
        let Size { length, width } = sheet.size;
        let (_, space) = ui.allocate_space(vec2(length as f32, width as f32) * scale);
        if !ui.is_rect_visible(space) {
            return;
        }
        let painter = ui.painter();
        painter.rect_filled(space, 0.0, SHEET_FILL);
        painter.rect_stroke(space, 0.0, Stroke::new(1.0, EDGE), StrokeKind::Outside);
        let on_screen = |Place { at, size }: Place| {
            let corner = space.min + vec2(at.length as f32, at.width as f32) * scale;
            let size = vec2(size.length as f32, size.width as f32) * scale;
            Rect::from_min_size(corner, size).intersect(space)
        };
        for place in &sheet.left_over {
            let own = on_screen(*place);
            let size = figures(place.size, self.unit);
            write_first_fitting(ui, own, &[&[&format!("Left over {size}")], &[&size]], FAINT);
        }
        for cut in cuts {
            let own = on_screen(cut.place);
            let is_lit = self.is_lit(cut.at);
            let (fill, edge, color) = if is_lit {
                (LIT_FILL, Stroke::new(1.5, LIT_EDGE), BRIGHT)
            } else {
                (PIECE_FILL, Stroke::new(1.0, SHEET_FILL), PIECE_WORDS)
            };
            let inside = StrokeKind::Inside;
            ui.painter().rect(own, 0.0, fill, edge, inside);
            let size = figures(cut.place.size, self.unit);
            let both = format!("{}  {size}", cut.name);
            let upright = size.replace("× ", "×\n");
            let ways: [&[&str]; 6] = [
                &[cut.name, &size],
                &[&both],
                &[cut.name, &upright],
                &[&size],
                &[&upright],
                &[cut.name],
            ];
            write_first_fitting(ui, own, &ways, color);
            if ui.rect_contains_pointer(own) {
                pointed_at.push(cut.at);
                let Size { length, width } = cut.place.size;
                let [length, width] = [length, width].map(|own| own as f64 / 1000.0);
                let words = format!("{}\n{}", cut.name, self.size_of(length, width));
                egui::Tooltip::always_open(
                    ui.ctx().clone(),
                    ui.layer_id(),
                    panel_id().with("piece"),
                    egui::PopupAnchor::Pointer,
                )
                .gap(12.0)
                .show(|ui| ui.label(words));
            }
        }
    }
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
    use crate::ui::test_support::Screen;
    use crate::viewport::axes::Axis;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const OAK: Option<(Material, Axis)> = Some((Material::Oak, Axis::X));

    type Named<'a> = (&'a str, [f64; 3], Option<(Material, Axis)>);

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
            let mut sheets = cuts.sheets_for(Some(Material::Oak), 18.0);
            sheets.own.extend(sizes.iter().map(|size| Pile {
                size: DVec2::from(*size),
                count: 1,
                to_buy: false,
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

        fn sheets(&self) -> crate::cut_list::stock::Sheets {
            self.cuts.sheets_for(Some(Material::Oak), 18.0)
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
            "Sheet 1 of 1: 2440 × 1220, in stock",
            "Uses 1 of the 1 in stock",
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
        for words in ["Sheet 1", "2440", "used", "fit", "Uses"] {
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
            count: 1,
            to_buy: true,
        };
        assert_eq!(own, [pile]);
        for words in [
            "To buy",
            "1 × Oak, 18 mm thick, 800 × 600 mm",
            "Buy 1",
            "Sheet 1 of 1: 800 × 600, to buy",
            "1 part does not fit. Add another sheet.",
            "Longer than any of these sheets",
        ] {
            assert!(rig.screen.shows(words), "{words}: {:?}", rig.screen.words);
        }
        let other = rig.cuts.sheets_for(None, 6.0);
        assert!(other.own.is_empty(), "left alone");

        // It was there all along.
        rig.with(|screen, ui| screen.click("In stock", 0, ui));
        rig.settle();
        pile.to_buy = false;
        assert_eq!(rig.sheets().own, [pile]);
        assert!(rig.screen.shows("Sheet 1 of 1: 800 × 600, in stock"));
        assert!(!has(&rig, "To buy"));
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
        // Past the button that removes it.
        rig.with(|screen, ui| {
            screen.press(Key::Tab, ui);
            screen.press(Key::Space, ui);
        });
        rig.settle();
        assert_eq!(rig.sheets().own.len(), 1);
        assert!(!rig.sheets().own[0].to_buy, "that ticked the box");
    }

    #[test]
    fn sheets_and_the_blade_are_typed_over_and_sheets_can_be_removed() {
        let mut rig = Rig::bookcase();
        rig.enter("2440", "1000");
        rig.enter("3", "2.5");
        rig.enter("1", "2");
        let size = DVec2::new(1000.0, 1220.0);
        let pile = Pile {
            size,
            count: 2,
            to_buy: false,
        };
        assert_eq!(rig.sheets().own, [pile]);
        assert_eq!(rig.cuts.blade, 2.5);
        assert!(rig.screen.shows("Uses 1 of the 2 in stock"));
        rig.enter("1000", "0");
        rig.enter("2", "0");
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
}
