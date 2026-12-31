//! Tests of giving an outline other corners, whether that was cut out or stands out.

use glam::{DVec2, DVec3};

use super::super::modeler::Modeler;
use super::super::parts::HoleMade;
use super::super::protocol::{
    BodyId, Boolean, CutSite, Hole, HoleEdit, HoleRow, HoleSpot, KernelCommand, KernelResult,
    Reshape, Retraced,
};
use super::tests::{
    LEG, NEXT, RAIL, SIZE, TOOL, VOLUME, WHOLE, assert_volume, board, do_all, draw, joined, on_top,
    rail, refusal,
};
use crate::digging::asked_of;
use crate::viewport::axes::Axis;
use crate::viewport::blends::{self, Blend, Blending};
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::frame::OwnBox;
use crate::viewport::mirror::Mirror;
use crate::viewport::polygon::Polygon;
use crate::viewport::rotation::Rotation;
use crate::viewport::side::Side;
use crate::viewport::traced::Traced;

const IN_THE_WAY: &str = "An edge that was rounded later goes by these corners. Remove that first.";

/// Something like a hook, which nothing turns or flips onto itself.
const HOOK: [[f64; 2]; 6] = [
    [-14.0, -12.0],
    [14.0, -12.0],
    [14.0, 8.0],
    [8.0, 12.0],
    [8.0, 2.0],
    [-14.0, 2.0],
];

fn hook() -> Traced {
    Traced::new(HOOK.map(DVec2::from))
}

fn on_board(at: [f64; 2], outline: Traced, pull: Pull) -> KernelCommand {
    let drawing = Drawing {
        pull,
        ..on_top([at[0], at[1], SIZE.z], Figure::Outline(outline), 1.0)
    };
    draw(TOOL, drawing, WHOLE, false)
}

fn at(modeler: &mut Modeler, spot: HoleSpot) -> Hole {
    match modeler.execute(KernelCommand::FindHole(spot)) {
        KernelResult::HoleFound(_, found) => *found.expect("known").expect("one"),
        other => panic!("{other:?}"),
    }
}

/// Where the pointer is on one side of an outline, just off the side that it was drawn on.
fn beside(body: BodyId, made: &HoleMade, side: usize) -> HoleSpot {
    let own = made.removed.cutter().own_box();
    let Some(Figure::Outline(outline)) = &made.figure else {
        panic!("not an outline")
    };
    let [min, max] = own.reach;
    let ends = outline.side(side);
    let on = min.midpoint(max).truncate() + ends[0].midpoint(ends[1]);
    let look = (outline.look(side) * -outline.area().signum()).extend(0.0);
    let (up, look) = if made.is_raised {
        (min.z + 1.0, look)
    } else {
        (max.z - 1.0, -look)
    };
    HoleSpot {
        body,
        at: own.frame.to_world(on.extend(up)),
        look: own.frame.to_world(look) - own.frame.to_world(DVec3::ZERO),
    }
}

/// The first outline in a body, found by the middle of one of its sides.
fn found(modeler: &mut Modeler, body: BodyId) -> Hole {
    let made = modeler.holes_of(body).iter();
    let made = made.filter(|hole| matches!(hole.figure, Some(Figure::Outline(_))));
    let made = made.min_by_key(|hole| !hole.is_first).expect("an outline");
    let spot = beside(body, made, 0);
    at(modeler, spot)
}

/// Where the corners of an outline are, at both ends of it.
fn places(hole: &Hole) -> Vec<DVec3> {
    let Some(Figure::Outline(outline)) = &hole.figure else {
        panic!("not an outline")
    };
    let own = OwnBox::of(&hole.mesh, &hole.contact);
    let middle = own.reach[0].midpoint(own.reach[1]).truncate();
    let corners = outline.corners.iter();
    let corners = corners.flat_map(|corner| {
        let at = middle + *corner;
        own.reach.map(|end| own.frame.to_world(at.extend(end.z)))
    });
    corners.collect()
}

