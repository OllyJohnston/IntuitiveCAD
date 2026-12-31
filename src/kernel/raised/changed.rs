//! Tests of changing, repeating and removing what stands out of a body.

use std::f64::consts::PI;

use glam::{DVec2, DVec3};

use super::super::modeler::Modeler;
use super::super::protocol::{
    BodyId, Boolean, CutSite, Feature, Hole, HoleEdit, HoleRow, HoleSpot, KernelCommand,
    KernelResult, Reshape, Unchangeable,
};
use super::tests::{
    COPY, LEG, NEXT, RAIL, SIZE, TENON, TOOL, VOLUME, WHOLE, assert_volume, board, do_all, draw,
    found, joined, on_end, on_top, pieces, rail, refusal,
};
use super::{NOT_ALL_ON_IT, NOT_ON_IT};
use crate::digging::asked_of;
use crate::setup::Setup;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::frame::OwnBox;
use crate::viewport::mirror::Mirror;
use crate::viewport::polygon::Polygon;
use crate::viewport::rotation::Rotation;
use crate::viewport::side::Side;
use crate::viewport::traced::Traced;

fn at_spot(modeler: &mut Modeler, body: BodyId, at: DVec3, look: DVec3) -> Found {
    let spot = HoleSpot { body, at, look };
    match modeler.execute(KernelCommand::FindHole(spot)) {
        KernelResult::HoleFound(of, found) if of == spot => found,
        other => panic!("{other:?}"),
    }
}

type Found = Result<Option<Box<Hole>>, Unchangeable>;

pub fn shape(modeler: &mut Modeler, body: BodyId, at: [f64; 3], look: DVec3) -> Hole {
    let found = at_spot(modeler, body, at.into(), look);
    let shape = *found.expect("known").expect("one");
    assert!(shape.base.is_some(), "it stands out");
    shape
}

fn moved(by: DVec3) -> HoleEdit {
    HoleEdit::Reshape(Reshape {
        by,
        ..Reshape::default()
    })
}

/// By the ways of a drawing, the last of which is out.
fn sized(sizes: &[(Axis, f64)]) -> HoleEdit {
    let sizes = sizes.iter();
    HoleEdit::Reshape(Reshape {
        sizes: sizes
            .map(|&(axis, length)| (Size::Along(axis, End::Max), length))
            .collect(),
        ..Reshape::default()
    })
}

fn removed(shape: &Hole) -> KernelCommand {
    asked_of(shape, HoleEdit::Remove(shape.sites.clone()))
}

/// A rail with a tenon of 40 × 10 × 30.
fn tenoned() -> Modeler {
    let mut modeler = rail(0.0);
    let tenon = draw(TOOL, on_end(&modeler, TENON, 30.0), WHOLE, false);
    do_all(&mut modeler, [tenon]);
    modeler
}

const TIP: [f64; 3] = [150.0, 40.0, 9.0];

fn longer(body: BodyId, length: f64) -> KernelCommand {
    KernelCommand::ResizeBody {
        body,
        size: Size::Along(Axis::X, End::Max),
        called: Axis::X,
        length,
        keeps_raised: true,
    }
}

pub fn turned(body: BodyId, axis: Axis, degrees: f64) -> KernelCommand {
    KernelCommand::RotateBody {
        body,
        rotation: Rotation::new(axis, degrees, None).expect("a turn"),
    }
}

fn mirrored(copy: Option<BodyId>, axis: Axis, by: f64) -> KernelCommand {
    KernelCommand::MirrorBody {
        body: RAIL,
        copy,
        mirror: Mirror { axis, by },
    }
}

/// Every corner of a body, to the nearest hundredth.
pub fn corners(modeler: &Modeler, body: BodyId) -> Vec<[i64; 3]> {
    let edges = &modeler.body(body).expect("there").mesh.edges;
    let ends = edges.iter().flat_map(|edge| edge.ends);
    let ends = ends.map(|end| end.to_array().map(|at| (at * 100.0).round() as i64));
    let mut corners: Vec<_> = ends.collect();
    corners.sort_unstable();
    corners.dedup();
    corners
}

/// How many of these corners are no longer there.
pub fn lost(before: &[[i64; 3]], after: &[[i64; 3]]) -> usize {
    before.iter().filter(|at| !after.contains(at)).count()
}

