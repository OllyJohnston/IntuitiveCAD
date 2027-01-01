//! The menu that opens where a body is right-clicked.

use egui::{
    Button, Id, LayerId, Popup, PopupCloseBehavior, PopupKind, Pos2, RichText, ScrollArea,
    TextWrapMode, Ui,
};

use super::length_box::pad_rows;
use super::listed;
use super::merge_strip;
use glam::DVec3;

use crate::digging::row as drilling;
use crate::kernel::protocol::{Feature, Fit, Unchangeable};
use crate::merger::Verdict;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::blends::Blend;
use crate::viewport::changes::End;
use crate::viewport::floor_contact::Standing;
use crate::viewport::hollowing::Hollowable;
use crate::viewport::landmarks::Landmark;

const WIDTH: f32 = 170.0;
/// Above and below a menu that is as high as the window lets it be.
const MARGIN: f32 = 12.0;
const HOLLOW: &str = "Hollow out";
const CUT: &str = "Cut with this object";
const DRAW: &str = "Draw on this face";
/// What can be done to a hole.
const HOLE_ROWS: [&str; 3] = ["Change hole", "Repeat hole", "Remove hole"];
/// The same for what stands out.
const SHAPE_ROWS: [&str; 3] = ["Change shape", "Repeat shape", "Remove shape"];
/// Why a piece is not repeated or removed as a shape.
const OF_ITS_OWN: &str = "A separate piece";

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Choice {
    SelectWhole,
    /// The face that was right-clicked.
    SelectFace(u32),
    /// Move it with this corner going onto others.
    MoveBy(Landmark),
    /// Turn it with the pivot on this corner.
    RotateAbout(Landmark),
    SnapToFloor,
    ChangeSize,
    Move,
    Rotate,
    /// Hollow it out from the face that was right-clicked, by its number.
    HollowOut(u32),
    /// Take the room that it has out of others.
    Cut,
    /// Draw a shape on the face that was right-clicked, by its number, and push it in.
    Draw(u32),
    /// Move the hole that was right-clicked, or give it another size.
    ChangeHole,
    /// Fill it in again.
    RemoveHole,
    /// Makes more of them.
    RepeatHole,
    /// Slope the end of a timber that was right-clicked.
    Mitre(u32),
    /// Do that to the edge that was right-clicked, by its number, or else to those chosen next.
    BlendEdge(Blend, Option<u32>),
    /// Round all the edges of a face.
    BlendAround(u32),
    /// Give edges that were rounded or bevelled another shape or size, by a face that came of that.
    ChangeBlend(u32),
    /// Make them sharp again.
    SharpenBlend(u32),
    /// Call it something else.
    Rename,
    /// Make an even row of more like it.
    Repeat,
    /// Make its mirror image, with the mirror facing this side of it.
    Mirror(Axis, End),
    /// Make another one like it.
    Duplicate,
    /// Choose what it is made of.
    Material,
    Delete,
    /// Make one body of all those selected.
    Merge,
    ClearSelection,
}

/// What is selected as the menu opens.
#[derive(Clone, Copy, Debug)]
pub enum Target<'a> {
    Part,
    /// All of a body, which stands on the floor like this.
    Whole(Standing),
    /// So many bodies together.
    Several(usize, &'a Verdict),
}

/// What a body could cut out of others.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Overlap<'a> {
    /// The kernel is still working on it.
    Unsure,
    Nothing,
    /// What it could not be worked out for.
    Unknown,
    /// What all of them that it overlaps are called.
    With(&'a [String]),
}

