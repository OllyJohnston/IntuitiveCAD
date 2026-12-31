//! Tests of giving other corners to an outline that was drawn out as a piece of its own.

use glam::{DVec2, DVec3};

use super::super::modeler::Modeler;
use super::super::protocol::{
    BodyId, Boolean, CutOut, CutSite, Feature, Hole, HoleSpot, KernelCommand, KernelResult,
};
use super::changed::{corners, lost, turned};
use super::corners::{at, beside, hook, is_sharp, places, retraced, round};
use super::rounded::IN_THE_WAY;
use super::tests::{
    COPY, LEG, NEXT, RAIL, SIZE, TOOL, VOLUME, WHOLE, assert_volume, board, do_all, draw, on_top,
    pieces, rail, refusal,
};
use crate::setup::Setup;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::floor_contact::Standing;
use crate::viewport::mirror::Mirror;
use crate::viewport::traced::Traced;

const THICK: f64 = 9.0;
/// Where the middle of the outline is drawn.
const AT: DVec3 = DVec3::new(60.0, 40.0, SIZE.z);

/// A hook that lies on the board as a piece of its own.
fn hooked() -> Modeler {
    let mut modeler = rail(0.0);
    let drawing = on_top(AT.into(), Figure::Outline(hook()), THICK);
    do_all(&mut modeler, [draw(TOOL, drawing, WHOLE, true)]);
    modeler
}

fn moved(body: BodyId, by: [f64; 3]) -> KernelCommand {
    let by = by.into();
    KernelCommand::MoveBody { body, by }
}

fn mirrored(copy: Option<BodyId>, axis: Axis, by: f64) -> KernelCommand {
    KernelCommand::MirrorBody {
        body: TOOL,
        copy,
        mirror: Mirror { axis, by },
    }
}

/// The piece, by the middle of one of its sides.
fn found(modeler: &mut Modeler) -> Hole {
    let spot = beside(TOOL, &modeler.holes_of(TOOL)[0], 0);
    at(modeler, spot)
}

fn outline_of(hole: &Hole) -> Traced {
    match &hole.figure {
        Some(Figure::Outline(outline)) => outline.clone(),
        other => panic!("{other:?}"),
    }
}

fn volume_of(modeler: &Modeler, body: BodyId) -> f64 {
    let body = modeler.body(body).expect("there");
    body.shape.solid.volume()
}

fn assert_like(modeler: &Modeler, body: BodyId, outline: &Traced, what: &str) {
    let (volume, expected) = (volume_of(modeler, body), outline.area().abs() * THICK);
    assert!((volume - expected).abs() < 1e-3, "{what}: {volume}");
}