/// Any place on the end of what the modeler has as the shape of the first cut, and which way it looks.
fn tip_of(modeler: &Modeler, body: BodyId) -> (DVec3, DVec3) {
    let own = &modeler.holes_of(body)[0].removed.cutter().own_box();
    let out = own.frame.direction(Axis::Z);
    (
        own.middle() + out * (own.reach[1] - own.reach[0]).z / 2.0,
        out,
    )
}

fn tenon_of(modeler: &mut Modeler, body: BodyId) -> Hole {
    let (at, look) = tip_of(modeler, body);
    let found = at_spot(modeler, body, at, look);
    *found.expect("known").expect("one")
}

#[test]
fn a_tenon_can_go_somewhere_else_and_be_another_size_in_one_step() {
    let mut modeler = tenoned();
    let beside = at_spot(&mut modeler, RAIL, [120.0, 5.0, 9.0].into(), DVec3::X);
    assert!(beside.expect("known").is_none(), "only the shoulder");
    let tenon = shape(&mut modeler, RAIL, TIP, DVec3::X);
    assert_eq!((tenon.cutter, &*tenon.sites), (TOOL, &[WHOLE][..]));
    // It is measured from the edges of the end of the rail, as if it were not there.
    let base = tenon.base.as_ref().expect("a base");
    let side = Side::new(&base.mesh, &base.contact, base.side).expect("flat");
    assert!((side.reach[1] - side.reach[0]).abs_diff_eq([80.0, 18.0].into(), 1e-3));
    assert!((side.place(side.middle(), 0.0).x - 120.0).abs() < 1e-3);

    let edit = HoleEdit::Reshape(Reshape {
        by: DVec3::Y * 10.0,
        sizes: vec![
            (Size::Along(Axis::X, End::Max), 50.0),
            (Size::Along(Axis::Z, End::Max), 60.0),
        ],
        ..Reshape::default()
    });
    let edit = asked_of(&tenon, edit);
    let steps = modeler.past().rows.len();
    let tried = modeler.execute(KernelCommand::Try(edit.clone().into()));
    assert!(matches!(tried, KernelResult::Tried(Ok(_))), "{tried:?}");
    assert_volume(&modeler, VOLUME + 40.0 * 10.0 * 30.0);
    do_all(&mut modeler, [edit]);
    assert_eq!(modeler.past().rows.len(), steps + 1);
    assert_volume(&modeler, VOLUME + 50.0 * 10.0 * 60.0);
    assert_eq!(pieces(&modeler, RAIL), [[180.0, 80.0, 18.0]]);
    // From 20 to 60 before that, and now from 30 to 80.
    shape(&mut modeler, RAIL, [180.0, 78.0, 9.0], DVec3::X);
    do_all(&mut modeler, [KernelCommand::Undo]);
    assert_volume(&modeler, VOLUME + 40.0 * 10.0 * 30.0);

    let tenon = shape(&mut modeler, RAIL, TIP, DVec3::X);
    let off = asked_of(&tenon, moved(DVec3::Y * 200.0));
    let past = modeler.past();
    assert_eq!(refusal(&mut modeler, off), NOT_ON_IT);
    assert_eq!(modeler.past(), past);
    do_all(&mut modeler, [removed(&tenon)]);
    assert_volume(&modeler, VOLUME);
    assert_eq!(pieces(&modeler, RAIL), [SIZE.to_array()]);
    assert!(modeler.holes_of(RAIL).is_empty());
    let rows = modeler.past().rows;
    assert!(rows.last().expect("the last").is_raised, "not a hole");
}

#[test]
fn a_round_peg_can_get_another_size_and_stays_in_its_place() {
    let mut modeler = rail(30.0);
    let peg = Figure::Circle { radius: 5.0 };
    let peg = draw(TOOL, on_end(&modeler, peg, 20.0), WHOLE, false);
    do_all(&mut modeler, [peg]);
    let (tip, out) = tip_of(&modeler, RAIL);
    let peg = tenon_of(&mut modeler, RAIL);
    let edit = HoleEdit::Reshape(Reshape {
        sizes: vec![
            (Size::Along(Axis::Z, End::Max), 30.0),
            (Size::Diameter(Axis::Z), 16.0),
        ],
        ..Reshape::default()
    });
    do_all(&mut modeler, [asked_of(&peg, edit)]);
    assert_volume(&modeler, VOLUME + std::f64::consts::PI * 64.0 * 30.0);
    let (now, _) = tip_of(&modeler, RAIL);
    assert!(now.abs_diff_eq(tip + out * 10.0, 1e-4), "{now} {tip}");
}

