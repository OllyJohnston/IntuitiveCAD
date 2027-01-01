//! The list of everything done so far, down the left side, where any one thing can be switched off.

use std::fmt::Display;

use egui::{
    Align, Area, Color32, Frame, Id, Label, Rect, Response, RichText, Role, ScrollArea, Sense,
    Stroke, StrokeKind, Ui, UiBuilder, Vec2, WidgetInfo,
};
use glam::DVec3;

use super::{MARGIN, PANEL_GAP, listed, panel, to_color};
use crate::kernel::protocol::{
    BodyId, Boolean, CutOut, HoleEdit, HoleRow, KernelCommand, Past, Row, RowState, StepId, Turn,
};
use crate::units::{LengthUnit, degrees, percentage};
use crate::viewport::axes::Axis;
use crate::viewport::changes;
use crate::viewport::drawing::{Figure, Pull};
use crate::viewport::guides::OVERHANG_COLOR;
use crate::viewport::polygon::Polygon;

const PADDING: i8 = 10;
const WIDTH: f32 = 230.0;
const TITLE_SIZE: f32 = 13.0;
const DETAIL_SIZE: f32 = 12.0;
const ROW_PADDING: Vec2 = Vec2::new(4.0, 4.0);
const SWITCH_SIZE: Vec2 = Vec2::new(28.0, 16.0);
/// Between a switch and the words beside it.
const SWITCH_GAP: f32 = 8.0;

const PLAIN: Color32 = Color32::from_rgb(225, 227, 233);
const FAINT: Color32 = Color32::from_rgb(150, 153, 162);
/// For what has been switched off or undone.
const FADED: Color32 = Color32::from_rgb(112, 115, 124);
const ROW_FILL: Color32 = Color32::from_rgb(40, 43, 51);
const ON_FILL: Color32 = Color32::from_rgb(62, 98, 184);
const HERE: Color32 = Color32::from_rgb(255, 225, 40);

pub fn list_id() -> Id {
    Id::unique("history list")
}

fn switch_id(step: StepId) -> Id {
    Id::unique(("history switch", step))
}

/// What happened on the list.
#[derive(Debug)]
pub struct Shown {
    /// The space it takes up.
    pub area: Rect,
    /// The body of the edit being pointed at.
    pub pointed_at: Option<BodyId>,
    /// What to ask of the kernel.
    pub asked: Option<KernelCommand>,
}

/// Where on the screen the list may go: down the left side, below whatever else is in that corner,
/// and above whichever of the bars along the bottom reach that far across.
pub fn room(screen: Rect, corner: Rect, bars: [Rect; 2]) -> Rect {
    let mut room = screen.shrink(MARGIN);
    room.min.y = corner.bottom() + PANEL_GAP;
    let right = room.left() + WIDTH + 2.0 * f32::from(PADDING);
    for bar in bars.into_iter().filter(|bar| bar.left() < right) {
        room.max.y = room.bottom().min(bar.top() - PANEL_GAP);
    }
    room
}

/// Draws the list in as much of `room` as it needs.
pub fn show(ctx: &egui::Context, past: &Past, unit: LengthUnit, room: Rect) -> Shown {
    let (mut pointed_at, mut asked) = (None, None);
    let area = Area::new(list_id()).fixed_pos(room.min).show(ctx, |ui| {
        let frame = panel();
        frame.inner_margin(PADDING).show(ui, |ui| {
            ui.set_width(WIDTH);
            ui.label(RichText::new("History").strong().size(14.0));
            if past.rows.is_empty() {
                let purpose = "Each change you make will be listed here.";
                ui.label(RichText::new(purpose).color(FAINT));
            }
            let height = room.bottom() - ui.cursor().top() - f32::from(PADDING);
            let height = height.max(0.0);
            // Otherwise it would keep to the height that it had with fewer edits.
            let list = ScrollArea::vertical().min_scrolled_height(height);
            let list = list.max_height(height);
            list.show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 1.0;
                let in_effect = |row: &&Row| row.state != RowState::Undone;
                let done = past.rows.iter().filter(in_effect).count();
                for (index, row) in past.rows.iter().enumerate() {
                    if index == done {
                        here(ui);
                    }
                    let (shown, switch) = edit(ui, row, unit);
                    if shown.contains_pointer() {
                        // What was cut is still there, unlike most of what does the cutting.
                        let cut = row.command.cut().first().copied();
                        pointed_at = cut.or(row.command.body());
                    }
                    if switch.is_some_and(|switch| switch.clicked()) {
                        let (step, on) = (row.step, row.state == RowState::Off);
                        asked = Some(KernelCommand::SwitchStep { step, on });
                    }
                    if index + 1 == done {
                        follow(ui, row.step, shown.rect);
                    }
                }
            });
        });
    });
    Shown {
        area: area.response.rect,
        pointed_at,
        asked,
    }
}

/// Scrolls to the latest edit in effect, whenever that has become a different one.
fn follow(ui: &Ui, latest: StepId, rect: Rect) {
    let before = ui.data_mut(|data| {
        let last = data.get_temp_mut_or(list_id(), None);
        last.replace(latest)
    });
    if before != Some(latest) {
        ui.scroll_to_rect(rect, Some(Align::Center));
    }
}

/// The line between what is in effect and what has been undone.
fn here(ui: &mut Ui) {
    ui.horizontal(|ui| {
        ui.label(RichText::new("You are here").color(HERE).size(DETAIL_SIZE));
        let (_, rest) = ui.allocate_space(Vec2::new(ui.available_width(), 1.0));
        ui.painter()
            .hline(rest.x_range(), rest.center().y, Stroke::new(1.0, HERE));
    });
}