/// Has the outline be another one, with all corners that are the same where they are.
fn retraced(hole: &Hole, outline: &Traced, has_other_sides: bool) -> KernelCommand {
    let own = OwnBox::of(&hole.mesh, &hole.contact);
    let [min, max] = outline.bounds();
    let off = min.midpoint(max);
    let by = own.frame.to_world(off.extend(0.0)) - own.frame.to_world(DVec3::ZERO);
    let traced = Retraced {
        outline: outline.moved_by(-off),
        has_other_sides,
    };
    let reshape = Reshape {
        by: hole.turn.transpose() * by,
        traced: Some(traced),
        ..Reshape::default()
    };
    asked_of(hole, HoleEdit::Reshape(reshape))
}

fn turned(axis: Axis, degrees: f64) -> KernelCommand {
    KernelCommand::RotateBody {
        body: RAIL,
        rotation: Rotation::new(axis, degrees, None).expect("a turn"),
    }
}

fn flipped(axis: Axis) -> KernelCommand {
    KernelCommand::MirrorBody {
        body: RAIL,
        copy: None,
        mirror: Mirror { axis, by: 0.0 },
    }
}

/// How much more or less of the board there is with an outline.
fn adds(outline: &Traced, pull: Pull) -> f64 {
    let by = match pull {
        Pull::By(by) => by,
        Pull::Through => -SIZE.z,
    };
    outline.area().abs() * by
}

const PULLS: [Pull; 3] = [Pull::By(-7.5), Pull::Through, Pull::By(5.0)];

#[test]
fn only_the_corner_that_is_moved_goes_anywhere() {
    let laters = [
        vec![],
        vec![turned(Axis::Z, 90.0), turned(Axis::X, 30.0)],
        vec![flipped(Axis::Y)],
        vec![
            turned(Axis::Z, 30.0),
            flipped(Axis::X),
            turned(Axis::Y, 45.0),
        ],
    ];
    for (kind, pull) in PULLS.into_iter().enumerate() {
        // Each of them with half of what can be done to the board.
        for (index, later) in laters.iter().enumerate().skip(kind % 2).step_by(2) {
            let what = format!("{pull:?} {later:?}");
            let mut outline = hook();
            let is_reversed = (index / 2 + kind) % 2 == 1;
            if is_reversed {
                outline.corners.reverse();
            }
            let mut modeler = rail(0.0);
            do_all(
                &mut modeler,
                [on_board([60.3, 41.7], outline.clone(), pull)],
            );
            do_all(&mut modeler, later.clone());
            assert_volume(&modeler, VOLUME + adds(&outline, pull));
            // Further out than any other, so that the middle of all of it is somewhere else, twice.
            for by in [DVec2::new(5.0, -3.5), DVec2::new(1.25, -7.0)] {
                let hole = found(&mut modeler, RAIL);
                let Some(Figure::Outline(before)) = &hole.figure else {
                    panic!("{what}")
                };
                let corner = if is_reversed { 4 } else { 1 };
                let moved = before.with_corner(corner, before.corner(corner) + by);
                do_all(&mut modeler, [retraced(&hole, &moved, false)]);
                assert_volume(&modeler, VOLUME + adds(&moved, pull));
                let now = found(&mut modeler, RAIL);
                assert!(now.is_traced());
                let pairs = places(&hole).into_iter().zip(places(&now));
                for (number, (was, is)) in pairs.enumerate() {
                    let is_same = was.abs_diff_eq(is, 1e-3);
                    assert_eq!(is_same, number / 2 != corner, "{what}: {number} {was} {is}");
                }
                let drawn = now.mesh.vertices.iter();
                let drawn: Vec<_> = drawn.map(|vertex| vertex.position.as_dvec3()).collect();
                let is_there = |at: DVec3| drawn.iter().any(|own| own.abs_diff_eq(at, 1e-3));
                assert!(places(&now).into_iter().all(is_there), "{what}");
            }
            modeler.execute(KernelCommand::Undo);
            modeler.execute(KernelCommand::Undo);
            assert_volume(&modeler, VOLUME + adds(&outline, pull));
        }
    }
}

