//! What the app asks of the kernel, and what it hears back. All lengths are in millimetres.

use std::collections::HashMap;
use std::hash::Hash;
use std::ops::Not;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::SystemTime;

use glam::{DMat3, DVec3, Vec3};
use serde::{Deserialize, Serialize};

use crate::setup::Setup;
use crate::viewport::axes::Axis;
use crate::viewport::blends::{Blend, BlendRef, Blending};
use crate::viewport::changes::{Change, Size};
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::finish::{Coat, Material};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::frame::OwnBox;
use crate::viewport::hollowing::{Hollowing, Limits};
use crate::viewport::mesh::Mesh;
use crate::viewport::mirror::Mirror;
use crate::viewport::polygon::Polygon;
use crate::viewport::rotation::Rotation;
use crate::viewport::sizes::{self, Listed};
use crate::viewport::stock::Stock;
use crate::viewport::timber::Mitre;
use crate::viewport::traced::Traced;
use crate::viewport::wedge::Slope;

/// Holes closer together than this many millimetres are one and the same.
const SAME_PLACE: f64 = 1e-3;

/// Names a body. The app chooses these, so it can refer to a body before that has been made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct BodyId(pub u32);

/// Names one edit in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct StepId(pub u32);

/// Renaming any of these, or what is in them, would keep files that have them from being read.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum KernelCommand {
    CreateBox {
        body: BodyId,
        min: DVec3,
        size: DVec3,
        color: Vec3,
    },
    CreateCylinder {
        body: BodyId,
        /// The middle of the end that the height starts from.
        base: DVec3,
        height: DVec3,
        radius: f64,
        color: Vec3,
    },
    /// Sweeps a flat outline, given by its corners in order, along a straight line.
    CreatePrism {
        body: BodyId,
        outline: Vec<DVec3>,
        sweep: DVec3,
        color: Vec3,
    },
    /// Gives a body one new size, and leaves its others as they are.
    ResizeBody {
        body: BodyId,
        size: Size,
        /// The axis that it went most nearly along, which it is called after.
        called: Axis,
        length: f64,
        /// Whether what was drawn out of the side that moves stays as long as it is. It did not in
        /// projects from before the nineteenth version of their files.
        #[serde(default, skip_serializing_if = "Not::not")]
        keeps_raised: bool,
    },
    /// Makes all of a body this many times as big, keeping the point it is placed by.
    ScaleBody {
        body: BodyId,
        factor: f64,
    },
    /// Turns a body about a point.
    RotateBody {
        body: BodyId,
        rotation: Rotation,
    },
    /// Slopes one end of a timber, whatever it was like before.
    MitreEnd {
        body: BodyId,
        mitre: Mitre,
    },
    /// Gives the slope of a wedge a new angle, keeping the length of the side that it is from.
    SlopeBody {
        body: BodyId,
        slope: Slope,
    },
    /// Makes a body look like something else.
    SetMaterial {
        body: BodyId,
        coat: Coat,
    },
    /// Makes a new body like another one, which stays as it is.
    DuplicateBody {
        body: BodyId,
        of: BodyId,
        /// How far it is from the other.
        by: DVec3,
    },
    /// Makes a row of new bodies like `body`, which stays as it is.
    RepeatBody {
        body: BodyId,
        copies: Vec<BodyId>,
        /// How far the first copy is from it, and each of the others from the one before.
        by: DVec3,
    },
    /// Makes a mirror image of `body`, either as a new one beside it or in its place.
    MirrorBody {
        body: BodyId,
        copy: Option<BodyId>,
        mirror: Mirror,
    },
    /// Shifts a body without changing anything else about it.
    MoveBody {
        body: BodyId,
        by: DVec3,
    },
    /// Moves a body straight up or down until its lowest point is on the floor.
    SnapToFloor {
        body: BodyId,
    },
    /// Rounds edges by the numbers that they have at the time. The app has never asked for this, but
    /// the format of its files has always had it.
    FilletEdges {
        body: BodyId,
        edges: Vec<u32>,
        radius: f64,
    },
    /// Rounds or bevels edges, which stay that size as the body changes.
    BlendEdges {
        body: BodyId,
        blending: Blending,
    },
    /// Gives edges that were rounded or bevelled another shape or size.
    ReblendEdges {
        body: BodyId,
        which: BlendRef,
        blend: Blend,
        size: f64,
    },
    /// Makes edges that were rounded or bevelled sharp again.
    SharpenEdges {
        body: BodyId,
        which: BlendRef,
    },
    /// Hollows out a body, whose walls stay that thick as it changes.
    HollowBody {
        body: BodyId,
        hollowing: Hollowing,
    },
    /// Works all the `tools` into `body` at once, which uses them up.
    BooleanOp {
        body: BodyId,
        tools: Vec<BodyId>,
        operation: Boolean,
    },
    /// Takes the room that one body has out of others, all in one edit, or has a shape that was drawn
    /// on one of them stand out of it.
    CutWith(CutOut),
    /// Has a cut come out another way. It goes down in the history just ahead of that cut, and does
    /// nothing by itself.
    ChangeHole(HoleChange),
    DeleteBody {
        body: BodyId,
    },
    /// Calls a body something else, or what it was called to begin with if `name` is empty.
    RenameBody {
        body: BodyId,
        name: String,
    },
    /// Leaves everything behind, for a project with nothing in it.
    NewProject,
    /// Leaves everything behind for a new project in which these edits were made already.
    StartWith(Vec<KernelCommand>),
    /// Leaves everything behind for what is in a file, if that can be read.
    OpenProject {
        path: PathBuf,
    },
    /// Leaves everything behind for a copy of the example of this name.
    OpenExample {
        name: String,
    },
    /// Puts the whole history in a file, along with whatever else is kept with it.
    SaveProject {
        path: PathBuf,
        setup: Setup,
    },
    Spare(SpareCommand),
    Undo,
    Redo,
    /// Leaves one edit out, or puts it back, without undoing those after it.
    SwitchStep {
        step: StepId,
        on: bool,
    },
    /// Makes an edit of a part of the merged body `whole` from before it was merged, and merges it
    /// again. That goes down in the history just ahead of the merge. For a hole that is the cut.
    ChangePart {
        whole: BodyId,
        part: PartId,
        edit: Box<KernelCommand>,
    },
    /// Works out what an edit would make of its body, without changing anything.
    Try(Box<KernelCommand>),
    /// Finds out whether bodies could be joined, without changing anything.
    CheckFit {
        bodies: Vec<BodyId>,
    },
    /// Finds out what one body would cut out of others, without changing anything.
    CheckCut(CutPlan),
    /// Finds out which boards a body was merged from, without changing anything.
    FindBoards {
        body: BodyId,
    },
    /// Finds out which hole there is at some point of a body, without changing anything.
    FindHole(HoleSpot),
    /// Finds out how far a body can be hollowed out from these of its sides, without changing anything.
    CheckHollow {
        body: BodyId,
        open: Vec<u32>,
    },
    ExportStep {
        bodies: Vec<BodyId>,
        path: PathBuf,
    },
    ExportStl {
        bodies: Vec<BodyId>,
        path: PathBuf,
    },
}