#[test]
fn only_the_corner_that_is_moved_goes_anywhere_on_a_piece_and_on_its_copies() {
    let repeated = KernelCommand::RepeatBody {
        body: TOOL,
        copies: vec![NEXT, COPY],
        by: DVec3::new(0.0, 0.0, 50.0),
    };
    let duplicate = KernelCommand::DuplicateBody {
        body: NEXT,
        of: TOOL,
        by: DVec3::new(11.0, 0.0, 70.0),
    };
    let leant = |body| turned(body, Axis::X, 30.0);
    let upright = |body| turned(body, Axis::X, 90.0);
    let down = |body| KernelCommand::SnapToFloor { body };
    for (later, copies) in [
        (vec![], vec![]),
        (
            vec![
                moved(TOOL, [300.0, 20.0, 5.0]),
                turned(TOOL, Axis::Z, 90.0),
                leant(TOOL),
            ],
            vec![],
        ),
        (vec![mirrored(None, Axis::X, 0.0), leant(TOOL)], vec![]),
        // Put on the floor before or after it was stood upright, on one of the ends of its hook.
        (vec![down(TOOL), upright(TOOL)], vec![]),
        (vec![upright(TOOL), down(TOOL)], vec![]),
        (vec![leant(TOOL), repeated], vec![NEXT, COPY]),
        (
            vec![
                duplicate,
                leant(NEXT),
                KernelCommand::DeleteBody { body: RAIL },
            ],
            vec![NEXT],
        ),
        (
            vec![mirrored(Some(NEXT), Axis::X, 90.0), leant(NEXT)],
            vec![NEXT],
        ),
    ] {
        let what = format!("{later:?}");
        let mut modeler = hooked();
        do_all(&mut modeler, later);
        let first = corners(&modeler, TOOL);
        // Further out than any other, so that the middle of all of it is somewhere else, twice.
        for by in [DVec2::new(5.0, -3.5), DVec2::new(1.25, -7.0)] {
            let hole = found(&mut modeler);
            assert_eq!((hole.body, &hole.others), (TOOL, &copies), "{what}");
            let before = outline_of(&hole);
            let after = before.with_corner(1, before.corner(1) + by);
            let copied = copies.iter().map(|copy| corners(&modeler, *copy));
            let copied: Vec<_> = copied.collect();
            do_all(&mut modeler, [retraced(&hole, &after, false)]);
            assert_like(&modeler, TOOL, &after, &what);
            let now = found(&mut modeler);
            let pairs = places(&hole).into_iter().zip(places(&now));
            for (number, (was, is)) in pairs.enumerate() {
                let is_same = was.abs_diff_eq(is, 1e-3);
                assert_eq!(is_same, number / 2 != 1, "{what}: {number} {was} {is}");
            }
            // That is where they really are.
            let made = corners(&modeler, TOOL);
            let is_there = |at: DVec3| {
                let at = at.to_array().map(|at| (at * 100.0).round() as i64);
                let is_near = |own: &[i64; 3]| (0..3).all(|way| (own[way] - at[way]).abs() <= 1);
                made.iter().any(is_near)
            };
            assert!(places(&now).into_iter().all(is_there), "{what}");
            for (copy, before) in copies.iter().zip(copied) {
                assert_like(&modeler, *copy, &after, &what);
                assert_eq!(lost(&before, &corners(&modeler, *copy)), 2, "{what}");
            }
        }
        // Each of them is one step to take back.
        do_all(&mut modeler, [KernelCommand::Undo, KernelCommand::Undo]);
        assert_eq!(corners(&modeler, TOOL), first, "{what}");
        assert_like(&modeler, TOOL, &hook(), &what);
    }
}

#[test]
fn a_piece_can_go_anywhere_and_keeps_its_hole_and_its_place_in_the_cut_list() {
    let mut modeler = hooked();
    let far = moved(TOOL, [0.0, 400.0, 0.0]);
    let peg = Drawing {
        pull: Pull::Through,
        ..on_top(
            [50.0, 433.0, SIZE.z + THICK],
            Figure::Rectangle([4.0, 4.0]),
            1.0,
        )
    };
    let site = CutSite {
        body: TOOL,
        board: None,
    };
    do_all(&mut modeler, [far, draw(NEXT, peg, site, false)]);
    let around = [[28.0, 24.0, THICK]];
    assert_eq!(pieces(&modeler, TOOL), around);
    let hole = found(&mut modeler);
    let wider = hook().with_corner(1, DVec2::new(34.0, -12.0));
    let wider = wider.with_corner(2, DVec2::new(34.0, 8.0));
    do_all(&mut modeler, [retraced(&hole, &wider, false)]);
    let left = wider.area() * THICK - 16.0 * THICK;
    assert!((volume_of(&modeler, TOOL) - left).abs() < 1e-3);
    assert_eq!(pieces(&modeler, TOOL), [[48.0, 24.0, THICK]]);
    // Far from the board that it was drawn on, which is as it was.
    let hole = found(&mut modeler);
    let all = wider.moved_by(DVec2::new(-300.0, 0.0));
    let refused = refusal(&mut modeler, retraced(&hole, &all, false));
    assert_eq!(
        refused,
        "A later cut would miss the object. Change or remove that first."
    );
    do_all(&mut modeler, [KernelCommand::Undo, KernelCommand::Undo]);
    let hole = found(&mut modeler);
    let all = hook().moved_by(DVec2::new(-300.0, 0.0));
    do_all(&mut modeler, [retraced(&hole, &all, false)]);
    assert_like(&modeler, TOOL, &all, "without the hole");
    assert_volume(&modeler, VOLUME);
}