#[test]
fn a_depth_and_corners_can_change_in_one_step_and_one_after_the_other() {
    for (pull, end) in [(-7.5, End::Min), (5.0, End::Max)] {
        let mut modeler = rail(0.0);
        do_all(
            &mut modeler,
            [on_board([60.0, 40.0], hook(), Pull::By(pull))],
        );
        let deeper = |length| vec![(Size::Along(Axis::Z, end), length)];
        let split = hook().split(5).with_corner(0, DVec2::new(-14.0, -10.0));
        let hole = found(&mut modeler, RAIL);
        let mut both = retraced(&hole, &split, true);
        if let KernelCommand::ChangePart { edit, .. } = &mut both
            && let KernelCommand::ChangeHole(change) = &mut **edit
            && let HoleEdit::Reshape(reshape) = &mut change.edit
        {
            reshape.sizes = deeper(9.0);
        }
        do_all(&mut modeler, [both]);
        let sign = pull.signum();
        assert_volume(&modeler, VOLUME + split.area() * 9.0 * sign);
        let only = HoleEdit::Reshape(Reshape {
            sizes: deeper(4.0),
            ..Reshape::default()
        });
        let hole = found(&mut modeler, RAIL);
        do_all(&mut modeler, [asked_of(&hole, only)]);
        assert_volume(&modeler, VOLUME + split.area() * 4.0 * sign);
        let hole = found(&mut modeler, RAIL);
        assert!(hole.figure == Some(Figure::Outline(split)));
        do_all(&mut modeler, [retraced(&hole, &hook(), true)]);
        assert_volume(&modeler, VOLUME + hook().area() * 4.0 * sign);
    }
}

/// Somewhere that single precision has nothing exactly.
const MIN: DVec3 = DVec3::new(1013.37, -707.21, 333.3);

#[test]
fn a_notch_flush_with_the_edges_still_leaves_no_skin_with_other_corners() {
    for pull in [Pull::Through, Pull::By(-7.5)] {
        let deep = if pull == Pull::Through { SIZE.z } else { 7.5 };
        let mut modeler = Modeler::default();
        do_all(&mut modeler, [board(RAIL, MIN)]);
        let step = [
            [-30.0, -20.0],
            [30.0, -20.0],
            [30.0, 0.0],
            [-10.0, 0.0],
            [-10.0, 20.0],
            [-30.0, 20.0],
        ];
        // As single precision has the board.
        let near = |at: f64| f64::from(at as f32);
        let middle = [near(MIN.x) + 30.0, near(MIN.y) + 20.0, near(MIN.z + SIZE.z)];
        let step = Traced::new(step.map(DVec2::from));
        let drawing = Drawing {
            pull,
            ..on_top(middle, Figure::Outline(step.clone()), 1.0)
        };
        do_all(&mut modeler, [draw(TOOL, drawing, WHOLE, false)]);
        let mut outline = step;
        for (corner, to) in [(3, [5.0, 5.0]), (1, [41.3, -20.0]), (5, [-30.0, 33.7])] {
            let hole = found_notch(&mut modeler);
            let Some(Figure::Outline(now)) = &hole.figure else {
                panic!("not an outline")
            };
            let off = now.corner(0) - outline.corner(0);
            outline = outline.with_corner(corner, DVec2::from(to));
            do_all(
                &mut modeler,
                [retraced(&hole, &outline.moved_by(off), false)],
            );
            let left = VOLUME - outline.area() * deep;
            let volume = modeler.body(RAIL).expect("there").shape.solid.volume();
            assert!((volume - left).abs() < 0.05, "{corner}: {volume} {left}");
            let faces = modeler.body(RAIL).expect("there").shape.solid.iter_face();
            // Two of its sides are along the edges, and four are new.
            assert_eq!(faces.count(), if deep == SIZE.z { 10 } else { 11 });
        }
    }
}

