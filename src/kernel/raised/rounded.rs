//! Tests of edges that were rounded, whatever happens to a hole or a shape that was there before.

use glam::{DVec3, Vec3};

use super::super::modeler::Modeler;
use super::super::protocol::{
    BodyId, Boolean, CutOut, HoleChange, HoleEdit, HoleRow, KernelCommand, PartId, Reshape,
};
use super::corners::{is_sharp, round, sharpened};
use super::tests::{
    COPY, LEG, NEXT, RAIL, SIZE, TOOL, WHOLE, board, do_all, draw, on_top, rail, refusal,
};
use crate::viewport::axes::Axis;
use crate::viewport::blends::{self, Blend, Blending};
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::polygon::Polygon;

pub const IN_THE_WAY: &str =
    "An edge that was rounded later would not stay as it is. Remove that first.";
const RECTANGLE: Figure = Figure::Rectangle([20.0, 14.0]);
const CIRCLE: Figure = Figure::Circle { radius: 8.0 };
const SLOT: Figure = Figure::Slot([30.0, 14.0]);
const SIX: Polygon = Polygon {
    sides: 6,
    across: 20.0,
    has_point_down: false,
};
const BLIND: Pull = Pull::By(-7.5);
const OUT: Pull = Pull::By(5.0);

fn drawn(cutter: BodyId, x: f64, figure: &Figure, pull: Pull) -> KernelCommand {
    let drawing = Drawing {
        pull,
        ..on_top([x, 40.0, SIZE.z], figure.clone(), 1.0)
    };
    draw(cutter, drawing, WHOLE, false)
}

/// Rounds an edge of the top of a body, the one that is the furthest this way within reach of a point
/// on that.
fn round_by(modeler: &mut Modeler, body: BodyId, [x, y]: [f64; 2], way: DVec3) {
    let borders = &modeler.body(body).expect("there").mesh.borders;
    let middle = DVec3::new(x, y, SIZE.z);
    let is_near = |at: DVec3| at.distance(middle) < 17.0 && (at.z - SIZE.z).abs() < 1e-3;
    let near = blends::sharp_edges(borders).filter(|edge| is_near(edge.middle().at));
    let far = |edge: &blends::SharpEdge| edge.middle().at.dot(way);
    let edge = near.max_by(|a, b| far(a).total_cmp(&far(b)));
    let edge = blends::ref_to(borders, edge.expect("an edge").number);
    let blending = Blending {
        edges: vec![edge.expect("sharp")],
        blend: Blend::Round,
        size: 1.0,
    };
    do_all(modeler, [KernelCommand::BlendEdges { body, blending }]);
}

/// Changes the first hole in a body, or the first shape that stands out of it.
fn change(modeler: &Modeler, whole: BodyId, edit: HoleEdit) -> KernelCommand {
    let hole = &modeler.holes_of(whole)[0];
    let (cut, body) = (hole.cut, hole.cutter);
    let change = HoleChange::new(cut, body, edit);
    KernelCommand::ChangePart {
        whole,
        part: PartId { merge: cut, body },
        edit: Box::new(KernelCommand::ChangeHole(change)),
    }
}

fn moved(by: DVec3) -> HoleEdit {
    HoleEdit::Reshape(Reshape {
        by,
        ..Reshape::default()
    })
}

fn sized(axis: Axis, length: f64) -> HoleEdit {
    HoleEdit::Reshape(Reshape {
        sizes: vec![(Size::Along(axis, End::Min), length)],
        ..Reshape::default()
    })
}

fn repeated(by: DVec3) -> HoleEdit {
    HoleEdit::Repeat(HoleRow {
        more: 1,
        by,
        only: None,
    })
}

fn with_sides(sides: u32) -> HoleEdit {
    HoleEdit::Reshape(Reshape {
        polygon: Some(Polygon { sides, ..SIX }),
        ..Reshape::default()
    })
}

/// Has a change refused, which has to leave everything as it was.
fn assert_in_the_way(modeler: &mut Modeler, edit: KernelCommand, what: &str) {
    let before = modeler.past();
    assert_eq!(refusal(modeler, edit), IN_THE_WAY, "{what}");
    assert_eq!(modeler.past(), before, "{what}");
}

