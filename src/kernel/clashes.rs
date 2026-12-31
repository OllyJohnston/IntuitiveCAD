//! Finding out what a shape that stands out runs into. Nothing keeps it from being there, as whatever is
//! in its way may be cut or moved next.

use super::parts::HoleMade;
use super::protocol::{BodyId, Clash};
use super::shape::{Outcome, Shape, explain};
use super::steps::Body;
use super::tessellator::mesh_of;

/// Bodies with less than this many millimetres of each other only touch.
const CLOSE: f64 = 1e-3;

/// All of these bodies that any of the shapes are partly inside of.
pub fn of<'a>(
    shapes: &[Shape],
    bodies: impl IntoIterator<Item = (BodyId, &'a Body)>,
) -> Outcome<Vec<Clash>> {
    let mut clashes = Vec::new();
    for (id, body) in bodies {
        let shared = shared(shapes, &body.shape)?;
        clashes.extend(clash(id, shared.into_iter().map(|(_, piece)| piece))?);
    }
    clashes.sort_by_key(|clash| clash.body);
    Ok(clashes)
}

/// What shapes that were changed run into of the body that they stand on. By now it is one with them, so
/// that goes by what it was like `before` it had any of them, and what was drawn out of it `since`.
pub fn with_own(
    raised: &[&HoleMade],
    id: BodyId,
    before: Option<&Body>,
    since: &[&HoleMade],
) -> Outcome<Option<Clash>> {
    let mut found = Vec::new();
    if let Some(before) = before {
        let made = raised.iter().map(|raised| raised.as_made());
        let made: Vec<_> = made.collect::<Outcome<_>>()?;
        let shared = shared(&made, &before.shape)?.into_iter();
        found.extend(shared.map(|(of, piece)| raised[of].as_it_went(&piece)));
    }
    let now = raised.iter().map(|raised| raised.removed.shape());
    let now: Vec<_> = now.collect::<Outcome<_>>()?;
    for other in since {
        let shared = shared(&now, &other.removed.shape()?)?.into_iter();
        found.extend(shared.map(|(_, piece)| piece));
    }
    clash(id, found.into_iter())
}

/// Has each body only once, with everything that runs into it.
pub fn add(all: &mut Vec<Clash>, more: Vec<Clash>) {
    for clash in more {
        match all.iter_mut().find(|own| own.body == clash.body) {
            Some(own) => own.shared.extend(clash.shared),
            None => all.push(clash),
        }
    }
}

fn clash(body: BodyId, shared: impl Iterator<Item = Shape>) -> Outcome<Option<Clash>> {
    let meshes = shared.map(|piece| mesh_of(&piece));
    let shared: Vec<_> = meshes.collect::<Result<_, _>>().map_err(explain)?;
    Ok((!shared.is_empty()).then_some(Clash { body, shared }))
}

/// What there is of something where any of these are, each with the first one that is there.
fn shared(shapes: &[Shape], other: &Shape) -> Outcome<Vec<(usize, Shape)>> {
    let [low, high] = other.solid.bounding_box();
    let is_near = |shape: &Shape| {
        let [min, max] = shape.solid.bounding_box();
        min.cmplt(high - CLOSE).all() && low.cmplt(max - CLOSE).all()
    };
    let near = (0..shapes.len()).filter(|&shape| is_near(&shapes[shape]));
    let near: Vec<_> = near.collect();
    // This takes long enough to leave it out wherever that is possible.
    let tools: Vec<_> = near.iter().map(|&shape| shapes[shape].same()).collect();
    let pieces = Shape::shared_by_all(&tools, other)?.into_iter();
    let pieces = pieces.map(|(of, piece)| (near[of.first().copied().unwrap_or_default()], piece));
    Ok(pieces.collect())
}

#[cfg(test)]
mod tests {
    use glam::DVec3;

    use super::super::modeler::Modeler;
    use super::super::protocol::{HoleEdit, HoleRow, KernelCommand, KernelResult, Tried};
    use super::super::raised::changed::shape;
    use super::super::raised::tests::{
        LEG, NEXT, RAIL, SIZE, TOOL, WHOLE, board, do_all, draw, on_top, rail,
    };
    use super::*;
    use crate::digging::asked_of;
    use crate::viewport::axes::Axis;
    use crate::viewport::drawing::Figure;
    use crate::viewport::mesh::bounds_of;
    use crate::viewport::rotation::Rotation;

    const BLOCK: Figure = Figure::Rectangle([10.0, 10.0]);
    const UP: f64 = SIZE.z;

    fn tried(modeler: &mut Modeler, edit: KernelCommand) -> Tried {
        match modeler.execute(KernelCommand::Try(edit.into())) {
            KernelResult::Tried(Ok(tried)) => *tried,
            other => panic!("{other:?}"),
        }
    }

    /// Which bodies there would be anything of in the way, and where.
    fn found(modeler: &mut Modeler, edit: KernelCommand) -> Vec<(BodyId, [DVec3; 2])> {
        let clashes = tried(modeler, edit).clashes.into_iter();
        let found = clashes.map(|clash| {
            let vertices = clash.shared.iter().flat_map(|mesh| &mesh.vertices);
            let bounds = bounds_of(vertices.map(|vertex| vertex.position.as_dvec3()));
            let rounded = |at: DVec3| (at * 1e3).round() / 1e3;
            (clash.body, bounds.expect("some of it").map(rounded))
        });
        found.collect()
    }