/// Where a new body is that is like another one.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    /// This far from it.
    Beside(DVec3),
    Mirrored(Mirror),
}

impl Placed {
    /// How a point of the other body goes to the same one of the new body: first through the matrix,
    /// and then shifted.
    pub fn motion(self, of: &FloorContact) -> (DMat3, DVec3) {
        match self {
            Self::Beside(by) => (DMat3::IDENTITY, by),
            Self::Mirrored(mirror) => mirror.motion(of),
        }
    }
}

/// What to cut, and with what.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutOut {
    pub cutter: BodyId,
    pub from: Vec<CutSite>,
    /// How much room to leave on each side of the cutter, in millimetres, if that is to stay there.
    /// Otherwise it is used up.
    pub clearance: Option<f64>,
    /// What the cutter is, if it was only drawn on the first of those. There is no body of that, unless
    /// this adds one.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub drawn: Option<Box<Drawing>>,
    /// Whether a shape that stands out becomes a body of its own, instead of one with what it is on.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub is_separate: bool,
    /// What to make of the cutter before that, which comes of the edits ahead of this one.
    #[serde(skip)]
    pub reshaped: Vec<Reshape>,
    /// How to cut the same several times over, which comes of those edits as well.
    #[serde(skip)]
    pub rows: Vec<HoleRow>,
}

impl CutOut {
    /// Whether this adds something instead of taking it out.
    pub fn is_raised(&self) -> bool {
        let drawn = self.drawn.as_deref();
        drawn.is_some_and(|drawing| matches!(drawing.pull, Pull::By(by) if by > 0.0))
    }

    /// What the cutter was drawn as, if it was. Of what is made anew for another size, only a polygon
    /// and an outline go by later changes.
    pub fn figure(&self) -> Option<Figure> {
        let drawn = &self.drawn.as_deref()?.figure;
        let later = self.reshaped.iter().rev().find_map(Reshape::figure);
        Some(later.unwrap_or_else(|| drawn.clone()))
    }

    /// Tells the sides of one of its holes, or of one of the shapes that stand out, from those of any
    /// other. Once there are other corners between them, they are no longer the same sides either.
    pub fn mark(&self, step: StepId, nth: usize) -> impl Hash + use<> {
        let sides = match self.figure() {
            Some(Figure::Polygon(polygon)) => Some(polygon.sides),
            _ => None,
        };
        let traced = self.reshaped.iter().filter_map(|own| own.traced.as_ref());
        let others = traced.filter(|traced| traced.has_other_sides).count();
        (step, nth, sides, others)
    }