/// What there is to change of a piece, as seen from somewhere on it.
fn looked_at(modeler: &mut Modeler, body: BodyId) -> Result<Hole, (String, Feature)> {
    Ok(maybe_at(modeler, body)?.expect("one"))
}

/// The same for something that may have nothing to change.
fn maybe_at(modeler: &mut Modeler, body: BodyId) -> Result<Option<Hole>, (String, Feature)> {
    let at = modeler.body(body).expect("there").contact.middle();
    let look = DVec3::Z;
    match modeler.execute(KernelCommand::FindHole(HoleSpot { body, at, look })) {
        KernelResult::HoleFound(_, Ok(hole)) => Ok(hole.map(|hole| *hole)),
        KernelResult::HoleFound(_, Err(fixed)) => Err((fixed.reason, fixed.of)),
        other => panic!("{other:?}"),
    }
}

fn longer(size: Size, length: f64) -> KernelCommand {
    KernelCommand::ResizeBody {
        body: TOOL,
        size,
        called: Axis::Z,
        length,
        keeps_raised: true,
    }
}

#[test]
fn a_piece_of_another_size_and_a_copy_of_one_say_why_they_cannot_be_changed() {
    let fixed = |reason: &str| Some((reason.to_owned(), Feature::Piece));
    let top = Size::Along(Axis::Z, End::Max);
    let mut modeler = hooked();
    assert!(looked_at(&mut modeler, TOOL).is_ok());
    assert!(modeler.past().merged.is_empty());
    let peg = on_top(
        [55.0, 33.0, SIZE.z + THICK],
        Figure::Rectangle([4.0, 4.0]),
        5.0,
    );
    let site = CutSite {
        body: TOOL,
        board: None,
    };
    // The end that moves is then only that of what stands on it.
    do_all(
        &mut modeler,
        [draw(LEG, peg, site, false), longer(top, 24.0)],
    );
    assert_eq!(looked_at(&mut modeler, TOOL).err(), fixed("Scaled since"));
    do_all(&mut modeler, [KernelCommand::Undo]);
    assert!(looked_at(&mut modeler, TOOL).is_ok());

    let copy = KernelCommand::DuplicateBody {
        body: NEXT,
        of: TOOL,
        by: DVec3::Z * 50.0,
    };
    let again = KernelCommand::DuplicateBody {
        body: COPY,
        of: NEXT,
        by: DVec3::Z * 50.0,
    };
    do_all(&mut modeler, [copy, again]);
    for body in [NEXT, COPY] {
        let copied = looked_at(&mut modeler, body).err();
        assert_eq!(copied, fixed("Change the original"));
    }
    do_all(&mut modeler, [KernelCommand::DeleteBody { body: TOOL }]);
    let copied = looked_at(&mut modeler, COPY).err();
    assert_eq!(copied, fixed("The original is gone"));
}

#[test]
fn a_copy_that_was_put_on_the_floor_stays_on_it() {
    let mut modeler = hooked();
    let copy = KernelCommand::DuplicateBody {
        body: NEXT,
        of: TOOL,
        by: DVec3::X * 300.0,
    };
    let upright = turned(NEXT, Axis::X, 90.0);
    let down = KernelCommand::SnapToFloor { body: NEXT };
    do_all(&mut modeler, [copy, upright, down]);
    let hole = found(&mut modeler);
    let lower = hook().with_corner(1, DVec2::new(14.0, -20.0));
    do_all(&mut modeler, [retraced(&hole, &lower, false)]);
    let made = modeler.body(NEXT).expect("there");
    assert_eq!(made.contact.standing, Standing::Touching);
}

