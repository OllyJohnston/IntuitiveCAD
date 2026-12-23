//! Carries out one edit on the bodies that there are, without changing any of them.

use std::collections::HashMap;
use std::rc::Rc;

use super::protocol::{BodyId, KernelCommand};
use super::shape::{Outcome, Shape, explain};
use super::tessellator::mesh_of;
use super::timeline::Trouble;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;

/// Everything standing at some point in time. Bodies are shared with other points in time.
pub type Bodies = HashMap<BodyId, Rc<Body>>;

pub struct Body {
    pub shape: Shape,
    pub mesh: Mesh,
    pub contact: FloorContact,
}

impl Body {
    /// Keeps a shape once it has proved that it can be drawn.
    fn new(shape: Shape) -> Outcome<Rc<Self>> {
        let mesh = mesh_of(&shape).map_err(explain)?;
        let contact = FloorContact::of(&mesh).ok_or("Nothing would be left of the body.")?;
        Ok(Rc::new(Self {
            shape,
            mesh,
            contact,
        }))
    }
}

/// What an edit makes of its body, which is nothing if it deletes that.
pub type Made = Result<Option<Rc<Body>>, Trouble>;

/// The bodies that an edit is worked out from, where they are there.
pub fn inputs(command: &KernelCommand, bodies: &Bodies) -> Vec<Option<Rc<Body>>> {
    let own = command.body().into_iter();
    let used = own.chain(command.tool());
    used.map(|body| bodies.get(&body).cloned()).collect()
}

/// Works out what an edit makes, which depends on nothing but its [`inputs`].
pub fn work_out(command: &KernelCommand, bodies: &Bodies) -> Made {
    let there = |body: &BodyId| bodies.get(body).ok_or(Trouble::Resting);
    let shape = |body: &BodyId| there(body).map(|body| &body.shape);
    let shape = match command {
        KernelCommand::CreateBox {
            min, size, color, ..
        } => Shape::cuboid(*min, *size, *color),
        KernelCommand::CreateCylinder {
            base,
            height,
            radius,
            color,
            ..
        } => Shape::cylinder(*base, *height, *radius, *color),
        KernelCommand::CreatePrism {
            outline,
            sweep,
            color,
            ..
        } => Shape::prism(outline, *sweep, *color),
        KernelCommand::ExtrudeFace {
            body,
            face,
            distance,
        } => shape(body)?.extrude(*face, *distance),
        KernelCommand::ResizeBody {
            body,
            size,
            anchors,
        } => shape(body)?.resize(*size, *anchors),
        KernelCommand::MoveBody { body, by } => shape(body)?.moved_by(*by),
        KernelCommand::SnapToFloor { body } => {
            let body = there(body)?;
            body.shape.moved_by(body.contact.to_floor())
        }
        KernelCommand::FilletEdges {
            body,
            edges,
            radius,
        } => shape(body)?.fillet(edges, *radius),
        KernelCommand::BooleanOp {
            body,
            tool,
            operation,
        } => shape(body)?.combine(shape(tool)?, *operation),
        KernelCommand::DeleteBody { body } => {
            there(body)?;
            return Ok(None);
        }
        KernelCommand::StartHistory
        | KernelCommand::Undo
        | KernelCommand::Redo
        | KernelCommand::SwitchStep { .. }
        | KernelCommand::ExportStep { .. }
        | KernelCommand::ExportStl { .. } => unreachable!("not an edit"),
    };
    shape.and_then(Body::new).map(Some).map_err(Trouble::Failed)
}

/// Puts what an edit made among the other bodies.
pub fn apply(command: &KernelCommand, made: Option<Rc<Body>>, bodies: &mut Bodies) {
    if let Some(tool) = command.tool() {
        bodies.remove(&tool);
    }
    let Some(body) = command.body() else {
        return;
    };
    match made {
        Some(made) => bodies.insert(body, made),
        None => bodies.remove(&body),
    };
}