#[test]
fn blocks_can_be_repeated_and_all_of_them_change_together() {
    let mut modeler = rail(0.0);
    let block = Figure::Rectangle([10.0, 10.0]);
    let block = draw(TOOL, on_top([20.0, 20.0, 18.0], block, 5.0), WHOLE, false);
    do_all(&mut modeler, [block]);
    let row = |more| {
        let by = DVec3::X * 25.0;
        HoleEdit::Repeat(HoleRow {
            more,
            by,
            only: None,
        })
    };
    let first = shape(&mut modeler, RAIL, [20.0, 20.0, 23.0], DVec3::Z);
    let refused = refusal(&mut modeler, asked_of(&first, row(6)));
    assert_eq!(refused, NOT_ALL_ON_IT);
    do_all(&mut modeler, [asked_of(&first, row(3))]);
    assert_volume(&modeler, VOLUME + 4.0 * 500.0);
    // Any of them stands for them all.
    let third = shape(&mut modeler, RAIL, [70.0, 20.0, 23.0], DVec3::Z);
    assert_eq!(third.row.len(), 3);
    let base = third.base.as_ref().expect("a base").contact.bounds;
    assert!((base[1].z - 18.0).abs() < 1e-3, "without any of them");
    do_all(&mut modeler, [asked_of(&third, sized(&[(Axis::Z, 8.0)]))]);
    assert_volume(&modeler, VOLUME + 4.0 * 800.0);
    assert_eq!(pieces(&modeler, RAIL), [[120.0, 80.0, 26.0]]);
    do_all(&mut modeler, [removed(&third)]);
    assert_volume(&modeler, VOLUME);
}

#[test]
fn a_tenon_of_one_board_of_a_merged_body_changes_and_so_do_copies() {
    let mut modeler = joined();
    let site = found(&mut modeler, RAIL).planks[0].site;
    let tenon = draw(TOOL, on_end(&modeler, TENON, 30.0), site, false);
    let copy = KernelCommand::RepeatBody {
        body: RAIL,
        copies: vec![COPY],
        by: DVec3::Y * 200.0,
    };
    do_all(&mut modeler, [tenon, copy]);
    let in_copy = at_spot(&mut modeler, COPY, [150.0, 240.0, 9.0].into(), DVec3::X);
    let fixed = in_copy.expect_err("a copy");
    assert_eq!(
        (&*fixed.reason, fixed.of),
        ("Change the original", Feature::Raised)
    );
    let tenon = shape(&mut modeler, RAIL, TIP, DVec3::X);
    assert_eq!(tenon.board.as_ref().map(|(body, _)| *body), Some(RAIL));
    assert_eq!(tenon.others, [COPY]);
    do_all(&mut modeler, [asked_of(&tenon, sized(&[(Axis::Z, 40.0)]))]);
    let all = [[160.0, 80.0, 18.0], SIZE.to_array()];
    for body in [RAIL, COPY] {
        assert_eq!(pieces(&modeler, body), all);
    }
    let tenon = tenon_of(&mut modeler, RAIL);
    do_all(&mut modeler, [removed(&tenon)]);
    for body in [RAIL, COPY] {
        assert_eq!(pieces(&modeler, body), [SIZE.to_array(); 2]);
    }
}

#[test]
fn a_tenon_that_was_merged_since_can_still_change() {
    let mut modeler = tenoned();
    let merge = KernelCommand::BooleanOp {
        body: LEG,
        tools: vec![RAIL],
        operation: Boolean::Union,
    };
    do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x), merge]);
    let tenon = shape(&mut modeler, LEG, TIP, DVec3::X);
    assert_eq!(tenon.board.as_ref().map(|(body, _)| *body), Some(RAIL));
    do_all(&mut modeler, [asked_of(&tenon, sized(&[(Axis::Z, 40.0)]))]);
    let made = modeler.body(LEG).expect("there").shape.solid.volume();
    assert!((made - 2.0 * VOLUME - 40.0 * 10.0 * 40.0).abs() < 1e-3);
}

