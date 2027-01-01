//! Carries out one edit on the bodies that there are, without changing any of them.

use std::cell::OnceCell;
use std::collections::{HashMap, HashSet};
use std::ops::Deref;
use std::rc::Rc;

use glam::DVec3;

use super::cutting;
use super::parts::Assemblies;
use super::protocol::{BodyId, KernelCommand, Placed, StepId};
use super::shape::{Outcome, Shape, explain};
use super::tessellator::{draft_of, drafts_of, mesh_of, meshes_of};
use super::timeline::Trouble;
use crate::viewport::changes::Change;
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::frame::OwnBox;
use crate::viewport::mesh::Mesh;
use crate::viewport::mirror::Mirror;
use crate::viewport::rotation::Rotation;
use crate::viewport::sizes::position_of;
use crate::viewport::wedge::NOT_A_WEDGE;

/// Everything standing at some point in time. Bodies are shared with other points in time.
pub type Bodies = HashMap<BodyId, Rc<Body>>;

pub struct Body {
    pub shape: Shape,
    /// Which of several holes took something out of it, if it is what a cut left.
    pub cut_by: HashSet<usize>,
    drawn: OnceCell<Drawn>,
}

/// What a body looks like.
pub struct Drawn {
    pub mesh: Mesh,
    pub contact: FloorContact,
}

impl Deref for Body {
    type Target = Drawn;

    /// Draws it if that was put off. [`draw`] finds out beforehand whether that is possible.
    fn deref(&self) -> &Drawn {
        self.drawn.get_or_init(|| {
            let drawn = mesh_of(&self.shape).map_err(explain);
            let drawn = drawn.and_then(|mesh| Drawn::new(&self.shape, mesh));
            drawn.unwrap_or_else(|reason| panic!("A body cannot be drawn: {reason}"))
        })
    }
}

impl Drawn {
    fn new(shape: &Shape, mesh: Mesh) -> Outcome<Self> {
        shape.check_blends(&mesh)?;
        let contact = FloorContact::of(&mesh).ok_or(NOTHING_LEFT)?;
        Ok(Self { mesh, contact })
    }
}

const NOTHING_LEFT: &str = "Nothing would be left of the body.";
const NOT_A_TIMBER: &str = "Only an object with square sides all along it can be mitred.";

impl Body {
    /// Keeps a shape once it has proved that it can be drawn.
    pub fn new(shape: Shape) -> Outcome<Rc<Self>> {
        let mesh = mesh_of(&shape).map_err(explain)?;
        Self::drawn(shape, mesh)
    }

    fn drawn(shape: Shape, mesh: Mesh) -> Outcome<Rc<Self>> {
        let drawn = Drawn::new(&shape, mesh)?;
        Ok(Self::with(shape, drawn.into()))
    }

    /// What several holes leave of a body. It is not drawn yet, as another cut may come right after.
    pub fn left(shape: Shape, cut_by: HashSet<usize>) -> Rc<Self> {
        Rc::new(Self {
            shape,
            cut_by,
            drawn: OnceCell::new(),
        })
    }

    fn with(shape: Shape, drawn: OnceCell<Drawn>) -> Rc<Self> {
        Rc::new(Self {
            shape,
            cut_by: HashSet::new(),
            drawn,
        })
    }

    fn copied(&self, placed: Placed) -> Outcome<Rc<Self>> {
        match placed {
            Placed::Beside(by) => self.beside(by),
            Placed::Mirrored(mirror) => Self::new(self.mirrored(mirror)?),
        }
    }

    fn mirrored(&self, mirror: Mirror) -> Outcome<Shape> {
        self.shape.mirrored(mirror.axis, mirror.at(&self.contact))
    }

    /// Another one like it, so far away from it. What is drawn goes along, as working that out again
    /// would take longer than all of the rest.
    fn beside(&self, by: DVec3) -> Outcome<Rc<Self>> {
        let shape = self.shape.duplicate(by)?;
        let drawn = Change::Move(by).apply(&self.mesh, &self.contact);
        let (mesh, contact) = drawn.ok_or(NOTHING_LEFT)?;
        Ok(Self::with(shape, Drawn { mesh, contact }.into()))
    }
}

/// Draws all the bodies that have not been yet, at the same time. If one of them cannot be, this says
/// which and why.
pub fn draw<'a>(
    bodies: impl IntoIterator<Item = (&'a BodyId, &'a Rc<Body>)>,
) -> Result<(), (BodyId, String)> {
    let bodies = bodies.into_iter();
    let bodies: Vec<_> = bodies.filter(|(_, it)| it.drawn.get().is_none()).collect();
    let shapes: Vec<_> = bodies.iter().map(|(_, body)| &body.shape).collect();
    for ((id, body), mesh) in bodies.into_iter().zip(meshes_of(&shapes)) {
        let drawn = mesh.map_err(explain);
        let drawn = drawn.and_then(|mesh| Drawn::new(&body.shape, mesh));
        let drawn = drawn.map_err(|reason| (*id, reason))?;
        body.drawn.get_or_init(|| drawn);
    }
    Ok(())
}

/// Draws bodies less finely, only to be shown until the next edit is tried.
pub fn drafts<'a>(
    bodies: impl IntoIterator<Item = (BodyId, &'a Rc<Body>)>,
) -> Outcome<Vec<(BodyId, Drawn)>> {
    let (ids, bodies): (Vec<_>, Vec<_>) = bodies.into_iter().unzip();
    let shapes: Vec<_> = bodies.iter().map(|body| &body.shape).collect();
    let drawn = bodies.iter().zip(drafts_of(&shapes));
    let drawn = drawn.map(|(body, mesh)| Drawn::new(&body.shape, mesh.map_err(explain)?));
    ids.into_iter()
        .zip(drawn)
        .map(|(id, drawn)| Ok((id, drawn?)))
        .collect()
}

/// Every body that an edit makes, changes or uses up. There is nothing left of the last.
pub type Made = Result<Vec<(BodyId, Option<Rc<Body>>)>, Trouble>;

/// The bodies that an edit is worked out from, where they are there.
pub fn inputs(command: &KernelCommand, bodies: &Bodies) -> Vec<Option<Rc<Body>>> {
    let numbers = command.numbers();
    numbers.map(|body| bodies.get(&body).cloned()).collect()
}

