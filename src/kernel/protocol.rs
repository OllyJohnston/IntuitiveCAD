//! What the app asks of the kernel, and what it hears back. All lengths are in millimetres.

use std::path::PathBuf;

use glam::{DVec3, Vec3};

use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;

/// Names a body. The app chooses these, so it can refer to a body before that has been made.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct BodyId(pub u32);

#[derive(Clone, Debug)]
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
    /// Pushes a flat face straight out, or with a negative distance cuts straight in.
    ExtrudeFace {
        body: BodyId,
        face: u32,
        distance: f64,
    },
    /// Gives a body new overall sizes along X, Y and Z, keeping the anchored side of each in place.
    ResizeBody {
        body: BodyId,
        size: DVec3,
        anchors: [Anchor; 3],
    },
    /// Shifts a body without changing anything else about it.
    MoveBody {
        body: BodyId,
        by: DVec3,
    },
    FilletEdges {
        body: BodyId,
        edges: Vec<u32>,
        radius: f64,
    },
    /// Works `tool` into `body`, which uses the tool up.
    BooleanOp {
        body: BodyId,
        tool: BodyId,
        operation: Boolean,
    },
    DeleteBody {
        body: BodyId,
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
            | Self::ExtrudeFace { body, .. }
            | Self::ResizeBody { body, .. }
            | Self::MoveBody { body, .. }
            | Self::FilletEdges { body, .. }
            | Self::BooleanOp { body, .. }
            | Self::DeleteBody { body } => Some(*body),
            Self::ExportStep { .. } | Self::ExportStl { .. } => None,
        }
    }

    /// A fixed name for logs.
    pub fn name(&self) -> &'static str {
        match self {
            Self::CreateBox { .. } => "CreateBox",
            Self::CreateCylinder { .. } => "CreateCylinder",
            Self::CreatePrism { .. } => "CreatePrism",
            Self::ExtrudeFace { .. } => "ExtrudeFace",
            Self::ResizeBody { .. } => "ResizeBody",
            Self::MoveBody { .. } => "MoveBody",
            Self::FilletEdges { .. } => "FilletEdges",
            Self::BooleanOp { .. } => "BooleanOp",
            Self::DeleteBody { .. } => "DeleteBody",
            Self::ExportStep { .. } => "ExportStep",
            Self::ExportStl { .. } => "ExportStl",
        }
    }
}

/// The part of a body that stays where it is along one axis while its size changes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(
    not(test),
    expect(
        dead_code,
        reason = "chosen in the object catalog, which comes with chunk 5.1"
    )
)]
pub enum Anchor {
    Min,
    Center,
    Max,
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

#[derive(Clone, Debug)]
pub enum KernelResult {
    MeshUpdate {
        body: BodyId,
        mesh: Box<Mesh>,
        /// How the body stands on the floor.
        contact: FloorContact,
        /// A body that was used up in making this one.
        consumed: Option<BodyId>,
    },
    BodyDeleted {
        body: BodyId,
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
    /// The body that this is about, if it is about just one.
    pub fn body(&self) -> Option<BodyId> {
        match self {
            Self::MeshUpdate { body, .. } | Self::BodyDeleted { body } => Some(*body),
            Self::KernelError { body, .. } => *body,
            Self::ExportComplete { .. } => None,
        }
    }
}