/// The board must not move or change length only because what stands out of it does.
#[test]
fn whatever_was_done_to_the_board_since_stays_as_it_was() {
    let to_floor = KernelCommand::SnapToFloor { body: RAIL };
    let up = KernelCommand::MoveBody {
        body: RAIL,
        by: DVec3::Z * 50.0,
    };
    let laters = [
        vec![longer(RAIL, 200.0)],
        vec![turned(RAIL, Axis::Z, 30.0)],
        vec![
            up,
            turned(RAIL, Axis::X, 90.0),
            to_floor,
            turned(RAIL, Axis::Z, 45.0),
        ],
        vec![mirrored(None, Axis::X, 0.0)],
        vec![turned(RAIL, Axis::Z, 90.0), mirrored(None, Axis::Y, 0.0)],
        vec![mirrored(Some(COPY), Axis::X, 200.0)],
        vec![
            longer(RAIL, 200.0),
            turned(RAIL, Axis::Z, 30.0),
            mirrored(Some(COPY), Axis::Y, 300.0),
            turned(COPY, Axis::Z, 15.0),
        ],
    ];
    for later in laters {
        let what = format!("{later:?}");
        let bodies = [RAIL, COPY];
        let mut modeler = tenoned();
        do_all(&mut modeler, later);
        let bodies = bodies
            .into_iter()
            .filter(|body| modeler.body(*body).is_some());
        let bodies: Vec<_> = bodies.collect();
        let all = |modeler: &Modeler| -> Vec<_> {
            bodies.iter().map(|body| corners(modeler, *body)).collect()
        };
        let before = all(&modeler);
        let (tip, out) = tip_of(&modeler, RAIL);
        for (length, by) in [(45.0, 15.0), (20.0, -10.0)] {
            let tenon = tenon_of(&mut modeler, RAIL);
            do_all(
                &mut modeler,
                [asked_of(&tenon, sized(&[(Axis::Z, length)]))],
            );
            for (before, after) in before.iter().zip(all(&modeler)) {
                assert_eq!((before.len(), after.len()), (16, 16), "{what}");
                assert_eq!(lost(before, &after), 4, "only the tip: {what}");
            }
            let (now, _) = tip_of(&modeler, RAIL);
            assert!(now.abs_diff_eq(tip + out * by, 1e-4), "{what}: {now} {tip}");
        }
        let tenon = tenon_of(&mut modeler, RAIL);
        do_all(&mut modeler, [removed(&tenon)]);
        for (before, after) in before.iter().zip(all(&modeler)) {
            assert_eq!((after.len(), lost(before, &after)), (8, 8), "{what}");
        }
        let undone = [
            KernelCommand::Undo,
            KernelCommand::Undo,
            KernelCommand::Undo,
        ];
        do_all(&mut modeler, undone);
        assert_eq!(all(&modeler), before, "{what}");
    }
}

#[test]
fn a_slot_that_stands_out_becomes_a_circle_and_a_slot_again_and_is_repeated_and_removed() {
    let mut modeler = rail(0.0);
    let slot = on_top([20.0, 20.0, 18.0], Figure::Slot([20.0, 8.0]), 5.0);
    do_all(&mut modeler, [draw(TOOL, slot, WHOLE, false)]);
    let area = |[one, other]: [f64; 2]| {
        let wide = one.min(other);
        (one - other).abs() * wide + PI * wide * wide / 4.0
    };
    let look = |modeler: &mut Modeler| {
        let (at, up) = tip_of(modeler, RAIL);
        shape(modeler, RAIL, at.to_array(), up)
    };
    for [x, y] in [[8.0, 8.0], [8.0, 26.0], [10.0, 10.0], [24.0, 10.0]] {
        let found = look(&mut modeler);
        assert!(found.is_slot(), "{x} x {y}");
        let edit = asked_of(&found, sized(&[(Axis::X, x), (Axis::Y, y)]));
        do_all(&mut modeler, [edit]);
        assert_volume(&modeler, VOLUME + area([x, y]) * 5.0);
    }
    let found = look(&mut modeler);
    let row = HoleEdit::Repeat(HoleRow {
        more: 2,
        by: DVec3::Y * 15.0,
        only: None,
    });
    do_all(&mut modeler, [asked_of(&found, row)]);
    assert_volume(&modeler, VOLUME + 3.0 * area([24.0, 10.0]) * 5.0);
    let found = look(&mut modeler);
    let all = asked_of(&found, sized(&[(Axis::Y, 12.0)]));
    do_all(&mut modeler, [all]);
    assert_volume(&modeler, VOLUME + 3.0 * area([24.0, 12.0]) * 5.0);
    do_all(&mut modeler, [removed(&found)]);
    assert_volume(&modeler, VOLUME);
}