#[test]
fn the_edge_of_a_hole_that_was_rounded_stays_the_same_one_or_is_in_the_way() {
    const UP: DVec3 = DVec3::Y;
    let through = || sized(Axis::Z, SIZE.z + 1.0);
    let six = Figure::Polygon(SIX);
    let [over, beyond, aside] = [DVec3::Y * -36.0, DVec3::Y * 36.0, DVec3::X * 56.0];
    // Where the edge has to be in the end, if it is still there then.
    let cases = [
        (&RECTANGLE, BLIND, UP, moved(over), Some([60.0, 11.0])),
        (
            &RECTANGLE,
            Pull::Through,
            UP,
            moved(over),
            Some([60.0, 11.0]),
        ),
        (&RECTANGLE, Pull::Through, UP, moved(beyond), None),
        (&RECTANGLE, Pull::Through, UP, moved(aside), None),
        (&RECTANGLE, OUT, UP, moved(over), None),
        (&RECTANGLE, BLIND, UP, through(), Some([60.0, 47.0])),
        (
            &RECTANGLE,
            OUT,
            UP,
            repeated(DVec3::X * 32.0),
            Some([60.0, 47.0]),
        ),
        (&CIRCLE, Pull::Through, UP, moved(over), None),
        (
            &CIRCLE,
            Pull::Through,
            UP,
            moved(aside),
            Some([108.0, 40.0]),
        ),
        (&SLOT, Pull::Through, UP, moved(over), None),
        (&SLOT, Pull::Through, UP, moved(aside), Some([101.0, 40.0])),
        // The other way across, and as a circle in between.
        (&SLOT, BLIND, UP, sized(Axis::X, 8.0), Some([75.0, 40.0])),
        (&SLOT, BLIND, UP, sized(Axis::X, 14.0), Some([75.0, 40.0])),
        (&six, BLIND, UP, moved(DVec3::X * 20.0), Some([80.0, 50.0])),
        (&six, BLIND, UP, moved(aside), None),
        (&six, BLIND, UP, with_sides(5), None),
    ];
    for (figure, pull, way, edit, expected) in cases {
        let what = format!("{figure:?} {pull:?} {edit:?}");
        let mut modeler = rail(0.0);
        do_all(&mut modeler, [drawn(TOOL, 60.0, figure, pull)]);
        round_by(&mut modeler, RAIL, [60.0, 40.0], way);
        let edit = change(&modeler, RAIL, edit);
        match expected {
            Some([x, y]) => {
                do_all(&mut modeler, [edit]);
                let body = modeler.body(RAIL).expect("there");
                let blended = &body.mesh.blends[0];
                let run = blended.run.iter();
                let edges = run.filter_map(|edge| blends::edge_at(&blended.before, *edge));
                let at = DVec3::new(x, y, SIZE.z);
                let nearest = edges.map(|edge| edge.spot(at).at.distance(at));
                let nearest = nearest.fold(f64::INFINITY, f64::min);
                assert!(nearest < 1.0, "{what}: {nearest} off");
            }
            None => assert_in_the_way(&mut modeler, edit, &what),
        }
    }
}

#[test]
fn an_edge_of_a_later_hole_that_was_rounded_stays_the_same_one_or_is_in_the_way() {
    let rim = DVec3::new(90.0, 33.0, SIZE.z);
    let six = Figure::Polygon(SIX);
    let through = || sized(Axis::Z, SIZE.z + 1.0);
    let cases = [
        (&RECTANGLE, moved(DVec3::Y * 10.0), true),
        (&RECTANGLE, sized(Axis::X, 30.0), true),
        (&RECTANGLE, moved(DVec3::Y * -36.0), false),
        (&RECTANGLE, through(), false),
        (&RECTANGLE, repeated(DVec3::Y * -25.0), false),
        (&RECTANGLE, HoleEdit::Remove(vec![WHOLE]), false),
        (&CIRCLE, HoleEdit::Remove(vec![WHOLE]), false),
        (&six, with_sides(5), false),
    ];
    for (figure, edit, stays) in cases {
        let what = format!("{figure:?} {edit:?}");
        let mut modeler = rail(0.0);
        let first = drawn(TOOL, 30.0, figure, BLIND);
        do_all(&mut modeler, [first, drawn(NEXT, 90.0, &RECTANGLE, BLIND)]);
        let edge = round(&modeler, RAIL, rim);
        do_all(&mut modeler, [edge]);
        let edit = change(&modeler, RAIL, edit);
        if stays {
            do_all(&mut modeler, [edit]);
        } else {
            assert_in_the_way(&mut modeler, edit.clone(), &what);
            // Nothing is, once the edge is as it was.
            let mut modeler = modeler;
            let sharpen = sharpened(&modeler);
            do_all(&mut modeler, [sharpen, edit]);
            continue;
        }
        assert!(!is_sharp(&modeler, RAIL, rim), "{what}");
    }
}