#[test]
fn an_edge_of_a_piece_that_was_rounded_stays_the_same_one_or_is_in_the_way() {
    // Along the side between the corners 2 and 3, and along the one between 0 and 1.
    let [near, far] = [[11.0, 10.0], [0.0, -12.0]].map(DVec2::from);
    for (at, is_gone) in [(near, true), (far, false)] {
        let mut modeler = hooked();
        let middle = |at: DVec2| AT + at.extend(THICK);
        let edge = round(&modeler, TOOL, middle(at));
        do_all(&mut modeler, [edge]);
        assert!(!is_sharp(&modeler, TOOL, middle(at)));
        let hole = found(&mut modeler);
        let split = hook().split(5).with_corner(0, DVec2::new(-14.0, -10.0));
        let refused = refusal(&mut modeler, retraced(&hole, &split, true));
        assert_eq!(refused, IN_THE_WAY);
        let moved = hook().with_corner(3, DVec2::new(8.0, 11.0));
        do_all(&mut modeler, [retraced(&hole, &moved, false)]);
        let sides = [moved.side(2), moved.side(0)].map(|ends| ends[0].midpoint(ends[1]));
        for (side, is_round) in sides.into_iter().zip([is_gone, !is_gone]) {
            assert_eq!(is_sharp(&modeler, TOOL, middle(side)), !is_round, "{side}");
        }
    }
}

#[test]
fn a_piece_that_was_merged_since_can_still_be_changed() {
    for (body, tool) in [(RAIL, TOOL), (TOOL, RAIL)] {
        let mut modeler = hooked();
        let merge = KernelCommand::BooleanOp {
            body,
            tools: vec![tool],
            operation: Boolean::Union,
        };
        do_all(&mut modeler, [merge]);
        let spot = beside(body, &modeler.holes_of(body)[0], 0);
        let whole = at(&mut modeler, spot);
        let [min, max] = whole.base.expect("a board").contact.bounds;
        assert!((max - min).abs_diff_eq(SIZE, 1e-6), "without the piece");
        do_all(&mut modeler, [turned(body, Axis::X, 30.0)]);
        let spot = beside(body, &modeler.holes_of(body)[0], 0);
        let hole = at(&mut modeler, spot);
        assert_eq!((hole.body, hole.feature()), (body, Feature::Piece));
        assert!(!hole.base.as_ref().expect("a board").is_loose);
        let after = hook().with_corner(1, DVec2::new(17.0, -15.0));
        let before = corners(&modeler, body);
        let boards = |piece: [f64; 3]| {
            let mut boards = vec![SIZE.to_array(), piece];
            boards.sort_by(|a, b| b.partial_cmp(a).expect("numbers"));
            boards
        };
        let listed = |modeler: &Modeler| {
            let mut listed = pieces(modeler, body);
            listed.sort_by(|a, b| b.partial_cmp(a).expect("numbers"));
            listed
        };
        assert_eq!(listed(&modeler), boards([28.0, 24.0, THICK]), "{body:?}");
        do_all(&mut modeler, [retraced(&hole, &after, false)]);
        assert_eq!(listed(&modeler), boards([31.0, 27.0, THICK]), "{body:?}");
        let volume = VOLUME + after.area() * THICK;
        assert!(
            (volume_of(&modeler, body) - volume).abs() < 1e-3,
            "{body:?}"
        );
        assert_eq!(lost(&before, &corners(&modeler, body)), 2);
        // The rest of it is not that piece.
        let elsewhere = HoleSpot {
            body,
            ..beside(body, &modeler.holes_of(body)[0], 0)
        };
        let elsewhere = HoleSpot {
            at: elsewhere.at + elsewhere.look * 30.0,
            ..elsewhere
        };
        let nothing = modeler.execute(KernelCommand::FindHole(elsewhere));
        assert!(matches!(nothing, KernelResult::HoleFound(_, Ok(None))));
    }
}

