//! A few bodies that stand on the floor, or do not quite, for trying things on.

use glam::{DVec3, Vec3};

use crate::kernel::protocol::{BodyId, Boolean, KernelCommand};
use crate::shape_maker::PLAIN_COLOR;

const BLUE: Vec3 = Vec3::new(0.33, 0.42, 0.55);
/// Nothing like the orange of what is selected.
const VIOLET: Vec3 = Vec3::new(0.30, 0.22, 0.52);

const JOINED: BodyId = BodyId(0);
const UPRIGHT: BodyId = BodyId(1);

/// One body of two parts on the floor, three blocks around it that are not quite, and a ramp that
/// is.
pub fn commands() -> Vec<KernelCommand> {
    let block = |body: u32, x: f64, y: f64, bottom: f64| KernelCommand::CreateBox {
        body: BodyId(body),
        min: DVec3::new(x, y, bottom),
        size: DVec3::new(30.0, 30.0, 20.0),
        color: PLAIN_COLOR,
    };
    vec![
        KernelCommand::CreateBox {
            body: JOINED,
            min: DVec3::new(-25.0, -25.0, 0.0),
            size: DVec3::new(50.0, 50.0, 30.0),
            color: BLUE,
        },
        KernelCommand::CreateBox {
            body: UPRIGHT,
            min: DVec3::new(-10.0, -40.0, 10.0),
            size: DVec3::new(20.0, 80.0, 40.0),
            color: VIOLET,
        },
        KernelCommand::BooleanOp {
            body: JOINED,
            tools: vec![UPRIGHT],
            operation: Boolean::Union,
        },
        block(2, 60.0, -70.0, 0.02),
        block(3, 60.0, 30.0, 15.0),
        block(4, -90.0, -70.0, -0.5),
        // A slice of a triangle with sides of 30, 40 and 50 mm, none of them alike.
        KernelCommand::CreatePrism {
            body: BodyId(5),
            outline: [[20.0, 0.0], [60.0, 0.0], [60.0, 30.0]]
                .map(|[y, z]| DVec3::new(-90.0, y, z))
                .into(),
            sweep: DVec3::X * 20.0,
            color: PLAIN_COLOR,
        },
    ]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use super::*;
    use crate::bodies::Bodies;
    use crate::kernel::modeler::Modeler;
    use crate::kernel::protocol::{KernelResult, RowState};
    use crate::viewport::floor_contact::{FloorContact, drops};
    use crate::viewport::mesh::Mesh;
    use crate::viewport::test_scene;

    fn solids() -> Vec<Mesh> {
        let mut modeler = Modeler::default();
        let mut bodies = Bodies::default();
        for command in commands() {
            bodies.apply(modeler.execute(command), |_| ());
        }
        bodies.meshes().to_vec()
    }

    /// To the nearest tenth of a micrometre, so that it can be compared.
    fn rounded(point: DVec3) -> [i64; 3] {
        (point * 1e4).round().as_i64vec3().to_array()
    }

    #[test]
    fn the_app_can_start_with_them_as_a_project_with_nothing_to_save() {
        let result = Modeler::default().execute(KernelCommand::StartWith(commands()));
        let KernelResult::ProjectOpened {
            path,
            is_saved,
            bodies,
            next,
            ..
        } = result
        else {
            panic!("{result:?}");
        };
        assert_eq!((path, is_saved, bodies.len()), (None, true, 5));
        assert_eq!(next, BodyId(6), "none of their numbers is used again");

        let mut modeler = Modeler::default();
        modeler.execute(KernelCommand::StartWith(commands()));
        let rows = modeler.past().rows;
        assert_eq!(rows.len(), commands().len());
        assert!(rows.iter().all(|row| row.state == RowState::InEffect));
    }

    #[test]
    fn exact_solids_match_the_bodies_made_by_hand() {
        let (solids, by_hand) = (solids(), test_scene::bodies());
        assert_eq!(solids.len(), by_hand.len());
        for (solid, by_hand) in solids.iter().zip(&by_hand) {
            let edges = |mesh: &Mesh| {
                let edges = mesh.edges.iter().map(|edge| {
                    let ends = BTreeSet::from(edge.ends.map(rounded));
                    (ends, BTreeSet::from(edge.faces.map(rounded)))
                });
                edges.collect::<BTreeSet<_>>()
            };
            assert_eq!(edges(solid), edges(by_hand));
            assert_eq!(solid.edges.len(), by_hand.edges.len());

            let drops = |mesh: &Mesh| -> BTreeSet<_> {
                drops(mesh).iter().map(|line| line.map(rounded)).collect()
            };
            assert_eq!(drops(solid), drops(by_hand));

            let stands = |mesh: &Mesh| {
                let contact = FloorContact::of(mesh).expect("not empty");
                let corners: BTreeSet<_> = contact.corners.into_iter().map(rounded).collect();
                let bounds = contact.bounds.map(rounded);
                (format!("{:.4?}", contact.standing), corners, bounds)
            };
            assert_eq!(stands(solid), stands(by_hand));

            // Every face that can be seen has the same color as before.
            let colors = |mesh: &Mesh| -> BTreeSet<_> {
                let vertices = mesh.vertices.iter();
                vertices
                    .map(|vertex| {
                        let color = rounded(vertex.color.as_dvec3());
                        (rounded(vertex.position.as_dvec3()), color)
                    })
                    .collect()
            };
            assert!(colors(solid).is_superset(&colors(by_hand)));
        }
    }
}