#[test]
fn an_edge_of_the_board_that_was_rounded_is_not_cut_in_two_afterwards() {
    let mut modeler = rail(0.0);
    do_all(&mut modeler, [drawn(TOOL, 30.0, &RECTANGLE, Pull::Through)]);
    let edge = round(&modeler, RAIL, DVec3::new(60.0, 0.0, SIZE.z));
    do_all(&mut modeler, [edge]);
    let inside = change(&modeler, RAIL, moved(DVec3::Y * -20.0));
    do_all(&mut modeler, [inside]);
    let over = change(&modeler, RAIL, moved(DVec3::Y * -16.0));
    assert_in_the_way(&mut modeler, over, "over the edge");
}

#[test]
fn a_rounded_edge_stays_the_same_one_whatever_has_cut_it_and_whatever_it_went_into() {
    // A body of its own cuts the rail, with room to spare or without.
    for clearance in [0.0, 0.5] {
        let mut modeler = rail(0.0);
        let block = KernelCommand::CreateBox {
            body: TOOL,
            min: DVec3::new(50.0, 33.0, 10.5),
            size: DVec3::new(20.0, 14.0, 30.0),
            color: Vec3::ONE,
        };
        let cut = KernelCommand::CutWith(CutOut {
            cutter: TOOL,
            from: vec![WHOLE],
            clearance: Some(clearance),
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        });
        do_all(&mut modeler, [block, cut]);
        round_by(&mut modeler, RAIL, [60.0, 40.0], DVec3::Y);
        let aside = change(&modeler, RAIL, moved(DVec3::X * 56.0));
        assert_in_the_way(&mut modeler, aside, "a body that cuts");
        let inside = change(&modeler, RAIL, moved(DVec3::X * 20.0));
        do_all(&mut modeler, [inside]);
        let rim = DVec3::new(80.0, 47.0 + clearance, SIZE.z);
        assert!(!is_sharp(&modeler, RAIL, rim));
    }
    // Everything on what is merged into another body is numbered anew.
    let mut modeler = rail(0.0);
    let merge = KernelCommand::BooleanOp {
        body: LEG,
        tools: vec![RAIL],
        operation: Boolean::Union,
    };
    let cut = drawn(TOOL, 60.0, &RECTANGLE, BLIND);
    do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x), cut, merge]);
    round_by(&mut modeler, LEG, [60.0, 40.0], DVec3::Y);
    let over = change(&modeler, LEG, moved(DVec3::Y * 36.0));
    assert_in_the_way(&mut modeler, over, "merged");
    let inside = change(&modeler, LEG, moved(DVec3::Y * 10.0));
    do_all(&mut modeler, [inside]);
    let rim = DVec3::new(60.0, 57.0, SIZE.z);
    assert!(!is_sharp(&modeler, LEG, rim));
}

#[test]
fn an_edge_that_is_only_still_rounded_on_a_copy_counts_as_well() {
    let rim = DVec3::new(60.0, 47.0, SIZE.z);
    let away = DVec3::Y * 200.0;
    let copy = KernelCommand::DuplicateBody {
        body: COPY,
        of: RAIL,
        by: away,
    };
    for is_copied in [true, false] {
        let mut modeler = rail(0.0);
        do_all(&mut modeler, [drawn(TOOL, 60.0, &RECTANGLE, BLIND)]);
        let edge = round(&modeler, RAIL, rim);
        do_all(&mut modeler, [edge]);
        do_all(&mut modeler, is_copied.then(|| copy.clone()));
        let sharpen = sharpened(&modeler);
        do_all(&mut modeler, [sharpen]);
        let aside = change(&modeler, RAIL, moved(DVec3::X * 56.0));
        if is_copied {
            assert_in_the_way(&mut modeler, aside, "a copy");
            assert!(!is_sharp(&modeler, COPY, rim + away));
        } else {
            do_all(&mut modeler, [aside]);
        }
    }
}

#[test]
fn making_another_edge_sharp_again_leaves_one_that_was_rounded_before_a_cut() {
    let mut modeler = rail(0.0);
    let rim = DVec3::new(60.0, 47.0, SIZE.z);
    do_all(&mut modeler, [drawn(TOOL, 60.0, &RECTANGLE, BLIND)]);
    let edge = round(&modeler, RAIL, rim);
    do_all(&mut modeler, [edge, drawn(NEXT, 100.0, &CIRCLE, BLIND)]);
    let other = round(&modeler, RAIL, DVec3::new(0.0, 40.0, SIZE.z));
    do_all(&mut modeler, [other]);
    let sharpen = sharpened(&modeler);
    do_all(&mut modeler, [sharpen]);
    let aside = change(&modeler, RAIL, moved(DVec3::X * -56.0));
    assert_in_the_way(&mut modeler, aside, "before a cut");
    assert!(!is_sharp(&modeler, RAIL, rim));
}