#[test]
fn a_piece_is_measured_from_what_it_was_drawn_on_only_while_it_is_there() {
    let is_loose = |modeler: &mut Modeler| {
        let base = found(modeler).base.expect("something");
        let own = modeler.body(RAIL).map(|rail| rail.contact.bounds);
        assert_eq!(Some(base.contact.bounds) == own, !base.is_loose);
        base.is_loose
    };
    let mut modeler = hooked();
    assert!(!is_loose(&mut modeler));
    do_all(&mut modeler, [moved(TOOL, [20.0, -5.0, 0.0])]);
    assert!(!is_loose(&mut modeler), "still on it");
    for by in [[0.0, 0.0, 5.0], [200.0, 0.0, 0.0]] {
        do_all(&mut modeler, [moved(TOOL, by)]);
        assert!(is_loose(&mut modeler), "{by:?}");
        do_all(&mut modeler, [KernelCommand::Undo]);
    }
    do_all(&mut modeler, [KernelCommand::DeleteBody { body: RAIL }]);
    assert!(is_loose(&mut modeler));
    // It still stands on that if it is only a part of something by now.
    let next = board(LEG, DVec3::X * SIZE.x);
    let merge = KernelCommand::BooleanOp {
        body: LEG,
        tools: vec![RAIL],
        operation: Boolean::Union,
    };
    do_all(&mut modeler, [KernelCommand::Undo, next, merge]);
    let base = found(&mut modeler).base.expect("something");
    let whole = modeler.body(LEG).expect("there");
    assert!(!base.is_loose);
    assert_eq!(base.contact.bounds, whole.contact.bounds);
}

#[test]
fn a_notch_in_the_end_of_a_piece_does_not_make_its_blank_any_shorter() {
    for (later, length) in [
        (vec![], 28.0),
        (vec![longer(Size::Stretched(Axis::X, End::Max), 40.0)], 40.0),
    ] {
        let mut modeler = hooked();
        do_all(&mut modeler, later);
        let [min, max] = modeler.body(TOOL).expect("there").contact.bounds;
        let middle = [max.x, min.midpoint(max).y, max.z];
        let notch = Drawing {
            pull: Pull::Through,
            ..on_top(middle, Figure::Rectangle([8.0, 60.0]), 1.0)
        };
        let site = CutSite {
            body: TOOL,
            board: None,
        };
        do_all(&mut modeler, [draw(NEXT, notch, site, false)]);
        let bounds = modeler.body(TOOL).expect("there").contact.bounds;
        assert!((bounds[1].x - max.x + 4.0).abs() < 1e-6);
        assert_eq!(pieces(&modeler, TOOL), [[length, 24.0, THICK]]);
    }
}

#[test]
fn a_changed_piece_is_the_same_once_it_was_saved_and_opened() {
    let mut modeler = hooked();
    let down = KernelCommand::SnapToFloor { body: TOOL };
    do_all(&mut modeler, [turned(TOOL, Axis::X, 90.0), down]);
    let hole = found(&mut modeler);
    let before = outline_of(&hole);
    // On the end that it stands on.
    let after = before.with_corner(1, before.corner(1) + DVec2::new(5.0, -3.5));
    do_all(&mut modeler, [retraced(&hole, &after, false)]);
    let (past, before) = (modeler.past(), corners(&modeler, TOOL));
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("Hook.icad");
    modeler.execute(KernelCommand::SaveProject {
        path: path.clone(),
        setup: Setup::default(),
    });
    let mut modeler = Modeler::default();
    modeler.execute(KernelCommand::OpenProject { path });
    assert_eq!(modeler.past(), past);
    assert_eq!(corners(&modeler, TOOL), before);
}

/// What the piece would run into with these corners.
fn clashes(modeler: &mut Modeler, outline: &Traced) -> Vec<BodyId> {
    let edit = retraced(&found(modeler), outline, false);
    match modeler.execute(KernelCommand::Try(edit.into())) {
        KernelResult::Tried(Ok(tried)) => {
            let bodies = tried.clashes.iter().map(|clash| clash.body);
            bodies.collect::<Vec<_>>()
        }
        other => panic!("{other:?}"),
    }
}

#[test]
fn a_piece_that_grows_into_another_body_says_so_and_can_still_do_that() {
    let mut modeler = hooked();
    let beside = DVec3::new(60.0 + 16.0, 0.0, SIZE.z);
    do_all(&mut modeler, [board(LEG, beside)]);
    let hole = found(&mut modeler);
    let near = hook().with_corner(1, DVec2::new(15.0, -12.0));
    assert_eq!(clashes(&mut modeler, &near), []);
    let into = hook().with_corner(1, DVec2::new(26.0, -12.0));
    assert_eq!(clashes(&mut modeler, &into), [LEG]);
    do_all(&mut modeler, [retraced(&hole, &into, false)]);
    // What it was drawn on is another object as well.
    let block = on_top([84.0, 30.0, SIZE.z], Figure::Rectangle([12.0, 20.0]), 5.0);
    let mut modeler = rail(0.0);
    let piece = on_top(AT.into(), Figure::Outline(hook()), THICK);
    let block = draw(LEG, block, WHOLE, false);
    do_all(&mut modeler, [block, draw(TOOL, piece, WHOLE, true)]);
    assert_eq!(clashes(&mut modeler, &into), [RAIL]);
}