/// One edit, with its switch unless it has been undone. Out of sight, only its place is kept, so
/// that a long history costs no more to show than a short one.
fn edit(ui: &mut Ui, row: &Row, unit: LengthUnit) -> (Response, Option<Response>) {
    let height_id = Id::unique(("history row", row.step));
    if let Some(height) = ui.data(|data| data.get_temp(height_id)) {
        let size = Vec2::new(WIDTH, height);
        if !ui.is_rect_visible(Rect::from_min_size(ui.cursor().min, size)) {
            return (ui.allocate_response(size, Sense::hover()), None);
        }
    }
    let (shown, switch) = edit_in_sight(ui, row, unit);
    ui.data_mut(|data| data.insert_temp(height_id, shown.rect.height()));
    (shown, switch)
}

fn edit_in_sight(ui: &mut Ui, row: &Row, unit: LengthUnit) -> (Response, Option<Response>) {
    let behind = ui.painter().add(egui::Shape::Noop);
    let whole = UiBuilder::new().sense(Sense::hover());
    let shown = ui.scope_builder(whole, |ui| {
        let frame = Frame::new().inner_margin(ROW_PADDING);
        let shown = frame.show(ui, |ui| {
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = SWITCH_GAP;
                let switch = switch(ui, row);
                ui.vertical(|ui| words(ui, row, unit));
                ui.add_space(ui.available_width());
                switch
            })
            .inner
        });
        shown.inner
    });
    if shown.response.contains_pointer() {
        let fill = egui::Shape::rect_filled(shown.response.rect, 4.0, ROW_FILL);
        ui.painter().set(behind, fill);
    }
    (shown.response, shown.inner)
}

fn words(ui: &mut Ui, row: &Row, unit: LengthUnit) {
    let [what, how] = describe(row, unit);
    let [bright, faint] = colors(&row.state);
    let mut line = |words: &str, size: f32, color: Color32, is_struck: bool| {
        let mut words = RichText::new(words).size(size).color(color);
        if is_struck {
            words = words.strikethrough();
        }
        ui.add(Label::new(words).selectable(false).wrap());
    };
    let is_off = row.state == RowState::Off;
    line(&what, TITLE_SIZE, bright, is_off);
    if !how.is_empty() {
        line(&capitalised(&how), DETAIL_SIZE, faint, is_off);
    }
    match &row.state {
        RowState::Failed(reason) => line(reason, DETAIL_SIZE, to_color(OVERHANG_COLOR), false),
        RowState::Resting => {
            line(
                "Waiting for its object to come back.",
                DETAIL_SIZE,
                HERE,
                false,
            );
        }
        RowState::InEffect | RowState::Off | RowState::Undone => {}
    }
}

/// What to write an edit in, and what goes under it.
fn colors(state: &RowState) -> [Color32; 2] {
    match state {
        RowState::InEffect | RowState::Resting => [PLAIN, FAINT],
        RowState::Off | RowState::Undone => [FADED, FADED],
        RowState::Failed(_) => [to_color(OVERHANG_COLOR), FAINT],
    }
}

fn switch(ui: &mut Ui, row: &Row) -> Option<Response> {
    let (_, rect) = ui.allocate_space(SWITCH_SIZE);
    if row.state == RowState::Undone {
        return None;
    }
    let is_on = row.state != RowState::Off;
    let response = ui.interact(rect, switch_id(row.step), Sense::click());
    let edge = if response.hovered() || response.has_focus() {
        Color32::WHITE
    } else {
        FAINT
    };
    let (fill, knob) = if is_on {
        (ON_FILL, rect.right() - rect.height() / 2.0)
    } else {
        (Color32::TRANSPARENT, rect.left() + rect.height() / 2.0)
    };
    let round = rect.height() / 2.0;
    let stroke = Stroke::new(1.0, edge);
    let painter = ui.painter();
    painter.rect(rect, round, fill, stroke, StrokeKind::Inside);
    painter.circle_filled(egui::pos2(knob, rect.center().y), round - 4.0, edge);
    response.widget_info(|| WidgetInfo::selected(Role::Switch, true, is_on, "In effect"));
    Some(response)
}

/// What Undo or Redo would do, in words.
pub fn describe_turn(past: &Past, turn: Turn, is_undo: bool, unit: LengthUnit) -> String {
    let (Turn::Edit(step) | Turn::Switch { step, .. }) = turn;
    let does = match turn {
        Turn::Edit(_) if is_undo => "Takes back",
        Turn::Edit(_) => "Does again",
        Turn::Switch { on, .. } if on == is_undo => "Switches off",
        Turn::Switch { .. } => "Switches back on",
    };
    let row = past.rows.iter().find(|row| row.step == step);
    let [what, how] = row.map(|row| describe(row, unit)).unwrap_or_default();
    if how.is_empty() {
        format!("{does}: {what}.")
    } else {
        format!("{does}: {what}, {how}.")
    }
}

