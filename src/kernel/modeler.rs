//! Holds every solid, and carries out one command at a time on them.

use std::collections::HashMap;
use std::fs;
use std::path::PathBuf;

use cadrum::{Solid, Step, Tessellation};

use super::protocol::{BodyId, KernelCommand, KernelResult};
use super::shape::{Outcome, Shape, explain};
use super::tessellator::mesh_of;
use crate::viewport::floor_contact::FloorContact;

/// Finer than a 3D printer can follow.
const PRINT_DETAIL: Tessellation = Tessellation {
    deflection_linear: 0.01,
    deflection_angular: 0.1,
    relative_linear: false,
};

#[derive(Default)]
pub struct Modeler {
    shapes: HashMap<BodyId, Shape>,
}

impl Modeler {
    /// Carries out a command, or changes nothing and says why.
    pub fn execute(&mut self, command: KernelCommand) -> KernelResult {
        let (name, body) = (command.name(), command.body());
        self.try_execute(command)
            .unwrap_or_else(|message| KernelResult::KernelError {
                body,
                command: name,
                message,
            })
    }

    fn try_execute(&mut self, command: KernelCommand) -> Outcome<KernelResult> {
        match command {
            KernelCommand::CreateBox {
                body,
                min,
                size,
                color,
            } => self.add(body, || Shape::cuboid(min, size, color)),
            KernelCommand::CreateCylinder {
                body,
                base,
                height,
                radius,
                color,
            } => self.add(body, || Shape::cylinder(base, height, radius, color)),
            KernelCommand::CreatePrism {
                body,
                outline,
                sweep,
                color,
            } => self.add(body, || Shape::prism(&outline, sweep, color)),
            KernelCommand::ExtrudeFace {
                body,
                face,
                distance,
            } => self.change(body, |shape| shape.extrude(face, distance)),
            KernelCommand::ResizeBody {
                body,
                size,
                anchors,
            } => self.change(body, |shape| shape.resize(size, anchors)),
            KernelCommand::MoveBody { body, by } => self.change(body, |shape| shape.moved_by(by)),
            KernelCommand::FilletEdges {
                body,
                edges,
                radius,
            } => self.change(body, |shape| shape.fillet(&edges, radius)),
            KernelCommand::BooleanOp {
                body,
                tool,
                operation,
            } => {
                if body == tool {
                    return Err("A body cannot be combined with itself.".into());
                }
                let combined = self.shape(body)?.combine(self.shape(tool)?, operation)?;
                let result = self.store(body, combined, Some(tool))?;
                self.shapes.remove(&tool);
                Ok(result)
            }
            KernelCommand::DeleteBody { body } => {
                self.shape(body)?;
                self.shapes.remove(&body);
                Ok(KernelResult::BodyDeleted { body })
            }
            KernelCommand::ExportStep { bodies, path } => {
                let mut file = Vec::new();
                Solid::write_step(self.solids(&bodies)?, &mut file, Step::default())
                    .map_err(explain)?;
                save(path, &file)
            }
            KernelCommand::ExportStl { bodies, path } => {
                let mut file = Vec::new();
                Solid::mesh(self.solids(&bodies)?, PRINT_DETAIL)
                    .and_then(|mesh| mesh.write_stl(&mut file))
                    .map_err(explain)?;
                save(path, &file)
            }
        }
    }

    fn add(
        &mut self,
        body: BodyId,
        make: impl FnOnce() -> Outcome<Shape>,
    ) -> Outcome<KernelResult> {
        if self.shapes.contains_key(&body) {
            return Err("There is already a body with that number.".into());
        }
        self.store(body, make()?, None)
    }

    fn change(
        &mut self,
        body: BodyId,
        change: impl FnOnce(&Shape) -> Outcome<Shape>,
    ) -> Outcome<KernelResult> {
        let changed = change(self.shape(body)?)?;
        self.store(body, changed, None)
    }

