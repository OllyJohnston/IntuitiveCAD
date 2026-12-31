//! Shapes that are drawn on a side of a body and stand out of it, as part of the same piece or as an
//! object of their own.

use std::collections::HashSet;
use std::rc::Rc;

use super::cutting::cutter_of;
use super::parts::Assemblies;
use super::protocol::{BodyId, Boolean, CutOut, CutSite, Fit, StepId};
use super::shape::{Outcome, Shape};
use super::steps::{Bodies, Body, Made};
use super::timeline::Trouble;
use crate::viewport::finish::Coat;
use crate::viewport::frame::OwnBox;

const NOT_ON_IT: &str = "No part of the shape is on the face, so nothing would hold it.";
const NOT_ALL_ON_IT: &str = "Some of them would not be on the face.";
const NOTHING_NEW: &str = "There is already as much of the object where the shape would be.";
const PART_GONE: &str = "The part that it is drawn on is no longer there.";
/// Less than this many cubic millimetres is nothing but rounding.
const LEAST: f64 = 1e-3;

/// Joins what was drawn to the body that it is on, or makes a body of it.
pub fn carry_out((step, cut): (StepId, &CutOut), bodies: &Bodies, assemblies: &Assemblies) -> Made {
    if cut.from.is_empty() {
        // It was taken off again.
        return Ok(vec![(cut.cutter, None)]);
    }
    if cut.adds_body() && !cut.reshaped.is_empty() {
        let piece = reshaped_piece((step, cut), bodies, assemblies)?;
        return Ok(vec![(cut.cutter, Some(piece))]);
    }
    let (host, Raised { shapes, joined }) = raise((step, cut), bodies, assemblies)?;
    Ok(if cut.adds_body() {
        let piece = shapes.into_iter().next();
        let piece = piece.map(|piece| Body::left(piece, HashSet::new()));
        vec![(cut.cutter, piece)]
    } else {
        let all = (0..cut.places().len()).collect();
        vec![(host, Some(Body::left(joined, all))), (cut.cutter, None)]
    })
}