/// What an edit did, and by how much.
fn describe(row: &Row, unit: LengthUnit) -> [String; 2] {
    let name = &row.name;
    let sides = |size: DVec3| {
        let mut sides = size.to_array();
        sides.sort_by(|a, b| b.total_cmp(a));
        let [length, width, depth] = sides.map(|side| unit.figure(side));
        format!("{length} × {width} × {depth} {}", unit.symbol())
    };
    let nothing = String::new;
    match &row.command {
        KernelCommand::CreateBox { size, .. } => [format!("Add {name}"), sides(*size)],
        KernelCommand::CreateCylinder { height, radius, .. } => {
            let across = unit.figure(2.0 * radius);
            let length = unit.describe(height.length());
            [format!("Add {name}"), format!("Ø {across} × {length}")]
        }
        KernelCommand::CreatePrism { .. } => [format!("Add {name}"), nothing()],
        KernelCommand::ResizeBody {
            size,
            called,
            length,
            ..
        } => {
            let length = unit.describe(*length);
            [
                format!("Resize {name}"),
                format!("{} {length}", size.name(*called)),
            ]
        }
        KernelCommand::ScaleBody { factor, .. } => {
            [format!("Scale {name}"), format!("{}%", percentage(*factor))]
        }
        KernelCommand::RotateBody { rotation, .. } => {
            let by = degrees(rotation.degrees);
            [
                format!("Rotate {name}"),
                format!("{} {by}°", rotation.axis.name()),
            ]
        }
        KernelCommand::MitreEnd { mitre, .. } if mitre.degrees == 0.0 => {
            [format!("Square end of {name}"), nothing()]
        }
        KernelCommand::MitreEnd { mitre, .. } => {
            let cut = degrees(mitre.degrees);
            [format!("Mitre end of {name}"), format!("{cut}°")]
        }
        KernelCommand::SlopeBody { slope, .. } => {
            let angle = degrees(slope.degrees);
            [format!("Resize {name}"), format!("Angle {angle}°")]
        }
        KernelCommand::SetMaterial { coat, .. } => {
            let material = coat.material.name().to_lowercase();
            let grain = format!("Grain along {}", coat.called.name());
            let has_grain = coat.material.has_grain();
            let grain = if has_grain { grain } else { nothing() };
            [format!("Make {name} {material}"), grain]
        }
        KernelCommand::DuplicateBody { .. } => [
            format!("Duplicate {}", listed(&row.others)),
            format!("makes {name}"),
        ],
        KernelCommand::RepeatBody { copies, by, .. } => [
            format!("Repeat {name}"),
            makes_more(copies.len(), *by, unit),
        ],
        KernelCommand::MirrorBody { copy, mirror, .. } => {
            let along = format!("along {}", mirror.axis.name());
            let makes = copy.map(|_| format!("makes {}, {along}", listed(&row.others)));
            [format!("Mirror {name}"), makes.unwrap_or(along)]
        }
        KernelCommand::MoveBody { by, .. } => [format!("Move {name}"), distances(*by, unit)],
        KernelCommand::SnapToFloor { .. } => [format!("Snap {name} to floor"), nothing()],
        KernelCommand::FilletEdges { radius, .. } => {
            let radius = unit.describe(*radius);
            [format!("Round edges of {name}"), format!("radius {radius}")]
        }
        KernelCommand::BlendEdges { blending, .. } => {
            let what = blending.blend.name();
            let edges = edges(blending.edges.len());
            let size = unit.describe(blending.size);
            [format!("{what} {edges} of {name}"), size]
        }
        KernelCommand::ReblendEdges {
            which, blend, size, ..
        } => {
            let edges = edges(which.count());
            let what = blend.name().to_lowercase();
            let size = unit.describe(*size);
            [
                format!("Change {edges} of {name}"),
                format!("{what}, {size}"),
            ]
        }
        KernelCommand::SharpenEdges { which, .. } => {
            let edges = edges(which.count());
            [format!("Make {edges} of {name} sharp"), nothing()]
        }
        KernelCommand::HollowBody { hollowing, .. } => {
            let walls = format!("walls {}", unit.describe(hollowing.walls));
            let is_even = hollowing.bottom == hollowing.walls;
            let base = unit.describe(hollowing.bottom);
            let base = (!is_even).then(|| format!(", base {base}"));
            [
                format!("Hollow out {name}"),
                walls + &base.unwrap_or_default(),
            ]
        }
        KernelCommand::BooleanOp { operation, .. } => {
            let what = match operation {
                Boolean::Union => format!("Merge into {name}"),
                Boolean::Subtract => format!("Cut into {name}"),
                Boolean::Intersect => format!("Keep the overlap of {name}"),
            };
            [what, format!("with {}", listed(&row.others))]
        }
        KernelCommand::CutWith(
            cut @ CutOut {
                drawn: Some(drawing),
                ..
            },
        ) => {
            let across = match &drawing.figure {
                Figure::Rectangle([one, other]) | Figure::Slot([one, other]) => {
                    let sides = [one.max(*other), one.min(*other)].map(|side| unit.figure(side));
                    format!("{} {}", sides.join(" × "), unit.symbol())
                }
                Figure::Circle { radius } => format!("Ø {}", unit.describe(2.0 * radius)),
                Figure::Polygon(polygon) => described(*polygon, unit),
                Figure::Outline(outline) => format!("{} sides", outline.plain().count()),
            };
            let depth = match drawing.pull {
                Pull::By(out) if out > 0.0 => format!("{} out", unit.describe(out)),
                Pull::By(by) => format!("{} deep", unit.describe(by.abs())),
                Pull::Through => "right through".to_owned(),
            };
            let on = listed(&row.others);
            let what = if cut.adds_body() {
                format!("Add {name} on {on}")
            } else if cut.is_raised() {
                format!("Raise {name} on {on}")
            } else {
                format!("Cut {name} into {on}")
            };
            [what, format!("{across}, {depth}")]
        }
        KernelCommand::CutWith(cut) => {
            let room = match cut.clearance {
                None => String::new(),
                Some(0.0) => ", which stays".to_owned(),
                Some(room) => format!(", which stays with {} clearance", unit.describe(room)),
            };
            let what = format!("Cut {}", listed(&row.others));
            [what, format!("with {name}{room}")]
        }
        KernelCommand::ChangeHole(change) => {
            let of = listed(&row.others);
            let what = if row.is_raised && of.is_empty() {
                // A piece of its own is not on anything.
                format!("shape of {name}")
            } else if row.is_raised {
                format!("shape on {of}")
            } else {
                format!("hole in {of}")
            };
            match &change.edit {
                HoleEdit::Remove(_) if row.is_raised => {
                    [format!("Remove shape from {of}"), name.to_owned()]
                }
                HoleEdit::Remove(_) => [format!("Remove {what}"), format!("cut by {name}")],
                HoleEdit::Repeat(HoleRow { more, by, .. }) => {
                    [format!("Repeat {what}"), makes_more(*more, *by, unit)]
                }
                HoleEdit::Reshape(reshape) => {
                    let moved = distances(reshape.by, unit);
                    let sizes = reshape.sizes.iter();
                    let sizes = sizes.map(|(size, length)| match size {
                        changes::Size::Diameter(_) => format!("Ø {}", unit.describe(*length)),
                        changes::Size::Along(axis, _)
                        | changes::Size::Stretched(axis, _)
                        | changes::Size::Across(axis) => {
                            // Of what made the hole, which reaches as deep as that is long.
                            format!("{name} {} along {}", unit.describe(*length), axis.name())
                        }
                    });
                    let room = reshape
                        .clearance
                        .map(|room| format!("{} clearance", unit.describe(room)));
                    let moved = (!moved.is_empty()).then_some(moved);
                    let polygon = reshape.polygon.map(|polygon| described(polygon, unit));
                    let all = moved.into_iter().chain(polygon).chain(sizes).chain(room);
                    let all: Vec<_> = all.collect();
                    [format!("Change {what}"), all.join(", ")]
                }
            }
        }
        KernelCommand::DeleteBody { .. } => [format!("Delete {name}"), nothing()],
        KernelCommand::RenameBody { name: new, .. } => {
            let to = if new.is_empty() {
                format!("back to {}", listed(&row.others))
            } else {
                format!("to {new}")
            };
            [format!("Rename {name}"), to]
        }
        KernelCommand::NewProject
        | KernelCommand::StartWith(_)
        | KernelCommand::OpenProject { .. }
        | KernelCommand::OpenExample { .. }
        | KernelCommand::SaveProject { .. }
        | KernelCommand::Spare(_)
        | KernelCommand::Undo
        | KernelCommand::Redo
        | KernelCommand::SwitchStep { .. }
        | KernelCommand::ChangePart { .. }
        | KernelCommand::Try(_)
        | KernelCommand::CheckFit { .. }
        | KernelCommand::CheckCut(_)
        | KernelCommand::FindBoards { .. }
        | KernelCommand::FindHole(_)
        | KernelCommand::CheckHollow { .. }
        | KernelCommand::ExportStep { .. }
        | KernelCommand::ExportStl { .. } => [row.command.name().to_owned(), nothing()],
    }
}