#[test]
fn copies_of_a_piece_say_what_they_grow_into_as_well() {
    let copied = |by: [f64; 3]| {
        let mut modeler = hooked();
        let copy = KernelCommand::DuplicateBody {
            body: NEXT,
            of: TOOL,
            by: by.into(),
        };
        do_all(&mut modeler, [copy]);
        modeler
    };
    let right = hook().with_corner(1, DVec2::new(26.0, -12.0));
    // Only where the copy is.
    let mut modeler = copied([0.0, 100.0, 0.0]);
    let block = board(LEG, AT + DVec3::new(20.0, 80.0, 0.0));
    do_all(&mut modeler, [block]);
    assert_eq!(clashes(&mut modeler, &hook()), []);
    assert_eq!(clashes(&mut modeler, &right), [LEG]);
    // Both of them run into the same thing, which is said once.
    let mut modeler = copied([0.0, 50.0, 0.0]);
    let block = board(LEG, AT + DVec3::new(20.0, -20.0, 0.0));
    do_all(&mut modeler, [block]);
    assert_eq!(clashes(&mut modeler, &right), [LEG]);
    // Into each other, either way.
    let mut modeler = copied([30.0, 0.0, 0.0]);
    let left = hook().with_corner(0, DVec2::new(-26.0, -12.0));
    assert_eq!(clashes(&mut modeler, &hook()), []);
    for outline in [&right, &left] {
        assert_eq!(clashes(&mut modeler, outline), [NEXT]);
    }
}

#[test]
fn a_piece_that_is_no_outline_says_what_to_change_it_with() {
    let hint = |modeler: &mut Modeler, body| maybe_at(modeler, body).err();
    let expected = Some(("Use Change size".to_owned(), Feature::Piece));
    let mut modeler = rail(0.0);
    let drawing = on_top(AT.into(), Figure::Rectangle([28.0, 24.0]), THICK);
    let repeated = KernelCommand::RepeatBody {
        body: TOOL,
        copies: vec![NEXT],
        by: DVec3::Z * 50.0,
    };
    let bigger = longer(Size::Along(Axis::X, End::Max), 40.0);
    let block = draw(TOOL, drawing, WHOLE, true);
    do_all(&mut modeler, [block, repeated, bigger]);
    for body in [TOOL, NEXT] {
        assert_eq!(hint(&mut modeler, body), expected);
    }
    // A board was not drawn on anything.
    assert!(matches!(maybe_at(&mut modeler, RAIL), Ok(None)));
    let merge = KernelCommand::BooleanOp {
        body: TOOL,
        tools: vec![RAIL],
        operation: Boolean::Union,
    };
    do_all(&mut modeler, [merge]);
    assert!(matches!(maybe_at(&mut modeler, TOOL), Ok(None)));
}

#[test]
fn a_piece_that_was_cut_with_and_stayed_stands_for_the_hole_that_it_made() {
    let mut modeler = hooked();
    let cut = KernelCommand::CutWith(CutOut {
        cutter: TOOL,
        from: vec![WHOLE],
        clearance: Some(0.0),
        drawn: None,
        is_separate: false,
        reshaped: Vec::new(),
        rows: Vec::new(),
    });
    do_all(&mut modeler, [moved(TOOL, [0.0, 0.0, -4.0]), cut]);
    let hole = looked_at(&mut modeler, TOOL).expect("a hole");
    assert_eq!((hole.body, hole.feature()), (RAIL, Feature::Hole));
    assert_volume(&modeler, VOLUME - hook().area() * 4.0);
}