fn polygon(sides: u32, across: f64, has_point_down: bool) -> Polygon {
    Polygon {
        sides,
        across,
        has_point_down,
    }
}

#[test]
fn a_polygon_that_stands_out_goes_by_its_own_foot_however_its_board_was_turned_or_mirrored() {
    for is_mirrored in [false, true] {
        let mut modeler = rail(0.0);
        let first = polygon(3, 12.0, false);
        let drawing = on_end(&modeler, Figure::Polygon(first), 5.0);
        do_all(&mut modeler, [draw(TOOL, drawing.clone(), WHOLE, false)]);
        assert_volume(&modeler, VOLUME + first.area() * 5.0);
        let flipped = is_mirrored.then(|| mirrored(None, Axis::Z, 0.0));
        do_all(&mut modeler, flipped);
        do_all(&mut modeler, [turned(RAIL, Axis::X, 90.0)]);
        let look = |modeler: &mut Modeler| {
            let (at, up) = tip_of(modeler, RAIL);
            shape(modeler, RAIL, at.to_array(), up)
        };
        let lie = |found: &Hole| {
            let own = OwnBox::of(&found.mesh, &found.contact);
            let polygon = found.polygon().expect("still one");
            let at = own.middle_of(polygon).extend(own.reach[0].z);
            (own.frame.to_world(at), -own.frame.direction(Axis::Y))
        };
        let (middle, foot) = lie(&look(&mut modeler));
        // It was towards the bottom of the board, or then towards the top.
        let expected = if is_mirrored { DVec3::NEG_Y } else { DVec3::Y };
        assert!(foot.abs_diff_eq(expected, 1e-9), "{foot}");
        for next in [
            polygon(3, 12.0, true),
            polygon(5, 16.0, true),
            polygon(6, 10.0, false),
        ] {
            let found = look(&mut modeler);
            let edit = HoleEdit::Reshape(Reshape {
                sizes: vec![(Size::Along(Axis::Z, End::Max), 8.0)],
                polygon: Some(next),
                ..Reshape::default()
            });
            do_all(&mut modeler, [asked_of(&found, edit)]);
            assert_volume(&modeler, VOLUME + next.area() * 8.0);
            let found = look(&mut modeler);
            assert_eq!(found.polygon(), Some(next));
            let (at, down) = lie(&found);
            assert!(at.abs_diff_eq(middle, 1e-6), "{next:?}: {at} {middle}");
            assert!(down.abs_diff_eq(foot, 1e-9));
            // As far as it goes that way, there is a point or a flat side.
            let is_on = |far: f64| {
                let at = middle + foot * far + drawing.ways[2] * 4.0;
                let body = modeler.body(RAIL).expect("there");
                body.shape.solid.contains(at)
            };
            let reach = -next.upright().bounds()[0].y;
            assert!(is_on(reach - 0.1) && !is_on(reach + 0.1), "{next:?}");
        }
        let found = look(&mut modeler);
        let row = HoleEdit::Repeat(HoleRow {
            more: 2,
            by: DVec3::Y * 15.0,
            only: None,
        });
        let last = polygon(6, 10.0, false).area() * 8.0;
        do_all(&mut modeler, [asked_of(&found, row)]);
        assert_volume(&modeler, VOLUME + 3.0 * last);
        // They all change together, and go together.
        let found = look(&mut modeler);
        let next = polygon(3, 9.0, true);
        let edit = HoleEdit::Reshape(Reshape {
            polygon: Some(next),
            ..Reshape::default()
        });
        do_all(&mut modeler, [asked_of(&found, edit)]);
        assert_volume(&modeler, VOLUME + 3.0 * next.area() * 8.0);
        let found = look(&mut modeler);
        do_all(&mut modeler, [removed(&found)]);
        assert_volume(&modeler, VOLUME);
    }
}