/// What sets a polygon apart from others.
fn described(polygon: Polygon, unit: LengthUnit) -> String {
    let across = unit.describe(polygon.across);
    let to = if polygon.is_odd() { "point" } else { "flat" };
    format!("{} sides, {across} flat to {to}", polygon.sides)
}

fn edges(count: usize) -> String {
    match count {
        1 => "edge".to_owned(),
        count => format!("{count} edges"),
    }
}

/// How far a move went each way, leaving out what is too little to show.
fn makes_more(more: impl Display, by: DVec3, unit: LengthUnit) -> String {
    format!("makes {more} more, each {} further", distances(by, unit))
}

fn distances(by: DVec3, unit: LengthUnit) -> String {
    let moved = Axis::ALL.into_iter().filter_map(|axis| {
        let by = by[axis as usize];
        let name = match axis {
            Axis::X | Axis::Y => axis.name(),
            Axis::Z => "height",
        };
        (unit.figure(by) != "0").then(|| format!("{name} {}", unit.describe_change(by)))
    });
    moved.collect::<Vec<_>>().join(", ")
}

pub(super) fn capitalised(words: &str) -> String {
    let mut letters = words.chars();
    let first = letters.next().into_iter().flat_map(char::to_uppercase);
    first.chain(letters.clone()).collect()
}

#[cfg(test)]
mod tests {
    use egui::{Key, Pos2, Shape, pos2, vec2};
    use glam::{DVec2, DVec3, Vec3};

    use super::*;
    use crate::kernel::protocol::{HoleChange, Reshape};
    use crate::ui::test_support::Screen;
    use crate::viewport::blends::{Blend, BlendRef};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::drawing::Drawing;
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::hollowing::Hollowing;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::timber::Mitre;
    use crate::viewport::traced::Traced;
    use crate::viewport::wedge::Slope;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const ROOM: Rect = Rect::from_min_max(pos2(12.0, 12.0), pos2(400.0, 500.0));

    fn row(step: u32, command: KernelCommand, state: RowState) -> Row {
        Row {
            step: StepId(step),
            command,
            name: "box 1".into(),
            others: Vec::new(),
            is_raised: false,
            state,
        }
    }

    fn slide(by: DVec3) -> KernelCommand {
        KernelCommand::MoveBody {
            body: BodyId(6),
            by,
        }
    }

    #[test]
    fn a_turn_says_about_which_axis_and_how_far() {
        for (axis, degrees, expected) in [(Axis::Z, 30.0, "Z 30°"), (Axis::X, -22.5, "X -22.5°")]
        {
            let rotation = Rotation::new(axis, degrees, None).expect("a turn");
            let body = BodyId(6);
            let command = KernelCommand::RotateBody { body, rotation };
            let row = row(0, command, RowState::InEffect);
            assert_eq!(describe(&row, UNIT), ["Rotate box 1", expected]);
        }
    }

    #[test]
    fn a_new_name_says_what_it_was_and_is_now() {
        for (new, expected) in [("top Shelf", "to top Shelf"), ("", "back to box 1")] {
            let command = KernelCommand::RenameBody {
                body: BodyId(6),
                name: new.into(),
            };
            let row = Row {
                name: "Rack".into(),
                others: vec!["box 1".into()],
                ..row(0, command, RowState::InEffect)
            };
            assert_eq!(describe(&row, UNIT), ["Rename Rack", expected]);
        }
    }

    #[test]
    fn a_material_says_which_way_the_grain_goes_if_it_has_any() {
        for (material, expected) in [
            (Material::Oak, ["Make box 1 oak", "Grain along Z"]),
            (Material::Steel, ["Make box 1 steel", ""]),
            (Material::WhitePlastic, ["Make box 1 white plastic", ""]),
            (Material::Plain, ["Make box 1 plain", ""]),
        ] {
            let coat = Coat {
                material,
                along: Axis::X,
                called: Axis::Z,
            };
            let body = BodyId(6);
            let command = KernelCommand::SetMaterial { body, coat };
            let row = row(0, command, RowState::InEffect);
            assert_eq!(describe(&row, UNIT), expected);
        }
    }

