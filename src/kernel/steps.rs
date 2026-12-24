//! Carries out one edit on the bodies that there are, without changing any of them.

use std::collections::HashMap;
use std::rc::Rc;

use super::protocol::{BodyId, KernelCommand};
use super::shape::{Outcome, Shape, explain};
use super::tessellator::mesh_of;
use super::timeline::Trouble;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;
use crate::viewport::sizes::position_of;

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
    let used = own.chain(command.tools().iter().copied());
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
        KernelCommand::ResizeBody { body, size, length } => {
            let body = there(body)?;
            body.shape.resize(body.contact.bounds, *size, *length)
        }
        KernelCommand::ScaleBody { body, factor } => {
            let body = there(body)?;
            let position = position_of(&body.mesh, &body.contact);
            body.shape.scaled(body.contact.bounds, position, *factor)
        }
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
            tools,
            operation,
        } => {
            let tools: Result<Vec<_>, _> = tools.iter().map(shape).collect();
            shape(body)?.combine(&tools?, *operation)
        }
        KernelCommand::DeleteBody { body } => {
            there(body)?;
            return Ok(None);
        }
        KernelCommand::StartHistory
        | KernelCommand::Undo
        | KernelCommand::Redo
        | KernelCommand::SwitchStep { .. }
        | KernelCommand::CheckFit { .. }
        | KernelCommand::ExportStep { .. }
        | KernelCommand::ExportStl { .. } => unreachable!("not an edit"),
    };
    shape.and_then(Body::new).map(Some).map_err(Trouble::Failed)
}

/// Puts what an edit made among the other bodies.
pub fn apply(command: &KernelCommand, made: Option<Rc<Body>>, bodies: &mut Bodies) {
    for tool in command.tools() {
        bodies.remove(tool);
    }
    let Some(body) = command.body() else {
        return;
    };
    match made {
        Some(made) => bodies.insert(body, made),
        None => bodies.remove(&body),
    };
}

#[cfg(test)]
mod tests {
    use glam::{DVec3, Vec3};

    use super::super::protocol::Boolean;
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::changes::{Change, Size};
    use crate::viewport::sizes::Sizes;

    const BODY: BodyId = BodyId(1);
    const TOOL: BodyId = BodyId(2);
    /// In millimetres. Meshes are in single precision.
    const CLOSE: f64 = 1e-4;

    fn made(commands: &[KernelCommand]) -> Rc<Body> {
        let mut bodies = Bodies::new();
        for command in commands {
            let made = work_out(command, &bodies).unwrap_or_else(|_| panic!("{command:?}"));
            apply(command, made, &mut bodies);
        }
        bodies.remove(&BODY).expect("made")
    }

    fn cuboid(body: BodyId, min: DVec3, size: DVec3) -> KernelCommand {
        let color = Vec3::ONE;
        KernelCommand::CreateBox {
            body,
            min,
            size,
            color,
        }
    }

    fn examples() -> Vec<Vec<KernelCommand>> {
        let rod = |axis: Axis| KernelCommand::CreateCylinder {
            body: BODY,
            base: DVec3::new(30.0, -12.0, 7.0),
            height: axis.direction() * 25.0,
            radius: 4.0,
            color: Vec3::ONE,
        };
        let outline = [[20.0, 0.0], [60.0, 0.0], [60.0, 30.0]];
        let ramp = KernelCommand::CreatePrism {
            body: BODY,
            outline: outline.map(|[y, z]| DVec3::new(-90.0, y, z)).into(),
            sweep: DVec3::X * 20.0,
            color: Vec3::ONE,
        };
        let block = cuboid(
            BODY,
            DVec3::new(-25.0, -25.0, 0.0),
            DVec3::new(50.0, 50.0, 30.0),
        );
        let joined = vec![
            block.clone(),
            cuboid(
                TOOL,
                DVec3::new(-10.0, -40.0, 10.0),
                DVec3::new(20.0, 80.0, 40.0),
            ),
            KernelCommand::BooleanOp {
                body: BODY,
                tools: vec![TOOL],
                operation: Boolean::Union,
            },
        ];
        let rods = Axis::ALL.map(|axis| vec![rod(axis)]);
        let mut examples = vec![vec![block], joined, vec![ramp]];
        examples.extend(rods);
        examples
    }

    /// Every point of a list, in an order that does not depend on how it was made.
    fn sorted(points: impl Iterator<Item = DVec3>) -> Vec<[i64; 3]> {
        let mut points: Vec<_> = points
            .map(|point| (point * 100.0).round().as_i64vec3().to_array())
            .collect();
        points.sort_unstable();
        points
    }

    #[test]
    fn what_is_shown_at_once_is_what_the_kernel_then_makes() {
        for example in examples() {
            let body = made(&example);
            let sizes = Sizes::of(&body.mesh, &body.contact);
            assert!(!sizes.sides.is_empty());
            let resized = sizes.sides.iter().flat_map(|side| {
                let length = side.size.within(sizes.bounds);
                [length + 12.5, side.least.midpoint(length)].map(|length| Change::Resize {
                    size: side.size,
                    length,
                })
            });
            let others = [
                Change::Move(DVec3::new(3.0, -7.0, 11.0)),
                Change::Scale(1.75),
                Change::Scale(0.25),
            ];
            for change in resized.chain(others) {
                let mut commands = example.clone();
                commands.push(change.command(BODY));
                let exact = made(&commands);
                let applied = change.apply(&body.mesh, &body.contact);
                let (mesh, contact) = applied.expect("something is left");
                let what = format!("{change:?} of {:?}", example.last());
                for end in 0..2 {
                    let [shown, exact] = [&contact, &exact.contact].map(|c| c.bounds[end]);
                    assert!(shown.abs_diff_eq(exact, CLOSE), "{what}: {shown} {exact}");
                    let shown = change.bounds(sizes.bounds, sizes.position)[end];
                    assert!(shown.abs_diff_eq(exact, CLOSE), "{what}: {shown} {exact}");
                }
                assert_eq!(contact.standing, exact.contact.standing, "{what}");
                let position = position_of(&mesh, &contact);
                let exactly = position_of(&exact.mesh, &exact.contact);
                assert!(position.abs_diff_eq(exactly, CLOSE), "{what}");
                let ends = |mesh: &Mesh| sorted(mesh.edges.iter().flat_map(|edge| edge.ends));
                assert_eq!(ends(&mesh), ends(&exact.mesh), "{what}");
                assert_eq!(mesh.rounds.len(), exact.mesh.rounds.len());
                for (shown, exact) in mesh.rounds.iter().zip(&exact.mesh.rounds) {
                    assert!((shown.radius - exact.radius).abs() < CLOSE, "{what}");
                }
                let is_round = matches!(
                    change,
                    Change::Resize {
                        size: Size::Diameter(_),
                        ..
                    } | Change::Scale(_)
                ) && !mesh.rounds.is_empty();
                // A bigger circle is made of more short lines.
                if !is_round {
                    let outline = |mesh: &Mesh| sorted(mesh.pieces().flat_map(|(_, ends)| ends));
                    assert_eq!(outline(&mesh), outline(&exact.mesh), "{what}");
                }
                let hit = mesh.bounds().expect("sorted");
                assert!(hit[0].cmple(contact.bounds[1]).all());
            }
        }
    }
}