/// The one in the corner of the board, by the side of it that is well inside.
fn found_notch(modeler: &mut Modeler) -> Hole {
    let spot = beside(RAIL, &modeler.holes_of(RAIL)[0], 2);
    at(modeler, spot)
}

#[test]
fn a_slot_or_a_polygon_of_another_size_leaves_no_skin_over_it() {
    let nut = Polygon {
        sides: 6,
        across: 12.0,
        has_point_down: false,
    };
    // Four sides and the bottom, or six and that.
    for (figure, new) in [(Figure::Slot([30.0, 12.0]), 5), (Figure::Polygon(nut), 7)] {
        let mut modeler = Modeler::default();
        do_all(&mut modeler, [board(RAIL, MIN)]);
        // On its end, for what cuts it to be turned.
        let middle = MIN + DVec3::new(SIZE.x, 40.0, 9.0);
        let pocket = Drawing {
            ways: [DVec3::Y, DVec3::Z, DVec3::X],
            ..on_top(middle.to_array(), figure, -7.5)
        };
        do_all(&mut modeler, [draw(TOOL, pocket, WHOLE, false)]);
        let spot = HoleSpot {
            body: RAIL,
            at: middle - DVec3::X * 7.5,
            look: DVec3::X,
        };
        let hole = at(&mut modeler, spot);
        let deeper = Reshape {
            sizes: vec![(Size::Along(Axis::Z, End::Min), 9.0)],
            ..Reshape::default()
        };
        do_all(&mut modeler, [asked_of(&hole, HoleEdit::Reshape(deeper))]);
        let faces = modeler.body(RAIL).expect("there").shape.solid.iter_face();
        assert_eq!(faces.count(), 6 + new);
    }
}

/// Rounds the edge that has a point in the middle of it.
fn round(modeler: &Modeler, body: BodyId, at: DVec3) -> KernelCommand {
    let borders = &modeler.body(body).expect("there").mesh.borders;
    let middle = |points: &[DVec3]| Some(points.first()?.midpoint(*points.last()?));
    let edge = borders
        .iter()
        .find(|border| middle(&border.points).is_some_and(|middle| middle.distance(at) < 1e-3));
    let edge = blends::ref_to(borders, edge.expect("an edge").edge).expect("sharp");
    KernelCommand::BlendEdges {
        body,
        blending: Blending {
            edges: vec![edge],
            blend: Blend::Round,
            size: 1.0,
        },
    }
}

/// Whether the edge that has a point in the middle of it is still sharp.
fn is_sharp(modeler: &Modeler, body: BodyId, at: DVec3) -> bool {
    let body = modeler.body(body).expect("there");
    body.shape.distance_to(at) < 1e-3
}