    #[test]
    fn edges_say_what_has_become_of_them() {
        let edge = r#"{"between":[0,7],"nth":1}"#;
        let body = BodyId(6);
        let told = |count: usize| {
            let edges = vec![edge; count].join(",");
            let blending = format!(r#"{{"edges":[{edges}],"blend":"Round","size":5.0}}"#);
            let which = format!(r#"{{"edges":[{edges}],"nth":0}}"#);
            let which: BlendRef = serde_json::from_str(&which).expect("a name");
            let commands = [
                KernelCommand::BlendEdges {
                    body,
                    blending: serde_json::from_str(&blending).expect("edges"),
                },
                KernelCommand::ReblendEdges {
                    body,
                    which: which.clone(),
                    blend: Blend::Bevel,
                    size: 8.0,
                },
                KernelCommand::SharpenEdges { body, which },
            ];
            commands.map(|command| describe(&row(0, command, RowState::InEffect), UNIT))
        };
        let one = [
            ["Round edge of box 1", "5 mm"],
            ["Change edge of box 1", "bevel, 8 mm"],
            ["Make edge of box 1 sharp", ""],
        ];
        assert_eq!(told(1), one);
        let several = told(3).map(|[what, _]| what);
        let expected = [
            "Round 3 edges of box 1",
            "Change 3 edges of box 1",
            "Make 3 edges of box 1 sharp",
        ];
        assert_eq!(several, expected);
    }

    #[test]
    fn hollowing_out_says_how_thick_it_leaves_things() {
        let detail = |walls, bottom| {
            let hollowing = Hollowing {
                open: vec![5],
                walls,
                bottom,
            };
            let body = BodyId(6);
            let command = KernelCommand::HollowBody { body, hollowing };
            describe(&row(0, command, RowState::InEffect), UNIT)
        };
        assert_eq!(detail(12.0, 12.0), ["Hollow out box 1", "walls 12 mm"]);
        assert_eq!(detail(12.0, 6.5)[1], "walls 12 mm, base 6.5 mm");
    }

    #[test]
    fn a_mitre_says_what_the_saw_is_set_to() {
        for (degrees, expected) in [
            (22.5, ["Mitre end of box 1", "22.5°"]),
            (0.0, ["Square end of box 1", ""]),
        ] {
            let mitre = Mitre {
                along: Axis::X,
                end: End::Max,
                short: (Axis::Y, End::Min),
                degrees,
            };
            let body = BodyId(6);
            let command = KernelCommand::MitreEnd { body, mitre };
            let row = row(0, command, RowState::InEffect);
            assert_eq!(describe(&row, UNIT), expected);
        }
    }

    #[test]
    fn a_new_angle_says_what_it_is() {
        let slope = Slope {
            along: Axis::Y,
            side: (Axis::Z, End::Max),
            degrees: 22.5,
        };
        let body = BodyId(6);
        let command = KernelCommand::SlopeBody { body, slope };
        let row = row(0, command, RowState::InEffect);
        assert_eq!(describe(&row, UNIT), ["Resize box 1", "Angle 22.5°"]);
    }

    fn block() -> KernelCommand {
        KernelCommand::CreateBox {
            body: BodyId(6),
            min: DVec3::ZERO,
            size: DVec3::new(25.0, 30.5, 20.0),
            color: Vec3::ONE,
        }
    }

    /// An edit in every state there is.
    fn past() -> Past {
        let failed = RowState::Failed("The radius is too large for these edges.".into());
        let body = BodyId(6);
        let rows = vec![
            row(0, block(), RowState::InEffect),
            row(1, slide(DVec3::X * 40.0), RowState::Off),
            row(2, slide(DVec3::Z * -12.0), failed),
            row(3, KernelCommand::SnapToFloor { body }, RowState::Resting),
            row(4, KernelCommand::DeleteBody { body }, RowState::Undone),
        ];
        Past {
            rows,
            undo: Some(Turn::Edit(StepId(3))),
            redo: Some(Turn::Edit(StepId(4))),
            ..Past::default()
        }
    }

    struct Rig {
        screen: Screen,
        past: Past,
        room: Rect,
        last: Shown,
        asked: Vec<KernelCommand>,
    }

    impl Rig {
        fn new(past: Past) -> Self {
            Self::in_room(past, ROOM)
        }

        fn in_room(past: Past, room: Rect) -> Self {
            let mut rig = Self {
                screen: Screen::new(vec2(800.0, 600.0)),
                past,
                room,
                last: Shown {
                    area: Rect::NOTHING,
                    pointed_at: None,
                    asked: None,
                },
                asked: Vec::new(),
            };
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                self.last = show(ctx, &self.past, UNIT, self.room);
                self.asked.extend(self.last.asked.clone());
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }

        fn flip(&mut self, step: u32) {
            let at = self.screen.widget(switch_id(StepId(step))).center();
            self.with(|screen, ui| screen.click_at(at, ui));
        }

        fn hover(&mut self, at: Pos2) {
            self.with(|screen, ui| screen.hover(at, ui));
        }

        fn area(&self) -> Rect {
            self.screen.area(list_id())
        }
    }

    #[test]
    fn an_edit_is_told_in_plain_words_and_the_unit_in_use() {
        let told = |command: KernelCommand, unit| {
            let [what, how] = describe(&row(0, command, RowState::InEffect), unit);
            format!("{what} | {how}")
        };
        let millimetre = |command| told(command, UNIT);
        assert_eq!(millimetre(block()), "Add box 1 | 30.5 × 25 × 20 mm");
        assert_eq!(
            told(block(), LengthUnit::Centimetre),
            "Add box 1 | 3.05 × 2.5 × 2 cm"
        );
        let round = KernelCommand::CreateCylinder {
            body: BodyId(6),
            base: DVec3::ZERO,
            height: DVec3::Y * -60.0,
            radius: 12.0,
            color: Vec3::ONE,
        };
        assert_eq!(millimetre(round), "Add box 1 | Ø 24 × 60 mm");
        assert_eq!(millimetre(slide(DVec3::X * 40.0)), "Move box 1 | X +40 mm");
        // What is too little to show is left out.
        let both = slide(DVec3::new(1e-9, -3.0, 12.5));
        assert_eq!(millimetre(both), "Move box 1 | Y -3 mm, height +12.5 mm");
        let mut copy = row(
            0,
            KernelCommand::DuplicateBody {
                body: BodyId(7),
                of: BodyId(6),
                by: DVec3::X * 40.0,
            },
            RowState::InEffect,
        );
        (copy.name, copy.others) = ("box 2".to_owned(), vec!["box 1".to_owned()]);
        let copy = describe(&copy, UNIT).join(" | ");
        assert_eq!(copy, "Duplicate box 1 | makes box 2");
        let repeated = KernelCommand::RepeatBody {
            body: BodyId(6),
            copies: vec![BodyId(7), BodyId(8)],
            by: DVec3::X * -80.0,
        };
        assert_eq!(
            millimetre(repeated),
            "Repeat box 1 | makes 2 more, each X -80 mm further"
        );
        let mirrored = |copy: Option<BodyId>| {
            let command = KernelCommand::MirrorBody {
                body: BodyId(6),
                copy,
                mirror: Mirror {
                    axis: Axis::X,
                    by: 180.0,
                },
            };
            let mut row = row(0, command, RowState::InEffect);
            row.others = copy.map(|_| "box 2".to_owned()).into_iter().collect();
            describe(&row, UNIT).join(" | ")
        };
        let image = mirrored(Some(BodyId(7)));
        assert_eq!(image, "Mirror box 1 | makes box 2, along X");
        assert_eq!(mirrored(None), "Mirror box 1 | along X");
        let combined = |operation, tools: &[&str]| {
            let command = KernelCommand::BooleanOp {
                body: BodyId(6),
                tools: Vec::new(),
                operation,
            };
            let mut row = row(0, command, RowState::InEffect);
            row.others = tools.iter().copied().map(str::to_owned).collect();
            describe(&row, UNIT).join(" | ")
        };
        let more = HoleEdit::Repeat(HoleRow {
            more: 4,
            by: DVec3::Z * 32.0,
            only: None,
        });
        let repeated = KernelCommand::ChangeHole(HoleChange::new(StepId(0), BodyId(6), more));
        let mut repeated = row(0, repeated, RowState::InEffect);
        repeated.others = vec!["box 2".into()];
        assert_eq!(
            describe(&repeated, UNIT),
            [
                "Repeat hole in box 2",
                "makes 4 more, each height +32 mm further"
            ]
        );
        let raised = |edit| {
            let command = KernelCommand::ChangeHole(HoleChange::new(StepId(0), BodyId(6), edit));
            let mut row = row(0, command, RowState::InEffect);
            (row.others, row.is_raised) = (vec!["Rail".into()], true);
            describe(&row, UNIT)[0].clone()
        };
        let edits = [
            HoleEdit::Repeat(HoleRow {
                more: 4,
                by: DVec3::Z,
                only: None,
            }),
            HoleEdit::Remove(Vec::new()),
            HoleEdit::Reshape(Reshape::default()),
        ];
        assert_eq!(
            edits.map(raised),
            [
                "Repeat shape on Rail",
                "Remove shape from Rail",
                "Change shape on Rail"
            ]
        );
        let corners = HoleEdit::Reshape(Reshape::default());
        let corners = KernelCommand::ChangeHole(HoleChange::new(StepId(0), BodyId(6), corners));
        let mut piece = row(0, corners, RowState::InEffect);
        (piece.name, piece.is_raised) = ("shape 1".into(), true);
        assert_eq!(describe(&piece, UNIT)[0], "Change shape of shape 1");
        let merged = |tools: &[&str]| combined(Boolean::Union, tools);
        assert_eq!(merged(&["box 2"]), "Merge into box 1 | with box 2");
        let three = ["box 2", "cylinder 1", "box 3"];
        let three = merged(&three);
        assert_eq!(three, "Merge into box 1 | with box 2, cylinder 1 and box 3");
        let cut = combined(Boolean::Subtract, &["cylinder 1"]);
        assert_eq!(cut, "Cut into box 1 | with cylinder 1");
        let cut = |clearance| {
            let cut = CutOut {
                cutter: BodyId(6),
                from: Vec::new(),
                clearance,
                drawn: None,
                is_separate: false,
                reshaped: Vec::new(),
                rows: Vec::new(),
            };
            let mut row = row(0, KernelCommand::CutWith(cut), RowState::InEffect);
            row.others = vec!["box 2".into(), "box 3".into()];
            describe(&row, UNIT).join(" | ")
        };
        let used_up = "Cut box 2 and box 3 | with box 1";
        assert_eq!(cut(None), used_up);
        assert_eq!(cut(Some(0.0)), format!("{used_up}, which stays"));
        let room = format!("{used_up}, which stays with 0.2 mm clearance");
        assert_eq!(cut(Some(0.2)), room);
        let drawn_as = |is_separate, figure, pull| {
            let cut = CutOut {
                cutter: BodyId(6),
                from: Vec::new(),
                clearance: None,
                drawn: Some(
                    Drawing {
                        ways: DVec3::AXES,
                        middle: DVec3::ZERO,
                        figure,
                        pull,
                    }
                    .into(),
                ),
                is_separate,
                reshaped: Vec::new(),
                rows: Vec::new(),
            };
            let mut row = row(0, KernelCommand::CutWith(cut), RowState::InEffect);
            row.others = vec!["box 2".into()];
            describe(&row, UNIT).join(" | ")
        };
        let drawn = |figure, pull| drawn_as(false, figure, pull);
        let tenon = drawn(Figure::Rectangle([60.0, 10.0]), Pull::By(30.0));
        assert_eq!(tenon, "Raise box 1 on box 2 | 60 × 10 mm, 30 mm out");
        let tab = drawn_as(true, Figure::Circle { radius: 5.0 }, Pull::By(30.0));
        assert_eq!(tab, "Add box 1 on box 2 | Ø 10 mm, 30 mm out");
        let pocket = drawn(Figure::Rectangle([20.0, 40.0]), Pull::By(-12.0));
        assert_eq!(pocket, "Cut box 1 into box 2 | 40 × 20 mm, 12 mm deep");
        let bore = drawn(Figure::Circle { radius: 10.0 }, Pull::Through);
        assert_eq!(bore, "Cut box 1 into box 2 | Ø 20 mm, right through");
        let polygon = |sides, across| Polygon {
            sides,
            across,
            has_point_down: false,
        };
        let nut = drawn(Figure::Polygon(polygon(6, 40.0)), Pull::By(-12.0));
        let told = "6 sides, 40 mm flat to flat, 12 mm deep";
        assert_eq!(nut, format!("Cut box 1 into box 2 | {told}"));
        // The one in the middle of a side is not a corner.
        let corners = [
            [0.0, 0.0],
            [20.0, 0.0],
            [40.0, 0.0],
            [40.0, 30.0],
            [0.0, 60.0],
        ];
        let outline = || Figure::Outline(Traced::new(corners.map(DVec2::from)));
        let notch = drawn(outline(), Pull::By(-10.0));
        assert_eq!(notch, "Cut box 1 into box 2 | 4 sides, 10 mm deep");
        let shelf = drawn_as(true, outline(), Pull::By(18.0));
        assert_eq!(shelf, "Add box 1 on box 2 | 4 sides, 18 mm out");
        let sides = HoleEdit::Reshape(Reshape {
            polygon: Some(polygon(5, 30.0)),
            ..Reshape::default()
        });
        let sides = KernelCommand::ChangeHole(HoleChange::new(StepId(0), BodyId(6), sides));
        let sides = describe(&row(0, sides, RowState::InEffect), UNIT);
        assert_eq!(sides[1], "5 sides, 30 mm flat to point");
        let body = BodyId(6);
        let width = Size::Along(Axis::X, End::Max);
        for (size, called, expected) in [
            (width, Axis::X, "Resize box 1 | Width 45 mm"),
            // Turned to stand on its end.
            (width, Axis::Z, "Resize box 1 | Height 45 mm"),
            (
                Size::Diameter(Axis::Z),
                Axis::X,
                "Resize box 1 | Diameter 45 mm",
            ),
        ] {
            let resize = KernelCommand::ResizeBody {
                body,
                size,
                called,
                length: 45.0,
                keeps_raised: true,
            };
            assert_eq!(millimetre(resize), expected);
        }
        let factor = 1.255;
        let scale = KernelCommand::ScaleBody { body, factor };
        assert_eq!(millimetre(scale), "Scale box 1 | 125.5%");
        let snap = KernelCommand::SnapToFloor { body };
        assert_eq!(millimetre(snap), "Snap box 1 to floor | ");
        assert_eq!(
            millimetre(KernelCommand::DeleteBody { body }),
            "Delete box 1 | "
        );
    }

    #[test]
    fn undo_and_redo_say_what_they_would_do() {
        let past = past();
        let step = StepId(1);
        let say = |turn, is_undo| describe_turn(&past, turn, is_undo, UNIT);
        assert_eq!(
            say(Turn::Edit(step), true),
            "Takes back: Move box 1, X +40 mm."
        );
        assert_eq!(
            say(Turn::Edit(StepId(4)), false),
            "Does again: Delete box 1."
        );
        for (on, is_undo) in [(false, true), (true, false)] {
            let said = say(Turn::Switch { step, on }, is_undo);
            assert_eq!(said, "Switches back on: Move box 1, X +40 mm.");
        }
        for (on, is_undo) in [(true, true), (false, false)] {
            let said = say(Turn::Switch { step, on }, is_undo);
            assert_eq!(said, "Switches off: Move box 1, X +40 mm.");
        }
    }

    #[test]
    fn every_edit_is_listed_oldest_first_with_the_undone_ones_below_a_line() {
        let rig = Rig::new(past());
        let height = |words: &str| rig.screen.find(words, 0).y;
        let order = [
            "History",
            "Add box 1",
            "X +40 mm",
            "Height -12 mm",
            "Snap box 1 to floor",
            "You are here",
            "Delete box 1",
        ];
        assert!(order.map(height).is_sorted(), "{:?}", order.map(height));
        let mut all_done = past();
        all_done.rows.truncate(2);
        assert!(!Rig::new(all_done).screen.shows("You are here"));
    }

    #[test]
    fn an_edit_that_is_not_in_effect_says_why() {
        let rig = Rig::new(past());
        assert!(rig.screen.shows("The radius is too large for these edges."));
        assert!(rig.screen.shows("Waiting for its object to come back."));
    }

    #[test]
    fn an_edit_that_is_not_possible_stands_out_in_red() {
        let [title, _] = colors(&RowState::Failed("Too far.".into()));
        assert!(
            title.r() > 200 && title.g() < 120 && title.b() < 120,
            "{title:?}"
        );
        assert_ne!(title, colors(&RowState::InEffect)[0]);
    }

    #[test]
    fn an_empty_history_says_what_it_is_for() {
        let rig = Rig::new(Past::default());
        assert!(rig.screen.shows("History"));
        assert!(
            rig.screen
                .shows("Each change you make will be listed here.")
        );
    }

    #[test]
    fn a_switch_asks_once_for_that_edit_only() {
        for (step, on) in [(0, false), (1, true), (2, false), (3, false)] {
            let mut rig = Rig::new(past());
            rig.flip(step);
            let step = StepId(step);
            assert_eq!(rig.asked, [KernelCommand::SwitchStep { step, on }]);
        }
    }

    #[test]
    fn what_is_undone_cannot_be_switched() {
        let mut rig = Rig::new(past());
        let words = rig.screen.find("Delete box 1", 0);
        let switches = rig.screen.widget(switch_id(StepId(0)));
        let beside = pos2(switches.center().x, words.y);
        rig.with(|screen, ui| screen.click_at(beside, ui));
        assert_eq!(rig.asked, []);
    }

    #[test]
    fn a_switch_looks_different_when_it_is_off() {
        let rig = Rig::new(past());
        let look = |step: u32| -> Vec<Shape> {
            let own = rig.screen.widget(switch_id(StepId(step)));
            let shapes = rig.screen.shapes.iter();
            let within = |shape: &&Shape| own.contains_rect(shape.visual_bounding_rect());
            let to_corner = |mut shape: Shape| {
                shape.translate(-own.min.to_vec2());
                shape
            };
            shapes.filter(within).cloned().map(to_corner).collect()
        };
        assert!(!look(0).is_empty());
        assert_ne!(look(0), look(1));
    }

    #[test]
    fn pointing_at_an_edit_tells_which_body_it_is_about() {
        let mut rig = Rig::new(past());
        for words in ["Add box 1", "X +40 mm", "Delete box 1"] {
            rig.hover(rig.screen.find(words, 0));
            assert_eq!(rig.last.pointed_at, Some(BodyId(6)), "{words}");
        }
        rig.hover(rig.screen.find("History", 0));
        assert_eq!(rig.last.pointed_at, None);
        rig.hover(pos2(700.0, 550.0));
        assert_eq!(rig.last.pointed_at, None);
    }

    fn long(count: u32, undone: u32) -> Past {
        let state = |step| {
            if step < count - undone {
                RowState::InEffect
            } else {
                RowState::Undone
            }
        };
        let rows = (0..count).map(|step| {
            let by = DVec3::X * f64::from(step + 1);
            row(step, slide(by), state(step))
        });
        Past {
            rows: rows.collect(),
            ..Past::default()
        }
    }

    #[test]
    fn a_long_list_stays_in_its_room_and_follows_the_latest_edit() {
        let room = Rect::from_min_max(pos2(12.0, 90.0), pos2(400.0, 300.0));
        let mut rig = Rig::in_room(long(60, 0), room);
        let is_in_view = |rig: &Rig, words: &str| {
            let shown = rig.screen.words.iter().find(|(shown, _)| shown == words);
            shown.is_some_and(|(_, at)| rig.area().contains_rect(*at))
        };
        for _ in 0..40 {
            rig.settle();
        }
        assert!(room.contains_rect(rig.area()), "{}", rig.area());
        assert!(is_in_view(&rig, "X +60 mm") && !is_in_view(&rig, "X +1 mm"));
        rig.past = long(60, 55);
        for _ in 0..40 {
            rig.settle();
        }
        assert!(is_in_view(&rig, "X +5 mm") && !is_in_view(&rig, "X +60 mm"));
        // It can still be scrolled to look at the rest.
        let at = rig.area().center();
        let wheel = egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Line,
            delta: vec2(0.0, -200.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        rig.with(|screen, ui| screen.frame(vec![egui::Event::PointerMoved(at), wheel], ui));
        for _ in 0..40 {
            rig.settle();
        }
        assert!(is_in_view(&rig, "X +60 mm"));
    }

    #[test]
    fn the_list_grows_with_each_edit_while_there_is_room() {
        let mut rig = Rig::new(Past::default());
        for count in 1..=8 {
            rig.past = long(count, 0);
            rig.settle();
        }
        assert!(rig.screen.shows("X +1 mm") && rig.screen.shows("X +8 mm"));
        let first = rig.screen.widget(switch_id(StepId(0)));
        assert!(rig.area().contains_rect(first), "{first} in {}", rig.area());
        assert!(rig.area().height() > 8.0 * 36.0, "{}", rig.area());
    }

    #[test]
    fn edits_out_of_sight_take_no_time_but_keep_their_place() {
        let room = Rect::from_min_max(pos2(12.0, 12.0), pos2(400.0, 300.0));
        let mut rig = Rig::in_room(long(60, 0), room);
        for _ in 0..40 {
            rig.settle();
        }
        let is_drawn = |step| {
            let switch = rig.screen.ctx.read_response(switch_id(StepId(step)));
            switch.is_some()
        };
        assert!(is_drawn(59) && !is_drawn(0));
        assert!((0..60).filter(|&step| is_drawn(step)).count() < 12);
    }

    #[test]
    fn the_list_goes_around_whatever_else_is_there() {
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let bar = Rect::from_min_max(pos2(340.0, 750.0), pos2(940.0, 800.0));
        let strip = Rect::from_min_max(pos2(420.0, 660.0), pos2(860.0, 742.0));
        let corner = Rect::from_min_size(pos2(12.0, 12.0), vec2(196.0, 28.0));
        let free = room(screen, corner, [bar, strip]);
        assert_eq!((free.min, free.bottom()), (pos2(12.0, 48.0), 788.0));
        // In a small window both bars reach under it.
        let small = Rect::from_min_size(Pos2::ZERO, vec2(640.0, 400.0));
        let bar = Rect::from_min_max(pos2(20.0, 350.0), pos2(620.0, 400.0));
        let strip = Rect::from_min_max(pos2(100.0, 260.0), pos2(540.0, 342.0));
        assert_eq!(room(small, corner, [bar, bar]).bottom(), 342.0);
        assert_eq!(room(small, corner, [bar, strip]).bottom(), 252.0);
    }

    #[test]
    fn a_short_list_takes_no_more_room_than_it_needs() {
        let rig = Rig::new(long(2, 0));
        assert_eq!(rig.area().min, ROOM.min);
        assert!(rig.area().height() < 170.0, "{}", rig.area());
        assert!(rig.area().width() < 270.0, "{}", rig.area());
    }

    #[test]
    fn a_switch_can_be_reached_and_flipped_from_the_keyboard() {
        let mut rig = Rig::new(long(2, 0));
        rig.with(|screen, ui| screen.press(Key::Tab, ui));
        rig.with(|screen, ui| screen.press(Key::Space, ui));
        let step = StepId(0);
        assert_eq!(rig.asked, [KernelCommand::SwitchStep { step, on: false }]);
    }
}