/// Whether it was a hole that was right-clicked, or something that stands out.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hollow<'a> {
    /// The kernel is still looking.
    Unsure,
    NoHole,
    /// One that cannot be changed.
    Fixed(&'a Unchangeable),
    /// One in a body that is called this, and how many there are that belong together with it, itself
    /// among them.
    In(&'a str, usize),
    /// The same for a shape that stands out of a body.
    On(&'a str, usize),
    /// All of an object that was drawn out of another one, with so many copies that change along with it.
    Piece(usize),
}

#[derive(Debug, Default)]
pub struct BodyMenu {
    at: Pos2,
    on: Spot,
}

/// What was right-clicked.
#[derive(Clone, Copy, Debug, Default)]
pub struct Spot {
    /// Where that is.
    pub near: DVec3,
    pub face: Option<u32>,
    /// Whether that is flat, so that it can be drawn on.
    pub is_flat: bool,
    /// Whether that is an end that can be mitred.
    pub is_end: bool,
    pub corner: Option<Landmark>,
    /// The edge, if it can be rounded or bevelled.
    pub edge: Option<u32>,
    /// Whether there is any such edge on the body.
    pub has_edges: bool,
    /// How many there are round the face.
    pub around: usize,
    /// What the face came about by, if that was rounding or bevelling edges, and how many of them.
    pub blended: Option<(Blend, usize)>,
    /// What all that is selected is made of, in a word.
    pub material: &'static str,
    pub side: Side,
    pub hollowable: Hollowable,
}

/// What a mirror could face.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Side {
    /// It was not a side that was right-clicked.
    #[default]
    Unknown,
    /// One that no mirror square to an axis can face, and why not, in a few words.
    Unfit(&'static str),
    /// One that looks straight along an axis, by which end of the body it is.
    Square(Axis, End),
}

impl BodyMenu {
    fn id() -> Id {
        Id::unique("body menu")
    }

    /// Opens the menu at a position in points, or moves it there. `on` is what is under it.
    pub fn open(&mut self, ctx: &egui::Context, at: Pos2, on: Spot) {
        self.at = at;
        self.on = on;
        Popup::open_id(ctx, Self::id());
    }

    /// Where it was opened.
    pub fn near(&self) -> DVec3 {
        self.on.near
    }

    pub fn close(&self, ctx: &egui::Context) {
        if self.is_open(ctx) {
            Popup::close_id(ctx, Self::id());
        }
    }

    pub fn is_open(&self, ctx: &egui::Context) -> bool {
        Popup::is_id_open(ctx, Self::id())
    }

    /// The edge that it is open for, if it can be rounded or bevelled.
    pub fn edge(&self, ctx: &egui::Context) -> Option<u32> {
        self.on.edge.filter(|_| self.is_open(ctx))
    }

    /// Where it was last opened.
    pub fn place(&self) -> Pos2 {
        self.at
    }

    /// Draws the menu if it is open, and returns what was chosen from it.
    pub fn show(
        &self,
        ctx: &egui::Context,
        target: Target<'_>,
        overlap: Overlap<'_>,
        hollow: Hollow<'_>,
        unit: LengthUnit,
    ) -> Option<Choice> {
        let shown = Popup::new(Self::id(), ctx.clone(), self.at, LayerId::background())
            .kind(PopupKind::Menu)
            .open_memory(None)
            .close_behavior(PopupCloseBehavior::CloseOnClick)
            .width(WIDTH)
            .show(|ui| {
                let most = ctx.content_rect().height() - 2.0 * MARGIN;
                let list = ScrollArea::vertical()
                    .max_height(most)
                    .min_scrolled_height(most);
                let rows = |ui: &mut Ui| rows(ui, target, (overlap, hollow), self.on, unit);
                list.show(ui, rows).inner
            });
        shown.and_then(|shown| shown.inner)
    }
}

fn rows(
    ui: &mut Ui,
    target: Target<'_>,
    (overlap, hollow): (Overlap<'_>, Hollow<'_>),
    on: Spot,
    unit: LengthUnit,
) -> Option<Choice> {
    let Spot {
        face,
        is_flat,
        is_end,
        corner,
        edge,
        has_edges,
        around,
        blended,
        material,
        side,
        hollowable,
        near: _,
    } = on;
    pad_rows(ui);
    // Rather a wider menu than a row on two lines.
    ui.style_mut().wrap_mode = Some(TextWrapMode::Extend);
    let mut chosen = None;
    let mut row = |choice: Option<Choice>, name: &str, aside: &str| {
        let row = Button::selectable(false, name).right_text(RichText::new(aside).weak());
        if ui.add_enabled(choice.is_some(), row).clicked() {
            chosen = choice;
            // The menu closes by itself for the mouse, but not for the keyboard.
            ui.close();
        }
    };
    if let Some(corner) = corner.filter(|_| !matches!(target, Target::Several(..))) {
        row(Some(Choice::MoveBy(corner)), "Move by this corner", "");
        let about = Some(Choice::RotateAbout(corner));
        row(about, "Rotate about this corner", "");
    }
    if !matches!(target, Target::Several(..)) {
        let aside = if has_edges { "" } else { "No edges for this" };
        for blend in Blend::ALL {
            let choice = has_edges.then_some(Choice::BlendEdge(blend, edge));
            row(choice, &format!("{} edge", blend.name()), aside);
        }
        let all = face.filter(|_| around > 0).map(Choice::BlendAround);
        let aside = match (face, around) {
            (None, _) => "Not on a face".to_owned(),
            (_, 0) => "No edges for this".to_owned(),
            (_, count) => counted(count),
        };
        row(all, "Round edges of face", &aside);
        let (name, count) = match blended {
            Some((Blend::Round, count)) => ("rounding", counted(count)),
            Some((Blend::Bevel, count)) => ("bevel", counted(count)),
            None => ("rounding", "Not a rounding".into()),
        };
        let made = face.filter(|_| blended.is_some());
        row(
            made.map(Choice::ChangeBlend),
            &format!("Change {name}"),
            &count,
        );
        row(
            made.map(Choice::SharpenBlend),
            &format!("Remove {name}"),
            &count,
        );
    }
    match target {
        Target::Part => row(Some(Choice::SelectWhole), "Select whole object", ""),
        Target::Whole(standing) => {
            if let Some(face) = face {
                row(Some(Choice::SelectFace(face)), "Single face", "");
            }
            if standing == Standing::Touching {
                row(None, "Snap to floor", "On the floor");
            } else {
                row(Some(Choice::SnapToFloor), "Snap to floor", "");
            }
        }
        Target::Several(count, verdict) => {
            let merge = verdict.can_merge().then_some(Choice::Merge);
            let reason = match verdict {
                Verdict::Fits(Fit::Apart(gap)) => merge_strip::describe(Fit::Apart(*gap), unit),
                Verdict::Fits(Fit::Grazing) => "Only a line or point".to_owned(),
                _ => String::new(),
            };
            row(merge, &format!("Merge {count} objects"), &reason);
            row(None, HOLLOW, "One object at a time");
            row(None, CUT, "One object at a time");
            row(None, DRAW, "One object at a time");
            for name in HOLE_ROWS {
                row(None, name, "One object at a time");
            }
            row(Some(Choice::Material), "Material", material);
            row(None, "Rename", "One object at a time");
            row(None, "Repeat", "One object at a time");
            row(None, "Mirror", "One object at a time");
            row(Some(Choice::ClearSelection), "Clear selection", "Esc");
            return chosen;
        }
    }
    row(Some(Choice::Move), "Move", "");
    row(Some(Choice::Rotate), "Rotate", "");
    row(Some(Choice::ChangeSize), "Change size", "");
    let (opened, aside) = match (hollowable, face) {
        (Hollowable::Hollow, _) => (None, "Hollow already"),
        (Hollowable::Worked, _) => (None, "Merged or has holes"),
        (Hollowable::Yes, None) => (None, "Not on a face"),
        (Hollowable::Yes, Some(_)) if blended.is_some() => (None, "Not on an edge"),
        (Hollowable::Yes, Some(_)) if !is_flat => (None, "Round side"),
        (Hollowable::Yes, face) => (face, "Opens this side"),
    };
    row(opened.map(Choice::HollowOut), HOLLOW, aside);
    let (cut, aside) = match overlap {
        Overlap::Unsure => (None, String::new()),
        Overlap::Nothing => (None, "Overlaps nothing".to_owned()),
        Overlap::Unknown => (None, "Not possible".to_owned()),
        Overlap::With(names) => {
            let aside = match names {
                [first, more @ ..] if more.len() > 1 => format!("{first} and {} more", more.len()),
                names => listed(names),
            };
            (Some(Choice::Cut), aside)
        }
    };
    row(cut, CUT, &aside);
    let aside = match face {
        None => "Not on a face",
        Some(_) if !is_flat => "Round side",
        Some(_) => "",
    };
    row(face.filter(|_| is_flat).map(Choice::Draw), DRAW, aside);
    let of = match hollow {
        Hollow::Fixed(fixed) => fixed.of,
        Hollow::On(..) => Feature::Raised,
        Hollow::Piece(_) => Feature::Piece,
        Hollow::Unsure | Hollow::NoHole | Hollow::In(..) => Feature::Hole,
    };
    // How many belong together, as changing or removing one of them does that to the others.
    let (together, aside) = match hollow {
        Hollow::Unsure => (None, String::new()),
        Hollow::NoHole => (None, "Not a hole".to_owned()),
        Hollow::Fixed(fixed) => (None, fixed.reason.clone()),
        Hollow::In(name, 1) => (Some(1), format!("In {name}")),
        Hollow::On(name, 1) => (Some(1), format!("On {name}")),
        Hollow::In(name, together) => (Some(together), format!("All {together} in {name}")),
        Hollow::On(name, together) => (Some(together), format!("All {together} on {name}")),
        Hollow::Piece(0) => (Some(1), String::new()),
        Hollow::Piece(1) => (Some(1), "And its copy".to_owned()),
        Hollow::Piece(copies) => (Some(1), format!("And its {copies} copies")),
    };
    let one = match hollow {
        Hollow::In(name, _) => format!("In {name}"),
        Hollow::On(name, _) => format!("On {name}"),
        _ => aside.clone(),
    };
    let [change, repeat, remove] = match of {
        Feature::Hole => HOLE_ROWS,
        Feature::Raised | Feature::Piece => SHAPE_ROWS,
    };
    row(together.map(|_| Choice::ChangeHole), change, &aside);
    if of == Feature::Piece {
        // There are rows for doing that to any object.
        row(None, repeat, OF_ITS_OWN);
        row(None, remove, OF_ITS_OWN);
    } else if together.is_some_and(|together| together > drilling::MOST) {
        row(None, repeat, "Too many already");
    } else {
        // Of those only the one that is there, unless all are chosen then.
        row(together.map(|_| Choice::RepeatHole), repeat, &one);
    }
    if of != Feature::Piece {
        row(together.map(|_| Choice::RemoveHole), remove, &aside);
    }
    if let Some(face) = face.filter(|_| is_end) {
        row(Some(Choice::Mitre(face)), "Mitre end", "");
    }
    row(Some(Choice::Material), "Material", material);
    row(Some(Choice::Rename), "Rename", "F2");
    row(Some(Choice::Repeat), "Repeat", "");
    let (mirror, aside) = match side {
        Side::Unknown => (None, "Not on a side"),
        Side::Unfit(reason) => (None, reason),
        Side::Square(axis, end) => (Some(Choice::Mirror(axis, end)), ""),
    };
    row(mirror, "Mirror", aside);
    row(Some(Choice::Duplicate), "Duplicate", "Ctrl+D");
    row(Some(Choice::Delete), "Delete object", "Del");
    chosen
}

fn counted(edges: usize) -> String {
    match edges {
        1 => "1 edge".to_owned(),
        count => format!("{count} edges"),
    }
}

#[cfg(test)]
mod tests {
    use std::sync::LazyLock;

    use egui::{Key, pos2, vec2};
    use glam::DVec3;

    use super::*;
    use crate::ui::test_support::Screen;
    use crate::viewport::landmarks::Kind;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const AT: Pos2 = pos2(300.0, 100.0);
    const ON_FACE: Spot = Spot {
        near: DVec3::ZERO,
        face: Some(3),
        is_flat: true,
        is_end: false,
        corner: None,
        edge: None,
        has_edges: true,
        around: 4,
        blended: None,
        material: "Oak",
        side: Side::Square(Axis::X, End::Max),
        hollowable: Hollowable::Yes,
    };

    struct Rig {
        screen: Screen,
        menu: BodyMenu,
        target: Target<'static>,
        overlapped: Option<Vec<String>>,
        hollow: Hollow<'static>,
        chosen: Vec<Choice>,
    }

    impl Rig {
        fn opened_at(at: Pos2) -> Self {
            Self::in_window(vec2(640.0, 640.0), at)
        }

        fn in_window(size: egui::Vec2, at: Pos2) -> Self {
            let mut rig = Self {
                screen: Screen::new(size),
                menu: BodyMenu::default(),
                target: Target::Part,
                overlapped: Some(Vec::new()),
                hollow: Hollow::NoHole,
                chosen: Vec::new(),
            };
            rig.settle();
            rig.menu.open(&rig.screen.ctx, at, ON_FACE);
            rig.settle();
            rig
        }

        fn with(&mut self, act: impl FnOnce(&mut Screen, &mut dyn FnMut(&egui::Context))) {
            act(&mut self.screen, &mut |ctx| {
                let overlap = match self.overlapped.as_deref() {
                    None => Overlap::Unsure,
                    Some([]) => Overlap::Nothing,
                    Some(names) => Overlap::With(names),
                };
                let chosen = self.menu.show(ctx, self.target, overlap, self.hollow, UNIT);
                self.chosen.extend(chosen);
            });
        }

        fn settle(&mut self) {
            self.with(|screen, ui| screen.settle(ui));
        }
    }

    #[test]
    fn choosing_a_row_says_so_once_and_closes_the_menu() {
        for (words, choice) in [
            ("Select whole object", Choice::SelectWhole),
            ("Move", Choice::Move),
            ("Rotate", Choice::Rotate),
            ("Change size", Choice::ChangeSize),
            ("Hollow out", Choice::HollowOut(3)),
            ("Draw on this face", Choice::Draw(3)),
            ("Material", Choice::Material),
            ("Rename", Choice::Rename),
            ("Repeat", Choice::Repeat),
            ("Mirror", Choice::Mirror(Axis::X, End::Max)),
            ("Duplicate", Choice::Duplicate),
            ("Delete object", Choice::Delete),
        ] {
            let mut rig = Rig::opened_at(AT);
            assert!(Popup::is_any_open(&rig.screen.ctx));
            assert!(rig.screen.shows("Oak"), "that is what it is made of");
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.chosen, [choice]);
            assert!(!rig.screen.shows("Move"), "it stays open");
        }
    }

    #[test]
    fn a_side_that_no_mirror_can_face_says_why() {
        for (side, reason) in [
            (Side::Unknown, "Not on a side"),
            (Side::Unfit("At an angle"), "At an angle"),
        ] {
            let mut rig = Rig::opened_at(AT);
            let on = Spot {
                side,
                ..rig.menu.on
            };
            rig.menu.open(&rig.screen.ctx, AT, on);
            rig.settle();
            assert!(rig.screen.shows(reason));
            rig.with(|screen, ui| screen.click("Mirror", 0, ui));
            assert_eq!(rig.chosen, []);
        }
    }

    #[test]
    fn what_cannot_be_hollowed_out_says_why() {
        let on = |hollowable, face, is_flat, blended| Spot {
            hollowable,
            face,
            is_flat,
            blended,
            ..ON_FACE
        };
        for (on, reason) in [
            (
                on(Hollowable::Hollow, Some(3), true, None),
                "Hollow already",
            ),
            (
                on(Hollowable::Worked, None, false, None),
                "Merged or has holes",
            ),
            (on(Hollowable::Yes, None, false, None), "Not on a face"),
            (on(Hollowable::Yes, Some(3), false, None), "Round side"),
            (
                on(Hollowable::Yes, Some(3), true, Some((Blend::Bevel, 1))),
                "Not on an edge",
            ),
        ] {
            let mut rig = Rig::opened_at(AT);
            assert!(rig.screen.shows("Opens this side"));
            rig.menu.open(&rig.screen.ctx, AT, on);
            rig.settle();
            assert!(rig.screen.shows(reason), "{reason}");
            rig.with(|screen, ui| screen.click(HOLLOW, 0, ui));
            assert_eq!(rig.chosen, []);
        }
    }

    #[test]
    fn what_cannot_be_drawn_on_says_why() {
        for (face, reason) in [(None, "Not on a face"), (Some(3), "Round side")] {
            let mut rig = Rig::opened_at(AT);
            let on = Spot {
                face,
                is_flat: false,
                ..ON_FACE
            };
            rig.menu.open(&rig.screen.ctx, AT, on);
            rig.settle();
            assert!(rig.screen.shows(reason));
            rig.with(|screen, ui| screen.click(DRAW, 0, ui));
            assert_eq!(rig.chosen, []);
        }
    }

    #[test]
    fn a_body_that_is_selected_whole_can_be_let_go_of_but_for_one_face() {
        let mut rig = Rig::opened_at(AT);
        assert!(!rig.screen.shows("Single face"), "that is what is selected");
        rig.target = Target::Whole(Standing::Touching);
        rig.settle();
        rig.with(|screen, ui| screen.click("Single face", 0, ui));
        assert_eq!(rig.chosen, [Choice::SelectFace(3)]);
        rig.menu.open(&rig.screen.ctx, AT, Spot::default());
        rig.settle();
        assert!(rig.screen.shows("Move") && !rig.screen.shows("Single face"));
    }

    #[test]
    fn only_a_whole_body_that_is_off_the_floor_can_be_snapped_to_it() {
        let mut rig = Rig::opened_at(AT);
        assert!(!rig.screen.shows("Snap to floor"));
        for standing in [Standing::Above(0.02), Standing::Below(7.0)] {
            let mut rig = Rig::opened_at(AT);
            rig.target = Target::Whole(standing);
            rig.settle();
            rig.with(|screen, ui| screen.click("Snap to floor", 0, ui));
            assert_eq!(rig.chosen, [Choice::SnapToFloor]);
        }
        rig.target = Target::Whole(Standing::Touching);
        rig.settle();
        assert!(rig.screen.shows("On the floor"));
        rig.with(|screen, ui| screen.click("Snap to floor", 0, ui));
        assert_eq!(rig.chosen, [], "it is there already");
    }

    #[test]
    fn several_bodies_can_only_be_merged_made_of_something_or_let_go_of() {
        const TOUCHING: Verdict = Verdict::Fits(Fit::Touching);
        for (words, choice) in [
            ("Merge 3 objects", Choice::Merge),
            ("Material", Choice::Material),
            ("Clear selection", Choice::ClearSelection),
        ] {
            let mut rig = Rig::opened_at(AT);
            rig.target = Target::Several(3, &TOUCHING);
            rig.settle();
            for other in [
                "Move",
                "Rotate",
                "Change size",
                "Duplicate",
                "Delete object",
                "Single face",
            ] {
                assert!(!rig.screen.shows(other), "{other}");
            }
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.chosen, [choice]);
        }
    }

    #[test]
    fn bodies_that_do_not_touch_cannot_be_merged_and_the_menu_says_why() {
        const APART: Verdict = Verdict::Fits(Fit::Apart(1234.56));
        const GRAZING: Verdict = Verdict::Fits(Fit::Grazing);
        const WAITING: Verdict = Verdict::Waiting;
        for (verdict, reason) in [
            (&APART, "Gap 1234.56 mm"),
            (&GRAZING, "Only a line or point"),
            (&WAITING, "Clear selection"),
        ] {
            let mut rig = Rig::opened_at(AT);
            rig.target = Target::Several(12, verdict);
            rig.settle();
            assert!(rig.screen.shows(reason), "{:?}", rig.screen.words);
            let merge = rig.screen.space_of("Merge 12 objects", 0);
            assert!(
                !merge.intersects(rig.screen.space_of(reason, 0)),
                "{reason}"
            );
            assert!(merge.height() < 20.0, "on more than one line: {merge}");
            rig.with(|screen, ui| screen.click("Merge 12 objects", 0, ui));
            assert_eq!(rig.chosen, []);
        }
    }

    #[test]
    fn the_menu_says_what_a_body_would_cut_or_why_it_cannot() {
        const APART: Verdict = Verdict::Fits(Fit::Apart(5.0));
        let names = |count: u32| (1..=count).map(|number| format!("Box {number}")).collect();
        for (overlapped, aside, is_possible) in [
            (Some(names(1)), "Box 1", true),
            (Some(names(2)), "Box 1 and Box 2", true),
            (Some(names(3)), "Box 1 and 2 more", true),
            (Some(names(0)), "Overlaps nothing", false),
            (None, "Cut with this object", false),
        ] {
            for target in [Target::Part, Target::Whole(Standing::Touching)] {
                let mut rig = Rig::opened_at(AT);
                (rig.target, rig.overlapped) = (target, overlapped.clone());
                rig.settle();
                assert!(rig.screen.shows(aside), "{:?}", rig.screen.words);
                rig.with(|screen, ui| screen.click(CUT, 0, ui));
                assert_eq!(rig.chosen.len(), usize::from(is_possible), "{aside}");
            }
        }
        let mut rig = Rig::opened_at(AT);
        rig.target = Target::Several(2, &APART);
        rig.settle();
        rig.with(|screen, ui| screen.click(CUT, 0, ui));
        assert_eq!(rig.chosen, []);
    }

    #[test]
    fn a_corner_that_is_right_clicked_comes_first() {
        let corner = Landmark {
            kind: Kind::Corner,
            at: DVec3::X,
        };
        for (words, choice) in [
            ("Move by this corner", Choice::MoveBy(corner)),
            ("Rotate about this corner", Choice::RotateAbout(corner)),
        ] {
            for target in [Target::Part, Target::Whole(Standing::Touching)] {
                let mut rig = Rig::opened_at(AT);
                assert!(!rig.screen.shows(words));
                rig.target = target;
                let on = Spot {
                    corner: Some(corner),
                    ..ON_FACE
                };
                rig.menu.open(&rig.screen.ctx, AT, on);
                rig.settle();
                assert!(rig.screen.shows("Move"), "as well as without a corner");
                let first = rig.screen.words.iter().find(|(words, _)| !words.is_empty());
                assert_eq!(first.expect("a row").0, "Move by this corner");
                rig.with(|screen, ui| screen.click(words, 0, ui));
                assert_eq!(rig.chosen, [choice]);
            }
        }
    }

    #[test]
    fn edges_can_be_rounded_or_bevelled_wherever_the_body_is_right_clicked() {
        for (words, blend) in [("Round edge", Blend::Round), ("Bevel edge", Blend::Bevel)] {
            for target in [Target::Part, Target::Whole(Standing::Touching)] {
                for edge in [None, Some(7)] {
                    let mut rig = Rig::opened_at(AT);
                    rig.target = target;
                    rig.menu.open(&rig.screen.ctx, AT, Spot { edge, ..ON_FACE });
                    rig.settle();
                    assert_eq!(rig.menu.edge(&rig.screen.ctx), edge);
                    let first = rig.screen.words.iter().find(|(words, _)| !words.is_empty());
                    assert_eq!(first.expect("a row").0, "Round edge");
                    rig.with(|screen, ui| screen.click(words, 0, ui));
                    assert_eq!(rig.chosen, [Choice::BlendEdge(blend, edge)]);
                    assert_eq!(rig.menu.edge(&rig.screen.ctx), None, "it is closed");
                }
            }
        }
    }

    #[test]
    fn a_body_without_such_edges_says_why_there_is_nothing_to_round() {
        for words in ["Round edge", "Bevel edge", "Round edges of face"] {
            let mut rig = Rig::opened_at(AT);
            assert!(!rig.screen.shows("No edges for this"));
            let on = Spot {
                has_edges: false,
                around: 0,
                ..ON_FACE
            };
            rig.menu.open(&rig.screen.ctx, AT, on);
            rig.settle();
            assert!(rig.screen.shows("No edges for this"));
            rig.with(|screen, ui| screen.click(words, 0, ui));
            assert_eq!(rig.chosen, [], "{words}");
        }
    }

    #[test]
    fn all_edges_of_the_face_can_be_rounded_at_once() {
        let mut rig = Rig::opened_at(AT);
        assert!(rig.screen.shows("4 edges"));
        rig.with(|screen, ui| screen.click("Round edges of face", 0, ui));
        assert_eq!(rig.chosen, [Choice::BlendAround(3)]);
    }

    #[test]
    fn a_rounding_or_bevel_that_is_right_clicked_can_be_changed_or_removed() {
        for (blend, name) in [(Blend::Round, "rounding"), (Blend::Bevel, "bevel")] {
            for (what, choice) in [
                ("Change", Choice::ChangeBlend(3)),
                ("Remove", Choice::SharpenBlend(3)),
            ] {
                let mut rig = Rig::opened_at(AT);
                // Both are there for all to see, but there is nothing to change.
                assert!(rig.screen.shows("Not a rounding"));
                rig.with(|screen, ui| screen.click(&format!("{what} rounding"), 0, ui));
                assert_eq!(rig.chosen, []);
                let on = Spot {
                    blended: Some((blend, 1)),
                    ..ON_FACE
                };
                rig.menu.open(&rig.screen.ctx, AT, on);
                rig.settle();
                assert!(rig.screen.shows("1 edge"));
                rig.with(|screen, ui| screen.click(&format!("{what} {name}"), 0, ui));
                assert_eq!(rig.chosen, [choice]);
            }
        }
    }

    #[test]
    fn only_the_end_of_a_timber_can_be_mitred() {
        for target in [Target::Part, Target::Whole(Standing::Touching)] {
            let mut rig = Rig::opened_at(AT);
            rig.target = target;
            rig.settle();
            assert!(!rig.screen.shows("Mitre end"), "{target:?}");
            let end = Spot {
                is_end: true,
                ..ON_FACE
            };
            rig.menu.open(&rig.screen.ctx, AT, end);
            rig.settle();
            rig.with(|screen, ui| screen.click("Mitre end", 0, ui));
            assert_eq!(rig.chosen, [Choice::Mitre(3)], "{target:?}");
        }
    }

    #[test]
    fn choosing_with_the_keyboard_closes_the_menu_too() {
        let mut rig = Rig::opened_at(AT);
        for key in [Key::ArrowDown, Key::Enter] {
            rig.with(|screen, ui| screen.press(key, ui));
        }
        rig.settle();
        assert_eq!(rig.chosen, [Choice::BlendEdge(Blend::Round, None)]);
        assert!(!rig.screen.shows("Move"), "it stays open");
    }

    #[test]
    fn the_menu_moves_up_rather_than_leave_rows_out() {
        for y in [10.0, 370.0, 700.0] {
            let at = pos2(300.0, y);
            let mut rig = Rig::in_window(vec2(640.0, 800.0), at);
            // With every row that there can be.
            let end = Spot {
                is_end: true,
                ..ON_FACE
            };
            rig.menu.open(&rig.screen.ctx, at, end);
            rig.settle();
            let area = rig.screen.area(BodyMenu::id());
            let (last, _) = rig.screen.box_around("Delete object");
            assert!(area.contains_rect(last), "{last} in {area}");
        }
    }

    #[test]
    fn the_menu_scrolls_in_a_window_that_is_too_small_for_it() {
        let rig = Rig::in_window(crate::ui::SMALLEST_WINDOW, AT);
        let area = rig.screen.area(BodyMenu::id());
        let screen = egui::Rect::from_min_size(Pos2::ZERO, rig.screen.size);
        assert!(screen.contains_rect(area), "{area}");
    }

    #[test]
    fn the_menu_opens_at_the_pointer_but_never_off_the_screen() {
        let rig = Rig::opened_at(AT);
        let area = rig.screen.area(BodyMenu::id());
        assert!(area.min.distance(AT) < 4.0, "{area}");
        for at in [pos2(638.0, 638.0), pos2(638.0, 2.0), pos2(1.0, 638.0)] {
            let rig = Rig::opened_at(at);
            let area = rig.screen.area(BodyMenu::id());
            let screen = egui::Rect::from_min_size(Pos2::ZERO, rig.screen.size);
            assert!(screen.contains_rect(area), "{area} from {at}");
        }
    }

    #[test]
    fn escape_or_a_click_elsewhere_closes_the_menu_and_chooses_nothing() {
        let mut rig = Rig::opened_at(AT);
        rig.with(|screen, ui| screen.press(Key::Escape, ui));
        assert!(!rig.screen.shows("Move"));
        let mut rig = Rig::opened_at(AT);
        rig.with(|screen, ui| screen.click_at(pos2(20.0, 20.0), ui));
        assert!(!rig.screen.shows("Move"));
        assert_eq!(rig.chosen, []);
    }

    #[test]
    fn a_body_that_is_selected_whole_is_not_offered_that_again() {
        let mut rig = Rig::opened_at(AT);
        assert!(rig.screen.shows("Select whole object"));
        rig.target = Target::Whole(Standing::Touching);
        rig.settle();
        assert!(!rig.screen.shows("Select whole object") && rig.screen.shows("Move"));
    }

    #[test]
    fn the_menu_moves_when_it_is_opened_again_somewhere_else() {
        let mut rig = Rig::opened_at(AT);
        rig.menu
            .open(&rig.screen.ctx, pos2(100.0, 100.0), Spot::default());
        rig.settle();
        let area = rig.screen.area(BodyMenu::id());
        assert!(area.min.distance(pos2(100.0, 100.0)) < 4.0, "{area}");
        rig.menu.close(&rig.screen.ctx);
        rig.settle();
        assert!(!rig.screen.shows("Move"));
    }

    #[test]
    fn a_hole_or_a_shape_can_be_changed_or_removed_and_what_is_neither_says_so() {
        static FIXED: LazyLock<[Unchangeable; 2]> = LazyLock::new(|| {
            [Feature::Hole, Feature::Raised].map(|of| Unchangeable {
                reason: "Change the original".into(),
                of,
            })
        });
        for (hollow, change, aside) in [
            (Hollow::NoHole, "Change hole", "Not a hole"),
            (
                Hollow::Fixed(&FIXED[0]),
                "Change hole",
                "Change the original",
            ),
            (
                Hollow::Fixed(&FIXED[1]),
                "Change shape",
                "Change the original",
            ),
        ] {
            let mut rig = Rig::opened_at(AT);
            rig.hollow = hollow;
            rig.settle();
            assert!(rig.screen.shows(aside));
            rig.with(|screen, ui| screen.click(change, 0, ui));
            assert_eq!(rig.chosen, []);
        }
        let choices = [Choice::ChangeHole, Choice::RepeatHole, Choice::RemoveHole];
        for (hollow, rows, aside) in [
            (Hollow::In("Top", 1), HOLE_ROWS, "In Top"),
            (Hollow::On("Rail", 1), SHAPE_ROWS, "On Rail"),
        ] {
            for (words, choice) in rows.into_iter().zip(choices) {
                let mut rig = Rig::opened_at(AT);
                rig.hollow = hollow;
                rig.settle();
                assert!(rig.screen.shows(aside));
                rig.with(|screen, ui| screen.click(words, 0, ui));
                assert_eq!(rig.chosen, [choice]);
            }
        }
        for (hollow, repeat, aside) in [
            (Hollow::In("Top", 100), "Repeat hole", "All 100 in Top"),
            (Hollow::On("Rail", 100), "Repeat shape", "All 100 on Rail"),
        ] {
            let mut rig = Rig::opened_at(AT);
            rig.hollow = hollow;
            rig.settle();
            assert!(rig.screen.shows(aside));
            rig.with(|screen, ui| screen.click(repeat, 0, ui));
            assert_eq!(rig.chosen, []);
        }
    }

    #[test]
    fn a_separate_piece_can_be_changed_but_is_repeated_and_deleted_like_any_object() {
        static RESIZED: LazyLock<Unchangeable> = LazyLock::new(|| Unchangeable {
            reason: "Scaled since".into(),
            of: Feature::Piece,
        });
        for (hollow, change, aside) in [
            (Hollow::Piece(0), Some(Choice::ChangeHole), OF_ITS_OWN),
            (Hollow::Piece(1), Some(Choice::ChangeHole), "And its copy"),
            (
                Hollow::Piece(3),
                Some(Choice::ChangeHole),
                "And its 3 copies",
            ),
            (Hollow::Fixed(&RESIZED), None, "Scaled since"),
        ] {
            for (words, choice) in SHAPE_ROWS.into_iter().zip([change, None, None]) {
                let mut rig = Rig::opened_at(AT);
                rig.hollow = hollow;
                rig.settle();
                assert!(rig.screen.shows(aside) && rig.screen.shows(OF_ITS_OWN));
                rig.with(|screen, ui| screen.click(words, 0, ui));
                assert_eq!(rig.chosen, choice.into_iter().collect::<Vec<_>>());
            }
        }
    }
}