/// Works out what an edit makes, which depends on nothing but its number and its [`inputs`]. What those were merged
/// from is only another way to look at them.
pub fn work_out(
    step: StepId,
    command: &KernelCommand,
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Made {
    if let KernelCommand::CutWith(cut) = command {
        return cutting::carry_out((step, cut), bodies, assemblies);
    }
    if let Some((of, copies)) = command.copies() {
        let original = bodies.get(&of).ok_or(Trouble::Resting)?;
        let made = copies.into_iter().map(|(body, placed)| {
            let copy = original.copied(placed).map_err(Trouble::Failed)?;
            Ok((body, Some(copy)))
        });
        return made.collect();
    }
    let Some(body) = command.body() else {
        return Ok(Vec::new());
    };
    let leaves_it = matches!(
        command,
        KernelCommand::RenameBody { .. } | KernelCommand::ChangeHole(_)
    );
    let made = if leaves_it {
        // The very same one, so that nothing after it has to be worked out again.
        Some(bodies.get(&body).cloned().ok_or(Trouble::Resting)?)
    } else {
        let shape = shape_after(command, bodies)?;
        let made = shape.map(Body::new).transpose();
        made.map_err(Trouble::Failed)?
    };
    let used_up = command.tools().iter().map(|&tool| (tool, None));
    Ok([(body, made)].into_iter().chain(used_up).collect())
}

/// Works out what an edit would make, only to be shown until the next one is tried.
pub fn try_out(command: &KernelCommand, bodies: &Bodies) -> Result<Option<Rc<Body>>, Trouble> {
    let shape = shape_after(command, bodies)?;
    let body = shape.map(|shape| {
        let mesh = draft_of(&shape).map_err(explain)?;
        Body::drawn(shape, mesh)
    });
    body.transpose().map_err(Trouble::Failed)
}

fn shape_after(command: &KernelCommand, bodies: &Bodies) -> Result<Option<Shape>, Trouble> {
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
        KernelCommand::ResizeBody {
            body,
            size,
            length,
            keeps_raised,
            ..
        } => {
            let body = there(body)?;
            let own = OwnBox::of(&body.mesh, &body.contact);
            let own = if *keeps_raised { own } else { own.all_one() };
            body.shape.resize(&own, *size, *length)
        }
        KernelCommand::ScaleBody { body, factor } => {
            let body = there(body)?;
            let position = position_of(&body.mesh, &body.contact);
            body.shape.scaled(body.contact.bounds, position, *factor)
        }
        KernelCommand::RotateBody { body, rotation } => rotated(there(body)?, *rotation),
        KernelCommand::MitreEnd { body, mitre } => {
            let body = there(body)?;
            let own = OwnBox::of(&body.mesh, &body.contact);
            let mitred = mitre.applied(&body.mesh, &own).ok_or(NOT_A_TIMBER);
            mitred
                .map_err(Into::into)
                .and_then(|to| body.shape.reseated(&own, &to))
        }
        KernelCommand::SlopeBody { body, slope } => {
            let body = there(body)?;
            let own = OwnBox::of(&body.mesh, &body.contact).all_one();
            match slope.applied(&body.mesh, &own) {
                Some((size, length)) => body.shape.resize(&own, size, length),
                None => Err(NOT_A_WEDGE.into()),
            }
        }
        KernelCommand::SetMaterial { body, coat } => {
            let body = there(body)?;
            let own = OwnBox::of(&body.mesh, &body.contact);
            body.shape.coated(&own, *coat)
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
        KernelCommand::BlendEdges { body, blending } => shape(body)?.blend(blending),
        KernelCommand::ReblendEdges {
            body,
            which,
            blend,
            size,
        } => shape(body)?.reblend(which, *blend, *size),
        KernelCommand::SharpenEdges { body, which } => shape(body)?.sharpen(which),
        KernelCommand::HollowBody { body, hollowing } => shape(body)?.hollow(hollowing),
        KernelCommand::BooleanOp {
            body,
            tools,
            operation,
        } => {
            let marked = |tool| Ok(shape(tool)?.marked(tool));
            let tools: Vec<_> = tools.iter().map(marked).collect::<Result<_, Trouble>>()?;
            shape(body)?.combine(&tools.iter().collect::<Vec<_>>(), *operation)
        }
        KernelCommand::MirrorBody { body, mirror, .. } => there(body)?.mirrored(*mirror),
        KernelCommand::DeleteBody { body } => {
            there(body)?;
            return Ok(None);
        }
        KernelCommand::RenameBody { .. }
        | KernelCommand::DuplicateBody { .. }
        | KernelCommand::RepeatBody { .. }
        | KernelCommand::CutWith(_)
        | KernelCommand::ChangeHole(_)
        | KernelCommand::NewProject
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
        | KernelCommand::ExportStl { .. } => unreachable!("no change of shape"),
    };
    shape.map(Some).map_err(Trouble::Failed)
}

/// Turns a body, and puts it back on the floor if it has to stay there.
fn rotated(body: &Body, rotation: Rotation) -> Outcome<Shape> {
    let pivot = rotation.pivot_on(&body.mesh, &body.contact);
    let turned = body.shape.rotated(rotation, pivot)?;
    if rotation.lifted.is_none() && !rotation.is_kept_on_floor(&body.contact) {
        return Ok(turned);
    }
    let turned = Body::new(turned)?;
    let lift = rotation.lift(&body.contact, turned.contact.bounds);
    turned.shape.moved_by(DVec3::Z * lift)
}

/// Puts what an edit made among the other bodies.
pub fn apply(made: Vec<(BodyId, Option<Rc<Body>>)>, bodies: &mut Bodies) {
    for (body, made) in made {
        match made {
            Some(made) => bodies.insert(body, made),
            None => bodies.remove(&body),
        };
    }
}

#[cfg(test)]
mod tests {
    use std::collections::{BTreeMap, BTreeSet};
    use std::f64::consts::PI;
    use std::slice;

    use glam::Vec3;

    use super::super::protocol::{Boolean, CutOut, CutSite};
    use super::super::shape::IN_THE_WAY;
    use super::*;
    use crate::shape_maker::SIZE_LIMITS;
    use crate::viewport::axes::{Axis, WorkPlane};
    use crate::viewport::blends::{self, Blend, Blending};
    use crate::viewport::box_edges::Edge;
    use crate::viewport::camera::Camera;
    use crate::viewport::changes::{End, Size};
    use crate::viewport::cuts::Cut;
    use crate::viewport::drawing::{Drawing, Figure, Pull};
    use crate::viewport::finish::{Coat, Finish, Material};
    use crate::viewport::floor_contact::Standing;
    use crate::viewport::joins;
    use crate::viewport::measured;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::sizes::{Listed, Sizes};
    use crate::viewport::surroundings::Surroundings;
    use crate::viewport::timber::{Mitre, Mitres, TOO_SHORT, Timber};
    use crate::viewport::wedge::Steepness;

    const BODY: BodyId = BodyId(1);
    const TOOL: BodyId = BodyId(2);
    /// In millimetres. Meshes are in single precision.
    const CLOSE: f64 = 1e-4;

    fn made(commands: &[KernelCommand]) -> Rc<Body> {
        carried_out(commands, Bodies::new())
    }

    /// What some changes make of a body that is there already. Bodies that were joined take long
    /// to make, so a test of many changes makes its body once.
    fn after(body: &Rc<Body>, changes: &[Change]) -> Rc<Body> {
        let changes: Vec<_> = changes.iter().map(|change| change.command(BODY)).collect();
        carried_out(&changes, Bodies::from([(BODY, Rc::clone(body))]))
    }

    fn carried_out(commands: &[KernelCommand], mut bodies: Bodies) -> Rc<Body> {
        for command in commands {
            let made = work_out(StepId(0), command, &bodies, &Assemblies::default());
            let made = made.unwrap_or_else(|trouble| match trouble {
                Trouble::Failed(reason) => panic!("{reason} {command:?}"),
                Trouble::Resting => panic!("nothing there for {command:?}"),
            });
            apply(made, &mut bodies);
        }
        bodies.remove(&BODY).expect("made")
    }

    fn made_of(example: &[KernelCommand], changes: &[Change]) -> Rc<Body> {
        after(&made(example), changes)
    }

    fn turn(axis: Axis, degrees: f64) -> Change {
        turn_about(None, axis, degrees)
    }

    fn turn_about(pivot: Option<DVec3>, axis: Axis, degrees: f64) -> Change {
        Change::Rotate(Rotation {
            axis,
            degrees,
            pivot,
            held: None,
            lifted: None,
        })
    }

    /// Ways to leave a body standing at an angle.
    fn tilts() -> Vec<Vec<Change>> {
        vec![
            vec![turn(Axis::X, 30.0)],
            vec![turn(Axis::Y, 45.0)],
            vec![turn(Axis::Z, 60.0)],
            vec![turn(Axis::Z, 30.0), turn(Axis::X, 20.0)],
            vec![turn(Axis::Y, -115.0), turn(Axis::Z, 200.0)],
        ]
    }

    #[test]
    fn a_body_that_was_pulled_to_another_really_touches_it_and_lines_up() {
        let size = DVec3::new(30.0, 20.0, 12.0);
        for turns in tilts() {
            let example = [cuboid(BODY, DVec3::ZERO, size)];
            let still = made_of(&example, &turns);
            let away = Change::Move(DVec3::new(70.3, 41.7, 0.0));
            let turned_away: Vec<_> = turns.iter().copied().chain([away]).collect();
            let moving = made_of(&example, &turned_away);
            // A little off from right beside it.
            let there = still.mesh.frame.direction(Axis::Y) * size.y;
            let off = DVec3::new(0.4, -0.3, 0.2);
            let from = position_of(&moving.mesh, &moving.contact);
            let wanted = position_of(&still.mesh, &still.contact) + there + off;
            let others = [(0, (&still.mesh, &still.contact))];
            let around = Surroundings::new((&moving.mesh, &moving.contact), from, others);
            for plane in WorkPlane::ALL {
                let ways = plane.axes().map(Axis::direction);
                let pulled = around.pull(wanted, &ways, &DVec3::length);
                let pulled = pulled.expect("near enough");
                assert!(pulled.free.is_empty(), "{turns:?} {plane:?}: {pulled:?}");
                let by = Change::Move(pulled.to - from);
                // Being shown there must not make it go anywhere else.
                let (mesh, contact) = by.apply(&moving.mesh, &moving.contact).expect("moved");
                let place = position_of(&mesh, &contact);
                let shown = Surroundings::new((&mesh, &contact), place, others);
                let again = shown
                    .pull(wanted, &ways, &DVec3::length)
                    .expect("near enough");
                assert!(
                    again.to.abs_diff_eq(pulled.to, 1e-9),
                    "{again:?} {pulled:?}"
                );
                let changes: Vec<_> = turned_away.iter().copied().chain([by]).collect();
                let moved = made_of(&example, &changes);
                let one = (&moved.mesh, &moved.contact);
                let joins = joins::between(one, (&still.mesh, &still.contact));
                let position = position_of(&moved.mesh, &moved.contact);
                assert!(position.abs_diff_eq(pulled.to, 1e-9));
                let around = Surroundings::new(one, position, others);
                let in_line = around.in_line(&ways);
                let planes = joins.iter().filter(|join| join.is_touching()).count() + in_line.len();
                let is_on_floor = position.z.abs() < 1e-9;
                assert!(
                    planes + usize::from(is_on_floor) >= 2,
                    "{turns:?} {plane:?}"
                );
            }
        }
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

    /// Something drawn on a level side of a body, which becomes a piece of its own if it stands out.
    fn draw(
        cutter: BodyId,
        on: BodyId,
        at: [f64; 3],
        (figure, pull): (Figure, f64),
    ) -> KernelCommand {
        let site = CutSite {
            body: on,
            board: None,
        };
        let drawing = Drawing {
            ways: DVec3::AXES,
            middle: at.into(),
            figure,
            pull: Pull::By(pull),
        };
        KernelCommand::CutWith(CutOut {
            cutter,
            from: vec![site],
            clearance: None,
            drawn: Some(drawing.into()),
            is_separate: true,
            reshaped: Vec::new(),
            rows: Vec::new(),
        })
    }

    /// A piece of its own with this outline that may have small holes from its top down, this far along X.
    fn drawn_out(figure: Figure, holes: &[f64]) -> Vec<KernelCommand> {
        let size = DVec3::new(90.0, 60.0, 10.0);
        let mut all = vec![
            cuboid(TOOL, DVec3::new(-20.0, -30.0, 0.0), size),
            draw(BODY, TOOL, [25.0, 0.0, 10.0], (figure, 12.0)),
            KernelCommand::DeleteBody { body: TOOL },
        ];
        let round = Figure::Circle { radius: 4.0 };
        let holes = (5..).zip(holes);
        all.extend(holes.map(|(cutter, x)| {
            draw(
                BodyId(cutter),
                BODY,
                [*x, 0.0, 22.0],
                (round.clone(), -15.0),
            )
        }));
        all
    }

    /// A piece with round ends that may have a hole in one of those, and one in the middle.
    fn link(is_drilled: bool) -> Vec<KernelCommand> {
        let holes: &[f64] = if is_drilled { &[50.0, 27.0] } else { &[] };
        drawn_out(Figure::Slot([80.0, 30.0]), holes)
    }

    #[test]
    fn a_piece_with_equal_sides_keeps_them_equal_at_every_size() {
        for (sides, has_point_down, turns, holes) in [
            (3, false, vec![], &[25.0][..]),
            (3, true, vec![turn(Axis::X, 90.0)], &[25.5]),
            (4, false, vec![turn(Axis::Z, 30.0)], &[]),
            (
                5,
                false,
                vec![turn(Axis::Y, 90.0), turn(Axis::X, 20.0)],
                &[27.0],
            ),
            (
                6,
                false,
                vec![turn(Axis::X, -90.0), turn(Axis::Y, 30.0)],
                &[25.0],
            ),
            (
                12,
                true,
                vec![turn(Axis::Z, 30.0), turn(Axis::Y, 20.0)],
                &[],
            ),
        ] {
            let drawn = Polygon {
                sides,
                across: 30.0,
                has_point_down,
            };
            let commands = drawn_out(Figure::Polygon(drawn), holes);
            let body = made_of(&commands, &turns);
            let sizes = Sizes::of(&body.mesh, &body.contact);
            assert!(sizes.listed().iter().flatten().all(|size| size.can_change));
            let middle_at = |body: &Body| {
                let own = OwnBox::of(&body.mesh, &body.contact);
                let polygon = own.polygon.expect("equal sides");
                let at = own.middle_of(polygon).extend(own.reach[0].z);
                (polygon, own.frame.to_world(at))
            };
            let (before, was) = middle_at(&body);
            assert!((before.across - 30.0).abs() < 1e-9);
            let numbers = |body: &Body| {
                let faces = body.shape.names.faces.values().copied();
                faces.collect::<BTreeSet<_>>()
            };
            for axis in [Axis::X, Axis::Y] {
                for factor in [1.7, 0.8] {
                    let what = format!("{axis:?} {factor} {drawn:?} after {turns:?}");
                    let change = Change::Resize {
                        size: Size::Across(axis),
                        called: axis,
                        length: sizes.own.size(axis) * factor,
                    };
                    let other = after(&body, &[change]);
                    let (polygon, is) = middle_at(&other);
                    assert_eq!(
                        (polygon.sides, polygon.has_point_down),
                        (sides, has_point_down)
                    );
                    assert!((polygon.across - 30.0 * factor).abs() < 1e-9, "{what}");
                    let drilled = holes.len() as f64 * PI * 16.0;
                    let volume = (polygon.area() - drilled) * 12.0;
                    let is_volume = other.shape.solid.volume();
                    assert!((is_volume - volume).abs() < 1e-6 * volume, "{what}");
                    // It only goes up, for as much as it takes to stay on what it lies on.
                    assert!((is - was).truncate().length() < 1e-9, "{what}");
                    let lowest = [&body, &other].map(|body| body.contact.bounds[0].z);
                    assert!((lowest[0] - lowest[1]).abs() < 1e-9, "{what}: {lowest:?}");
                    assert_eq!(numbers(&other), numbers(&body), "{what}");
                }
            }
            assert_shown_as_made(&commands, &turns);
        }
    }

    #[test]
    fn what_only_looks_like_a_polygon_still_has_sizes_of_its_own() {
        let square = drawn_out(Figure::Rectangle([30.0, 30.0]), &[]);
        let nut = Polygon {
            sides: 6,
            across: 30.0,
            has_point_down: false,
        };
        // One that is not as it was drawn any more, with a corner gone.
        let mut cut = drawn_out(Figure::Polygon(nut), &[]);
        let notch = Figure::Rectangle([10.0, 10.0]);
        cut.push(draw(BodyId(5), BODY, [40.0, 0.0, 22.0], (notch, -15.0)));
        for (commands, is_even) in [(square, false), (cut, true)] {
            let body = made(&commands);
            assert!(body.mesh.polygon.is_none());
            assert_eq!(body.shape.names.polygon.is_some(), is_even);
        }
    }

    #[test]
    fn a_piece_with_round_ends_keeps_them_round_at_every_size() {
        for (turns, is_drilled) in [
            (vec![], false),
            (vec![turn(Axis::X, 90.0)], true),
            (vec![turn(Axis::Z, 30.0), turn(Axis::Y, 20.0)], true),
        ] {
            let body = made_of(&link(is_drilled), &turns);
            let sizes = Sizes::of(&body.mesh, &body.contact);
            assert_eq!(sizes.sides.len(), 6, "{turns:?}");
            let volume = |[x, y, z]: [f64; 3]| {
                let holes = if is_drilled { 2.0 * PI * 16.0 } else { 0.0 };
                ((x - y) * y + PI * y * y / 4.0 - holes) * z
            };
            for (axis, end, length, to) in [
                (Axis::X, End::Max, 100.0, [100.0, 30.0, 12.0]),
                (Axis::X, End::Min, 65.0, [65.0, 30.0, 12.0]),
                (Axis::Y, End::Max, 44.0, [80.0, 44.0, 12.0]),
                (Axis::Y, End::Min, 14.0, [80.0, 14.0, 12.0]),
                (Axis::Z, End::Max, 25.0, [80.0, 30.0, 25.0]),
            ] {
                let what = format!("{axis:?} {end:?} {length} after {turns:?}");
                let own = sizes.own;
                let change = Change::Resize {
                    size: Size::Along(axis, end),
                    called: axis,
                    length,
                };
                let other = after(&body, &[change]);
                let round = other.mesh.round_ends.expect("round ends");
                assert_eq!((round.along, round.across), (Axis::X, Axis::Y), "{what}");
                let now = OwnBox::of(&other.mesh, &other.contact);
                let expected = own.with_length(axis, end, length);
                for ends in [[End::Min; 3], [End::Max; 3]] {
                    let [is, wanted] = [now, expected].map(|own| own.corner(ends));
                    assert!(is.abs_diff_eq(wanted, 1e-6), "{what}: {is} {wanted}");
                }
                let is = other.shape.solid.volume();
                assert!((is - volume(to)).abs() < 1e-6 * is, "{what}: {is}");
                let numbers = |body: &Body| {
                    let faces: BTreeSet<_> = body.shape.names.faces.values().copied().collect();
                    let edges: BTreeSet<_> = body.shape.names.edges.values().copied().collect();
                    (faces, edges.len())
                };
                assert_eq!(numbers(&other), numbers(&body), "{what}");
                // A hole in the middle of a round end stays there, and one between them halfway across.
                let holes = other.mesh.rounds.iter().filter(|round| round.is_hole);
                let mut depths: Vec<_> = holes
                    .map(|hole| {
                        let middle = hole.ends[0];
                        let half = now.depth(middle, Axis::Y, End::Max) - to[1] / 2.0;
                        assert!(half.abs() < 1e-6, "{what}: {half}");
                        now.depth(middle, Axis::X, End::Max)
                    })
                    .collect();
                depths.sort_by(f64::total_cmp);
                if let Some(first) = depths.first() {
                    assert!((first - to[1] / 2.0).abs() < 1e-6, "{what}: {depths:?}");
                }
                if let Some((mesh, contact)) = change.apply(&body.mesh, &body.contact) {
                    assert!(axis != Axis::Y);
                    assert_same_outline(&mesh, &other.mesh, &what);
                    let shown = OwnBox::of(&mesh, &contact);
                    for ends in [[End::Min; 3], [End::Max; 3]] {
                        assert!(shown.corner(ends).abs_diff_eq(now.corner(ends), 1e-6));
                    }
                } else {
                    assert_eq!(axis, Axis::Y, "only the kernel can tell");
                }
            }
        }
        let body = made(&link(true));
        let refused = |axis, length| {
            let own = body.shape.own_box();
            let refused = body.shape.resize(&own, Size::Along(axis, End::Max), length);
            refused.err().expect("too far")
        };
        let too_short = "It has to be longer than its width of 30 mm for its ends to stay round.";
        assert_eq!(refused(Axis::X, 30.0), too_short);
        let too_wide = "It has to be narrower than its length of 80 mm for its ends to stay round.";
        assert_eq!(refused(Axis::Y, 80.0), too_wide);
        assert_eq!(refused(Axis::X, 45.0), IN_THE_WAY, "of the other hole");
    }

    /// How long each of the lines to measure a body along is, to the nearest hundredth, without repeats.
    fn measured_from(body: &Body, eye: [f64; 3]) -> Vec<f64> {
        let camera = Camera::looking_at(body.shape.solid.center(), eye.into());
        let edges = measured::edges(&body.mesh, &camera).into_iter();
        let mut lengths: Vec<_> = edges
            .map(|edge| (edge.length() * 100.0).round() / 100.0)
            .collect();
        lengths.sort_by(f64::total_cmp);
        lengths.dedup();
        lengths
    }

    #[test]
    fn what_is_round_at_its_ends_is_measured_over_all_of_it() {
        let eye = [200.0, -300.0, 150.0];
        let link = made_of(&link(true), &[turn(Axis::Z, 30.0)]);
        assert_eq!(measured_from(&link, eye), [12.0, 30.0, 80.0]);
        // The same as a pocket in a board, but for how deep it is, and as part of one.
        for (pull, expected) in [
            (-5.0, vec![12.0, 30.0, 60.0, 80.0, 90.0]),
            (7.0, vec![7.0, 12.0, 30.0, 60.0, 80.0, 90.0]),
        ] {
            let size = DVec3::new(90.0, 60.0, 12.0);
            let from = vec![CutSite {
                body: BODY,
                board: None,
            }];
            let drawing = Drawing {
                ways: DVec3::AXES,
                middle: DVec3::new(45.0, 30.0, 12.0),
                figure: Figure::Slot([80.0, 30.0]),
                pull: Pull::By(pull),
            };
            let cut = KernelCommand::CutWith(CutOut {
                cutter: TOOL,
                from,
                clearance: None,
                drawn: Some(drawing.into()),
                is_separate: false,
                reshaped: Vec::new(),
                rows: Vec::new(),
            });
            let board = made(&[cuboid(BODY, DVec3::ZERO, size), cut]);
            assert_eq!(measured_from(&board, eye), expected, "{pull}");
        }
    }

    fn coat(body: BodyId, material: Material, along: Axis) -> KernelCommand {
        let called = along;
        let coat = Coat {
            material,
            along,
            called,
        };
        KernelCommand::SetMaterial { body, coat }
    }

    /// The same two boards, each made of something else before they are joined.
    fn patchwork(min: DVec3, materials: [Material; 2]) -> Vec<KernelCommand> {
        let [plate, upright, merge] = bracket(min).try_into().expect("three steps");
        let [one, other] = materials;
        let coats = [coat(BODY, one, Axis::X), coat(TOOL, other, Axis::Z)];
        [plate, upright]
            .into_iter()
            .chain(coats)
            .chain([merge])
            .collect()
    }

    /// Checks that every face shows the same part of the tree.
    fn assert_same_grain(one: &Mesh, other: &Mesh, what: &str) {
        let faces = |mesh: &Mesh| mesh.finishes.keys().copied().collect::<Vec<_>>();
        assert_eq!(faces(one), faces(other), "{what}");
        for (one, other) in one.finishes.values().zip(other.finishes.values()) {
            assert_eq!(one.material, other.material, "{what}");
            for point in [DVec3::ZERO, DVec3::new(90.0, -40.0, 25.0)] {
                let [one, other] = [one, other].map(|finish| finish.on_face(&[]).to_own(point));
                assert!(one.abs_diff_eq(other, 1e-6), "{what}: {one} {other}");
            }
        }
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
                    let after = after(&before, &turns);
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
            let bracket = made(&bracket);
            let before = middle(&bracket);
            for axis in Axis::ALL {
                for degrees in [30.0, 90.0, -115.0] {
                    let after = after(&bracket, &[turn(axis, degrees)]);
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
        examples.push(patchwork(DVec3::ZERO, [Material::Oak, Material::Pine]));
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
                let exact = after(&body, &[change]);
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
                assert_same_grain(&mesh, &exact.mesh, &what);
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
                let after = after(&before, &[change]);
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

    /// What typing a new length for the size called this asks for.
    fn typed(body: &Body, called: Axis, length: f64) -> Change {
        let listed = Sizes::of(&body.mesh, &body.contact).listed();
        let size = listed[called as usize].expect("a size").size;
        Change::Resize {
            size,
            called,
            length,
        }
    }

    #[test]
    fn after_a_quarter_turn_sizes_are_called_by_how_they_stand_now() {
        for axis in Axis::ALL {
            let min = DVec3::new(3.0, 4.0, 0.0);
            let block = cuboid(BODY, min, DVec3::new(30.0, 20.0, 10.0));
            let body = made_of(slice::from_ref(&block), &[turn(axis, 90.0)]);
            let before = body.contact.bounds;
            for called in Axis::ALL {
                let longer = typed(&body, called, 55.0);
                let body = made_of(slice::from_ref(&block), &[turn(axis, 90.0), longer]);
                let mut expected = before;
                expected[1][called as usize] = before[0][called as usize] + 55.0;
                for (found, expected) in body.contact.bounds.iter().zip(expected) {
                    assert!(found.abs_diff_eq(expected, 1e-9), "{axis:?} {called:?}");
                }
            }
        }
    }

    #[test]
    fn a_new_size_at_an_angle_leaves_the_opposite_side_and_the_other_sizes_alone() {
        let block = cuboid(
            BODY,
            DVec3::new(3.0, 4.0, 0.0),
            DVec3::new(30.0, 20.0, 10.0),
        );
        for turns in tilts() {
            let before = made_of(slice::from_ref(&block), &turns);
            let own = |body: &Body| OwnBox::of(&body.mesh, &body.contact);
            for side in Sizes::of(&before.mesh, &before.contact).sides {
                let longer = Change::Resize {
                    size: side.size,
                    called: side.axis,
                    length: 55.0,
                };
                let after = after(&before, &[longer]);
                let (Size::Along(axis, end) | Size::Stretched(axis, end)) = side.size else {
                    panic!("{side:?}");
                };
                let (was, is) = (own(&before), own(&after));
                let mut expected = was.reach[1] - was.reach[0];
                expected[axis as usize] = 55.0;
                let size = is.reach[1] - is.reach[0];
                assert!(size.abs_diff_eq(expected, 1e-9), "{turns:?} {side:?}");
                // A corner of the opposite side, which is one of the others as well.
                let stays = [&was, &is].map(|own| own.corner([end.opposite(); 3]));
                let moved = stays[1] - stays[0];
                assert!(moved.length() < 1e-9, "{turns:?} {side:?}: {moved}");
            }
        }
    }

    #[test]
    fn a_triangle_can_be_given_an_angle_however_far_away_and_turned_it_is() {
        let ramp = examples().swap_remove(2);
        let far = Change::Move(DVec3::new(50_000.0, -30_000.0, 0.0));
        for turns in tilts() {
            let changes: Vec<_> = turns.into_iter().chain([far]).collect();
            let body = made_of(&ramp, &changes);
            let sizes = |body: &Body| Sizes::of(&body.mesh, &body.contact);
            let slope = sizes(&body).sloped(Steepness::Angle(50.0));
            let body = after(&body, &[slope.expect("a triangle")]);
            let wedge = sizes(&body).wedge.expect("still a triangle");
            assert!((wedge.degrees() - 50.0).abs() < 1e-6, "{changes:?}");
        }
    }

    #[test]
    fn a_size_typed_for_a_body_on_the_floor_leaves_it_there() {
        let rod = |axis: Axis| {
            vec![KernelCommand::CreateCylinder {
                body: BODY,
                base: DVec3::Z * 4.0,
                height: axis.direction() * 25.0,
                radius: 4.0,
                color: Vec3::ONE,
            }]
        };
        let block = cuboid(BODY, DVec3::ZERO, DVec3::new(30.0, 20.0, 10.0));
        for example in [vec![block], rod(Axis::X), rod(Axis::Y)] {
            for turns in tilts() {
                let body = made_of(&example, &turns);
                assert_eq!(body.contact.standing, Standing::Touching);
                let listed = Sizes::of(&body.mesh, &body.contact).listed();
                let there = Axis::ALL.into_iter().zip(listed);
                for (called, _) in there.filter(|(_, listed)| listed.is_some()) {
                    for length in [55.0, 5.0] {
                        let change = typed(&body, called, length);
                        let after = after(&body, &[change]);
                        let what = format!("{turns:?} {change:?}");
                        let height = after.contact.bounds[0].z;
                        assert!(height.abs() < 1e-9, "{what}: {height}");
                    }
                }
            }
        }
    }

    #[test]
    fn a_merged_body_has_its_sizes_along_the_one_merged_into() {
        // A brace that leans against an upright board.
        let board = |body| cuboid(body, DVec3::ZERO, DVec3::new(10.0, 40.0, 80.0));
        let brace = |body| {
            cuboid(
                body,
                DVec3::new(-20.0, 5.0, 30.0),
                DVec3::new(50.0, 20.0, 10.0),
            )
        };
        let lean = |body| turn(Axis::Y, 35.0).command(body);
        let merge = KernelCommand::BooleanOp {
            body: BODY,
            tools: vec![TOOL],
            operation: Boolean::Union,
        };
        let into_board = [board(BODY), brace(TOOL), lean(TOOL), merge.clone()];
        let into_brace = [brace(BODY), lean(BODY), board(TOOL), merge];
        for (commands, is_square) in [(into_board, true), (into_brace, false)] {
            let body = made(&commands);
            assert_eq!(body.mesh.frame.is_square(), is_square);
            // It ends in corners across the board, and along the brace.
            let sizes = Sizes::of(&body.mesh, &body.contact).listed();
            assert!(sizes.iter().flatten().all(|size| size.can_change));
            let is_stretched = |size: &Listed| matches!(size.size, Size::Stretched(..));
            assert!(sizes.iter().flatten().any(is_stretched));
            assert_shown_as_made(&commands, &[]);
        }
    }

    #[test]
    fn a_new_size_is_of_the_same_side_when_an_earlier_turn_is_left_out() {
        let size = DVec3::new(30.0, 20.0, 10.0);
        let block = cuboid(BODY, DVec3::ZERO, size);
        // It is the width that goes most nearly along Y by now, and so is called the depth.
        let turned = made_of(slice::from_ref(&block), &[turn(Axis::Z, 60.0)]);
        let deeper = typed(&turned, Axis::Y, 55.0);
        let [min, max] = made_of(slice::from_ref(&block), &[deeper]).contact.bounds;
        assert!((max - min).abs_diff_eq(size.with_x(55.0), 1e-9));
    }

    #[test]
    fn turning_a_cylinder_about_itself_does_not_show_in_how_it_is_pulled() {
        for axis in Axis::ALL {
            let rod = KernelCommand::CreateCylinder {
                body: BODY,
                base: DVec3::new(3.0, 4.0, 9.0),
                height: axis.direction() * 25.0,
                radius: 4.0,
                color: Vec3::ONE,
            };
            let sizes = |changes: &[Change]| {
                let body = made_of(slice::from_ref(&rod), changes);
                Sizes::of(&body.mesh, &body.contact)
            };
            let (before, after) = (sizes(&[]), sizes(&[turn(axis, 65.0)]));
            assert_eq!(
                before.listed().map(|l| l.map(|l| l.size)),
                after.listed().map(|l| l.map(|l| l.size))
            );
            assert_eq!(before.sides.len(), after.sides.len());
            for (before, after) in before.sides.iter().zip(&after.sides) {
                assert_eq!((before.size, before.axis), (after.size, after.axis));
                assert!(
                    before.outwards.abs_diff_eq(after.outwards, 1e-9),
                    "{axis:?}"
                );
                assert!(before.middle.abs_diff_eq(after.middle, 1e-3), "{axis:?}");
            }
        }
    }

    #[test]
    fn a_body_at_an_angle_still_has_its_own_sizes() {
        let size = DVec3::new(30.0, 20.0, 10.0);
        let block = cuboid(BODY, DVec3::new(3.0, 4.0, 0.0), size);
        for turns in tilts() {
            let body = made_of(slice::from_ref(&block), &turns);
            let sizes = Sizes::of(&body.mesh, &body.contact);
            assert_eq!(sizes.sides.len(), 6, "{turns:?}");
            let mut lengths = sizes.listed().map(|listed| {
                let listed = listed.expect("three sizes");
                assert!(listed.can_change, "{turns:?}");
                listed.length
            });
            lengths.sort_by(f64::total_cmp);
            let close = DVec3::from(lengths).abs_diff_eq(DVec3::new(10.0, 20.0, 30.0), 1e-6);
            assert!(close, "{turns:?}: {lengths:?}");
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
        let bracket = made(&bracket);
        let before = numbers(&bracket);
        for change in [turn(Axis::Y, 30.0), Change::Move(DVec3::X)] {
            assert_eq!(numbers(&after(&bracket, &[change])), before);
        }
    }

    /// That every point of either list is in the other as well, in whatever order.
    fn assert_same_points(one: &[DVec3], other: &[DVec3], what: &str) {
        assert_eq!(one.len(), other.len(), "{what}");
        let is_in = |point: &DVec3, all: &[DVec3]| all.iter().any(|p| p.abs_diff_eq(*point, 1e-3));
        assert!(one.iter().all(|point| is_in(point, other)), "{what}");
        assert!(other.iter().all(|point| is_in(point, one)), "{what}");
    }

    /// Every way to change the sizes of a body, and some others.
    fn changes_to(body: &Body) -> Vec<Change> {
        let sizes = Sizes::of(&body.mesh, &body.contact);
        assert!(!sizes.sides.is_empty());
        let resized = sizes.sides.iter().flat_map(|side| {
            let length = side.size.within(&sizes.own);
            [length + 12.5, side.least.midpoint(length)].map(|length| Change::Resize {
                size: side.size,
                called: side.axis,
                length,
            })
        });
        let slopes = [
            Steepness::Angle(20.0),
            Steepness::Angle(70.0),
            Steepness::Cut(45.0),
        ];
        let sloped = slopes.into_iter().filter_map(|to| sizes.sloped(to).ok());
        let mitred = Mitres::of(&body.mesh, sizes.own.frame, sizes.own.reach);
        let mitres = mitred.into_iter().flat_map(|mitres| {
            let along = mitres.along;
            let across = Timber::new(&sizes.own, along).across();
            [0.0, 22.5, 45.0].into_iter().flat_map(move |degrees| {
                let sides = across.into_iter().zip(End::ALL);
                sides.map(move |short| {
                    let end = End::Max;
                    Change::Mitre(Mitre {
                        along,
                        end,
                        short,
                        degrees,
                    })
                })
            })
        });
        let mitres = mitres.filter(|change| {
            let after = change.own_box(sizes.own, sizes.position);
            let mut mitres = after.mitres.into_iter();
            mitres.all(|mitres| Timber::new(&after, mitres.along).shortest() > 0.1)
        });
        let others = [
            Change::Move(DVec3::new(3.0, -7.0, 11.0)),
            Change::Scale(1.75),
            Change::Scale(0.25),
        ];
        resized.chain(sloped).chain(mitres).chain(others).collect()
    }

    /// That every flat side is lit as it lies.
    fn assert_looks_right(mesh: &Mesh, what: &str) {
        for (triangle, corners) in mesh.indices.as_chunks::<3>().0.iter().zip(mesh.triangles()) {
            let [a, b, c] = corners;
            let across = (b - a).cross(c - a).normalize_or_zero();
            if across == DVec3::ZERO {
                // Where a rounded corner comes to a point.
                continue;
            }
            for &corner in triangle {
                let normal = mesh.vertices[corner as usize].normal.as_dvec3();
                // Round sides are lit as if they were not made of flat ones.
                assert!(normal.dot(across) > 0.99, "{what}: {normal} {across}");
            }
        }
    }

    fn assert_shown_as_made(example: &[KernelCommand], turns: &[Change]) {
        let mut body = made_of(example, turns);
        if body.mesh.finishes.is_empty() {
            let own = OwnBox::of(&body.mesh, &body.contact);
            let oak = Change::Coat(Coat::lengthways(Material::Oak, &own));
            let (shown, _) = oak.apply(&body.mesh, &body.contact).expect("still there");
            body = after(&body, &[oak]);
            assert_same_grain(&shown, &body.mesh, "made of oak");
            assert!(!shown.finishes.is_empty());
        }
        for change in changes_to(&body) {
            let what = format!("{change:?} after {turns:?} of {:?}", example.last());
            let exact = after(&body, &[change]);
            let applied = change.apply(&body.mesh, &body.contact);
            let (mesh, contact) = applied.expect("something is left");
            assert_same_shown((&mesh, &contact), &exact, &what);
            let is_round = matches!(
                change,
                Change::Resize {
                    size: Size::Diameter(_),
                    ..
                } | Change::Scale(_)
            ) && !mesh.rounds.is_empty();
            // A bigger circle is made of more short lines.
            if !is_round {
                assert_same_outline(&mesh, &exact.mesh, &what);
            }
        }
    }

    /// A shape to draw on a board, by which ways it goes, its middle, and how far it is pulled.
    type Shaped = ([DVec3; 3], [f64; 3], Figure, f64);

    /// A pinned tenon at one end, a peg at the other, and a block on top that goes all the way across.
    fn shapes() -> Vec<Shaped> {
        let round = |radius| Figure::Circle { radius };
        let (x, y, z) = (DVec3::X, DVec3::Y, DVec3::Z);
        let block = Figure::Rectangle([20.0, 80.0]);
        vec![
            (
                [y, z, x],
                [120.0, 40.0, 9.0],
                Figure::Rectangle([40.0, 10.0]),
                30.0,
            ),
            ([x, y, z], [135.0, 40.0, 14.0], round(3.0), -10.0),
            ([z, y, -x], [0.0, 30.0, 9.0], round(5.0), 12.0),
            ([x, y, z], [50.0, 40.0, 18.0], block, 25.0),
        ]
    }

    /// Two tenons at one end, of which the longer one is as thick as the board and has a peg on it.
    fn twins() -> Vec<Shaped> {
        let ways = [DVec3::Y, DVec3::Z, DVec3::X];
        let thick = Figure::Rectangle([20.0, 18.0]);
        vec![
            (
                ways,
                [120.0, 15.0, 9.0],
                Figure::Rectangle([20.0, 10.0]),
                20.0,
            ),
            (ways, [120.0, 60.0, 9.0], thick, 30.0),
            (
                ways,
                [150.0, 60.0, 9.0],
                Figure::Circle { radius: 4.0 },
                8.0,
            ),
        ]
    }

    fn board_with(shapes: Vec<Shaped>) -> Vec<KernelCommand> {
        let min = DVec3::new(3.0, 4.0, 0.0);
        let drawn = (2..).zip(shapes);
        let drawn = drawn.map(|(cutter, (ways, middle, figure, by))| {
            KernelCommand::CutWith(CutOut {
                cutter: BodyId(cutter),
                from: vec![CutSite {
                    body: BODY,
                    board: None,
                }],
                clearance: None,
                drawn: Some(
                    Drawing {
                        ways,
                        middle: min + DVec3::from(middle),
                        figure,
                        pull: Pull::By(by),
                    }
                    .into(),
                ),
                is_separate: false,
                reshaped: Vec::new(),
                rows: Vec::new(),
            })
        });
        let board = cuboid(BODY, min, DVec3::new(120.0, 80.0, 18.0));
        [board].into_iter().chain(drawn).collect()
    }

    #[test]
    fn a_new_length_leaves_every_number_as_it_was() {
        let numbers = |body: &Body| {
            let names = &body.shape.names;
            [&names.faces, &names.edges].map(|names| {
                let mut names: Vec<_> = names.values().copied().collect();
                names.sort_unstable();
                names
            })
        };
        for shapes in [shapes(), twins()] {
            let body = made(&board_with(shapes));
            let own = OwnBox::of(&body.mesh, &body.contact);
            let ends = [
                (Axis::X, End::Max),
                (Axis::X, End::Min),
                (Axis::Z, End::Max),
            ];
            let mut ends = ends.to_vec();
            ends.retain(|&(axis, end)| own.standing_out_at(axis, end) > 0.0);
            assert!(!ends.is_empty());
            for (axis, end) in ends {
                let size = Size::Along(axis, end);
                let grown = |body: &Body, by| Change::Resize {
                    size,
                    called: axis,
                    length: size.within(&OwnBox::of(&body.mesh, &body.contact)) + by,
                };
                let longer = after(&body, &[grown(&body, 50.0)]);
                let back = after(&longer, &[grown(&longer, -50.0)]);
                for changed in [&longer, &back] {
                    assert_eq!(numbers(changed), numbers(&body), "{size:?}");
                    let next = |body: &Body| body.shape.names.next();
                    assert_eq!(next(changed), next(&body), "{size:?}");
                }
                assert_same_shown((&back.mesh, &back.contact), &body, "there and back");
            }
        }
    }

    #[test]
    fn a_body_with_shapes_drawn_out_is_shown_as_the_kernel_then_makes_it() {
        let turns = [turn(Axis::Z, 30.0), turn(Axis::X, 20.0)];
        assert_shown_as_made(&board_with(shapes()), &turns);
        assert_shown_as_made(&board_with(twins()), &[]);
    }

    #[test]
    fn what_is_drawn_out_stays_as_it_is_when_the_body_changes_length() {
        let body = made(&board_with(shapes()));
        let own = |body: &Body| OwnBox::of(&body.mesh, &body.contact);
        let standing = [DVec3::X * 12.0, DVec3::new(30.0, 0.0, 25.0)];
        let volume = |body: &Body| body.shape.solid.volume();
        for (axis, end, length, across) in [
            (Axis::X, End::Max, 212.0, 80.0 * 18.0),
            (Axis::X, End::Max, 130.0, 80.0 * 18.0),
            (Axis::X, End::Min, 212.0, 80.0 * 18.0),
            (Axis::Z, End::Max, 55.0, 120.0 * 80.0),
        ] {
            let what = format!("{axis:?} {end:?} {length}");
            let before = own(&body);
            let size = Size::Along(axis, end);
            let change = Change::Resize {
                size,
                called: axis,
                length,
            };
            let longer = after(&body, &[change]);
            let own = own(&longer);
            assert!((size.within(&own) - length).abs() < 1e-6, "{what}");
            let gained = volume(&longer) - volume(&body);
            let by = length - size.within(&before);
            assert!((gained - by * across).abs() < 1e-3, "{what}: {gained}");
            for [found, depths] in [0, 1].map(|end| [own.standing_out[end], standing[end]]) {
                assert!(found.abs_diff_eq(depths, 1e-6), "{what}: {found}");
            }
            // The pin hole goes along with the tenon that it is through.
            let pin = |body: &Body| {
                let mut rounds = body.mesh.rounds.iter();
                rounds.find(|round| round.is_hole).expect("there").ends[0].x
            };
            let goes = if (axis, end) == (Axis::X, End::Max) {
                by
            } else {
                0.0
            };
            assert!((pin(&longer) - pin(&body) - goes).abs() < 1e-6, "{what}");
        }
        let scaled = own(&after(&body, &[Change::Scale(2.0)]));
        assert!(scaled.standing_out[1].abs_diff_eq(standing[1] * 2.0, 1e-6));
    }

    #[test]
    fn a_rounded_board_keeps_its_tenon_whichever_came_first() {
        let shapes = board_with(shapes());
        let before = blended(&shapes[..1], Blend::Round, 1);
        let drawn_later = carried_out(&shapes[1..], Bodies::from([(BODY, before)]));
        for body in [drawn_later, blended(&shapes, Blend::Round, 4)] {
            let own = |mesh: &Mesh, contact: &FloorContact| OwnBox::of(mesh, contact);
            let was = own(&body.mesh, &body.contact);
            assert!((was.standing_out[1].x - 30.0).abs() < 1e-6, "{was:?}");
            let size = Size::Along(Axis::X, End::Max);
            let change = Change::Resize {
                size,
                called: Axis::X,
                length: 212.0,
            };
            let longer = after(&body, &[change]);
            let gained = longer.shape.solid.volume() - body.shape.solid.volume();
            let by = 212.0 - size.within(&was);
            // A little less, for each edge that goes that way and is rounded.
            assert!(
                (gained / (by * 80.0 * 18.0) - 1.0).abs() < 0.005,
                "{gained}"
            );
            let own = own(&longer.mesh, &longer.contact);
            assert!((size.within(&own) - 212.0).abs() < 1e-6);
            assert!((own.standing_out[1].x - 30.0).abs() < 1e-6, "{own:?}");
        }
    }

    #[test]
    fn a_tenon_on_an_end_that_was_rounded_all_around_stays_as_long_as_it_is() {
        let shapes = board_with(shapes());
        let rounded = blended(&shapes[..1], Blend::Round, 12);
        let body = carried_out(&shapes[1..2], Bodies::from([(BODY, rounded)]));
        let across = 80.0 * 18.0 - (4.0 - PI) * 2.0 * 2.0;
        let volume = |body: &Body| body.shape.solid.volume();
        for length in [151.0, 200.0, 100.0] {
            let change = Change::Resize {
                size: Size::Along(Axis::X, End::Max),
                called: Axis::X,
                length,
            };
            let longer = after(&body, &[change]);
            let shown = change.apply(&body.mesh, &body.contact).expect("there");
            assert_same_shown((&shown.0, &shown.1), &longer, "rounded");
            let gained = volume(&longer) - volume(&body);
            assert!(
                (gained - (length - 150.0) * across).abs() < 1e-3,
                "{gained}"
            );
        }
    }

    #[test]
    fn a_peg_lower_down_than_the_side_does_not_stand_out_there() {
        let ways = [DVec3::X, DVec3::Y, DVec3::Z];
        let step = Figure::Rectangle([40.0, 80.0]);
        let peg = Figure::Circle { radius: 5.0 };
        let body = made(&board_with(vec![
            (ways, [20.0, 40.0, 18.0], step, -10.0),
            (ways, [20.0, 40.0, 8.0], peg, 4.0),
        ]));
        let own = OwnBox::of(&body.mesh, &body.contact);
        assert_eq!(own.standing_out[1].z, 0.0);
    }

    #[test]
    fn the_board_needs_some_length_besides_what_stands_out() {
        let shorter = |body: &Rc<Body>, end, length, keeps_raised| {
            let edit = KernelCommand::ResizeBody {
                body: BODY,
                size: Size::Along(Axis::X, end),
                called: Axis::X,
                length,
                keeps_raised,
            };
            let bodies = Bodies::from([(BODY, Rc::clone(body))]);
            match work_out(StepId(0), &edit, &bodies, &Assemblies::default()) {
                Err(Trouble::Failed(reason)) => reason,
                _ => panic!("it is too short"),
            }
        };
        let both = made(&board_with(shapes()[..3].to_vec()));
        let one = made(&board_with(twins()[1..2].to_vec()));
        for end in End::ALL {
            let reason = "The parts standing out take 42 mm of that.";
            assert_eq!(shorter(&both, end, 35.0, true), reason);
            assert_eq!(shorter(&both, end, 42.0, true), reason);
            let reason = "The part standing out takes 30 mm of that.";
            assert_eq!(shorter(&one, end, 30.0, true), reason);
        }
        assert_eq!(shorter(&both, End::Max, 30.0, false), IN_THE_WAY);
        // Down to the least there is, it is shown as it is then made.
        for (body, standing) in [(&both, 42.0), (&one, 30.0)] {
            for end in End::ALL {
                let change = Change::Resize {
                    size: Size::Along(Axis::X, end),
                    called: Axis::X,
                    length: standing + SIZE_LIMITS.0,
                };
                let shown = change.apply(&body.mesh, &body.contact).expect("there");
                let exact = after(body, &[change]);
                assert_same_shown((&shown.0, &shown.1), &exact, &format!("{change:?}"));
            }
        }
    }

    #[test]
    fn a_resize_from_an_older_project_still_makes_the_tenon_longer() {
        let resize = |length, keeps_raised| KernelCommand::ResizeBody {
            body: BODY,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length,
            keeps_raised,
        };
        let mut example = board_with(shapes());
        example.push(resize(182.0, false));
        let old = made(&example);
        let tenon = |body: &Body| OwnBox::of(&body.mesh, &body.contact).standing_out[1].x;
        assert!((tenon(&old) - 50.0).abs() < 1e-6);
        // From then on it stays that long.
        let longer = [resize(200.0, true)];
        let longer = carried_out(&longer, Bodies::from([(BODY, old)]));
        assert!((tenon(&longer) - 50.0).abs() < 1e-6);
    }

    fn assert_same_outline(shown: &Mesh, exact: &Mesh, what: &str) {
        let outline = |mesh: &Mesh| mesh.pieces().flat_map(|(_, ends)| ends).collect::<Vec<_>>();
        assert_same_points(&outline(shown), &outline(exact), what);
    }

    /// Checks everything that there is to see and to measure of a body, but for its outline.
    fn assert_same_shown((mesh, contact): (&Mesh, &FloorContact), exact: &Body, what: &str) {
        let own = OwnBox::of(mesh, contact);
        let exact_own = OwnBox::of(&exact.mesh, &exact.contact);
        for (shown, exact) in own.standing_out.iter().zip(&exact_own.standing_out) {
            assert!(shown.abs_diff_eq(*exact, 1e-6), "{what}: {shown} {exact}");
        }
        for end in 0..2 {
            let [shown, exact] = [contact, &exact.contact].map(|c| c.bounds[end]);
            assert!(shown.abs_diff_eq(exact, CLOSE), "{what}: {shown} {exact}");
            let [shown, exact] = [&own, &exact_own].map(|own| own.corner([End::ALL[end]; 3]));
            assert!(shown.abs_diff_eq(exact, 1e-6), "{what}: {shown} {exact}");
        }
        assert_same_grain(mesh, &exact.mesh, what);
        assert_stands_alike(contact, &exact.contact, what);
        assert!(
            !contact.corners.is_empty() || !mesh.blends.is_empty(),
            "{what}"
        );
        let position = position_of(mesh, contact);
        let exactly = position_of(&exact.mesh, &exact.contact);
        assert!(position.abs_diff_eq(exactly, CLOSE), "{what}");
        let ends = |mesh: &Mesh| {
            mesh.edges
                .iter()
                .flat_map(|edge| edge.ends)
                .collect::<Vec<_>>()
        };
        assert_same_points(&ends(mesh), &ends(&exact.mesh), what);
        for edge in &mesh.edges {
            let is_same = |other: &&Edge| {
                let [a, b] = edge.ends;
                let is_at =
                    |ends: [DVec3; 2]| ends[0].abs_diff_eq(a, 1e-3) && ends[1].abs_diff_eq(b, 1e-3);
                is_at(other.ends) || is_at([other.ends[1], other.ends[0]])
            };
            let same = exact.mesh.edges.iter().find(is_same).expect("there");
            assert_same_points(&edge.faces, &same.faces, what);
        }
        assert_looks_right(mesh, what);
        assert_eq!(mesh.rounds.len(), exact.mesh.rounds.len());
        for (shown, exact) in mesh.rounds.iter().zip(&exact.mesh.rounds) {
            assert!((shown.radius - exact.radius).abs() < CLOSE, "{what}");
            assert_same_points(&shown.ends, &exact.ends, what);
        }
        let hit = mesh.bounds().expect("sorted");
        assert!(hit[0].cmple(contact.bounds[1]).all());
    }

    #[test]
    fn a_block_with_a_ramp_as_high_as_it_against_it_stretches() {
        // Its flat top cannot go up by itself, as the slope starts from the same edge.
        let block = cuboid(BODY, DVec3::ZERO, DVec3::new(20.0, 25.0, 30.0));
        let outline = [[25.0, 0.0], [65.0, 0.0], [25.0, 30.0]];
        let ramp = KernelCommand::CreatePrism {
            body: TOOL,
            outline: outline.map(|[y, z]| DVec3::new(0.0, y, z)).into(),
            // Any wider, and the two would make a timber with a mitre.
            sweep: DVec3::X * 15.0,
            color: Vec3::ONE,
        };
        let merge = KernelCommand::BooleanOp {
            body: BODY,
            tools: vec![TOOL],
            operation: Boolean::Union,
        };
        let example = [block, ramp, merge];
        let body = made(&example);
        let higher = typed(&body, Axis::Z, 45.0);
        let size = Size::Stretched(Axis::Z, End::Max);
        assert!(matches!(higher, Change::Resize { size: found, .. } if found == size));
        assert_shown_as_made(&example, &[]);
    }

    fn mitre(end: End, short: (Axis, End), degrees: f64) -> Change {
        Change::Mitre(Mitre {
            along: Axis::X,
            end,
            short,
            degrees,
        })
    }

    /// A length of timber with its ends mitred in every way that differs.
    fn timbers() -> Vec<Vec<KernelCommand>> {
        const NEAR: (Axis, End) = (Axis::Y, End::Min);
        const FAR: (Axis, End) = (Axis::Y, End::Max);
        const TOP: (Axis, End) = (Axis::Z, End::Max);
        let mitred = [
            vec![mitre(End::Max, NEAR, 45.0)],
            vec![mitre(End::Max, NEAR, 45.0), mitre(End::Min, NEAR, 45.0)],
            vec![mitre(End::Max, NEAR, 30.0), mitre(End::Min, FAR, 60.0)],
            vec![mitre(End::Max, FAR, 45.0), mitre(End::Min, TOP, 22.5)],
        ];
        let mitred = mitred.into_iter().map(|mitres| {
            let min = DVec3::new(-3.0, 4.0, 0.0);
            let plain = cuboid(BODY, min, DVec3::new(200.0, 40.0, 25.0));
            let mitres = mitres.into_iter().map(|mitre| mitre.command(BODY));
            std::iter::once(plain).chain(mitres).collect()
        });
        mitred.collect()
    }

    #[test]
    fn a_mitred_timber_is_shown_as_it_is_then_made() {
        for example in timbers() {
            assert_shown_as_made(&example, &[]);
        }
    }

    #[test]
    fn and_so_is_one_that_was_turned() {
        for example in timbers() {
            for turns in tilts() {
                assert_shown_as_made(&example, &turns);
            }
        }
    }

    #[test]
    fn a_mitre_takes_off_just_the_corner_and_a_square_end_puts_it_back() {
        let plain = cuboid(BODY, DVec3::ZERO, DVec3::new(450.0, 100.0, 50.0));
        let numbers = |body: &Body| -> BTreeMap<u32, [i64; 3]> {
            let vertices = body.mesh.vertices.iter();
            let looks = vertices.map(|vertex| {
                let look = vertex.normal.as_dvec3() * 1e3;
                (vertex.face, look.round().as_i64vec3().to_array())
            });
            looks.collect()
        };
        let volume = |changes: &[Change]| {
            made_of(slice::from_ref(&plain), changes)
                .shape
                .solid
                .volume()
        };
        let near = (Axis::Y, End::Min);
        let steps = [45.0, 30.0, 0.0].map(|degrees| mitre(End::Max, near, degrees));
        let before = made_of(slice::from_ref(&plain), &[]);
        for (count, expected) in [(1, 100.0), (2, 100.0 / 3.0_f64.sqrt()), (3, 0.0)] {
            let taken = 100.0 * expected / 2.0 * 50.0;
            let left = volume(&steps[..count]);
            assert!(
                (left - (450.0 * 100.0 * 50.0 - taken)).abs() < 1e-3,
                "{left}"
            );
        }
        let after = made_of(slice::from_ref(&plain), &steps);
        assert_eq!(numbers(&after), numbers(&before));
        assert!(after.contact.bounds[1].abs_diff_eq(before.contact.bounds[1], 1e-9));
        // Meanwhile only the end looks another way.
        let mitred = numbers(&made_of(slice::from_ref(&plain), &steps[..1]));
        let was = numbers(&before);
        let turned = mitred.iter().filter(|(face, look)| was[face] != **look);
        assert_eq!(
            turned.map(|(_, look)| *look).collect::<Vec<_>>(),
            [[707, -707, 0]]
        );
    }

    #[test]
    fn a_saw_is_set_to_the_same_angle_as_was_asked_for() {
        let plain = cuboid(BODY, DVec3::ZERO, DVec3::new(450.0, 100.0, 50.0));
        for degrees in [10.0, 22.5, 45.0, 60.0] {
            let mitre = mitre(End::Max, (Axis::Y, End::Min), degrees);
            let body = made_of(slice::from_ref(&plain), &[mitre]);
            let cuts = Cut::of(&body.mesh);
            assert!(!cuts.is_empty(), "{degrees}");
            for cut in cuts {
                assert!((cut.setting - degrees).abs() < 1e-6, "{degrees} {cut:?}");
            }
        }
    }

    #[test]
    fn a_mitre_that_cannot_be_made_says_why() {
        let refused = |example: &[KernelCommand], change: Change| {
            let mut bodies = Bodies::new();
            for command in example {
                let made = work_out(StepId(0), command, &bodies, &Assemblies::default());
                apply(made.expect("possible"), &mut bodies);
            }
            match work_out(
                StepId(0),
                &change.command(BODY),
                &bodies,
                &Assemblies::default(),
            ) {
                Err(Trouble::Failed(reason)) => reason,
                _ => panic!("{change:?} was possible"),
            }
        };
        let near = (Axis::Y, End::Min);
        let cube = cuboid(BODY, DVec3::ZERO, DVec3::splat(30.0));
        let too_far = refused(slice::from_ref(&cube), mitre(End::Max, near, 45.0));
        assert_eq!(too_far, TOO_SHORT);
        let square = refused(&bracket(DVec3::ZERO), mitre(End::Max, near, 20.0));
        assert_eq!(square, NOT_A_TIMBER);
        let timber = &timbers()[1];
        let wide = Change::Resize {
            size: Size::Along(Axis::Y, End::Max),
            called: Axis::Y,
            length: 101.0,
        };
        assert_eq!(refused(timber, wide), TOO_SHORT);
    }

    /// The body of an example with some of its edges rounded or bevelled, which are any that can be.
    fn blended(example: &[KernelCommand], blend: Blend, count: usize) -> Rc<Body> {
        let body = made(example);
        let borders = &body.mesh.borders;
        let edges = blends::sharp_edges(borders).take(count);
        let edges = edges.map(|edge| blends::ref_to(borders, edge.number).expect("a name"));
        let edges = edges.collect();
        let size = 2.0;
        let blending = Blending { edges, blend, size };
        let blend = KernelCommand::BlendEdges {
            body: BODY,
            blending,
        };
        carried_out(&[blend], Bodies::from([(BODY, body)]))
    }

    #[test]
    fn a_body_with_blended_edges_is_shown_as_the_kernel_then_makes_it() {
        let block = cuboid(
            BODY,
            DVec3::new(3.0, 4.0, 0.0),
            DVec3::new(30.0, 20.0, 10.0),
        );
        let oak = coat(BODY, Material::Oak, Axis::X);
        for (blend, count) in [(Blend::Round, 1), (Blend::Bevel, 3), (Blend::Round, 12)] {
            let body = blended(slice::from_ref(&block), blend, count);
            let by = Change::Move(DVec3::new(-70.0, 9.0, 5.0));
            for change in changes_to(&body).into_iter().chain([
                by,
                turn(Axis::X, 30.0),
                turn(Axis::Z, 70.0),
                of_oak(&oak),
            ]) {
                let what = format!("{blend:?} {count} {change:?}");
                let shown = change.apply(&body.mesh, &body.contact);
                if change.is_uneven() {
                    assert!(shown.is_none(), "{what}");
                    continue;
                }
                let (mesh, contact) = shown.expect("left");
                let exact = after(&body, &[change]);
                let [shown, made] =
                    [(&mesh, &contact), (&exact.mesh, &exact.contact)].map(|(mesh, contact)| {
                        let sharp = mesh.sharp.as_ref().expect("what it was");
                        let own = OwnBox::of(mesh, contact);
                        let corners = End::ALL.map(|end| own.corner([end; 3]));
                        let places = [corners, contact.bounds, sharp.contact.bounds].concat();
                        (places, mesh.finishes.clone(), sharp.mesh.finishes.clone())
                    });
                for (one, other) in shown.0.iter().zip(&made.0) {
                    // Of the round parts, only the kernel knows exactly how low they go.
                    assert!(one.abs_diff_eq(*other, 0.05), "{what}: {one} {other}");
                }
                assert_eq!(
                    (shown.1.len(), shown.2.len()),
                    (made.1.len(), made.2.len()),
                    "{what}"
                );
                let ends = |mesh: &Mesh| -> Vec<_> {
                    let edges = mesh.before_blends().edges.iter();
                    edges.flat_map(|edge| edge.ends).collect()
                };
                let near = ends(&mesh).into_iter().zip(ends(&exact.mesh));
                for (one, other) in near {
                    assert!(one.abs_diff_eq(other, 0.05), "{what}: {one} {other}");
                }
                assert_same_borders(&mesh, &exact.mesh, &what);
            }
        }
    }

    /// Checks that everything needed to round more edges, or the same ones anew, is in its place.
    fn assert_same_borders(shown: &Mesh, made: &Mesh, what: &str) {
        let [shown, made] = [shown, made].map(|mesh| {
            let before = mesh.blends.iter().flat_map(|blended| blended.before.iter());
            let borders = mesh.borders.iter().chain(before);
            let places = borders.flat_map(|border| {
                let look = border.look;
                let places: Vec<_> = border.clone().places().map(|place| *place).collect();
                places.into_iter().chain([look])
            });
            let sizes = mesh.blends.iter().map(|blended| blended.blending.size);
            (places.collect::<Vec<_>>(), sizes.collect::<Vec<_>>())
        });
        assert_eq!(shown.0.len(), made.0.len(), "{what}");
        for (one, other) in shown.0.iter().zip(&made.0) {
            assert!(one.abs_diff_eq(*other, 0.05), "{what}: {one} {other}");
        }
        for (one, other) in shown.1.iter().zip(&made.1) {
            assert!((one - other).abs() < 1e-9, "{what}: {one} {other}");
        }
    }

    #[test]
    fn a_body_with_a_rounded_rim_is_shown_as_the_kernel_then_makes_it() {
        let rod = blended(&examples()[3], Blend::Bevel, 1);
        assert_eq!(rod.mesh.blends.len(), 1);
        let round = rod
            .mesh
            .borders
            .iter()
            .filter(|border| border.round.is_some());
        assert_eq!(round.count(), 1, "the other end is as it was");
        let by = Change::Move(DVec3::new(-70.0, 9.0, 5.0));
        let mut changes = vec![by, turn(Axis::X, 30.0), turn(Axis::Z, 70.0)];
        changes.extend(
            changes_to(&rod)
                .into_iter()
                .filter(|change| !change.is_uneven()),
        );
        for change in changes {
            let what = format!("{change:?}");
            let (mesh, _) = change.apply(&rod.mesh, &rod.contact).expect("left");
            assert_same_borders(&mesh, &after(&rod, &[change]).mesh, &what);
        }
    }

    fn of_oak(command: &KernelCommand) -> Change {
        match command {
            KernelCommand::SetMaterial { coat, .. } => Change::Coat(*coat),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_body_with_blended_edges_has_the_sizes_and_sides_that_it_had() {
        for example in examples().iter().chain(&timbers()) {
            let plain = made(example);
            if blends::sharp_edges(&plain.mesh.borders).next().is_none() {
                continue;
            }
            let body = blended(example, Blend::Round, 1);
            let [before, after] = [&plain, &body].map(|body| Sizes::of(&body.mesh, &body.contact));
            assert_eq!(before.own, after.own);
            assert_eq!(before.sides, after.sides);
            assert_eq!(before.wedge, after.wedge);
        }
    }

    #[test]
    fn a_side_that_runs_into_a_round_part_for_good_offers_nothing_to_pull() {
        let block = |body, x| cuboid(body, DVec3::X * x, DVec3::new(30.0, 20.0, 10.0));
        let merge = KernelCommand::BooleanOp {
            body: BODY,
            tools: vec![BodyId(99)],
            operation: Boolean::Union,
        };
        let next = block(BodyId(99), 30.0);
        let next = work_out(StepId(0), &next, &Bodies::new(), &Assemblies::default())
            .ok()
            .and_then(|made| made.into_iter().next()?.1)
            .expect("made");
        let rounded = blended(&[block(BODY, 0.0)], Blend::Round, 1);
        let bodies = Bodies::from([(BODY, rounded), (BodyId(99), next)]);
        let merged = carried_out(&[merge], bodies);
        assert!(merged.mesh.sharp.is_none());
        let sizes = Sizes::of(&merged.mesh, &merged.contact);
        assert!(!sizes.sides.is_empty() && sizes.sides.len() < 6);
        for side in sizes.sides {
            let change = Change::Resize {
                size: side.size,
                called: side.axis,
                length: side.size.within(&sizes.own) + 5.0,
            };
            after(&merged, &[change]);
        }
    }

    #[test]
    fn a_blended_timber_can_be_mitred_and_a_blended_triangle_sloped() {
        let timber = blended(&timbers()[0], Blend::Round, 1);
        let mitred = mitre(End::Max, (Axis::Y, End::Min), 30.0);
        assert!(after(&timber, &[mitred]).mesh.sharp.is_some());
        let sizes = |body: &Body| Sizes::of(&body.mesh, &body.contact);
        let ramp = blended(&examples()[2], Blend::Bevel, 1);
        let slope = sizes(&ramp).sloped(Steepness::Angle(50.0));
        let ramp = after(&ramp, &[slope.expect("a triangle")]);
        assert!(ramp.mesh.sharp.is_some());
        let wedge = sizes(&ramp).wedge.expect("still a triangle");
        assert!((wedge.degrees() - 50.0).abs() < 1e-6);
    }

    /// What each face is made of, in order, and which way the grain goes.
    fn grains(body: &Body) -> Vec<Option<(Material, Axis)>> {
        let faces = body.shape.names.faces.values();
        let mut faces: Vec<_> = faces.copied().collect();
        faces.sort_unstable();
        let frame = body.mesh.frame;
        let grain = |finish: &Finish| (finish.material, finish.along(frame));
        let finishes = &body.mesh.finishes;
        faces
            .iter()
            .map(|face| finishes.get(face).map(grain))
            .collect()
    }

    #[test]
    fn parts_of_different_woods_keep_them_once_joined() {
        use Material::{Oak, Plain, Walnut};
        let plain = made(&bracket(DVec3::ZERO));
        for (materials, expected) in [
            (
                [Oak, Walnut],
                [Some((Oak, Axis::X)), Some((Walnut, Axis::Z))],
            ),
            // The same wood, but with the grain another way.
            ([Oak, Oak], [Some((Oak, Axis::X)), Some((Oak, Axis::Z))]),
            ([Oak, Plain], [Some((Oak, Axis::X)), None]),
            ([Plain, Walnut], [None, Some((Walnut, Axis::Z))]),
        ] {
            let body = made(&patchwork(DVec3::ZERO, materials));
            let grains = grains(&body);
            for expected in expected {
                let count = grains.iter().filter(|grain| **grain == expected).count();
                assert!(count >= 4, "{materials:?}: {expected:?} in {grains:?}");
            }
            assert!(grains.iter().all(|grain| expected.contains(grain)));
            // The seams between them are no edges of the body, and cut none in two.
            let lengths = |body: &Body| {
                let edges = body.mesh.edges.iter().map(Edge::length);
                let mut lengths: Vec<_> = edges.map(|length| length.round() as i32).collect();
                lengths.sort_unstable();
                lengths
            };
            assert_eq!(lengths(&body), lengths(&plain), "{materials:?}");
            assert_eq!(body.mesh.hollows.len(), plain.mesh.hollows.len());

            // Once it is all of one thing, nothing is left of the seams.
            let pine = coat(BODY, Material::Pine, Axis::Y);
            let same = carried_out(&[pine], Bodies::from([(BODY, body)]));
            let faces = |body: &Body| body.shape.names.faces.len();
            assert_eq!(faces(&same), faces(&plain), "{materials:?}");
            let expected = Some((Material::Pine, Axis::Y));
            assert!(self::grains(&same).iter().all(|grain| *grain == expected));
        }
    }

    #[test]
    fn parts_of_one_metal_or_plastic_become_one_piece_whichever_way_they_lie() {
        let faces = |body: &Body| body.shape.names.faces.len();
        let plain = made(&bracket(DVec3::ZERO));
        for material in Material::METALS.into_iter().chain(Material::PLASTICS) {
            let body = made(&patchwork(DVec3::ZERO, [material; 2]));
            assert_eq!(faces(&body), faces(&plain), "{material:?}");
            let grains = grains(&body);
            let expected = Some((material, Axis::X));
            assert!(grains.iter().all(|grain| *grain == expected), "{grains:?}");
        }
    }

    #[test]
    fn boards_of_one_wood_become_one_piece_of_it() {
        let size = DVec3::new(80.0, 20.0, 10.0);
        let example = [
            cuboid(BODY, DVec3::ZERO, size),
            cuboid(TOOL, DVec3::Y * size.y, size),
            coat(BODY, Material::Beech, Axis::X),
            coat(TOOL, Material::Beech, Axis::X),
            KernelCommand::BooleanOp {
                body: BODY,
                tools: vec![TOOL],
                operation: Boolean::Union,
            },
        ];
        let board = made(&example);
        assert_eq!(grains(&board), [Some((Material::Beech, Axis::X)); 6]);
        let finishes: Vec<_> = board.mesh.finishes.values().collect();
        assert!(finishes.iter().all(|finish| *finish == finishes[0]));
        // Like any other timber, it can have its ends mitred.
        let near = (Axis::Y, End::Min);
        let mitred = after(&board, &[mitre(End::Max, near, 30.0)]);
        assert_eq!(grains(&mitred).len(), 6);
        assert!(grains(&mitred).iter().all(Option::is_some));
    }

    #[test]
    fn a_cut_shows_what_is_inside_the_body() {
        let hole = KernelCommand::CreateCylinder {
            body: TOOL,
            base: DVec3::new(10.0, 10.0, -5.0),
            height: DVec3::Z * 40.0,
            radius: 4.0,
            color: Vec3::ONE,
        };
        let cut = KernelCommand::BooleanOp {
            body: BODY,
            tools: vec![TOOL],
            operation: Boolean::Subtract,
        };
        let block = cuboid(BODY, DVec3::ZERO, DVec3::splat(20.0));
        for material in [Material::Oak, Material::Plain] {
            let [own, other] = [
                coat(BODY, material, Axis::Y),
                coat(TOOL, Material::Pine, Axis::Z),
            ];
            let body = made(&[block.clone(), hole.clone(), own, other, cut.clone()]);
            let expected = material.has_grain().then_some((material, Axis::Y));
            assert_eq!(grains(&body), [expected; 7], "{material:?}");
        }
    }

    #[test]
    fn a_copy_is_made_of_the_same_and_can_be_joined_to_what_it_is_of() {
        let by = DVec3::X * 80.0;
        let size = DVec3::new(80.0, 20.0, 10.0);
        let example = [
            cuboid(TOOL, DVec3::ZERO, size),
            coat(TOOL, Material::Oak, Axis::X),
            KernelCommand::DuplicateBody {
                body: BODY,
                of: TOOL,
                by,
            },
        ];
        let copy = made(&example);
        let shown = made(&[
            cuboid(BODY, DVec3::ZERO, size),
            coat(BODY, Material::Oak, Axis::X),
            KernelCommand::MoveBody { body: BODY, by },
        ]);
        assert_same_grain(&copy.mesh, &shown.mesh, "a copy");
        let merge = KernelCommand::BooleanOp {
            body: BODY,
            tools: vec![TOOL],
            operation: Boolean::Union,
        };
        let [block, oak, duplicate] = example;
        let joined = made(&[block, oak, duplicate, merge]);
        assert_eq!(grains(&joined), [Some((Material::Oak, Axis::X)); 6]);
    }

    #[test]
    fn what_is_shown_at_once_is_what_the_kernel_then_makes() {
        assert_shown_as_made(
            &patchwork(DVec3::ZERO, [Material::Oak, Material::Pine]),
            &[],
        );
        for example in examples() {
            assert_shown_as_made(&example, &[]);
        }
    }

    #[test]
    fn and_so_it_is_for_a_body_at_an_angle() {
        let mut examples = examples();
        examples.push(bracket(DVec3::new(900.0, -700.0, 0.0)));
        for example in examples {
            for turns in tilts() {
                assert_shown_as_made(&example, &turns);
            }
        }
    }

    #[test]
    fn a_copy_is_drawn_just_as_if_it_had_been_worked_out_by_itself() {
        let by = DVec3::new(1234.5, -87.3, 41.7);
        let coloured = patchwork(DVec3::ZERO, [Material::Oak, Material::Pine]);
        let mut bodies: Vec<_> = examples().iter().map(|example| made(example)).collect();
        bodies.push(made(&coloured));
        for (blend, count) in [(Blend::Round, 12), (Blend::Bevel, 3)] {
            bodies.push(blended(&examples()[0], blend, count));
        }
        let tilted: Vec<_> = bodies.iter().map(|body| after(body, &tilts()[3])).collect();
        for (number, body) in bodies.iter().chain(&tilted).enumerate() {
            let what = format!("body {number}");
            let copy = body.beside(by).expect("copied");
            let again = Body::new(copy.shape.duplicate(DVec3::ZERO).expect("the same"));
            let again = again.expect("worked out");
            assert_drawn_alike(&copy.mesh, &again.mesh, &what);
            assert_stands_alike(&copy.contact, &again.contact, &what);
            let sharp = [&copy, &again].map(|body| body.mesh.before_blends());
            assert_drawn_alike(sharp[0], sharp[1], &what);
            for end in 0..2 {
                let corners = |body: &Body| {
                    let own = OwnBox::of(&body.mesh, &body.contact);
                    [body.contact.bounds[end], own.corner([End::ALL[end]; 3])]
                };
                for (one, other) in corners(&copy).into_iter().zip(corners(&again)) {
                    assert!(one.abs_diff_eq(other, 1e-6), "{what}: {one} {other}");
                }
            }
        }
    }

    fn mirrored(axis: Axis, by: f64) -> KernelCommand {
        KernelCommand::MirrorBody {
            body: BODY,
            copy: None,
            mirror: Mirror { axis, by },
        }
    }

    #[test]
    fn an_image_is_shown_at_once_as_the_kernel_then_makes_it() {
        let mut bodies: Vec<_> = examples().iter().map(|example| made(example)).collect();
        bodies.push(made(&bracket(DVec3::new(30.0, 10.0, 12.0))));
        bodies.push(made(&patchwork(
            DVec3::ZERO,
            [Material::Oak, Material::Pine],
        )));
        bodies.extend(timbers().iter().map(|timber| made(timber)));
        for (blend, count) in [(Blend::Round, 12), (Blend::Bevel, 3)] {
            bodies.push(blended(&examples()[0], blend, count));
        }
        let tilted: Vec<_> = bodies.iter().map(|body| after(body, &tilts()[3])).collect();
        for (number, body) in bodies.iter().chain(&tilted).enumerate() {
            for (axis, by) in Axis::ALL.into_iter().zip([0.0, 180.5, -75.0]) {
                let what = format!("body {number} along {axis:?}");
                let mirror = Mirror { axis, by };
                let shown = mirror.apply(&body.mesh, &body.contact);
                let (mesh, contact) = shown.expect("something is there");
                let bodies = Bodies::from([(BODY, Rc::clone(body))]);
                let exact = carried_out(&[mirrored(axis, by)], bodies);
                assert_same_shown((&mesh, &contact), &exact, &what);
                assert_same_outline(&mesh, &exact.mesh, &what);
                assert_same_borders(&mesh, &exact.mesh, &what);
                if axis != Axis::Z {
                    // It is still as low in the same places.
                    let low = [&contact, &exact.contact].map(|own| own.corners.is_empty());
                    assert_eq!(low[0], low[1], "{what}");
                }
                // It takes up the same room, only somewhere else.
                for end in 0..2 {
                    let expected = body.contact.bounds[end] + axis.direction() * by;
                    let found = exact.contact.bounds[end];
                    assert!(found.abs_diff_eq(expected, 1e-6), "{what}: {found}");
                }
                let color = |mesh: &Mesh| -> BTreeMap<_, _> {
                    let vertices = mesh.vertices.iter();
                    let colors = vertices.map(|vertex| (vertex.face, vertex.color.to_array()));
                    colors
                        .map(|(face, color)| (face, color.map(f32::to_bits)))
                        .collect()
                };
                assert_eq!(color(&mesh), color(&exact.mesh), "{what}");
            }
        }
    }

    #[test]
    fn an_image_can_be_changed_like_any_other_body() {
        let mut examples = examples();
        examples.push(bracket(DVec3::new(900.0, -700.0, 0.0)));
        examples.extend(timbers());
        for (example, axis) in examples.into_iter().zip(Axis::ALL.into_iter().cycle()) {
            let image = [mirrored(axis, 90.0)];
            let example: Vec<_> = example.into_iter().chain(image).collect();
            assert_shown_as_made(&example, &[]);
            assert_shown_as_made(&example, &tilts()[3]);
        }
    }

    fn assert_drawn_alike(one: &Mesh, other: &Mesh, what: &str) {
        assert_same_grain(one, other, what);
        let faces = |mesh: &Mesh| {
            let faces = mesh.vertices.iter().map(|vertex| vertex.face);
            faces.collect::<Vec<_>>()
        };
        assert_eq!(faces(one), faces(other), "{what}");
        for (one, other) in one.vertices.iter().zip(&other.vertices) {
            assert!(one.position.abs_diff_eq(other.position, 1e-3), "{what}");
            assert!(one.normal.abs_diff_eq(other.normal, 1e-5), "{what}");
        }
        let points = |mesh: &Mesh| {
            let sides = mesh.edges.iter().chain(&mesh.hollows);
            let borders = mesh.borders.iter().flat_map(|border| border.points.clone());
            let blends = mesh.blends.iter().flat_map(|blended| blended.before.iter());
            let before = blends.flat_map(|border| border.points.clone());
            let rounds = mesh.rounds.iter().flat_map(|round| round.ends);
            let low = mesh.undersides.iter().flatten().copied();
            let pieces = mesh.pieces().flat_map(|(_, ends)| ends);
            let sides = sides.flat_map(|edge| edge.ends).chain(rounds).chain(low);
            sides
                .chain(borders)
                .chain(before)
                .chain(pieces)
                .chain(mesh.middle)
                .collect::<Vec<_>>()
        };
        let [one_points, other_points] = [one, other].map(points);
        assert_same_points(&one_points, &other_points, what);
    }
}
