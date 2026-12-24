//! What the app asks of the kernel, and what it hears back. All lengths are in millimetres.

use std::collections::HashMap;
use std::path::PathBuf;

use glam::{DVec3, Vec3};

use crate::viewport::axes::Axis;
use crate::viewport::changes::{Change, Size};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;
use crate::viewport::rotation::Rotation;
use crate::viewport::timber::Mitre;
use crate::viewport::wedge::Slope;

/// Names a body. The app chooses these, so it can refer to a body before that has been made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct BodyId(pub u32);

/// Names one edit in the history.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct StepId(pub u32);

#[derive(Clone, Debug, PartialEq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "the tools that send the rest come with chunks 3.2 to 5.2"
    )
)]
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
    /// Makes a new body like another one, which stays as it is.
    DuplicateBody {
        body: BodyId,
        of: BodyId,
        /// How far it is from the other.
        by: DVec3,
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
    FilletEdges {
        body: BodyId,
        edges: Vec<u32>,
        radius: f64,
    },
    /// Works all the `tools` into `body` at once, which uses them up.
    BooleanOp {
        body: BodyId,
        tools: Vec<BodyId>,
        operation: Boolean,
    },
    DeleteBody {
        body: BodyId,
    },
    /// Makes everything so far the starting point, which cannot be undone.
    StartHistory,
    Undo,
    Redo,
    /// Leaves one edit out, or puts it back, without undoing those after it.
    SwitchStep {
        step: StepId,
        on: bool,
    },
    /// Finds out whether bodies could be joined, without changing anything.
    CheckFit {
        bodies: Vec<BodyId>,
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
            },
            Self::Scale(factor) => KernelCommand::ScaleBody { body, factor },
            Self::Rotate(rotation) => KernelCommand::RotateBody { body, rotation },
            Self::Mitre(mitre) => KernelCommand::MitreEnd { body, mitre },
            Self::Slope(slope) => KernelCommand::SlopeBody { body, slope },
        }
    }
}

impl KernelCommand {
    pub fn saves_a_file(&self) -> bool {
        matches!(self, Self::ExportStep { .. } | Self::ExportStl { .. })
    }

    /// The body that this makes or changes, if it is about just one.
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
            | Self::DuplicateBody { body, .. }
            | Self::MoveBody { body, .. }
            | Self::SnapToFloor { body }
            | Self::FilletEdges { body, .. }
            | Self::BooleanOp { body, .. }
            | Self::DeleteBody { body } => Some(*body),
            Self::StartHistory
            | Self::Undo
            | Self::Redo
            | Self::SwitchStep { .. }
            | Self::CheckFit { .. }
            | Self::ExportStep { .. }
            | Self::ExportStl { .. } => None,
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

    pub fn makes_a_new_body(&self) -> bool {
        self.kind_made().is_some() || self.copied().is_some()
    }

    /// What kind of body this makes from nothing, if it does.
    pub fn kind_made(&self) -> Option<&'static str> {
        match self {
            Self::CreateBox { .. } => Some("box"),
            Self::CreateCylinder { .. } => Some("cylinder"),
            Self::CreatePrism { .. } => Some("shape"),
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
            Self::DuplicateBody { .. } => "DuplicateBody",
            Self::MoveBody { .. } => "MoveBody",
            Self::SnapToFloor { .. } => "SnapToFloor",
            Self::FilletEdges { .. } => "FilletEdges",
            Self::BooleanOp { .. } => "BooleanOp",
            Self::DeleteBody { .. } => "DeleteBody",
            Self::StartHistory => "StartHistory",
            Self::Undo => "Undo",
            Self::Redo => "Redo",
            Self::SwitchStep { .. } => "SwitchStep",
            Self::CheckFit { .. } => "CheckFit",
            Self::ExportStep { .. } => "ExportStep",
            Self::ExportStl { .. } => "ExportStl",
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(dead_code, reason = "the tools for the rest come with chunk 3.2")
)]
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
    FitChecked {
        bodies: Vec<BodyId>,
        fit: Fit,
    },
    ExportComplete {
        path: PathBuf,
    },
    /// The command changed nothing.
    KernelError {
        /// The body it was about.
        body: Option<BodyId>,
        command: &'static str,
        message: String,
    },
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
            Self::FitChecked { .. } | Self::ExportComplete { .. } => Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub struct Updated {
    pub body: BodyId,
    pub mesh: Mesh,
    /// How the body stands on the floor.
    pub contact: FloorContact,
}

/// One thing that Undo takes back.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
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
    pub names: HashMap<BodyId, String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Row {
    pub step: StepId,
    pub command: KernelCommand,
    /// What to call the body that it is about, such as "box 2".
    pub name: String,
    /// What to call the others that it uses up or copies.
    pub others: Vec<String>,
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