    /// Whether this leaves what it is on as it was, and makes another body of what was drawn.
    pub fn adds_body(&self) -> bool {
        self.is_raised() && self.is_separate
    }

    /// How far each hole is from the first, which comes first itself. Each of the rows is of one of them
    /// or of all that there are by then, but for what would be where there is one already.
    pub fn places(&self) -> Vec<DVec3> {
        let mut places = vec![DVec3::ZERO];
        for HoleRow { more, by, only } in &self.rows {
            let before = only.map_or_else(|| places.clone(), |only| vec![only]);
            for count in 1..=*more {
                for place in &before {
                    let next = *place + *by * f64::from(count);
                    if !places.iter().any(|other| other.distance(next) < SAME_PLACE) {
                        places.push(next);
                    }
                }
            }
        }
        places
    }

    /// The same cut after a change to it.
    pub fn changed(mut self, edit: &HoleEdit) -> Self {
        match edit {
            HoleEdit::Reshape(reshape) => {
                if self.clearance.is_some() && reshape.clearance.is_some() {
                    self.clearance = reshape.clearance;
                }
                self.reshaped.push(reshape.clone());
            }
            HoleEdit::Remove(sites) => self.from.retain(|site| !sites.contains(site)),
            HoleEdit::Repeat(row) => self.rows.push(*row),
        }
        self
    }
}

/// A change to the holes that came of one cut.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleChange {
    pub cut: StepId,
    pub cutter: BodyId,
    pub edit: HoleEdit,
    /// Where the later turns of whatever was cut go about, as seen from the middle of its bounds.
    /// Holes tell in how a body balances, so that these would otherwise not leave it where it was.
    pub turns: Vec<(StepId, DVec3)>,
    /// What stands out tells in how large a body is, and so in where its middle is. For that, this is a
    /// point that later turns go about or that later mirrors stand on, as the body lay at the start.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub points: Vec<(StepId, DVec3)>,
    /// How long later changes of its length left what is between the shapes that stand out.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lengths: Vec<(StepId, f64)>,
    /// How far up later steps took a piece to put it on the floor. Its corners stay where they are, even
    /// if it stands on others by now.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub lifts: Vec<(StepId, f64)>,
}

impl HoleChange {
    /// Takes no account of any edits after the cut, which only the kernel knows.
    pub fn new(cut: StepId, cutter: BodyId, edit: HoleEdit) -> Self {
        Self {
            cut,
            cutter,
            edit,
            turns: Vec::new(),
            points: Vec::new(),
            lengths: Vec::new(),
            lifts: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum HoleEdit {
    Reshape(Reshape),
    /// Leaves these out of the cut.
    Remove(Vec<CutSite>),
    /// Cuts the same again beside it.
    Repeat(HoleRow),
}

/// More holes like one, or like all that belong together with that.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleRow {
    pub more: u32,
    /// From each to the next, as things stood when they were cut.
    pub by: DVec3,
    /// Which one to repeat, by how far that is from the first in the same way. Without this it is all
    /// that there are by then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub only: Option<DVec3>,
}

/// How to have a hole somewhere else or of another size, by what makes it.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Reshape {
    /// How far to move the cutter, as things stood when it cut.
    pub by: DVec3,
    /// Its new sizes, each of which leaves the opposite side, or the middle of a round one, in place.
    pub sizes: Vec<(Size, f64)>,
    /// The same as in a [`CutOut`], if that is to be another one.
    pub clearance: Option<f64>,
    /// What to make of one that was drawn as a polygon, whose middle stays in place.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub polygon: Option<Polygon>,
    /// The same for one that was drawn corner by corner.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub traced: Option<Box<Retraced>>,
}

impl Reshape {
    /// What this makes of what was drawn, if that is something else than before.
    fn figure(&self) -> Option<Figure> {
        let traced = self.traced.as_ref();
        let traced = traced.map(|traced| Figure::Outline(traced.outline.clone()));
        self.polygon.map(Figure::Polygon).or(traced)
    }

    /// Whether the cutter gets another shape or size, rather than only going somewhere else.
    pub fn is_remade(&self) -> bool {
        !self.sizes.is_empty() || self.polygon.is_some() || self.traced.is_some()
    }
}

/// Other corners for an outline.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Retraced {
    /// By the ways of what was drawn, about the middle of the box around it.
    pub outline: Traced,
    /// Whether any of its corners was not there before or is gone, so that its sides count differently.
    #[serde(default, skip_serializing_if = "Not::not")]
    pub has_other_sides: bool,
}

/// Where to look for a hole.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct HoleSpot {
    pub body: BodyId,
    /// A point on the body, and which way its surface looks there.
    pub at: DVec3,
    pub look: DVec3,
}

/// A body to cut, or only one of the boards that it was merged from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct CutSite {
    pub body: BodyId,
    pub board: Option<BoardRef>,
}

/// Finds a board again after changes to the history. One that is merged with a copy of itself has the
/// same `id` twice, and then it is the `nth` of those.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct BoardRef {
    pub id: PartId,
    pub nth: usize,
}