/// An L with a slope, which is not the same the other way round either way.
fn traced() -> Traced {
    let corners = [
        [-9.0, -5.0],
        [9.0, -5.0],
        [9.0, -1.0],
        [-1.0, -1.0],
        [-5.0, 5.0],
        [-9.0, 5.0],
    ];
    Traced::new(corners.map(DVec2::from))
}

#[test]
fn an_outline_that_stands_out_moves_with_its_board_and_is_repeated_and_removed() {
    let area = traced().area();
    for is_mirrored in [false, true] {
        let mut modeler = rail(0.0);
        let drawing = on_end(&modeler, Figure::Outline(traced()), 5.0);
        do_all(&mut modeler, [draw(TOOL, drawing, WHOLE, false)]);
        assert_volume(&modeler, VOLUME + area * 5.0);
        let flipped = is_mirrored.then(|| mirrored(None, Axis::Z, 0.0));
        do_all(&mut modeler, flipped);
        do_all(&mut modeler, [turned(RAIL, Axis::X, 90.0)]);
        // On its longer leg.
        let look = |modeler: &mut Modeler| {
            let own = modeler.holes_of(RAIL)[0].removed.cutter().own_box();
            let [min, max] = own.reach;
            let at = own
                .frame
                .to_world(DVec3::new(min.x + 1.0, min.y + 1.0, max.z));
            shape(modeler, RAIL, at.to_array(), own.frame.direction(Axis::Z))
        };
        let found = look(&mut modeler);
        assert!(found.is_traced());
        let deeper = HoleEdit::Reshape(Reshape {
            sizes: vec![(Size::Along(Axis::Z, End::Max), 8.0)],
            ..Reshape::default()
        });
        do_all(&mut modeler, [asked_of(&found, deeper)]);
        assert_volume(&modeler, VOLUME + area * 8.0);
        let row = HoleEdit::Repeat(HoleRow {
            more: 1,
            by: DVec3::Y * 20.0 + DVec3::Z,
            only: None,
        });
        let found = look(&mut modeler);
        do_all(&mut modeler, [asked_of(&found, row)]);
        assert_volume(&modeler, VOLUME + 2.0 * area * 8.0);
        let found = look(&mut modeler);
        do_all(&mut modeler, [removed(&found)]);
        assert_volume(&modeler, VOLUME);
    }
}

#[test]
fn a_separate_piece_with_an_outline_of_its_own_takes_the_rectangle_round_that() {
    let slanted = [[-80.0, -50.0], [80.0, -50.0], [30.0, 50.0], [-80.0, 50.0]];
    for outline in [
        Traced::new(slanted.map(DVec2::from)),
        Traced::new(
            traced()
                .corners
                .iter()
                .map(|at| *at * 10.0)
                .collect::<Vec<_>>(),
        ),
    ] {
        let mut modeler = rail(0.0);
        let size = outline.bounds()[1] - outline.bounds()[0];
        let volume = outline.area() * 18.0;
        let piece = on_top([60.0, 40.0, 18.0], Figure::Outline(outline), 18.0);
        do_all(&mut modeler, [draw(TOOL, piece, WHOLE, true)]);
        assert_eq!(pieces(&modeler, TOOL), [[size.x, size.y, 18.0]]);
        let made = modeler.body(TOOL).expect("there").shape.solid.volume();
        assert!((made - volume).abs() < 1e-3);
        // Thicker, it is still the same all round.
        let thicker = KernelCommand::ResizeBody {
            body: TOOL,
            size: Size::Along(Axis::Z, End::Max),
            called: Axis::Z,
            length: 36.0,
            keeps_raised: true,
        };
        do_all(&mut modeler, [thicker]);
        let made = modeler.body(TOOL).expect("there").shape.solid.volume();
        assert!((made - 2.0 * volume).abs() < 1e-3);
    }
}