#[test]
fn an_edge_rounded_since_stays_round_or_is_in_the_way_of_another_corner() {
    const AT: [f64; 2] = [60.0, 40.0];
    let on = |x: f64, y: f64| DVec3::new(AT[0] + x, AT[1] + y, SIZE.z);
    let rim = on(-14.0, -5.0);
    let outer = DVec3::new(60.0, 0.0, 18.0);
    let other_corner = hook().with_corner(2, DVec2::new(17.0, 9.0));
    let one_more = hook().split(1).with_corner(2, DVec2::new(19.0, 0.0));
    let one_less = hook().without(3);
    // One more here and one less there, which leaves as many.
    let swapped = one_more.without(4);
    for pull in PULLS {
        let fresh = |edges: &[DVec3]| {
            let mut modeler = rail(0.0);
            do_all(&mut modeler, [on_board(AT, hook(), pull)]);
            for edge in edges {
                let edge = round(&modeler, RAIL, *edge);
                do_all(&mut modeler, [edge]);
                assert!(
                    edges
                        .iter()
                        .take(1)
                        .all(|edge| !is_sharp(&modeler, RAIL, *edge))
                );
            }
            modeler
        };
        if pull != PULLS[2] {
            let mut modeler = fresh(&[rim]);
            let hole = found(&mut modeler, RAIL);
            do_all(&mut modeler, [retraced(&hole, &other_corner, false)]);
            assert!(!is_sharp(&modeler, RAIL, rim), "{pull:?}");
            assert!(is_sharp(&modeler, RAIL, on(0.0, -12.0)), "{pull:?}");
            for outline in [&one_more, &one_less, &swapped] {
                let before = modeler.past();
                let hole = found(&mut modeler, RAIL);
                let edit = retraced(&hole, outline, true);
                assert_eq!(refusal(&mut modeler, edit), IN_THE_WAY);
                assert_eq!(modeler.past(), before);
                assert!(!is_sharp(&modeler, RAIL, rim));
            }
            if pull == PULLS[1] {
                // Nor with as many of which one is no longer beside any of the board.
                let over = |x| DVec2::new(x, -AT[1] - 5.0);
                let open = hook()
                    .with_corner(0, over(-30.0))
                    .with_corner(1, over(30.0));
                let hole = found(&mut modeler, RAIL);
                let edit = retraced(&hole, &open, false);
                assert_eq!(refusal(&mut modeler, edit), IN_THE_WAY);
                // Going over there without any other corners comes to the same.
                let over = Reshape {
                    by: DVec3::Y * -36.0,
                    ..Reshape::default()
                };
                let edit = asked_of(&hole, HoleEdit::Reshape(over));
                assert_eq!(refusal(&mut modeler, edit), IN_THE_WAY);
            }
            if pull == PULLS[0] {
                // Going right through as well only leaves out the bottom.
                let mut modeler = fresh(&[rim]);
                let hole = found(&mut modeler, RAIL);
                let deeper = Reshape {
                    sizes: vec![(Size::Along(Axis::Z, End::Min), SIZE.z + 1.0)],
                    traced: Some(Retraced {
                        outline: other_corner.clone(),
                        has_other_sides: false,
                    }),
                    ..Reshape::default()
                };
                do_all(&mut modeler, [asked_of(&hole, HoleEdit::Reshape(deeper))]);
                assert!(!is_sharp(&modeler, RAIL, rim));
            }
            // Without that nothing is in the way any more.
            let sharpen = sharpened(&modeler);
            do_all(&mut modeler, [sharpen]);
            let hole = found(&mut modeler, RAIL);
            do_all(&mut modeler, [retraced(&hole, &one_more, true)]);
            assert_volume(&modeler, VOLUME + adds(&one_more, pull));
        }
        // The edges that the board had before stay the same ones.
        let mut modeler = fresh(&[outer]);
        for outline in [&one_more, &one_less, &swapped] {
            let hole = found(&mut modeler, RAIL);
            do_all(&mut modeler, [retraced(&hole, outline, true)]);
            assert!(!is_sharp(&modeler, RAIL, outer), "{pull:?}");
        }
    }
}

/// Takes the first edge that was rounded back.
fn sharpened(modeler: &Modeler) -> KernelCommand {
    let blends = &modeler.body(RAIL).expect("there").mesh.blends;
    KernelCommand::SharpenEdges {
        body: RAIL,
        which: blends::blend_ref(blends, 0),
    }
}

#[test]
fn another_hole_that_was_rounded_since_is_in_the_way_of_more_sides() {
    let six = Polygon {
        sides: 6,
        across: 20.0,
        has_point_down: false,
    };
    let figures = [Figure::Outline(hook()), Figure::Polygon(six)];
    for figure in figures {
        // Everything on one that is merged into another is numbered anew.
        for body in [RAIL, LEG] {
            let mut modeler = rail(0.0);
            let first = on_top([30.0, 40.0, 18.0], figure.clone(), -7.5);
            let second = on_top([90.0, 40.0, 18.0], Figure::Rectangle([20.0, 10.0]), -7.5);
            do_all(&mut modeler, [draw(TOOL, first, WHOLE, false)]);
            if body == LEG {
                let merge = KernelCommand::BooleanOp {
                    body,
                    tools: vec![RAIL],
                    operation: Boolean::Union,
                };
                do_all(&mut modeler, [board(LEG, -DVec3::X * SIZE.x), merge]);
            }
            let on = CutSite { body, board: None };
            do_all(&mut modeler, [draw(NEXT, second, on, false)]);
            let rim = DVec3::new(90.0, 35.0, 18.0);
            let edge = round(&modeler, body, rim);
            do_all(&mut modeler, [edge]);
            let spot = HoleSpot {
                body,
                at: DVec3::new(30.0, 40.0, 10.5),
                look: DVec3::Z,
            };
            let hole = at(&mut modeler, spot);
            let edit = if hole.is_traced() {
                retraced(&hole, &hook().without(3), true)
            } else {
                let reshape = Reshape {
                    polygon: Some(Polygon { sides: 5, ..six }),
                    ..Reshape::default()
                };
                asked_of(&hole, HoleEdit::Reshape(reshape))
            };
            assert_eq!(refusal(&mut modeler, edit), IN_THE_WAY);
            assert!(!is_sharp(&modeler, body, rim));
        }
    }
}

