//! The toolbar's buttons: a picture or a value, explained by a tooltip.

use egui::{
    Align, Align2, Color32, FontId, Layout, Painter, Rect, Response, RichText, Role, Sense, Shape,
    Stroke, StrokeKind, Ui, Vec2, WidgetInfo,
};

use super::icons::{Accent, Icon};
use crate::shape_maker::ShapeKind;

/// How tall every button is, and how wide the ones that show a picture are, in points.
pub const SIZE: f32 = 36.0;
const ICON_SIZE: f32 = 22.0;
const TEXT_SIZE: f32 = 13.0;
const TEXT_MARGIN: f32 = 9.0;
/// Room for the arrow of a button that opens a list.
pub const ARROW_ROOM: f32 = 14.0;
const CORNER_RADIUS: f32 = 6.0;
const TIP_WIDTH: f32 = 230.0;

const LIT: Color32 = Color32::from_rgb(245, 246, 250);
const UNLIT: Color32 = Color32::from_rgb(150, 153, 162);
const ON_FILL: Color32 = Color32::from_rgb(46, 66, 112);
const ON_EDGE: Color32 = Color32::from_rgb(96, 132, 210);
const IMPOSSIBLE: Color32 = Color32::from_rgb(78, 80, 88);
const HOVER_FILL: Color32 = Color32::from_rgb(48, 50, 57);
const KEY_FILL: Color32 = Color32::from_rgb(52, 55, 64);

/// Everything on the toolbar, in order.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Tool {
    New,
    Open,
    Save,
    Select,
    Undo,
    Redo,
    History,
    Objects,
    CutList,
    Shape(ShapeKind),
    Plane,
    Lock,
    Snap,
    Step,
    StayAboveFloor,
    Sizes,
    Heights,
}

impl Tool {
    pub fn id(self) -> egui::Id {
        egui::Id::unique(("tool", self))
    }
}

/// What a tooltip says.
pub struct Hint<'a> {
    pub name: &'a str,
    /// The key that does the same.
    pub key: Option<&'static str>,
    pub purpose: &'a str,
}

/// Shows whether something is on, and switches it when pressed.
pub fn switch(ui: &mut Ui, tool: Tool, icon: Icon, is_on: bool, hint: &Hint<'_>) -> Response {
    let response = background(ui, tool, SIZE, is_on);
    let (color, accent) = if is_on {
        (LIT, Accent::Colored)
    } else {
        (UNLIT, Accent::Plain)
    };
    let square = Rect::from_center_size(response.rect.center(), Vec2::splat(ICON_SIZE));
    icon.paint(ui.painter(), square, color, accent);
    let info = || WidgetInfo::selected(Role::Switch, true, is_on, hint.name);
    response.widget_info(info);
    let state = if is_on { "Now on." } else { "Now off." };
    explain(response, hint, state)
}

/// Does something when pressed, unless there is nothing to do.
pub fn action(ui: &mut Ui, tool: Tool, icon: Icon, is_possible: bool, hint: &Hint<'_>) -> Response {
    let response = background(ui, tool, SIZE, false);
    let color = if is_possible { LIT } else { IMPOSSIBLE };
    let square = Rect::from_center_size(response.rect.center(), Vec2::splat(ICON_SIZE));
    icon.paint(ui.painter(), square, color, Accent::Plain);
    response.widget_info(|| WidgetInfo::labeled(Role::Button, is_possible, hint.name));
    explain(response, hint, "")
}

/// Shows a picture of what is chosen from a list.
pub fn icon_list(ui: &mut Ui, tool: Tool, icon: Icon, hint: &Hint<'_>) -> Response {
    let response = background(ui, tool, SIZE + ARROW_ROOM, false);
    let middle = response.rect.left_center() + Vec2::new(SIZE / 2.0, 0.0);
    let square = Rect::from_center_size(middle, Vec2::splat(ICON_SIZE));
    icon.paint(ui.painter(), square, LIT, Accent::Colored);
    finish_list(ui, response, hint)
}

/// Shows the value chosen from a list, less brightly while it is not in use.
pub fn text_list(
    ui: &mut Ui,
    tool: Tool,
    text: &str,
    is_in_use: bool,
    hint: &Hint<'_>,
) -> Response {
    let color = if is_in_use { LIT } else { UNLIT };
    let font = FontId::proportional(TEXT_SIZE);
    let text = ui.painter().layout_no_wrap(text.to_owned(), font, color);
    let width = TEXT_MARGIN + text.size().x + 4.0 + ARROW_ROOM;
    let response = background(ui, tool, width, false);
    let at = Align2::LEFT_CENTER.anchor_size(
        response.rect.left_center() + Vec2::new(TEXT_MARGIN, 0.0),
        text.size(),
    );
    ui.painter().galley(at.min, text, color);
    finish_list(ui, response, hint)
}

/// Makes room for a button and draws whatever is behind its face.
fn background(ui: &mut Ui, tool: Tool, width: f32, is_on: bool) -> Response {
    let (_, rect) = ui.allocate_space(Vec2::new(width, SIZE));
    let response = ui.interact(rect, tool.id(), Sense::click());
    let is_pointed_at = response.hovered() || response.has_focus();
    let (fill, edge) = match (is_on, is_pointed_at) {
        (true, false) => (ON_FILL, ON_EDGE),
        (true, true) => (ON_FILL, LIT),
        (false, true) => (HOVER_FILL, UNLIT),
        (false, false) => (Color32::TRANSPARENT, Color32::TRANSPARENT),
    };
    let stroke = Stroke::new(1.0, edge);
    ui.painter()
        .rect(rect, CORNER_RADIUS, fill, stroke, StrokeKind::Inside);
    response
}

/// Draws the arrow of a button that opens a list, at its right.
pub fn arrow(painter: &Painter, button: Rect) {
    let tip = button.right_center() + Vec2::new(-9.0, 2.0);
    let corners = [Vec2::new(-3.5, -4.0), Vec2::new(3.5, -4.0), Vec2::ZERO];
    painter.add(Shape::convex_polygon(
        corners.map(|corner| tip + corner).to_vec(),
        UNLIT,
        Stroke::NONE,
    ));
}

fn finish_list(ui: &Ui, response: Response, hint: &Hint<'_>) -> Response {
    arrow(ui.painter(), response.rect);
    response.widget_info(|| WidgetInfo::labeled(Role::ComboBox, true, hint.name));
    explain(response, hint, "")
}

fn explain(response: Response, hint: &Hint<'_>, state: &str) -> Response {
    response.on_hover_ui(|ui| {
        ui.set_max_width(TIP_WIDTH);
        ui.horizontal(|ui| {
            ui.label(RichText::new(hint.name).strong().size(14.0));
            if let Some(key) = hint.key {
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    let key = RichText::new(key).strong().background_color(KEY_FILL);
                    ui.label(key);
                });
            }
        });
        ui.label(format!("{} {state}", hint.purpose).trim_end());
    })
}