#[test]
fn a_hole_in_a_separate_polygon_stays_where_it_is_when_that_gets_another_size() {
    let mut modeler = rail(0.0);
    let nut = Figure::Polygon(polygon(5, 40.0, false));
    let nut = on_top([60.0, 40.0, 18.0], nut, 12.0);
    let on_nut = CutSite {
        body: TOOL,
        board: None,
    };
    let drill = on_top([63.0, 40.0, 30.0], Figure::Circle { radius: 4.0 }, -12.0);
    let wider = KernelCommand::ResizeBody {
        body: TOOL,
        size: Size::Across(Axis::Y),
        called: Axis::Y,
        length: 60.0,
        keeps_raised: true,
    };
    let edits = [
        draw(TOOL, nut, WHOLE, true),
        draw(BodyId(20), drill, on_nut, false),
        turned(TOOL, Axis::X, 90.0),
        wider,
    ];
    do_all(&mut modeler, edits);
    let own = modeler.body(TOOL).expect("there");
    let own = OwnBox::of(&own.mesh, &own.contact);
    let middle = own.middle_of(own.polygon.expect("equal sides"));
    let hole = modeler.holes_of(TOOL)[0]
        .removed
        .cutter()
        .own_box()
        .middle();
    let hole = own.frame.to_own(hole).truncate() - middle;
    assert!(hole.abs_diff_eq(DVec2::new(3.0, 0.0), 1e-6), "{hole}");
}

#[test]
fn holes_in_a_separate_slot_are_still_found_once_that_is_wider_and_longer() {
    let mut modeler = rail(0.0);
    let link = on_top([60.0, 40.0, 18.0], Figure::Slot([80.0, 30.0]), 12.0);
    do_all(&mut modeler, [draw(TOOL, link, WHOLE, true)]);
    let on_link = CutSite {
        body: TOOL,
        board: None,
    };
    let round = Figure::Circle { radius: 4.0 };
    // In the middle of one round end, and halfway between both.
    let holes = [(BodyId(20), 85.0), (BodyId(21), 60.0)];
    for (cutter, x) in holes {
        let drill = on_top([x, 40.0, 30.0], round.clone(), -12.0);
        do_all(&mut modeler, [draw(cutter, drill, on_link, false)]);
    }
    let size = |axis, length| KernelCommand::ResizeBody {
        body: TOOL,
        size: Size::Along(axis, End::Max),
        called: axis,
        length,
        keeps_raised: true,
    };
    do_all(&mut modeler, [size(Axis::Y, 40.0), size(Axis::X, 100.0)]);
    // The far end is 20 mm further out, and its hole is as far from there as that is wide.
    for (nth, x) in [100.0, 60.0].into_iter().enumerate() {
        let hole = modeler.holes_of(TOOL)[nth].removed.cutter().own_box();
        let is = hole.middle().truncate();
        assert!(is.abs_diff_eq(DVec2::new(x, 45.0), 1e-4), "{is}");
    }
    let wall = DVec3::new(100.0 - 4.0, 45.0, 24.0);
    let found = at_spot(&mut modeler, TOOL, wall, DVec3::X);
    let hole = *found.expect("known").expect("one");
    let wider = HoleEdit::Reshape(Reshape {
        sizes: vec![(Size::Diameter(Axis::Z), 12.0)],
        ..Reshape::default()
    });
    do_all(&mut modeler, [asked_of(&hole, wider)]);
    let volume = modeler.body(TOOL).expect("there").shape.solid.volume();
    let area = 60.0 * 40.0 + PI * (400.0 - 16.0 - 36.0);
    assert!((volume - area * 12.0).abs() < 1e-3, "{volume}");
}

#[test]
fn moving_a_tenon_of_a_flipped_and_turned_rail_goes_the_right_way() {
    let mut modeler = tenoned();
    do_all(
        &mut modeler,
        [mirrored(None, Axis::X, 0.0), turned(RAIL, Axis::Z, 90.0)],
    );
    let tenon = tenon_of(&mut modeler, RAIL);
    let own = OwnBox::of(&tenon.mesh, &tenon.contact);
    let across = own.frame.direction(Axis::X);
    let edit = HoleEdit::Reshape(Reshape {
        by: tenon.turn.transpose() * across * 5.0,
        sizes: vec![(Size::Along(Axis::X, End::Max), 45.0)],
        ..Reshape::default()
    });
    let (tip, _) = tip_of(&modeler, RAIL);
    do_all(&mut modeler, [asked_of(&tenon, edit)]);
    let (now, _) = tip_of(&modeler, RAIL);
    // The side at its lower end went 5 along, and the other one 5 more.
    assert!(now.abs_diff_eq(tip + across * 7.5, 1e-4), "{now} {tip}");
}