/// How to cut whatever a body overlaps, but for what is left out.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct CutPlan {
    pub cutter: BodyId,
    /// The same as in a [`CutOut`].
    pub clearance: Option<f64>,
    pub left_out: Vec<CutSite>,
}

/// What to do with the spare copies that are there in case the app crashes.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub enum SpareCommand {
    /// Looks for copies that a crash left behind.
    Find,
    /// Makes a copy of the project as it is, in place of the one before.
    Keep {
        /// The file that the project was last saved in.
        original: Option<PathBuf>,
        setup: Setup,
    },
    /// Deletes the copy of this project.
    Discard,
    /// Leaves everything behind for what is in the copy that was found.
    Recover,
    /// Deletes the copy that was found.
    Reject,
    /// Leaves the copy that was found for another time.
    Leave,
}

impl Change {
    /// What to ask of the kernel to change a body this way.
    pub fn command(self, body: BodyId) -> KernelCommand {
        match self {
            Self::Move(by) => KernelCommand::MoveBody { body, by },
            Self::Resize {
                size,
                called,
                length,
            } => KernelCommand::ResizeBody {
                body,
                size,
                called,
                length,
                keeps_raised: true,
            },
            Self::Scale(factor) => KernelCommand::ScaleBody { body, factor },
            Self::Rotate(rotation) => KernelCommand::RotateBody { body, rotation },
            Self::Mitre(mitre) => KernelCommand::MitreEnd { body, mitre },
            Self::Slope(slope) => KernelCommand::SlopeBody { body, slope },
            Self::Coat(coat) => KernelCommand::SetMaterial { body, coat },
        }
    }
}

impl KernelCommand {
    /// Whether it is about a file, which has to be right even once the app is closed.
    pub fn outlives_the_app(&self) -> bool {
        matches!(
            self,
            Self::SaveProject { .. }
                | Self::Spare(SpareCommand::Keep { .. } | SpareCommand::Reject)
                | Self::ExportStep { .. }
                | Self::ExportStl { .. }
        )
    }

    /// Whether this goes on without the user having any part in it.
    pub fn is_in_passing(&self) -> bool {
        match self {
            Self::Try(_)
            | Self::CheckCut(_)
            | Self::FindBoards { .. }
            | Self::FindHole(_)
            | Self::CheckHollow { .. } => true,
            Self::Spare(command) => *command != SpareCommand::Recover,
            _ => false,
        }
    }

    /// The body that this makes or changes, or cuts others with, if it is about just one.
    pub fn body(&self) -> Option<BodyId> {
        match self {
            Self::CreateBox { body, .. }
            | Self::CreateCylinder { body, .. }
            | Self::CreatePrism { body, .. }
            | Self::ResizeBody { body, .. }
            | Self::ScaleBody { body, .. }
            | Self::RotateBody { body, .. }
            | Self::MitreEnd { body, .. }
            | Self::SlopeBody { body, .. }
            | Self::SetMaterial { body, .. }
            | Self::DuplicateBody { body, .. }
            | Self::RepeatBody { body, .. }
            | Self::MirrorBody { body, .. }
            | Self::MoveBody { body, .. }
            | Self::SnapToFloor { body }
            | Self::FilletEdges { body, .. }
            | Self::BlendEdges { body, .. }
            | Self::ReblendEdges { body, .. }
            | Self::SharpenEdges { body, .. }
            | Self::HollowBody { body, .. }
            | Self::BooleanOp { body, .. }
            | Self::DeleteBody { body }
            | Self::CutWith(CutOut { cutter: body, .. })
            | Self::ChangeHole(HoleChange { cutter: body, .. })
            | Self::RenameBody { body, .. } => Some(*body),
            Self::NewProject
            | Self::StartWith(_)
            | Self::OpenProject { .. }
            | Self::OpenExample { .. }
            | Self::SaveProject { .. }
            | Self::Spare(_)
            | Self::Undo
            | Self::Redo
            | Self::SwitchStep { .. }
            | Self::ChangePart { .. }
            | Self::Try(_)
            | Self::CheckFit { .. }
            | Self::CheckCut(_)
            | Self::FindBoards { .. }
            | Self::FindHole(_)
            | Self::CheckHollow { .. }
            | Self::ExportStep { .. }
            | Self::ExportStl { .. } => None,
        }
    }

    /// The body to say something of if it is not possible.
    pub fn subject(&self) -> Option<BodyId> {
        match self {
            // There is no body of what cuts.
            Self::CutWith(CutOut {
                drawn: Some(_),
                from,
                ..
            }) => from.first().map(|site| site.body),
            _ => self.body(),
        }
    }

    /// The bodies that this uses up.
    pub fn tools(&self) -> &[BodyId] {
        match self {
            Self::BooleanOp { tools, .. } => tools,
            _ => &[],
        }
    }