    fn block(at: [f64; 2], out: f64, is_separate: bool) -> KernelCommand {
        let drawing = on_top([at[0], at[1], UP], BLOCK, out);
        draw(NEXT, drawing, WHOLE, is_separate)
    }

    #[test]
    fn whatever_a_new_shape_runs_into_is_found_but_not_what_it_only_touches() {
        // The other board is 12 above the rail, over its first half.
        let mut modeler = rail(0.0);
        let above = DVec3::new(-SIZE.x / 2.0, 0.0, UP + 12.0);
        do_all(&mut modeler, [board(LEG, above)]);
        for is_separate in [false, true] {
            let mut into = |at, out| found(&mut modeler, block(at, out, is_separate));
            assert_eq!(into([20.0, 40.0], 12.0), [], "it only touches it");
            assert_eq!(into([65.0, 40.0], 30.0), [], "it stands beside it");
            let shared = [[15.0, 35.0, UP + 12.0], [25.0, 45.0, UP + 20.0]];
            let shared = shared.map(DVec3::from);
            assert_eq!(into([20.0, 40.0], 20.0), [(LEG, shared)]);
        }
        // It is only a warning.
        do_all(&mut modeler, [block([20.0, 40.0], 20.0, true)]);
        assert!(modeler.body(NEXT).is_some());
    }

    #[test]
    fn it_can_run_into_what_stands_out_of_the_same_body_already() {
        let mut modeler = rail(0.0);
        let first = draw(TOOL, on_top([20.0, 40.0, UP], BLOCK, 8.0), WHOLE, false);
        do_all(&mut modeler, [first]);
        let shared = [[21.0, 35.0, UP], [25.0, 45.0, UP + 5.0]].map(DVec3::from);
        for is_separate in [false, true] {
            let edit = block([26.0, 40.0], 5.0, is_separate);
            assert_eq!(found(&mut modeler, edit), [(RAIL, shared)]);
        }
        let beside = block([30.0, 40.0], 5.0, false);
        assert_eq!(found(&mut modeler, beside), []);
    }

    #[test]
    fn so_can_one_that_is_changed_or_repeated_wherever_its_body_has_gone() {
        let mut modeler = rail(0.0);
        let blocks = [(TOOL, 20.0), (NEXT, 60.0)];
        let blocks =
            blocks.map(|(tool, x)| draw(tool, on_top([x, 40.0, UP], BLOCK, 5.0), WHOLE, false));
        do_all(&mut modeler, blocks);
        let away = DVec3::Y * 200.0;
        let moved = KernelCommand::MoveBody {
            body: RAIL,
            by: away,
        };
        // Over the last quarter of it.
        let other = board(LEG, away + DVec3::new(90.0, 0.0, UP + 2.0));
        do_all(&mut modeler, [moved, other]);
        let top = away + DVec3::new(20.0, 40.0, UP + 5.0);
        let first = shape(&mut modeler, RAIL, top.to_array(), DVec3::Z);
        let row = |more, by| {
            let row = HoleRow {
                more,
                by: DVec3::X * by,
                only: None,
            };
            asked_of(&first, HoleEdit::Repeat(row))
        };
        assert_eq!(found(&mut modeler, row(1, 20.0)), []);
        let in_block = [[55.0, 35.0, UP], [57.0, 45.0, UP + 5.0]].map(|at| away + DVec3::from(at));
        assert_eq!(found(&mut modeler, row(1, 32.0)), [(RAIL, in_block)]);
        let in_leg = [[90.0, 35.0, UP + 2.0], [97.0, 45.0, UP + 5.0]];
        let in_leg = in_leg.map(|at| away + DVec3::from(at));
        assert_eq!(found(&mut modeler, row(1, 72.0)), [(LEG, in_leg)]);
        assert_eq!(
            found(&mut modeler, row(2, 36.0)),
            [
                (
                    RAIL,
                    [[55.0, 35.0, UP], [61.0, 45.0, UP + 5.0]].map(|at| away + DVec3::from(at))
                ),
                (LEG, in_leg),
            ]
        );
        // The other way round, into what was there before it.
        let top = away + DVec3::new(60.0, 40.0, UP + 5.0);
        let second = shape(&mut modeler, RAIL, top.to_array(), DVec3::Z);
        let back = HoleRow {
            more: 1,
            by: DVec3::X * -32.0,
            only: None,
        };
        let back = asked_of(&second, HoleEdit::Repeat(back));
        let in_first = [[23.0, 35.0, UP], [25.0, 45.0, UP + 5.0]].map(|at| away + DVec3::from(at));
        assert_eq!(found(&mut modeler, back), [(RAIL, in_first)]);
        let away_with = |body| KernelCommand::MoveBody {
            body,
            by: DVec3::Z * 500.0,
        };
        // Turned as well, which the block in its way was along with it.
        let turned = KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(Axis::Z, 180.0, None).expect("a turn"),
        };
        do_all(&mut modeler, [away_with(LEG), turned]);
        let there = found(&mut modeler, row(1, 32.0));
        let [(RAIL, [min, max])] = there[..] else {
            panic!("{there:?}");
        };
        assert!((max - min).abs_diff_eq(DVec3::new(2.0, 10.0, 5.0), 1e-2));
        let [rail, _] = modeler.body(RAIL).expect("there").contact.bounds;
        assert!((min.x - rail.x - 63.0).abs() < 1e-2, "{min} {rail}");
    }
}