#[test]
fn a_tenon_and_a_hole_in_it_are_still_found_once_the_rail_changed_length() {
    let mut modeler = tenoned();
    let pin = Drawing {
        ways: DVec3::AXES,
        middle: DVec3::new(135.0, 40.0, 14.0),
        figure: Figure::Circle { radius: 3.0 },
        pull: Pull::Through,
    };
    do_all(
        &mut modeler,
        [draw(NEXT, pin, WHOLE, false), longer(RAIL, 200.0)],
    );
    let tenon = shape(&mut modeler, RAIL, [200.0, 40.0, 9.0], DVec3::X);
    let hole = at_spot(&mut modeler, RAIL, [182.0, 40.0, 9.0].into(), DVec3::X);
    let hole = hole.expect("known").expect("one");
    assert!(hole.base.is_none() && hole.cutter == NEXT);
    let further = asked_of(&hole, moved(DVec3::X * 5.0));
    do_all(&mut modeler, [further]);
    at_spot(&mut modeler, RAIL, [187.0, 40.0, 9.0].into(), DVec3::X)
        .expect("known")
        .expect("it moved");
    // Without the tenon there would be nothing for the hole to go through.
    let refused = refusal(&mut modeler, removed(&tenon));
    assert_eq!(
        refused,
        "A later cut would miss the object. Change or remove that first."
    );
}

#[test]
fn what_stands_on_a_tenon_goes_along_when_that_changes() {
    let mut modeler = tenoned();
    let peg = Figure::Rectangle([6.0, 6.0]);
    let peg = draw(NEXT, on_end(&modeler, peg, 5.0), WHOLE, false);
    do_all(&mut modeler, [peg]);
    let tenon = shape(&mut modeler, RAIL, [150.0, 22.0, 9.0], DVec3::X);
    assert_eq!(tenon.cutter, TOOL);
    let base = tenon.base.as_ref().expect("a base").contact.bounds;
    assert!((base[1].x - 120.0).abs() < 1e-3, "without the peg either");
    do_all(&mut modeler, [asked_of(&tenon, sized(&[(Axis::Z, 40.0)]))]);
    assert_eq!(pieces(&modeler, RAIL), [[165.0, 80.0, 18.0]]);
    let peg = shape(&mut modeler, RAIL, [165.0, 40.0, 9.0], DVec3::X);
    assert_eq!(peg.cutter, NEXT);
}

#[test]
fn what_was_stretched_along_with_the_rail_cannot_be_changed() {
    let mut modeler = rail(0.0);
    // Level with the end that moves.
    let strip = Figure::Rectangle([20.0, 10.0]);
    let strip = draw(TOOL, on_top([110.0, 40.0, 18.0], strip, 5.0), WHOLE, false);
    do_all(&mut modeler, [strip, longer(RAIL, 150.0)]);
    let found = at_spot(&mut modeler, RAIL, [105.0, 40.0, 23.0].into(), DVec3::Z);
    let fixed = found.expect_err("no longer as drawn");
    assert_eq!(
        (&*fixed.reason, fixed.of),
        ("Scaled since", Feature::Raised)
    );
}

#[test]
fn a_changed_tenon_is_the_same_once_it_was_saved_and_opened() {
    let mut modeler = tenoned();
    do_all(
        &mut modeler,
        [longer(RAIL, 200.0), turned(RAIL, Axis::Z, 30.0)],
    );
    let tenon = tenon_of(&mut modeler, RAIL);
    do_all(&mut modeler, [asked_of(&tenon, sized(&[(Axis::Z, 45.0)]))]);
    let (past, before) = (modeler.past(), corners(&modeler, RAIL));
    let folder = tempfile::tempdir().expect("a folder");
    let path = folder.path().join("Rail.icad");
    modeler.execute(KernelCommand::SaveProject {
        path: path.clone(),
        setup: Setup::default(),
    });
    let mut modeler = Modeler::default();
    modeler.execute(KernelCommand::OpenProject { path });
    assert_eq!(modeler.past(), past);
    assert_eq!(corners(&modeler, RAIL), before);
}