    /// The body that this makes another one like, which it does not change.
    pub fn copied(&self) -> Option<BodyId> {
        match self {
            Self::DuplicateBody { of, .. } => Some(*of),
            _ => None,
        }
    }

    /// The new body that this makes the mirror image of another, unless it is to be in place of that.
    pub fn image(&self) -> Option<BodyId> {
        match self {
            Self::MirrorBody { copy, .. } => *copy,
            _ => None,
        }
    }

    /// The body that this makes others like, if it does, and those others with where they are.
    pub fn copies(&self) -> Option<(BodyId, Vec<(BodyId, Placed)>)> {
        match self {
            Self::DuplicateBody { body, of, by } => Some((*of, vec![(*body, Placed::Beside(*by))])),
            Self::RepeatBody { body, copies, by } => {
                let places = (1..).map(|count| Placed::Beside(*by * f64::from(count)));
                Some((*body, copies.iter().copied().zip(places).collect()))
            }
            Self::MirrorBody {
                body,
                copy: Some(copy),
                mirror,
            } => Some((*body, vec![(*copy, Placed::Mirrored(*mirror))])),
            _ => None,
        }
    }

    /// The bodies that this takes something out of, each of them once.
    pub fn cut(&self) -> Vec<BodyId> {
        let mut bodies = Vec::new();
        if let Self::CutWith(CutOut { from, .. }) = self {
            for site in from {
                if !bodies.contains(&site.body) {
                    bodies.push(site.body);
                }
            }
        }
        bodies
    }

    /// Whether it goes down in the history.
    pub fn is_an_edit(&self) -> bool {
        self.body().is_some()
    }

    /// Every body that this has to do with.
    pub fn numbers(&self) -> impl Iterator<Item = BodyId> {
        let own = self.body().into_iter();
        let used = self.tools().iter().copied().chain(self.copied());
        let repeated: &[BodyId] = match self {
            Self::RepeatBody { copies, .. } => copies,
            _ => &[],
        };
        own.chain(used)
            .chain(self.image())
            .chain(self.cut())
            .chain(repeated.iter().copied())
    }

    /// The bodies that there were none of before.
    pub fn made(&self) -> Vec<BodyId> {
        match self.copies() {
            Some((_, copies)) => copies.into_iter().map(|(body, _)| body).collect(),
            None => self.kind_made().and(self.body()).into_iter().collect(),
        }
    }

    /// What kind of body this makes from nothing, if it does, or draws to cut with.
    pub fn kind_made(&self) -> Option<&'static str> {
        match self {
            Self::CreateBox { .. } => Some("box"),
            Self::CreateCylinder { .. } => Some("cylinder"),
            Self::CreatePrism { .. } => Some("shape"),
            Self::CutWith(cut) => {
                let figure = &cut.drawn.as_ref()?.figure;
                Some(match figure {
                    Figure::Rectangle(_) if cut.adds_body() => "box",
                    Figure::Circle { .. } if cut.adds_body() => "cylinder",
                    figure => figure.name(),
                })
            }
            _ => None,
        }
    }

    /// A fixed name for logs.
    pub fn name(&self) -> &'static str {
        match self {
            Self::CreateBox { .. } => "CreateBox",
            Self::CreateCylinder { .. } => "CreateCylinder",
            Self::CreatePrism { .. } => "CreatePrism",
            Self::ResizeBody { .. } => "ResizeBody",
            Self::ScaleBody { .. } => "ScaleBody",
            Self::RotateBody { .. } => "RotateBody",
            Self::MitreEnd { .. } => "MitreEnd",
            Self::SlopeBody { .. } => "SlopeBody",
            Self::SetMaterial { .. } => "SetMaterial",
            Self::DuplicateBody { .. } => "DuplicateBody",
            Self::RepeatBody { .. } => "RepeatBody",
            Self::MirrorBody { .. } => "MirrorBody",
            Self::MoveBody { .. } => "MoveBody",
            Self::SnapToFloor { .. } => "SnapToFloor",
            Self::FilletEdges { .. } => "FilletEdges",
            Self::BlendEdges { .. } => "BlendEdges",
            Self::ReblendEdges { .. } => "ReblendEdges",
            Self::SharpenEdges { .. } => "SharpenEdges",
            Self::HollowBody { .. } => "HollowBody",
            Self::BooleanOp { .. } => "BooleanOp",
            Self::CutWith(_) => "CutWith",
            Self::ChangeHole(_) => "ChangeHole",
            Self::DeleteBody { .. } => "DeleteBody",
            Self::RenameBody { .. } => "RenameBody",
            Self::NewProject => "NewProject",
            Self::StartWith(_) => "StartWith",
            Self::OpenProject { .. } => "OpenProject",
            Self::OpenExample { .. } => "OpenExample",
            Self::SaveProject { .. } => "SaveProject",
            Self::Spare(command) => match command {
                SpareCommand::Find => "FindSpare",
                SpareCommand::Keep { .. } => "KeepSpare",
                SpareCommand::Discard => "DiscardSpare",
                SpareCommand::Recover => "RecoverSpare",
                SpareCommand::Reject => "RejectSpare",
                SpareCommand::Leave => "LeaveSpare",
            },
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::SwitchStep { .. } => "SwitchStep",
            Self::ChangePart { .. } => "ChangePart",
            Self::Try(_) => "Try",
            Self::CheckFit { .. } => "CheckFit",
            Self::CheckCut(_) => "CheckCut",
            Self::FindBoards { .. } => "FindBoards",
            Self::FindHole(_) => "FindHole",
            Self::CheckHollow { .. } => "CheckHollow",
            Self::ExportStep { .. } => "ExportStep",
            Self::ExportStl { .. } => "ExportStl",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Boolean {
    Union,
    Subtract,
    Intersect,
}

/// How several bodies stand to one another.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Fit {
    /// They can be joined into one.
    Touching,
    /// Some of them touch the rest only along a line or at a point.
    Grazing,
    /// The smallest gap that keeps some of them from the rest, in millimetres.
    Apart(f64),
}