/// What to show while that is tried out: the body with what was drawn on it, whether or not they are
/// to be one, and all that was drawn.
pub fn shown(
    (step, cut): (StepId, &CutOut),
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Result<(BodyId, Rc<Body>, Vec<Shape>), Trouble> {
    let (host, Raised { joined, shapes, .. }) = raise((step, cut), bodies, assemblies)?;
    Ok((host, Body::left(joined, HashSet::new()), shapes))
}

/// A piece with another shape than it was drawn with. It can have gone anywhere since, so that this need
/// not be on anything, but it is still of the same as what it was drawn on.
fn reshaped_piece(
    (step, cut): (StepId, &CutOut),
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Result<Rc<Body>, Trouble> {
    let site = cut.from.first().ok_or(Trouble::Resting)?;
    let host = bodies.get(&site.body).ok_or(Trouble::Resting)?;
    let as_drawn = CutOut {
        reshaped: Vec::new(),
        ..cut.clone()
    };
    let [as_drawn, now] = [&as_drawn, cut].map(|cut| cutter_of(cut, |body| bodies.get(&body)));
    let (as_drawn, now) = (as_drawn?, now?);
    let piece = shapes_at(host, *site, assemblies).and_then(|on| {
        let looks = holding(&on, &as_drawn.shape)?.ok_or(NOT_ON_IT)?;
        Ok(separate(&now.shape, looks)?.marked(cut.mark(step, 0)))
    });
    let piece = piece.map_err(Trouble::Failed)?;
    Ok(Body::left(piece, HashSet::new()))
}

struct Raised {
    /// What was drawn, looking like what it is on, and all that was repeated from it.
    shapes: Vec<Shape>,
    /// What it is on together with that, and all that was repeated from it.
    joined: Shape,
}

fn raise(
    (step, cut): (StepId, &CutOut),
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Result<(BodyId, Raised), Trouble> {
    let site = cut.from.first().ok_or(Trouble::Resting)?;
    let host = bodies.get(&site.body).ok_or(Trouble::Resting)?;
    let raised = cutter_of(cut, |body| bodies.get(&body))?;
    let raised = join_all((step, cut), (host, *site), &raised.shape, assemblies);
    Ok((site.body, raised.map_err(Trouble::Failed)?))
}

fn join_all(
    (step, cut): (StepId, &CutOut),
    (host, site): (&Body, CutSite),
    drawn: &Shape,
    assemblies: &Assemblies,
) -> Outcome<Raised> {
    let on = shapes_at(host, site, assemblies)?;
    let looks = holding(&on, drawn)?.ok_or(NOT_ON_IT)?;
    let shape = if cut.adds_body() {
        separate(drawn, looks)?
    } else {
        drawn.looking_like(looks)
    };
    let places = cut.places().into_iter().enumerate();
    let shapes = places.map(|(nth, place)| Ok(shape.duplicate(place)?.marked(cut.mark(step, nth))));
    let shapes: Vec<_> = shapes.collect::<Outcome<_>>()?;
    for repeated in &shapes[1..] {
        holding(&on, repeated)?.ok_or(NOT_ALL_ON_IT)?;
    }
    let joined = join(host, &shapes)?;
    Ok(Raised { shapes, joined })
}

/// A piece of its own, of the same as what it is on. Any grain goes along its longest side, as nobody
/// would cut it any other way.
fn separate(raised: &Shape, on: &Shape) -> Outcome<Shape> {
    let piece = raised.looking_like(on);
    match piece.finish().map(|finish| finish.material) {
        Some(material) if material.has_grain() => {
            let made = Body::new(piece.same())?;
            let own = OwnBox::of(&made.mesh, &made.contact);
            piece.coated(&own, Coat::lengthways(material, &own))
        }
        _ => Ok(piece),
    }
}

/// All that there is of what a shape is drawn on.
fn shapes_at(host: &Body, site: CutSite, assemblies: &Assemblies) -> Outcome<Vec<Shape>> {
    let Some(at) = site.board else {
        return Ok(vec![host.shape.same()]);
    };
    let mut boards = assemblies.boards(site.body)?.into_iter();
    let board = boards.find(|board| board.at == at);
    Ok(board.ok_or(PART_GONE)?.shapes)
}

/// The first of these that a shape touches.
fn holding<'a>(on: &'a [Shape], raised: &Shape) -> Outcome<Option<&'a Shape>> {
    for shape in on {
        if Shape::fit(&[shape, raised])? == Fit::Touching {
            return Ok(Some(shape));
        }
    }
    Ok(None)
}

fn join(host: &Body, raised: &[Shape]) -> Outcome<Shape> {
    let all: Vec<_> = raised.iter().collect();
    let joined = host.shape.combine(&all, Boolean::Union)?;
    if joined.solid.volume() - host.shape.solid.volume() < LEAST {
        return Err(NOTHING_NEW.into());
    }
    Ok(joined.with_raised(raised))
}

#[cfg(test)]
pub mod changed;

#[cfg(test)]
mod corners;

#[cfg(test)]
mod pieces;

#[cfg(test)]
mod rounded;

#[cfg(test)]
pub mod tests {
    use std::f64::consts::PI;

    use glam::{DVec3, Vec3};

    use super::super::modeler::Modeler;
    use super::super::protocol::{Boards, BodyId, KernelCommand, KernelResult, StepId};
    use super::*;
    use crate::setup::Setup;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends;
    use crate::viewport::changes::{End, Size};
    use crate::viewport::drawing::{Drawing, Figure, Pull};
    use crate::viewport::finish::Material;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::rotation::Rotation;

    pub const RAIL: BodyId = BodyId(0);
    pub const LEG: BodyId = BodyId(1);
    pub const TOOL: BodyId = BodyId(7);
    pub const NEXT: BodyId = BodyId(8);
    pub const COPY: BodyId = BodyId(9);
    pub const SIZE: DVec3 = DVec3::new(120.0, 80.0, 18.0);
    pub const VOLUME: f64 = 120.0 * 80.0 * 18.0;
    pub const TENON: Figure = Figure::Rectangle([40.0, 10.0]);

    pub fn board(body: BodyId, min: DVec3) -> KernelCommand {
        KernelCommand::CreateBox {
            body,
            min,
            size: SIZE,
            color: Vec3::splat(0.4),
        }
    }

    pub fn do_all(modeler: &mut Modeler, edits: impl IntoIterator<Item = KernelCommand>) {
        for edit in edits {
            let done = modeler.execute(edit);
            let is_done = matches!(
                done,
                KernelResult::MeshUpdate { .. }
                    | KernelResult::Rebuilt { .. }
                    | KernelResult::BodyDeleted { .. }
            );
            assert!(is_done, "{done:?}");
        }
    }

    fn turn(degrees: f64) -> Option<KernelCommand> {
        let rotation = Rotation::new(Axis::Y, degrees, None)?;
        let body = RAIL;
        Some(KernelCommand::RotateBody { body, rotation })
    }

    /// A rail that may have been turned.
    pub fn rail(degrees: f64) -> Modeler {
        let mut modeler = Modeler::default();
        let made = [board(RAIL, DVec3::ZERO)].into_iter();
        do_all(&mut modeler, made.chain(turn(degrees)));
        modeler
    }

    /// The rail merged with another board, beyond its lower end along X.
    pub fn joined() -> Modeler {
        let mut modeler = rail(0.0);
        let merge = KernelCommand::BooleanOp {
            body: RAIL,
            tools: vec![LEG],
            operation: Boolean::Union,
        };
        do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x), merge]);
        modeler
    }

    /// On the side of the rail that looks along its own X, from there its Y goes across.
    pub fn on_end(modeler: &Modeler, figure: Figure, out: f64) -> Drawing {
        let own = modeler.body(RAIL).expect("there").shape.own_box();
        let [x, y, z] = own.frame.directions();
        let [min, max] = own.reach;
        let middle = min.midpoint(max).with_x(max.x);
        Drawing {
            ways: [y, z, x],
            middle: own.frame.to_world(middle),
            figure,
            pull: Pull::By(out),
        }
    }

    pub fn on_top(at: [f64; 3], figure: Figure, pull: f64) -> Drawing {
        Drawing {
            ways: DVec3::AXES,
            middle: at.into(),
            figure,
            pull: Pull::By(pull),
        }
    }

    pub fn draw(
        cutter: BodyId,
        drawing: Drawing,
        site: CutSite,
        is_separate: bool,
    ) -> KernelCommand {
        KernelCommand::CutWith(CutOut {
            cutter,
            from: vec![site],
            clearance: None,
            drawn: Some(drawing.into()),
            is_separate,
            reshaped: Vec::new(),
            rows: Vec::new(),
        })
    }

    pub const WHOLE: CutSite = CutSite {
        body: RAIL,
        board: None,
    };

    pub fn volume(modeler: &Modeler) -> f64 {
        let body = modeler.body(RAIL).expect("there");
        body.shape.solid.volume()
    }

    pub fn assert_volume(modeler: &Modeler, expected: f64) {
        let volume = volume(modeler);
        assert!(
            (volume - expected).abs() < 1e-3,
            "{volume} is not {expected}"
        );
    }

    pub fn found(modeler: &mut Modeler, body: BodyId) -> Boards {
        match modeler.execute(KernelCommand::FindBoards { body }) {
            KernelResult::BoardsFound(_, boards) => boards,
            other => panic!("{other:?}"),
        }
    }

    fn rounded(size: DVec3) -> [f64; 3] {
        size.to_array().map(|length| (length * 1e3).round() / 1e3)
    }

    /// How large each piece is that a body takes, as the cut list has it.
    pub fn pieces(modeler: &Modeler, body: BodyId) -> Vec<[f64; 3]> {
        let past = modeler.past();
        match past.merged.get(&body).filter(|own| !own.is_resized) {
            Some(own) => own.boards.iter().map(|board| rounded(board.size)).collect(),
            None => {
                let made = modeler.body(body).expect("there");
                let [min, max] = OwnBox::of(&made.mesh, &made.contact).reach;
                vec![rounded(max - min)]
            }
        }
    }

    pub fn refusal(modeler: &mut Modeler, edit: KernelCommand) -> String {
        match modeler.execute(edit) {
            KernelResult::KernelError { message, .. } => message,
            KernelResult::PartRefused { reason, .. } => reason,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_tenon_is_one_piece_with_its_board_however_that_is_turned() {
        for degrees in [0.0, 30.0] {
            let mut modeler = rail(degrees);
            let drawing = on_end(&modeler, TENON, 30.0);
            let stock = found(&mut modeler, RAIL).stock;
            assert_eq!(rounded(stock.size()), SIZE.to_array());
            let expected = [150.0, 80.0, 18.0];
            assert_eq!(rounded(stock.with(&drawing).size()), expected);

            let edit = draw(TOOL, drawing, WHOLE, false);
            let tried = modeler.execute(KernelCommand::Try(edit.clone().into()));
            assert!(matches!(tried, KernelResult::Tried(Ok(_))), "{tried:?}");
            assert_volume(&modeler, VOLUME);
            do_all(&mut modeler, [edit]);
            assert_volume(&modeler, VOLUME + 40.0 * 10.0 * 30.0);
            assert_eq!(pieces(&modeler, RAIL), [expected]);
            assert!(modeler.body(TOOL).is_none());
            do_all(&mut modeler, [KernelCommand::Undo]);
            assert_volume(&modeler, VOLUME);
            do_all(&mut modeler, [KernelCommand::Redo]);

            // Another on the end of that.
            let peg = Figure::Circle { radius: 4.0 };
            let more = draw(NEXT, on_end(&modeler, peg, 5.0), WHOLE, false);
            do_all(&mut modeler, [more]);
            let peg = PI * 16.0 * 5.0;
            assert_volume(&modeler, VOLUME + 40.0 * 10.0 * 30.0 + peg);
            assert_eq!(pieces(&modeler, RAIL), [[155.0, 80.0, 18.0]]);
        }
    }

    #[test]
    fn an_edge_rounded_after_a_new_length_is_still_that_one_without_it() {
        let mut modeler = rail(0.0);
        let tenon = draw(TOOL, on_end(&modeler, TENON, 30.0), WHOLE, false);
        let longer = KernelCommand::ResizeBody {
            body: RAIL,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 200.0,
            keeps_raised: true,
        };
        do_all(&mut modeler, [tenon, longer]);
        // Two edges of the shoulder, one of which is where the tenon stands on it.
        let edges = |modeler: &Modeler, at: f64| {
            let borders = &modeler.body(RAIL).expect("there").mesh.borders;
            let foot = DVec3::new(at, 40.0, 14.0);
            let corner = DVec3::new(at, 40.0, 18.0);
            [foot, corner].map(|middle| {
                let is_it = |ends: [DVec3; 2]| ends[0].midpoint(ends[1]).abs_diff_eq(middle, 1e-6);
                let edge = borders
                    .iter()
                    .find(|border| is_it([border.points[0], border.points[1]]));
                blends::ref_to(borders, edge.expect("there").edge).expect("a name")
            })
        };
        let named = edges(&modeler, 170.0);
        let step = modeler.past().rows[2].step;
        let without = KernelCommand::SwitchStep { step, on: false };
        do_all(&mut modeler, [without]);
        assert_eq!(edges(&modeler, 120.0), named);
    }

    #[test]
    fn a_tenon_stays_as_it_is_when_all_of_what_its_board_was_merged_into_grows() {
        // As thick as the boards, so that it is level with them.
        let flush = Figure::Rectangle([40.0, 18.0]);
        for woods in [[Material::Oak; 2], [Material::Oak, Material::Pine]] {
            let mut modeler = rail(0.0);
            let tenon = draw(TOOL, on_end(&modeler, flush.clone(), 30.0), WHOLE, false);
            do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x)]);
            let coats = [RAIL, LEG].into_iter().zip(woods);
            let coats = coats.map(|(body, material)| {
                let made = modeler.body(body).expect("there");
                let own = OwnBox::of(&made.mesh, &made.contact);
                let coat = Coat::lengthways(material, &own);
                KernelCommand::SetMaterial { body, coat }
            });
            let coats: Vec<_> = coats.collect();
            let merge = KernelCommand::BooleanOp {
                body: LEG,
                tools: vec![RAIL],
                operation: Boolean::Union,
            };
            let longer = KernelCommand::ResizeBody {
                body: LEG,
                size: Size::Along(Axis::X, End::Max),
                called: Axis::X,
                length: 300.0,
                keeps_raised: true,
            };
            do_all(
                &mut modeler,
                coats.into_iter().chain([tenon, merge, longer]),
            );
            let own = modeler.body(LEG).expect("there").shape.solid.volume();
            let expected = 270.0 * 80.0 * 18.0 + 40.0 * 18.0 * 30.0;
            assert!((own - expected).abs() < 1e-3, "{woods:?} {own}");
        }
    }

    #[test]
    fn a_board_of_a_merged_body_can_change_length_and_its_tenon_stays_as_it_is() {
        let tenon = 40.0 * 10.0 * 30.0;
        let merge = || KernelCommand::BooleanOp {
            body: RAIL,
            tools: vec![LEG],
            operation: Boolean::Union,
        };
        // Drawn on the rail before that was merged, or on the merged body.
        for is_first in [true, false] {
            let mut modeler = rail(0.0);
            let edit = draw(TOOL, on_end(&modeler, TENON, 30.0), WHOLE, false);
            do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x)]);
            let edits = if is_first {
                [edit, merge()]
            } else {
                [merge(), edit]
            };
            do_all(&mut modeler, edits);
            let listed = |modeler: &Modeler| {
                let part = modeler.past().merged[&RAIL].parts[0].clone();
                let along = part.sizes[0].expect("a length");
                let standing: f64 = along.kept.taken();
                assert!((standing - 30.0).abs() < 1e-6, "{along:?}");
                (part.id, along.length)
            };
            let (part, length) = listed(&modeler);
            assert!((length - 150.0).abs() < 1e-6, "{length}");
            let resize = |length| KernelCommand::ChangePart {
                whole: RAIL,
                part,
                edit: Box::new(KernelCommand::ResizeBody {
                    body: RAIL,
                    size: Size::Along(Axis::X, End::Max),
                    called: Axis::X,
                    length,
                    keeps_raised: true,
                }),
            };
            do_all(&mut modeler, [resize(200.0)]);
            assert!((listed(&modeler).1 - 200.0).abs() < 1e-6);
            let all = [[200.0, 80.0, 18.0], SIZE.to_array()];
            assert_eq!(pieces(&modeler, RAIL), all, "{is_first}");
            assert_volume(&modeler, (170.0 + 120.0) * 80.0 * 18.0 + tenon);
            let refused = refusal(&mut modeler, resize(30.0));
            assert_eq!(refused, "The part standing out takes 30 mm of that.");
        }
    }

    #[test]
    fn a_board_of_a_merged_body_grows_by_itself_and_so_do_its_copies() {
        let mut modeler = joined();
        let drawing = on_end(&modeler, TENON, 30.0);
        let planks = found(&mut modeler, RAIL).planks;
        let on = |index: usize| draw(TOOL, drawing.clone(), planks[index].site, false);
        assert_eq!(
            refusal(&mut modeler, on(1)),
            NOT_ON_IT,
            "it is on the other"
        );
        let grown = [150.0, 80.0, 18.0];
        assert_eq!(rounded(planks[0].stock.with(&drawing).size()), grown);
        do_all(&mut modeler, [on(0)]);
        assert_volume(&modeler, 2.0 * VOLUME + 40.0 * 10.0 * 30.0);
        let all = [grown, SIZE.to_array()];
        assert_eq!(pieces(&modeler, RAIL), all);

        // Turned and mirrored, there is still as much of it to draw on.
        let mirror = Mirror {
            axis: Axis::X,
            by: 100.0,
        };
        let image = KernelCommand::MirrorBody {
            body: RAIL,
            copy: Some(COPY),
            mirror,
        };
        do_all(&mut modeler, turn(30.0).into_iter().chain([image]));
        assert_eq!(pieces(&modeler, COPY), all);
        for body in [RAIL, COPY] {
            let boards = found(&mut modeler, body).planks;
            let sizes: Vec<_> = boards.iter().map(|own| rounded(own.stock.size())).collect();
            assert_eq!(sizes, all, "{body:?}");
            let ends = boards[0].meshes.iter().flat_map(|mesh| &mesh.vertices);
            let made = modeler.body(body).expect("there");
            let is_on =
                |at: DVec3| made.shape.distance_to(at) < 1e-3 || made.shape.solid.contains(at);
            assert!(ends.clone().count() > 8, "the tenon is there as well");
            for end in ends {
                assert!(is_on(end.position.as_dvec3()), "{end:?}");
            }
        }
    }

    #[test]
    fn what_stands_in_a_pocket_can_be_cut_again() {
        let mut modeler = joined();
        let planks = found(&mut modeler, RAIL).planks;
        let site = planks[0].site;
        let middle = [60.0, 40.0];
        let at = |z: f64| [middle[0], middle[1], z];
        let pocket = on_top(at(18.0), Figure::Rectangle([60.0, 50.0]), -10.0);
        let boss = on_top(at(8.0), Figure::Rectangle([20.0, 20.0]), 25.0);
        let hole = on_top(at(33.0), Figure::Circle { radius: 5.0 }, -20.0);
        let edits = [(TOOL, pocket), (NEXT, boss), (COPY, hole)];
        let edits = edits.map(|(cutter, drawing)| draw(cutter, drawing, site, false));
        let mut volume = 2.0 * VOLUME;
        for (edit, change) in
            edits
                .into_iter()
                .zip([-60.0 * 50.0 * 10.0, 20.0 * 20.0 * 25.0, -PI * 25.0 * 20.0])
        {
            do_all(&mut modeler, [edit]);
            volume += change;
            assert_volume(&modeler, volume);
        }
        // From the bottom of the pocket to 15 above the board, which is all that it takes more of.
        let all = [[120.0, 80.0, 33.0], SIZE.to_array()];
        assert_eq!(pieces(&modeler, RAIL), all);
    }

    #[test]
    fn a_separate_piece_is_an_object_like_any_other() {
        let mut modeler = rail(0.0);
        let own = modeler.body(RAIL).expect("there").shape.own_box();
        let oak = KernelCommand::SetMaterial {
            body: RAIL,
            coat: Coat::new(Material::Oak, Axis::X, &own),
        };
        do_all(&mut modeler, [oak]);
        let edit = draw(TOOL, on_end(&modeler, TENON, 30.0), WHOLE, true);
        // While it is tried out it is shown along with what it is on, as there is no body of it yet.
        let KernelResult::Tried(Ok(tried)) =
            modeler.execute(KernelCommand::Try(edit.clone().into()))
        else {
            panic!("it is possible")
        };
        assert!((tried.contact.bounds[1].x - 150.0).abs() < 1e-3);
        let made = modeler.execute(edit);
        let KernelResult::Rebuilt { updated, removed } = made else {
            panic!("{made:?}")
        };
        let updated: Vec<_> = updated.iter().map(|updated| updated.body).collect();
        assert_eq!((updated, removed), (vec![TOOL], Vec::new()));
        assert_volume(&modeler, VOLUME);
        assert_eq!(pieces(&modeler, RAIL), [SIZE.to_array()]);
        // By its own directions, the last of which is out of the side.
        assert_eq!(pieces(&modeler, TOOL), [[40.0, 10.0, 30.0]]);
        let past = modeler.past();
        assert!(past.merged.is_empty());
        assert_eq!(past.names.of(TOOL), Some("box 2"));
        assert_eq!(past.rows[2].others, ["box 1"], "what it was drawn on");
        // Its grain goes along the longest side, though that is across the rail.
        let tab = modeler.body(TOOL).expect("there");
        let coat = Coat::on(&tab.mesh, &OwnBox::of(&tab.mesh, &tab.contact)).expect("one");
        assert_eq!((coat.material, coat.along), (Material::Oak, Axis::X));

        // It can be changed by itself, and only a merge fixes it on.
        let longer = KernelCommand::ResizeBody {
            body: TOOL,
            size: Size::Along(Axis::Z, End::Max),
            called: Axis::X,
            length: 50.0,
            keeps_raised: true,
        };
        let named = KernelCommand::RenameBody {
            body: TOOL,
            name: "Bracket".into(),
        };
        do_all(&mut modeler, [longer, named]);
        assert_eq!(pieces(&modeler, TOOL), [[40.0, 10.0, 50.0]]);
        let bounds = modeler.body(TOOL).expect("there").contact.bounds;
        assert!((bounds[0].x - 120.0).abs() < 1e-3, "it stays on the rail");
        assert_volume(&modeler, VOLUME);
        let folder = tempfile::tempdir().expect("a folder");
        let path = folder.path().join("Tab.icad");
        modeler.execute(KernelCommand::SaveProject {
            path: path.clone(),
            setup: Setup::default(),
        });
        let past = modeler.past();
        let mut modeler = Modeler::default();
        let opened = modeler.execute(KernelCommand::OpenProject { path });
        assert!(matches!(
            opened,
            KernelResult::ProjectOpened { next: NEXT, .. }
        ));
        assert_eq!(modeler.past(), past);
        let merge = KernelCommand::BooleanOp {
            body: RAIL,
            tools: vec![TOOL],
            operation: Boolean::Union,
        };
        do_all(&mut modeler, [merge]);
        assert_volume(&modeler, VOLUME + 50.0 * 40.0 * 10.0);
        let all = [SIZE.to_array(), [40.0, 10.0, 50.0]];
        assert_eq!(pieces(&modeler, RAIL), all);
        do_all(&mut modeler, [KernelCommand::Undo]);
        let off = KernelCommand::SwitchStep {
            step: StepId(2),
            on: false,
        };
        do_all(&mut modeler, [off]);
        assert!(modeler.body(TOOL).is_none());
        assert_volume(&modeler, VOLUME);
    }

    #[test]
    fn a_separate_slot_keeps_its_round_ends_when_it_is_changed() {
        let mut modeler = rail(30.0);
        let slot = Figure::Slot([40.0, 10.0]);
        let edit = draw(TOOL, on_end(&modeler, slot, 30.0), WHOLE, true);
        do_all(&mut modeler, [edit]);
        assert_eq!(modeler.past().names.of(TOOL), Some("slot 1"));
        let size = |axis, length| KernelCommand::ResizeBody {
            body: TOOL,
            size: Size::Along(axis, End::Max),
            called: Axis::X,
            length,
            keeps_raised: true,
        };
        do_all(&mut modeler, [size(Axis::X, 70.0), size(Axis::Y, 24.0)]);
        assert_eq!(pieces(&modeler, TOOL), [[70.0, 24.0, 30.0]]);
        let volume = modeler.body(TOOL).expect("there").shape.solid.volume();
        let expected = (46.0 * 24.0 + PI * 144.0) * 30.0;
        assert!((volume - expected).abs() < 1e-3, "{volume}");
        assert_volume(&modeler, VOLUME);
    }

    #[test]
    fn what_was_drawn_out_is_still_counted_once_that_is_merged() {
        let mut modeler = rail(0.0);
        let pocket = on_top([60.0, 40.0, 18.0], TENON, -5.0);
        let tenon = on_end(&modeler, TENON, 30.0);
        let edits = [
            draw(TOOL, pocket, WHOLE, false),
            draw(NEXT, tenon, WHOLE, false),
            board(LEG, -DVec3::X * SIZE.x),
            KernelCommand::BooleanOp {
                body: RAIL,
                tools: vec![LEG],
                operation: Boolean::Union,
            },
        ];
        do_all(&mut modeler, edits);
        let all = [[150.0, 80.0, 18.0], SIZE.to_array()];
        assert_eq!(pieces(&modeler, RAIL), all);
    }

    #[test]
    fn it_has_to_touch_the_object_and_stand_out_of_it() {
        let mut modeler = rail(0.0);
        let circle = Figure::Circle { radius: 10.0 };
        let mut refused = |at, figure, out| {
            let drawing = on_top(at, figure, out);
            refusal(&mut modeler, draw(TOOL, drawing, WHOLE, false))
        };
        assert_eq!(refused([150.0, 40.0, 18.0], circle.clone(), 5.0), NOT_ON_IT);
        // Only along an edge.
        let beside = Figure::Rectangle([20.0, 20.0]);
        assert_eq!(refused([130.0, 40.0, 18.0], beside, 5.0), NOT_ON_IT);
        // Half of it is over the edge.
        let drawing = on_top([120.0, 40.0, 18.0], circle, 5.0);
        do_all(&mut modeler, [draw(TOOL, drawing, WHOLE, false)]);
        assert_volume(&modeler, VOLUME + PI * 100.0 * 5.0);
        // From the bottom of a pocket into the side of that.
        let pocket = on_top([40.0, 40.0, 18.0], Figure::Rectangle([20.0, 20.0]), -10.0);
        do_all(&mut modeler, [draw(NEXT, pocket, WHOLE, false)]);
        let side = Drawing {
            ways: [DVec3::Y, DVec3::Z, DVec3::X],
            middle: DVec3::new(120.0, 40.0, 9.0),
            figure: Figure::Rectangle([4.0, 4.0]),
            pull: Pull::By(3.0),
        };
        do_all(&mut modeler, [draw(COPY, side.clone(), WHOLE, false)]);
        let again = draw(BodyId(10), side, WHOLE, false);
        assert_eq!(refusal(&mut modeler, again), NOTHING_NEW);
    }
}
