//! Finds out whether two bodies touch or run into each other, from what is shown of them.

use glam::DVec3;

use super::faces::Body;
use super::floor_contact::FloorContact;
use super::joins;
use super::mesh::Mesh;
use super::picking::Ray;
use super::round::Round;

/// How far from parallel two directions may be, as the square of the sine of the angle.
const PARALLEL: f64 = 1e-12;

/// Whether two bodies are together anywhere. The slightest gap keeps them apart.
pub fn is_together(one: (&Mesh, &FloorContact), other: (&Mesh, &FloorContact)) -> bool {
    let [body, other_body] = [one, other].map(|(mesh, contact)| Body::new(mesh, contact.bounds));
    let slack = 4.0 * body.slack.max(other_body.slack);
    if body.gap_to(&other_body).max_element() > slack {
        return false;
    }
    let runs_into = |one: &Body<'_>, other: &Body<'_>| {
        rests_along(one, other, slack) || reaches_into(one, other, slack)
    };
    let mut joins = joins::between(one, other).into_iter();
    joins.any(|join| join.is_touching())
        || runs_into(&body, &other_body)
        || runs_into(&other_body, &body)
        || outer_rounds(&body).any(|one| {
            outer_rounds(&other_body).any(|other| are_rounds_together(one, other, slack))
        })
}

/// Whether a round side of a body lies along a flat one of the other, where only a line of it does.
fn rests_along(body: &Body<'_>, other: &Body<'_>, slack: f64) -> bool {
    let faces = other.flat_faces();
    let mut lines = outer_rounds(body).flat_map(|round| {
        faces.iter().filter_map(|face| {
            let towards = -face.normal.reject_from_normalized(round.axis());
            let towards = towards.try_normalize()?;
            Some(round.ends.map(|end| end + towards * (round.radius + slack)))
        })
    });
    lines.any(|line| crosses(line, other.mesh, 0.0) || is_inside(line[0], other.mesh))
}

fn outer_rounds<'a>(body: &Body<'a>) -> impl Iterator<Item = &'a Round> + use<'a> {
    body.mesh.rounds.iter().filter(|round| !round.is_hole)
}

/// Whether two round sides come together beside each other, rather than end to end.
fn are_rounds_together(one: &Round, other: &Round, slack: f64) -> bool {
    let [from, other_from] = [one.ends[0], other.ends[0]];
    let (along, other_along) = (one.ends[1] - from, other.ends[1] - other_from);
    let apart = from - other_from;
    let reach = one.radius + other.radius + slack;
    let across = along.cross(other_along);
    let steepness = across.length_squared();
    if steepness < PARALLEL * along.length_squared() * other_along.length_squared() {
        let share = |end: DVec3| (end - from).dot(along) / along.length_squared();
        let [a, b] = other.ends.map(share);
        let is_beside = a.min(b) < 1.0 && a.max(b) > 0.0;
        return is_beside && apart.reject_from(along).length() <= reach;
    }
    // Where the two axes are nearest to each other, as a share of each.
    let share = other_along.cross(apart).dot(across) / steepness;
    let other_share = along.cross(apart).dot(across) / steepness;
    let is_within = [share, other_share]
        .iter()
        .all(|share| (0.0..=1.0).contains(share));
    is_within && apart.dot(across).abs() / steepness.sqrt() <= reach
}

/// Whether any corner or side of a body's triangles is within the other one.
fn reaches_into(body: &Body<'_>, other: &Body<'_>, slack: f64) -> bool {
    let min = other.bounds[0] - slack;
    let max = other.bounds[1] + slack;
    let is_clear =
        |[from, to]: [DVec3; 2]| from.max(to).cmplt(min).any() || from.min(to).cmpgt(max).any();
    let within = body.mesh.vertices.first();
    let within = within.is_some_and(|corner| is_inside(corner.position.as_dvec3(), other.mesh));
    within
        || body.mesh.triangles().any(|[a, b, c]| {
            let mut sides = [[a, b], [b, c], [c, a]].into_iter();
            sides.any(|side| !is_clear(side) && crosses(side, other.mesh, slack))
        })
}

/// Whether a line passes through the surface of a body, further than `slack` from its ends, where it
/// may only just come up to that.
fn crosses([from, to]: [DVec3; 2], body: &Mesh, slack: f64) -> bool {
    let length = from.distance(to);
    if length <= 2.0 * slack {
        return false;
    }
    let direction = (to - from) / length;
    let ray = Ray {
        origin: from + direction * slack,
        direction,
    };
    let distance = body.nearest_to(ray);
    distance.is_some_and(|distance| distance < length - 2.0 * slack)
}