/// A rounding of the older kind goes by the numbers of edges, none of which last.
#[test]
fn an_edge_that_was_rounded_the_older_way_is_in_the_way_of_other_sides() {
    let six = Figure::Polygon(SIX);
    for (sides, stays) in [(5, false), (6, true)] {
        let mut modeler = rail(0.0);
        do_all(&mut modeler, [drawn(TOOL, 60.0, &six, BLIND)]);
        let borders = &modeler.body(RAIL).expect("there").mesh.borders;
        let edge = blends::sharp_edges(borders).next().expect("an edge");
        let fillet = KernelCommand::FilletEdges {
            body: RAIL,
            edges: vec![edge.number],
            radius: 1.0,
        };
        do_all(&mut modeler, [fillet]);
        let edit = change(&modeler, RAIL, with_sides(sides));
        if stays {
            do_all(&mut modeler, [edit]);
        } else {
            assert_in_the_way(&mut modeler, edit, "the older kind");
        }
    }
}

/// Another hole makes as many faces as each of the blocks has.
#[test]
fn an_edge_of_one_block_is_not_taken_for_that_of_one_just_like_it() {
    let mut modeler = rail(0.0);
    do_all(&mut modeler, [drawn(TOOL, 60.0, &RECTANGLE, BLIND)]);
    for (body, x) in [(LEG, 10.0), (NEXT, 90.0)] {
        let block = KernelCommand::CreateBox {
            body,
            min: DVec3::new(x, 60.0, SIZE.z),
            size: DVec3::splat(10.0),
            color: Vec3::ONE,
        };
        let merge = KernelCommand::BooleanOp {
            body: RAIL,
            tools: vec![body],
            operation: Boolean::Union,
        };
        do_all(&mut modeler, [block, merge]);
    }
    let rim = DVec3::new(95.0, 60.0, SIZE.z + 10.0);
    let edge = round(&modeler, RAIL, rim);
    do_all(&mut modeler, [edge]);
    let another = change(&modeler, RAIL, repeated(DVec3::Y * -25.0));
    assert_in_the_way(&mut modeler, another, "the other block");
    assert!(!is_sharp(&modeler, RAIL, rim));
}

/// Another hole makes as many faces as each of the bevels has.
#[test]
fn an_edge_of_one_bevel_is_not_taken_for_that_of_another() {
    let mut modeler = rail(0.0);
    do_all(&mut modeler, [drawn(TOOL, 60.0, &CIRCLE, Pull::Through)]);
    for y in [0.0, SIZE.y] {
        let mut bevel = round(&modeler, RAIL, DVec3::new(60.0, y, SIZE.z));
        if let KernelCommand::BlendEdges { blending, .. } = &mut bevel {
            blending.blend = Blend::Bevel;
        }
        do_all(&mut modeler, [bevel]);
    }
    let rim = DVec3::new(60.0, SIZE.y - 1.0, SIZE.z);
    let edge = round(&modeler, RAIL, rim);
    do_all(&mut modeler, [edge]);
    let another = change(&modeler, RAIL, repeated(DVec3::X * 25.0));
    assert_in_the_way(&mut modeler, another, "the other bevel");
    assert!(!is_sharp(&modeler, RAIL, rim));
}

#[test]
fn an_edge_of_one_hole_is_not_taken_for_that_of_another_by_the_same_body() {
    let mut modeler = rail(0.0);
    let rod = KernelCommand::CreateCylinder {
        body: NEXT,
        base: DVec3::new(60.0, 40.0, 10.5),
        height: DVec3::Z * 30.0,
        radius: 8.0,
        color: Vec3::ONE,
    };
    let cut = KernelCommand::CutWith(CutOut {
        cutter: NEXT,
        from: vec![WHOLE],
        clearance: Some(0.0),
        drawn: None,
        is_separate: false,
        reshaped: Vec::new(),
        rows: Vec::new(),
    });
    let along = KernelCommand::MoveBody {
        body: NEXT,
        by: DVec3::X * 30.0,
    };
    let first = drawn(TOOL, 20.0, &CIRCLE, BLIND);
    do_all(&mut modeler, [first, rod, cut.clone(), along, cut]);
    round_by(&mut modeler, RAIL, [60.0, 40.0], DVec3::Y);
    let remove = change(&modeler, RAIL, HoleEdit::Remove(vec![WHOLE]));
    assert_in_the_way(&mut modeler, remove, "the same body");
}