/// What came of one command.
#[derive(Clone, Debug)]
pub struct Answer {
    pub result: KernelResult,
    /// The history after it, unless the command could not be finished.
    pub past: Option<Past>,
}

#[derive(Clone, Debug)]
pub enum KernelResult {
    MeshUpdate {
        body: BodyId,
        mesh: Box<Mesh>,
        /// How the body stands on the floor.
        contact: FloorContact,
        /// The bodies that were used up in making this one.
        consumed: Vec<BodyId>,
    },
    BodyDeleted {
        body: BodyId,
    },
    /// The model after a change to its history.
    Rebuilt {
        /// Only the bodies that came out differently.
        updated: Vec<Updated>,
        removed: Vec<BodyId>,
    },
    /// What an edit would make of its body, or in words for the user why it is not possible.
    Tried(Result<Box<Tried>, String>),
    FitChecked {
        bodies: Vec<BodyId>,
        fit: Fit,
    },
    CutChecked(Box<CutChecked>),
    BoardsFound(BodyId, Boards),
    /// The hole that was looked for, if there is one, or why it cannot be changed.
    HoleFound(HoleSpot, Result<Option<Box<Hole>>, Unchangeable>),
    /// How far a body can be hollowed out from these of its sides, or in words for the user why that is
    /// not possible.
    HollowChecked {
        body: BodyId,
        open: Vec<u32>,
        limits: Result<Limits, String>,
    },
    ExportComplete {
        path: PathBuf,
    },
    /// All of a project that was left empty or came from a file, in place of what there was.
    ProjectOpened {
        path: Option<PathBuf>,
        /// Whether that file has all of it, which it may not for one from a spare copy.
        is_saved: bool,
        setup: Setup,
        bodies: Vec<Updated>,
        /// The first number that no body in its history has.
        next: BodyId,
    },
    /// There is no such file any more to open a project from.
    ProjectGone {
        path: PathBuf,
    },
    ProjectSaved {
        path: PathBuf,
        /// As it is in the file.
        setup: Setup,
    },
    Spare(SpareNews),
    /// A part of a body could not be changed, for a reason in words for the user.
    PartRefused {
        body: BodyId,
        reason: String,
    },
    /// The command changed nothing.
    KernelError {
        /// The body it was about.
        body: Option<BodyId>,
        command: &'static str,
        message: String,
    },
}

/// What has become of the spare copies.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SpareNews {
    /// A crash left this one behind.
    Found(Found),
    NoneFound,
    Kept,
    Discarded,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Found {
    /// The file that the project was last saved in.
    pub original: Option<PathBuf>,
    pub made: SystemTime,
    /// Whether that file has been saved again since.
    pub is_outdated: bool,
}

impl KernelResult {
    /// The bodies that this is about.
    pub fn bodies(&self) -> Vec<BodyId> {
        match self {
            Self::MeshUpdate { body, .. } | Self::BodyDeleted { body } => vec![*body],
            Self::Rebuilt { updated, removed } => {
                let updated = updated.iter().map(|updated| updated.body);
                updated.chain(removed.iter().copied()).collect()
            }
            Self::KernelError { body, .. } => Vec::from_iter(*body),
            // Nothing about them has changed.
            Self::Tried(_)
            | Self::FitChecked { .. }
            | Self::CutChecked(_)
            | Self::BoardsFound(..)
            | Self::HoleFound(..)
            | Self::HollowChecked { .. }
            | Self::ExportComplete { .. }
            | Self::ProjectGone { .. }
            | Self::ProjectSaved { .. }
            | Self::PartRefused { .. }
            | Self::Spare(_) => Vec::new(),
            Self::ProjectOpened { bodies, .. } => {
                bodies.iter().map(|updated| updated.body).collect()
            }
        }
    }
}