fn is_inside(point: DVec3, body: &Mesh) -> bool {
    // Along no edge that anything is likely to have.
    let direction = DVec3::new(0.36, 0.48, 0.8);
    let ray = Ray {
        origin: point,
        direction,
    };
    let surface = body.surface_under(ray);
    surface.is_some_and(|(_, outwards)| outwards.dot(direction) > 0.0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kernel::modeler::Modeler;
    use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
    use crate::viewport::axes::Axis;
    use crate::viewport::rotation::Rotation;
    use glam::Vec3;

    type Made = (Mesh, FloorContact);

    fn made(commands: impl IntoIterator<Item = KernelCommand>) -> Made {
        let mut modeler = Modeler::default();
        let mut last = None;
        for command in commands {
            match modeler.execute(command) {
                KernelResult::MeshUpdate { mesh, contact, .. } => last = Some((*mesh, contact)),
                other => panic!("{other:?}"),
            }
        }
        last.expect("a body")
    }

    fn block(min: [f64; 3], size: [f64; 3]) -> KernelCommand {
        KernelCommand::CreateBox {
            body: BodyId(0),
            min: min.into(),
            size: size.into(),
            color: Vec3::ONE,
        }
    }

    fn rod(base: [f64; 3], height: [f64; 3], radius: f64) -> KernelCommand {
        KernelCommand::CreateCylinder {
            body: BodyId(0),
            base: base.into(),
            height: height.into(),
            radius,
            color: Vec3::ONE,
        }
    }

    fn check(one: &Made, other: KernelCommand, expected: bool) {
        let words = format!("{other:?}");
        let other = made([other]);
        let [a, b] = [one, &other].map(|(mesh, contact)| (mesh, contact));
        assert_eq!(is_together(a, b), expected, "{words}");
        assert_eq!(is_together(b, a), expected, "the other way round: {words}");
    }

    #[test]
    fn boards_are_together_from_the_moment_that_they_touch() {
        let side = made([block([0.0, 0.0, 0.0], [18.0, 300.0, 1800.0])]);
        let shelf = |x: f64, z: f64| block([x, 10.0, z], [764.0, 280.0, 18.0]);
        check(&side, shelf(18.0, 500.0), true);
        check(&side, shelf(18.02, 500.0), false);
        check(&side, shelf(12.0, 500.0), true); // let into it
        check(&side, shelf(-300.0, 500.0), true); // right through it
        check(&side, shelf(0.0, 1800.0), true);
        check(&side, shelf(0.0, 1800.02), false);
        check(&side, shelf(900.0, 500.0), false);
        check(&side, block([4.0, 40.0, 40.0], [5.0; 3]), true); // all within it
    }

    #[test]
    fn a_rod_is_together_with_what_it_lies_on_or_goes_through() {
        let board = made([block([0.0, 0.0, 100.0], [18.0, 300.0, 50.0])]);
        // Lying across the narrow top, with both of its ends far out.
        let across = |z: f64| rod([-333.0, 150.0, z], [700.0, 0.0, 0.0], 10.0);
        check(&board, across(160.0), true);
        check(&board, across(160.02), false);
        check(&board, across(125.0), true);
        check(&board, across(90.0), true); // the board lies on it
        check(&board, across(89.98), false);
        let short = |z: f64| rod([4.0, 150.0, z], [6.0, 0.0, 0.0], 10.0);
        check(&board, short(160.0), true);
        check(&board, short(160.02), false);
    }

    #[test]
    fn a_rod_is_together_with_a_wall_or_another_rod_beside_it() {
        let wall = made([block([0.0, 0.0, 0.0], [18.0, 300.0, 300.0])]);
        let rail = |x: f64| rod([x, 20.0, 150.0], [0.0, 200.0, 0.0], 7.0);
        check(&wall, rail(25.0), true);
        check(&wall, rail(25.02), false);
        let lower = made([rod([0.0, 0.0, 10.0], [100.0, 0.0, 0.0], 10.0)]);
        let crossing = |z: f64| rod([33.0, -40.0, z], [0.0, 90.0, 0.0], 7.0);
        check(&lower, crossing(27.0), true);
        check(&lower, crossing(27.02), false);
        let along = |x: f64, y: f64| rod([x, y, 10.0], [50.0, 0.0, 0.0], 7.0);
        check(&lower, along(20.0, 17.0), true);
        check(&lower, along(20.0, 17.02), false);
        check(&lower, along(101.0, 0.0), false); // in line, just past its end
        check(&lower, along(100.0, 0.0), true);
    }

    #[test]
    fn a_body_at_an_angle_only_reaches_as_far_as_it_really_does() {
        let turned = made([
            block([0.0, 0.0, 100.0], [100.0; 3]),
            KernelCommand::RotateBody {
                body: BodyId(0),
                rotation: Rotation::new(Axis::Z, 45.0, None).expect("a turn"),
            },
        ]);
        // In the corner of the box around it, but not in the body.
        check(&turned, block([-18.0, -18.0, 120.0], [15.0; 3]), false);
        check(&turned, block([-18.0, 40.0, 120.0], [15.0; 3]), true);
    }
}