#[test]
fn all_of_a_row_get_the_same_corners() {
    for pull in PULLS {
        let mut modeler = rail(0.0);
        do_all(&mut modeler, [on_board([20.0, 40.0], hook(), pull)]);
        let hole = found(&mut modeler, RAIL);
        let row = HoleEdit::Repeat(HoleRow {
            more: 2,
            by: DVec3::X * 35.0,
            only: None,
        });
        do_all(&mut modeler, [asked_of(&hole, row)]);
        let other = hook().with_corner(2, DVec2::new(15.0, 9.0));
        let hole = found(&mut modeler, RAIL);
        assert_eq!(hole.row.len(), 2);
        do_all(&mut modeler, [retraced(&hole, &other, false)]);
        assert_volume(&modeler, VOLUME + 3.0 * adds(&other, pull));
    }
}

#[test]
fn a_hole_with_corners_comes_with_what_it_is_in_as_if_it_were_not_there() {
    let laters = [
        vec![],
        vec![turned(Axis::X, 30.0), flipped(Axis::Z)],
        vec![flipped(Axis::X), turned(Axis::Z, 45.0)],
    ];
    for pull in [Pull::Through, Pull::By(-7.5)] {
        // Well inside, and over an edge.
        for x in [60.0, 110.0] {
            for later in &laters {
                let mut modeler = joined();
                do_all(&mut modeler, [on_board([x, 40.0], hook(), pull)]);
                let hole = found(&mut modeler, RAIL);
                let row = HoleEdit::Repeat(HoleRow {
                    more: 1,
                    by: DVec3::X * -40.0,
                    only: None,
                });
                do_all(&mut modeler, [asked_of(&hole, row)]);
                do_all(&mut modeler, later.clone());
                let before = modeler.past();
                let hole = found(&mut modeler, RAIL);
                assert_eq!(modeler.past(), before);
                let opens = hole.opens.as_ref().expect("a side");
                let own = OwnBox::of(&hole.mesh, &hole.contact);
                let ways = [Axis::X, Axis::Y].map(|axis| own.frame.direction(axis));
                let side = Side::along(&opens.mesh, &opens.contact, opens.side, Some(ways));
                let side = side.expect("flat");
                assert!(side.out().abs_diff_eq(own.frame.direction(Axis::Z), 1e-6));
                let middle = own.reach[0].midpoint(own.reach[1]).with_z(own.reach[1].z);
                let middle = own.frame.to_world(middle);
                assert!(side.place(side.lay(middle), 0.0).distance(middle) < 1e-3);
                // It is whole again, and only one of the two boards.
                assert!(side.has(side.lay(middle)));
                let mut size = (side.reach[1] - side.reach[0]).to_array();
                size.sort_by(f64::total_cmp);
                let size = size.map(|length| (length * 1e2).round() / 1e2);
                let is_whole = hole.board.is_none();
                let long = if is_whole { 2.0 * SIZE.x } else { SIZE.x };
                assert_eq!(size, [SIZE.y, long], "{x} {later:?}");
            }
        }
    }
}