/// What came of looking into a cut.
#[derive(Clone, Debug)]
pub struct CutChecked {
    pub plan: CutPlan,
    /// All that the cutter overlaps, whether it is left out or not.
    pub bites: Vec<Bite>,
    /// The first of the bodies that could not be cut, and why, in words for the user.
    pub refused: Option<(BodyId, String)>,
}

/// What a body was made from.
#[derive(Clone, Debug)]
pub struct Boards {
    /// The piece that all of it takes, if that is just one.
    pub stock: Stock,
    /// There are none unless it was merged.
    pub planks: Vec<Plank>,
}

/// A board of a merged body, which can be cut by itself.
#[derive(Clone, Debug)]
pub struct Plank {
    pub site: CutSite,
    /// The body that it was made as, and what the user called that, if anything.
    pub named: (BodyId, Option<String>),
    /// What there is of it, in as many pieces as that is.
    pub meshes: Vec<Mesh>,
    /// The piece that it takes.
    pub stock: Stock,
}

/// What a cut takes out of a body, or out of one of its boards.
#[derive(Clone, Debug)]
pub struct Bite {
    pub site: CutSite,
    /// What it is called: the body that it was made as, and what the user called that, if anything.
    pub named: (BodyId, Option<String>),
    /// Whether the body was merged, but can only be cut as a whole.
    pub is_all_of_it: bool,
    /// The sizes of each separate piece that goes.
    pub pieces: Vec<[Option<Listed>; 3]>,
    /// Whether it comes out at the other side.
    pub is_through: bool,
    /// The edges of what goes.
    pub outline: Vec<[DVec3; 2]>,
    /// What it is taken out of, in as many pieces as there are of that by now.
    pub meshes: Vec<Mesh>,
}

/// A hole in a body, by the cut that made it.
#[derive(Clone, Debug)]
pub struct Hole {
    pub body: BodyId,
    pub cut: StepId,
    pub cutter: BodyId,
    /// What it is in, if that is only one of the boards that the body was merged from: the body that
    /// was made as, and what the user called that, if anything.
    pub board: Option<(BodyId, Option<String>)>,
    /// All that the cut took out of that, by what it was then.
    pub sites: Vec<CutSite>,
    /// The other boards of the same body that have holes of the same cut.
    pub beside: Vec<(BodyId, Option<String>)>,
    /// The other bodies that have holes of the same cut.
    pub others: Vec<BodyId>,
    /// How far the other holes that were repeated from the same one are from this one now.
    pub row: Vec<DVec3>,
    /// How far this one was from the first of them when they were cut.
    pub place: DVec3,
    /// The same as in a [`CutOut`].
    pub clearance: Option<f64>,
    /// How the body has been turned since.
    pub turn: DMat3,
    /// The cutter as it would lie in the hole now, without any clearance.
    pub mesh: Mesh,
    pub contact: FloorContact,
    /// What it was drawn as, if it was, with a polygon as it is by now.
    pub figure: Option<Figure>,
    /// What there is of that board.
    pub around: Vec<Mesh>,
    /// What it stands on, if it is a shape that stands out rather than a hole.
    pub base: Option<Base>,
    /// What it is in, if it was drawn corner by corner and there is still such a side level with where
    /// it opens.
    pub opens: Option<Base>,
    /// Whether it is no hole at all, but a piece that was drawn out as a body of its own.
    pub is_piece: bool,
}

impl Hole {
    pub fn feature(&self) -> Feature {
        match (self.is_piece, &self.base) {
            (true, _) => Feature::Piece,
            (false, Some(_)) => Feature::Raised,
            (false, None) => Feature::Hole,
        }
    }

    /// Whether it was drawn as a slot, which it is even while it is a circle.
    pub fn is_slot(&self) -> bool {
        matches!(self.figure, Some(Figure::Slot(_)))
    }

    /// Whether it was drawn corner by corner.
    pub fn is_traced(&self) -> bool {
        matches!(self.figure, Some(Figure::Outline(_)))
    }

    pub fn polygon(&self) -> Option<Polygon> {
        match self.figure.as_ref()? {
            Figure::Polygon(polygon) => Some(*polygon),
            Figure::Rectangle(_) | Figure::Circle { .. } | Figure::Slot(_) | Figure::Outline(_) => {
                None
            }
        }
    }

    /// Which axis of its box it is round about, unless it was drawn as a slot, which can get straight
    /// sides again.
    pub fn round_about(&self, own: &OwnBox) -> Option<Axis> {
        if self.is_slot() {
            return None;
        }
        sizes::round_about(&self.mesh, &self.contact, own)
    }
}

/// Why a hole or something that stands out cannot be changed.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Unchangeable {
    /// In a few words for the user.
    pub reason: String,
    pub of: Feature,
}

/// What can be changed by what was cut or drawn.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Feature {
    #[default]
    Hole,
    /// It stands out of a body, as one with that.
    Raised,
    /// It stood out of a body, but as one of its own.
    Piece,
}