    /// Keeps a shape once it has proved that it can be drawn.
    fn store(
        &mut self,
        body: BodyId,
        shape: Shape,
        consumed: Option<BodyId>,
    ) -> Outcome<KernelResult> {
        let mesh = mesh_of(&shape).map_err(explain)?;
        let contact = FloorContact::of(&mesh).ok_or("Nothing would be left of the body.")?;
        self.shapes.insert(body, shape);
        Ok(KernelResult::MeshUpdate {
            body,
            mesh: mesh.into(),
            contact,
            consumed,
        })
    }

    fn shape(&self, body: BodyId) -> Outcome<&Shape> {
        self.shapes
            .get(&body)
            .ok_or_else(|| "That body is no longer there.".into())
    }

    fn solids(&self, bodies: &[BodyId]) -> Outcome<Vec<&Solid>> {
        if bodies.is_empty() {
            return Err("No bodies were chosen.".into());
        }
        bodies
            .iter()
            .map(|&body| self.shape(body).map(|shape| &shape.solid))
            .collect()
    }
}

fn save(path: PathBuf, file: &[u8]) -> Outcome<KernelResult> {
    fs::write(&path, file).map_err(|error| explain(error.into()))?;
    Ok(KernelResult::ExportComplete { path })
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::path::Path;

    use glam::{DVec3, Vec3};

    use super::super::protocol::{Anchor, Boolean};
    use super::*;
    use crate::viewport::floor_contact::Standing;
    use crate::viewport::mesh::Mesh;

    const BLOCK: BodyId = BodyId(1);
    const DRILL: BodyId = BodyId(2);

    fn block() -> KernelCommand {
        KernelCommand::CreateBox {
            body: BLOCK,
            min: DVec3::ZERO,
            size: DVec3::splat(20.0),
            color: Vec3::ONE,
        }
    }

    fn drill() -> KernelCommand {
        KernelCommand::CreateCylinder {
            body: DRILL,
            base: DVec3::new(10.0, 10.0, -5.0),
            height: DVec3::Z * 30.0,
            radius: 4.0,
            color: Vec3::ONE,
        }
    }

    fn cut() -> KernelCommand {
        KernelCommand::BooleanOp {
            body: BLOCK,
            tool: DRILL,
            operation: Boolean::Subtract,
        }
    }

    /// A workshop with a block and a drill in it.
    fn modeler() -> Modeler {
        let mut modeler = Modeler::default();
        for command in [block(), drill()] {
            updated(modeler.execute(command));
        }
        modeler
    }

    fn updated(result: KernelResult) -> (BodyId, Mesh, Option<BodyId>) {
        match result {
            KernelResult::MeshUpdate {
                body,
                mesh,
                consumed,
                ..
            } => (body, *mesh, consumed),
            other => panic!("no new mesh: {other:?}"),
        }
    }

    fn assert_refused(result: KernelResult) {
        let KernelResult::KernelError { message, .. } = result else {
            panic!("should have been refused");
        };
        assert!(!message.is_empty());
    }

    fn highest(mesh: &Mesh) -> f32 {
        let heights = mesh.vertices.iter().map(|vertex| vertex.position.z);
        heights.fold(f32::NEG_INFINITY, f32::max)
    }

    #[test]
    fn a_new_body_comes_back_as_a_mesh() {
        let (body, mesh, consumed) = updated(Modeler::default().execute(block()));
        assert_eq!((body, consumed), (BLOCK, None));
        assert_eq!(mesh.indices.len(), 36);
    }

    #[test]
    fn a_name_in_use_is_not_given_to_a_second_body() {
        let mut modeler = modeler();
        assert_refused(modeler.execute(block()));
        assert_eq!(modeler.shapes.len(), 2);
    }

    #[test]
    fn cutting_uses_the_tool_up() {
        let mut modeler = modeler();
        let (body, _, consumed) = updated(modeler.execute(cut()));
        assert_eq!((body, consumed), (BLOCK, Some(DRILL)));
        assert_refused(modeler.execute(cut()));
    }

    #[test]
    fn a_deleted_body_is_gone_for_good() {
        let mut modeler = modeler();
        let delete = || KernelCommand::DeleteBody { body: BLOCK };
        let deleted = modeler.execute(delete());
        assert!(matches!(deleted, KernelResult::BodyDeleted { body: BLOCK }));
        assert_refused(modeler.execute(cut()));
        assert_refused(modeler.execute(delete()));
        assert_eq!(modeler.shapes.len(), 1);
    }

    #[test]
    fn a_failure_names_the_body_it_is_about() {
        let mut command = block();
        if let KernelCommand::CreateBox { size, .. } = &mut command {
            size.x = 0.0;
        }
        let result = Modeler::default().execute(command);
        assert!(matches!(
            result,
            KernelResult::KernelError {
                body: Some(BLOCK),
                ..
            }
        ));
    }

    /// Every face with its colour and the middle of its corners, and every edge likewise.
    fn parts(mesh: &Mesh, by: DVec3) -> Vec<(u32, String)> {
        let place = |points: Vec<DVec3>| {
            let middle = points.iter().sum::<DVec3>() / points.len() as f64 - by;
            format!("{:.3}", middle + DVec3::splat(1e-6))
        };
        let faces = mesh.vertices.iter().map(|vertex| vertex.face);
        let faces = faces.collect::<BTreeSet<_>>().into_iter().map(|face| {
            let own = || mesh.vertices.iter().filter(|vertex| vertex.face == face);
            let middle = place(own().map(|vertex| vertex.position.as_dvec3()).collect());
            let color = own().next().expect("not empty").color;
            (face, format!("{middle} {color}"))
        });
        let edges = mesh.outline.iter().map(|end| end.edge);
        let edges = edges.collect::<BTreeSet<_>>().into_iter().map(|edge| {
            let own = mesh.outline.iter().filter(|end| end.edge == edge);
            (
                edge,
                place(own.map(|end| end.position.as_dvec3()).collect()),
            )
        });
        faces.chain(edges).collect()
    }

    #[test]
    fn a_moved_body_keeps_its_faces_edges_and_colours() {
        let mut modeler = modeler();
        let (_, before, _) = updated(modeler.execute(cut()));
        let by = DVec3::new(-7.5, 12.25, 40.0);
        let (body, after, consumed) =
            updated(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
        assert_eq!((body, consumed), (BLOCK, None));
        assert_eq!(parts(&after, by), parts(&before, DVec3::ZERO));
        assert_eq!(highest(&after), highest(&before) + 40.0);
    }

    #[test]
    fn a_body_set_down_from_any_height_is_exactly_on_the_floor() {
        for height in [0.02, 0.1, 500.1, 1000.3, 77_777.7] {
            let mut modeler = Modeler::default();
            let mut raised = block();
            if let KernelCommand::CreateBox { min, .. } = &mut raised {
                *min = DVec3::new(33.3, -4.7, height);
            }
            let contact = |result| match result {
                KernelResult::MeshUpdate { contact, .. } => contact,
                other => panic!("no new mesh: {other:?}"),
            };
            let [min, _] = contact(modeler.execute(raised)).bounds;
            assert_eq!(min, DVec3::new(33.3, -4.7, height));
            let by = DVec3::new(0.0, 0.0, -min.z);
            let landed = contact(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
            assert_eq!(landed.standing, Standing::Touching, "from {height}");
            assert!(landed.bounds[0].z.abs() < 1e-9);
        }
    }

    #[test]
    fn a_body_is_not_moved_out_of_reach() {
        let mut modeler = modeler();
        for by in [DVec3::X * 1e9, DVec3::Y * f64::NAN] {
            assert_refused(modeler.execute(KernelCommand::MoveBody { body: BLOCK, by }));
        }
    }

    #[test]
    fn a_body_cannot_be_combined_with_itself() {
        let mut modeler = modeler();
        assert_refused(modeler.execute(KernelCommand::BooleanOp {
            body: BLOCK,
            tool: BLOCK,
            operation: Boolean::Union,
        }));
        assert_eq!(modeler.shapes.len(), 2);
    }

    #[test]
    fn later_commands_build_on_earlier_ones() {
        let mut modeler = modeler();
        let resized = modeler.execute(KernelCommand::ResizeBody {
            body: BLOCK,
            size: DVec3::new(20.0, 20.0, 35.0),
            anchors: [Anchor::Min; 3],
        });
        let (_, mesh, _) = updated(resized);
        assert_eq!(highest(&mesh), 35.0);
        let top = mesh.vertices.iter().find(|vertex| vertex.normal == Vec3::Z);
        let extruded = modeler.execute(KernelCommand::ExtrudeFace {
            body: BLOCK,
            face: top.expect("a top").face,
            distance: 5.0,
        });
        let (_, mesh, _) = updated(extruded);
        assert_eq!(highest(&mesh), 40.0);
        let corners = mesh.indices.len();
        let rounded = modeler.execute(KernelCommand::FilletEdges {
            body: BLOCK,
            edges: vec![mesh.outline[0].edge],
            radius: 2.0,
        });
        assert!(updated(rounded).1.indices.len() > corners);
    }

    #[test]
    fn a_failed_command_leaves_every_body_as_it_was() {
        let mut modeler = modeler();
        let before = modeler.shapes[&BLOCK].solid.id();
        for command in [
            KernelCommand::ExtrudeFace {
                body: BLOCK,
                face: 9999,
                distance: 5.0,
            },
            KernelCommand::FilletEdges {
                body: BodyId(77),
                edges: vec![0],
                radius: 1.0,
            },
            KernelCommand::BooleanOp {
                body: BLOCK,
                tool: BodyId(77),
                operation: Boolean::Union,
            },
        ] {
            assert_refused(modeler.execute(command));
        }
        assert_eq!(modeler.shapes[&BLOCK].solid.id(), before);
        assert_eq!(modeler.shapes.len(), 2);
    }

    /// One test, because the library keeps the state of its STEP reader and writer globally.
    #[test]
    fn step_files_hold_true_round_surfaces_at_full_size() {
        let mut modeler = modeler();
        updated(modeler.execute(cut()));
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("part.step");
        let export = |bodies, path: &Path| KernelCommand::ExportStep {
            bodies,
            path: path.into(),
        };
        let result = modeler.execute(export(vec![BLOCK], &path));
        assert!(matches!(result, KernelResult::ExportComplete { path: to } if to == path));
        let file = std::fs::read(&path).expect("a file");
        let text = String::from_utf8_lossy(&file);
        assert!(text.contains("CYLINDRICAL_SURFACE"));
        assert!(text.contains("SI_UNIT(.MILLI.,.METRE.)"));
        let read = Solid::read_step(&mut file.as_slice(), Default::default());
        let read = read.expect("a good file");
        let expected = 8000.0 - std::f64::consts::PI * 16.0 * 20.0;
        assert_eq!(read.len(), 1);
        assert!((read[0].volume() - expected).abs() < 1e-6);

        assert_refused(modeler.execute(export(vec![BLOCK], &folder.path().join("no/such.step"))));
        assert_refused(modeler.execute(export(vec![BodyId(77)], &path)));
        assert_refused(modeler.execute(export(vec![], &path)));
    }

    #[test]
    fn stl_files_hold_every_body_asked_for() {
        let mut modeler = modeler();
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("part.stl");
        let mut triangles_in = |bodies| {
            let path = path.clone();
            let result = modeler.execute(KernelCommand::ExportStl { bodies, path });
            assert!(matches!(result, KernelResult::ExportComplete { .. }));
            let file = std::fs::read(folder.path().join("part.stl")).expect("a file");
            let count = u32::from_le_bytes(file[80..84].try_into().expect("four bytes")) as usize;
            assert_eq!(file.len(), 84 + count * 50);
            count
        };
        assert_eq!(triangles_in(vec![BLOCK]), 12);
        assert!(triangles_in(vec![BLOCK, DRILL]) > 100);
    }
}
