//! Carries out one edit on the bodies that there are, without changing any of them.

use std::collections::HashMap;
use std::rc::Rc;

use super::protocol::{BodyId, KernelCommand};
use super::shape::{Outcome, Shape, explain};
use super::tessellator::mesh_of;
use super::timeline::Trouble;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::mesh::Mesh;
use crate::viewport::rotation::Rotation;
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
        KernelCommand::RotateBody { body, rotation } => rotated(there(body)?, *rotation),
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

/// Turns a body, and puts it back on the floor if it has to stay there.
fn rotated(body: &Body, rotation: Rotation) -> Outcome<Shape> {
    let turned = body.shape.rotated(rotation)?;
    if !rotation.is_kept_on_floor(&body.contact) {
        return Ok(turned);
    }
    let turned = Body::new(turned)?;
    turned.shape.moved_by(turned.contact.to_floor())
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
    use std::slice;

    use glam::{DVec3, Vec3};

    use super::super::protocol::Boolean;
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::changes::{Change, End, Size};
    use crate::viewport::floor_contact::Standing;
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

    fn made_of(example: &[KernelCommand], changes: &[Change]) -> Rc<Body> {
        let changes = changes.iter().map(|change| change.command(BODY));
        made(&example.iter().cloned().chain(changes).collect::<Vec<_>>())
    }

    fn turn(axis: Axis, degrees: f64) -> Change {
        turn_about(None, axis, degrees)
    }

    fn turn_about(pivot: Option<DVec3>, axis: Axis, degrees: f64) -> Change {
        Change::Rotate(Rotation {
            axis,
            degrees,
            pivot,
        })
    }

    /// Two boards that make an L, which the box around does not show the middle of.
    fn bracket(min: DVec3) -> Vec<KernelCommand> {
        vec![
            cuboid(BODY, min, DVec3::new(80.0, 20.0, 10.0)),
            cuboid(TOOL, min + DVec3::Z * 10.0, DVec3::new(10.0, 20.0, 50.0)),
            KernelCommand::BooleanOp {
                body: BODY,
                tools: vec![TOOL],
                operation: Boolean::Union,
            },
        ]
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

    fn ends(body: &Body) -> Vec<DVec3> {
        body.mesh.edges.iter().flat_map(|edge| edge.ends).collect()
    }

    fn assert_stands_alike(one: &FloorContact, other: &FloorContact, what: &str) {
        let height = |contact: &FloorContact| match contact.standing {
            Standing::Touching => 0.0,
            Standing::Above(height) => height,
            Standing::Below(depth) => -depth,
        };
        let is_touching = |contact: &FloorContact| contact.standing == Standing::Touching;
        assert_eq!(is_touching(one), is_touching(other), "{what}");
        assert!((height(one) - height(other)).abs() < 1e-6, "{what}");
    }

    fn assert_same_place(one: &Body, other: &Body, what: &str) {
        let [one, other] = [one, other].map(ends);
        assert_eq!(one.len(), other.len(), "{what}");
        for (one, other) in one.iter().zip(&other) {
            assert!(one.abs_diff_eq(*other, 1e-6), "{what}: {one} {other}");
        }
    }

    #[test]
    fn a_turn_goes_anticlockwise_about_the_middle_and_is_exact() {
        let block = cuboid(
            BODY,
            DVec3::new(10.0, 20.0, 50.0),
            DVec3::new(30.0, 20.0, 10.0),
        );
        let middle = DVec3::new(25.0, 30.0, 55.0);
        let (half, to) = (DVec3::new(15.0, 10.0, 5.0), 0.5_f64.sqrt());
        for (axis, from, turned) in [
            (Axis::X, DVec3::Y, DVec3::Z),
            (Axis::Y, DVec3::Z, DVec3::X),
            (Axis::Z, DVec3::X, DVec3::Y),
        ] {
            let body = made_of(slice::from_ref(&block), &[turn(axis, 45.0)]);
            // The corner that is furthest along all of the axes goes this way.
            let across =
                half.dot(from) * (from + turned) * to + half.dot(turned) * (turned - from) * to;
            let corner = middle + half * axis.direction() + across;
            let is_there = |end: &DVec3| end.abs_diff_eq(corner, 1e-9);
            assert!(ends(&body).iter().any(is_there), "{axis:?} {corner}");
            let [min, max] = body.contact.bounds;
            assert!(min.midpoint(max).abs_diff_eq(middle, 1e-9), "{axis:?}");
        }
    }

    #[test]
    fn turning_there_and_back_changes_nothing() {
        for min in [DVec3::ZERO, DVec3::new(300.0, -40.0, 25.0)] {
            let bracket = bracket(min);
            let before = made(&bracket);
            for axis in Axis::ALL {
                for turns in [&[45.0, -45.0][..], &[90.0; 4], &[300.0, 60.0]] {
                    let turns: Vec<_> = turns.iter().map(|&by| turn(axis, by)).collect();
                    let after = made_of(&bracket, &turns);
                    let what = format!("{turns:?} from {min}");
                    assert_same_place(&before, &after, &what);
                    assert_stands_alike(&after.contact, &before.contact, &what);
                }
            }
        }
    }

    #[test]
    fn only_a_body_on_the_floor_stays_there_when_tipped() {
        for (height, stands_on) in [(0.0, true), (25.0, false), (-4.0, false)] {
            let bracket = bracket(DVec3::Z * height);
            let middle = |body: &Body| body.shape.solid.center();
            let before = middle(&made(&bracket));
            for axis in Axis::ALL {
                for degrees in [30.0, 90.0, -115.0] {
                    let after = made_of(&bracket, &[turn(axis, degrees)]);
                    let is_touching = after.contact.standing == Standing::Touching;
                    let what = format!("{axis:?} {degrees} from {height}");
                    assert!(is_touching || !stands_on, "{what}");
                    let moved = middle(&after) - before;
                    assert!(moved.truncate().length() < 1e-9, "{what}: {moved}");
                    assert!(moved.z.abs() < 1e-9 || stands_on, "{what}: {moved}");
                }
            }
        }
    }

    #[test]
    fn a_turned_body_is_shown_at_once_as_the_kernel_then_makes_it() {
        let mut examples = examples();
        examples.push(bracket(DVec3::ZERO));
        examples.push(bracket(DVec3::new(900.0, -700.0, 0.0)));
        examples.push(bracket(DVec3::new(30.0, 10.0, 12.0)));
        let long_board = DVec3::new(600.0, 40.0, 20.0);
        examples.push(vec![cuboid(BODY, DVec3::new(-310.0, 7.3, 0.0), long_board)]);
        for example in examples {
            let body = made(&example);
            for (axis, degrees) in Axis::ALL
                .into_iter()
                .flat_map(|axis| [30.0, 90.0, -45.0, 195.0].map(|by| (axis, by)))
            {
                let change = turn(axis, degrees);
                let what = format!("{change:?} of {:?}", example.last());
                let exact = made_of(&example, &[change]);
                let shown = change.apply(&body.mesh, &body.contact);
                let (mesh, contact) = shown.expect("something is left");
                // Single precision is less fine this far from the origin.
                let close = CLOSE * if example.len() > 1 { 5.0 } else { 1.0 };
                let ends = |mesh: &Mesh| mesh.edges.iter().flat_map(|edge| edge.ends).collect();
                let points = |mesh: &Mesh| {
                    mesh.vertices
                        .iter()
                        .map(|v| v.position.as_dvec3())
                        .collect()
                };
                let looks = |mesh: &Mesh| mesh.edges.iter().flat_map(|edge| edge.faces).collect();
                let normals =
                    |mesh: &Mesh| mesh.vertices.iter().map(|v| v.normal.as_dvec3()).collect();
                let outline = |mesh: &Mesh| {
                    mesh.outline
                        .iter()
                        .map(|end| end.position.as_dvec3())
                        .collect()
                };
                let rounds =
                    |mesh: &Mesh| mesh.rounds.iter().flat_map(|round| round.ends).collect();
                type Parts<'a> = (&'a str, &'a dyn Fn(&Mesh) -> Vec<DVec3>, f64);
                let parts: [Parts<'_>; 6] = [
                    ("edges", &ends, 1e-6),
                    ("rounds", &rounds, 1e-6),
                    ("looks", &looks, 1e-6),
                    ("points", &points, close),
                    ("normals", &normals, 1e-5),
                    ("outline", &outline, close),
                ];
                for (name, part, close) in parts {
                    let [shown, exact] = [part(&mesh), part(&exact.mesh)];
                    assert_eq!(shown.len(), exact.len(), "{name} {what}");
                    for (shown, exact) in shown.iter().zip(&exact) {
                        assert!(
                            shown.abs_diff_eq(*exact, close),
                            "{name} {what}: {shown} {exact}"
                        );
                    }
                }
                assert_stands_alike(&contact, &exact.contact, &what);
                assert!(!contact.corners.is_empty(), "{what}");
                if !matches!(contact.standing, Standing::Below(_)) {
                    // Where the floor cuts through, that is one line for each triangle it only grazes.
                    let [shown, exact] = [&contact, &exact.contact].map(|c| c.outline.len());
                    assert_eq!(shown, exact, "{what}");
                }
                for end in 0..2 {
                    let [shown, exact] = [&contact, &exact.contact].map(|c| c.bounds[end]);
                    assert!(shown.abs_diff_eq(exact, 1e-6), "{what}: {shown} {exact}");
                }
                let [shown, exact] = [&mesh, &exact.mesh].map(|mesh| mesh.middle.expect("known"));
                assert!(shown.abs_diff_eq(exact, 1e-6), "{what}: {shown} {exact}");
            }
        }
    }

    #[test]
    fn a_pivot_of_its_own_stays_exactly_where_it_is() {
        // A corner of the bracket that is on the floor, one high up, and a point beside it.
        for pivot in [[80.0, 0.0, 0.0], [10.0, 20.0, 60.0], [-300.0, 7.5, 30.0]].map(DVec3::from) {
            let bracket = bracket(DVec3::ZERO);
            let before = made(&bracket);
            let offset = pivot - before.shape.solid.center();
            for axis in Axis::ALL {
                let change = turn_about(Some(offset), axis, 35.0);
                let after = made_of(&bracket, &[change]);
                for (from, to) in ends(&before).iter().zip(&ends(&after)) {
                    let [from, to] = [from, to].map(|end| end - pivot);
                    assert!((from.length() - to.length()).abs() < 1e-9);
                    let along = axis.direction();
                    assert!((from.dot(along) - to.dot(along)).abs() < 1e-9);
                }
                let shown = change.apply(&before.mesh, &before.contact).expect("left");
                assert_stands_alike(&shown.1, &after.contact, &format!("{axis:?} {pivot}"));
                for (shown, exact) in shown.0.edges.iter().zip(&after.mesh.edges) {
                    assert!(shown.ends[0].abs_diff_eq(exact.ends[0], 1e-6));
                }
            }
        }
    }

    #[test]
    fn after_a_quarter_turn_sizes_can_be_changed_as_before() {
        for axis in Axis::ALL {
            let block = cuboid(
                BODY,
                DVec3::new(3.0, 4.0, 0.0),
                DVec3::new(30.0, 20.0, 10.0),
            );
            let longer = Change::Resize {
                size: Size::Along(Axis::X, End::Max),
                length: 55.0,
            };
            let body = made_of(slice::from_ref(&block), &[turn(axis, 90.0), longer]);
            let [min, max] = body.contact.bounds;
            assert!((max.x - min.x - 55.0).abs() < 1e-9, "{axis:?}");
        }
    }

    #[test]
    fn a_merged_body_keeps_its_faces_and_edges_when_turned_or_moved() {
        let bracket = bracket(DVec3::ZERO);
        let numbers = |body: &Body| {
            let faces = body.mesh.vertices.iter().map(|vertex| vertex.face);
            let edges = body.mesh.outline.iter().map(|end| end.edge);
            (faces.collect::<Vec<_>>(), edges.collect::<Vec<_>>())
        };
        let before = numbers(&made(&bracket));
        for change in [turn(Axis::Y, 30.0), Change::Move(DVec3::X)] {
            assert_eq!(numbers(&made_of(&bracket, &[change])), before);
        }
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