/// A body without some hole or shape that stands out of it, nor any that were repeated from that.
#[derive(Clone, Debug)]
pub struct Base {
    pub mesh: Mesh,
    pub contact: FloorContact,
    /// The number of the side that the shape stands on or the hole opens at.
    pub side: u32,
    /// Whether there is no such body, but only something in its place under a piece that stands nowhere
    /// near where it was drawn. Its edges say nothing then.
    pub is_loose: bool,
}

/// A body as it would be.
#[derive(Clone, Debug)]
pub struct Tried {
    pub mesh: Mesh,
    /// How it would stand on the floor.
    pub contact: FloorContact,
    /// Whatever else would change along with it.
    pub others: Vec<Updated>,
    /// What a shape that stands out would run into. That does not make it impossible.
    pub clashes: Vec<Clash>,
}

/// Where a shape that stands out would be in the same place as something else.
#[derive(Clone, Debug)]
pub struct Clash {
    /// Which may be what it stands on.
    pub body: BodyId,
    /// The room that both would take up, in as many pieces as that is.
    pub shared: Vec<Mesh>,
}

#[derive(Clone, Debug)]
pub struct Updated {
    pub body: BodyId,
    pub mesh: Mesh,
    /// How the body stands on the floor.
    pub contact: FloorContact,
}

/// One thing that Undo takes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Turn {
    Edit(StepId),
    Switch { step: StepId, on: bool },
}

/// Every edit since the start of the history, as it stands now.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Past {
    /// Oldest first, with those that have been undone at the end.
    pub rows: Vec<Row>,
    /// What Undo and Redo would do next.
    pub undo: Option<Turn>,
    pub redo: Option<Turn>,
    /// What to call every body, those from before the history as well.
    pub names: Names,
    /// What there is to say of the bodies that were merged.
    pub merged: Arc<HashMap<BodyId, Merged>>,
}

/// What bodies are called.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Names {
    /// By kind and number, such as "box 2", for every body.
    pub automatic: HashMap<BodyId, String>,
    /// For those that the user has called something else, exactly as that was typed.
    pub given: HashMap<BodyId, String>,
}

impl Names {
    pub fn of(&self, body: BodyId) -> Option<&str> {
        let name = self.given.get(&body);
        name.or_else(|| self.automatic.get(&body))
            .map(String::as_str)
    }

    /// Calls a body something else, or by its automatic name again if that is empty.
    pub fn give(&mut self, body: BodyId, name: &str) {
        if name.is_empty() {
            self.given.remove(&body);
        } else {
            self.given.insert(body, name.to_owned());
        }
    }
}

/// A body that went into a merge, which may have had several.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct PartId {
    pub merge: StepId,
    pub body: BodyId,
}

/// A body made by merging others.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Merged {
    pub parts: Vec<PartOf>,
    /// Whether all of it was made another size, so that its parts are no longer as big as they were.
    pub is_resized: bool,
    /// What it takes to make it, which unlike `parts` a copy of a merged body has as well.
    pub boards: Vec<Board>,
}

/// Something that is one piece of material until it is joined to others.
#[derive(Clone, Debug, PartialEq)]
pub struct Board {
    /// What it was made as, which a copy has in common with the original.
    pub body: BodyId,
    /// What the user had called it by the time it was merged, if anything.
    pub given: Option<String>,
    /// Along its own axes.
    pub size: DVec3,
    /// Which of those it is round about, if it is.
    pub round_about: Option<Axis>,
    /// What it is made of and which of its own axes the grain goes along, unless that is mixed.
    pub made_of: Option<(Material, Axis)>,
    /// Its edges, where they are now.
    pub outline: Vec<[DVec3; 2]>,
}

/// A part of a merged body, which can be changed.
#[derive(Clone, Debug, PartialEq)]
pub struct PartOf {
    pub id: PartId,
    /// What the user had called it by the time it was merged, if anything.
    pub given: Option<String>,
    /// From before it was merged, but with what has been drawn out of it since.
    pub sizes: [Option<Listed>; 3],
    pub material: Option<Material>,
    /// In linear light, for one that is made of nothing in particular.
    pub color: Option<Vec3>,
    /// Its edges, where they are now.
    pub outline: Vec<[DVec3; 2]>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub step: StepId,
    pub command: KernelCommand,
    /// What to call the body that it is about, such as "box 2". For one that was renamed, what it
    /// was called until then.
    pub name: String,
    /// What to call the others that it uses up or copies. For one that was renamed, its automatic
    /// name.
    pub others: Vec<String>,
    /// Whether it changes something that stands out, rather than a hole.
    pub is_raised: bool,
    pub state: RowState,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RowState {
    InEffect,
    /// Switched off.
    Off,
    /// Its body is not there, because of another edit that is switched off or not possible.
    Resting,
    /// Not possible any more, with the reason in words for the user.
    Failed(String),
    Undone,
}
