//! What a shape that was drawn on a side of a body cuts with, or adds to it.

use glam::{DMat3, DVec3, Vec3};

use super::shape::{Outcome, Shape, check_point};
use crate::viewport::drawing::{Drawing, Figure, Pull};

/// How far off a plane can be that single precision has rounded, in millimetres, and how far a
/// direction, of unit length.
const ROUNDED: (f64, f64) = (0.01, 1e-5);
/// How far something that goes right through comes out at the other side, in millimetres.
const BEYOND: f64 = 1.0;

const FLAT: &str = "The shape has to go into the object or stand out of it.";
const NOT_SQUARE: &str = "The shape does not lie on a side of the object.";

/// Makes what has the room of a drawing, given what that is about, the first of which it is drawn on.
pub fn tool(drawing: &Drawing, from: &[&Shape]) -> Outcome<Shape> {
    let (turn, middle) = seat(drawing, from.first().copied())?;
    let out = match drawing.pull {
        Pull::By(0.0) => return Err(FLAT.into()),
        Pull::By(by) => by,
        Pull::Through => -(depth_of(from, middle, -turn.z_axis) + BEYOND),
    };
    let foot = DVec3::Z * out.min(0.0);
    let height = out.abs();
    // It goes by the looks of what it is cut out of.
    let color = Vec3::ONE;
    let around = |[x, y]: [f64; 2]| {
        let half = DVec3::new(x, y, 0.0) / 2.0;
        [foot - half, foot + half + DVec3::Z * height]
    };
    let own = match &drawing.figure {
        Figure::Rectangle(size) => {
            let [min, max] = around(*size);
            Shape::cuboid(min, max - min, color)?
        }
        Figure::Circle { radius } => Shape::cylinder(foot, DVec3::Z * height, *radius, color)?,
        Figure::Slot(size) => Shape::slot(around(*size), color)?,
        Figure::Polygon(polygon) => Shape::polygon(*polygon, foot, height, color)?,
        Figure::Outline(outline) => Shape::traced(outline, foot, height, color)?,
    };
    Ok(own.carried(turn, middle))
}

/// How to turn a drawing and where to put its middle, for it to lie exactly on the side that it was
/// drawn on. Any lower down would leave a skin over a hole, and any higher up a gap. What stands out
/// goes along with that side if it is further in or out by now.
fn seat(drawing: &Drawing, on: Option<&Shape>) -> Outcome<(DMat3, DVec3)> {
    let Drawing { ways, middle, .. } = *drawing;
    check_point(middle)?;
    let [x, y, out] = ways;
    let turn = DMat3::from_cols(x, y, out);
    let is_square = (turn.transpose() * turn).abs_diff_eq(DMat3::IDENTITY, ROUNDED.1);
    if !is_square || turn.determinant() < 0.0 {
        return Err(NOT_SQUARE.into());
    }
    let faces = on.into_iter().flat_map(|shape| shape.solid.iter_face());
    let faces = faces.filter_map(|face| {
        let (at, normal) = face.project(middle);
        let off = (at - middle).dot(out);
        let beside = (at - middle - out * off).length();
        let is_it = if matches!(drawing.pull, Pull::By(by) if by > 0.0) {
            off.abs() <= ROUNDED.0 || beside < drawing.figure.reach()
        } else {
            off.abs() <= ROUNDED.0
        };
        let is_it = is_it && normal.abs_diff_eq(out, ROUNDED.1);
        is_it.then_some((off, normal, at))
    });
    // One that it lies on already comes before any other.
    let nearest = faces.min_by(|(a, _, one), (b, _, other)| {
        let is_off = |off: f64| off.abs() > ROUNDED.0;
        let distance = |at: &DVec3| at.distance_squared(middle);
        let nearer = distance(one).total_cmp(&distance(other));
        is_off(*a).cmp(&is_off(*b)).then(nearer)
    });
    let Some((_, out, at)) = nearest else {
        return Ok((turn, middle));
    };
    let x = x.reject_from_normalized(out).normalize();
    let turn = DMat3::from_cols(x, out.cross(x), out);
    Ok((turn, middle + out * (at - middle).dot(out)))
}

/// How far these reach from a point, going one way.
fn depth_of(shapes: &[&Shape], from: DVec3, along: DVec3) -> f64 {
    let corners = shapes.iter().flat_map(|shape| {
        let [min, max] = shape.solid.bounding_box();
        (0..8).map(move |corner| {
            let end = |way: usize| if corner >> way & 1 == 0 { min } else { max };
            DVec3::new(end(0).x, end(1).y, end(2).z)
        })
    });
    corners.fold(0.0, |depth, corner| depth.max((corner - from).dot(along)))
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use glam::DVec2;

    use super::super::modeler::Modeler;
    use super::super::protocol::{
        Boards, BodyId, Boolean, CutOut, CutSite, Hole, HoleEdit, HoleRow, HoleSpot, KernelCommand,
        KernelResult, Reshape,
    };
    use super::*;
    use crate::digging::{self, Digging, Number, Outline};
    use crate::setup::Setup;
    use crate::viewport::axes::Axis;
    use crate::viewport::frame::OwnBox;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::picking::Ray;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::rotation::Rotation;
    use crate::viewport::traced::Traced;

    const FIRST: BodyId = BodyId(0);
    const SECOND: BodyId = BodyId(1);
    const TOOL: BodyId = BodyId(7);
    const MIN: DVec3 = DVec3::new(13.37, -7.21, 3.3);
    const BOARD: DVec3 = DVec3::new(120.0, 80.0, 18.0);

    fn board(body: BodyId, min: DVec3) -> KernelCommand {
        KernelCommand::CreateBox {
            body,
            min,
            size: BOARD,
            color: Vec3::splat(0.4),
        }
    }

    fn do_all(modeler: &mut Modeler, edits: impl IntoIterator<Item = KernelCommand>) {
        for edit in edits {
            let done = modeler.execute(edit);
            let is_done = matches!(
                done,
                KernelResult::MeshUpdate { .. } | KernelResult::Rebuilt { .. }
            );
            assert!(is_done, "{done:?}");
        }
    }

    /// Two boards end to end, the first of which may have been turned.
    fn boards(degrees: f64) -> Modeler {
        let mut modeler = Modeler::default();
        let turn = Rotation::new(Axis::Y, degrees, None);
        let turn = turn.map(|rotation| KernelCommand::RotateBody {
            body: FIRST,
            rotation,
        });
        let beside = MIN + DVec3::X * BOARD.x;
        let boards = [board(FIRST, MIN), board(SECOND, beside)];
        do_all(&mut modeler, boards.into_iter().chain(turn));
        modeler
    }

    /// On the top of the first board, this far from its middle, as that lies now.
    fn on_top(modeler: &Modeler, off: DVec3, figure: Figure, pull: Pull) -> Drawing {
        let own = modeler.body(FIRST).expect("there").shape.own_box();
        Drawing {
            ways: own.frame.directions(),
            middle: own.middle() + own.frame.to_world(off.with_z(BOARD.z / 2.0))
                - own.frame.to_world(DVec3::ZERO),
            figure,
            pull,
        }
    }

    fn cut(drawing: Drawing, site: CutSite) -> KernelCommand {
        KernelCommand::CutWith(CutOut {
            cutter: TOOL,
            from: vec![site],
            clearance: None,
            drawn: Some(drawing.into()),
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        })
    }

    const WHOLE: CutSite = CutSite {
        body: FIRST,
        board: None,
    };

    fn volume(modeler: &Modeler) -> f64 {
        let body = modeler.body(FIRST).expect("there");
        body.shape.solid.volume()
    }

    fn assert_taken(modeler: &Modeler, from: f64, taken: f64) {
        let left = from - volume(modeler);
        assert!((left - taken).abs() < 1e-3, "{left} is not {taken}");
    }

    /// Whether there is none of the board at a place in the frame of a drawing.
    fn is_open(modeler: &Modeler, drawing: &Drawing, own: DVec3) -> bool {
        let [x, y, out] = drawing.ways;
        let at = drawing.middle + x * own.x + y * own.y + out * own.z;
        let body = modeler.body(FIRST).expect("there");
        !body.shape.solid.contains(at)
    }

    fn hole_at(modeler: &mut Modeler, at: DVec3, look: DVec3) -> Option<Hole> {
        let spot = HoleSpot {
            body: FIRST,
            at,
            look,
        };
        match modeler.execute(KernelCommand::FindHole(spot)) {
            KernelResult::HoleFound(_, found) => found.expect("known").map(|hole| *hole),
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_pocket_drawn_on_a_turned_board_is_a_hole_like_any_other() {
        let whole = BOARD.element_product();
        for degrees in [0.0, 30.0] {
            let mut modeler = boards(degrees);
            let figure = Figure::Rectangle([40.0, 20.0]);
            let off = DVec3::new(-15.3, 4.1, 0.0);
            let drawing = on_top(&modeler, off, figure, Pull::By(-7.5));
            // As single precision may have it, which must not leave a skin over the hole.
            let low = Drawing {
                middle: drawing.middle - drawing.ways[2] * 4e-6,
                ..drawing.clone()
            };
            let edit = cut(low, WHOLE);
            let tried = modeler.execute(KernelCommand::Try(edit.clone().into()));
            assert!(matches!(tried, KernelResult::Tried(Ok(_))), "{tried:?}");
            assert_taken(&modeler, whole, 0.0);
            do_all(&mut modeler, [edit]);
            assert_taken(&modeler, whole, 40.0 * 20.0 * 7.5);
            for (depth, expected) in [(-1e-6, true), (-7.4, true), (-7.6, false)] {
                assert_eq!(is_open(&modeler, &drawing, DVec3::Z * depth), expected);
            }
            assert!(modeler.body(TOOL).is_none());

            // On the bottom of it.
            let [x, y, out] = drawing.ways;
            let bottom = drawing.middle - out * 7.5;
            let hole = hole_at(&mut modeler, bottom, out).expect("a hole");
            let body = modeler.body(FIRST).expect("there");
            let mut digging = Digging::start(hole.clone(), &body.mesh, &body.contact);
            let lengths = digging.numbers().into_iter().map(|number| {
                let length = digging.length(number);
                (length * 1e3).round() / 1e3
            });
            // From the nearest edges, then across and down.
            let expected = [24.7, 25.9, 40.0, 20.0, 7.5];
            assert_eq!(lengths.collect::<Vec<_>>(), expected, "{degrees}");

            digging.set(Number::Depth(Axis::Z), 10.0);
            let deeper = digging.command().expect("a change");
            let row = HoleEdit::Repeat(HoleRow {
                more: 1,
                by: x * 45.0,
                only: None,
            });
            let gone = HoleEdit::Remove(hole.sites.clone());
            let moved = HoleEdit::Reshape(Reshape {
                by: y * 5.0,
                ..Reshape::default()
            });
            let changes = [
                (deeper, 40.0 * 20.0 * 10.0),
                (digging::asked_of(&hole, moved), 40.0 * 20.0 * 10.0),
                (digging::asked_of(&hole, row), 2.0 * 40.0 * 20.0 * 10.0),
                (digging::asked_of(&hole, gone), 0.0),
            ];
            let count = changes.len();
            for (change, taken) in changes {
                do_all(&mut modeler, [change]);
                assert_taken(&modeler, whole, taken);
            }
            do_all(&mut modeler, [KernelCommand::Undo]);
            assert_taken(&modeler, whole, 2.0 * 40.0 * 20.0 * 10.0);

            let folder = tempfile::tempdir().expect("a folder");
            let path = folder.path().join("Drawn.icad");
            let setup = Setup::default();
            modeler.execute(KernelCommand::SaveProject {
                path: path.clone(),
                setup,
            });
            let past = modeler.past();
            let mut modeler = Modeler::default();
            let opened = modeler.execute(KernelCommand::OpenProject { path });
            let next = match opened {
                KernelResult::ProjectOpened { next, .. } => next,
                other => panic!("{other:?}"),
            };
            assert!(next > TOOL, "the number is not to be used again");
            assert_eq!(modeler.past(), past);
            assert_taken(&modeler, whole, 2.0 * 40.0 * 20.0 * 10.0);
            // The last of those is undone already.
            for _ in 0..count {
                do_all(&mut modeler, [KernelCommand::Undo]);
            }
            assert_taken(&modeler, whole, 0.0);
        }
    }

    #[test]
    fn a_slot_cut_in_can_be_changed_repeated_and_removed_however_long_it_is() {
        let whole = BOARD.element_product();
        let area = |[one, other]: [f64; 2]| {
            let wide = one.min(other);
            (one - other).abs() * wide + PI * wide * wide / 4.0
        };
        for degrees in [0.0, 30.0] {
            let mut modeler = boards(degrees);
            let off = DVec3::new(-15.3, 4.1, 0.0);
            let figure = Figure::Slot([40.0, 12.0]);
            let drawing = on_top(&modeler, off, figure, Pull::By(-7.5));
            do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
            assert_taken(&modeler, whole, area([40.0, 12.0]) * 7.5);
            let look = |modeler: &mut Modeler| {
                let own = modeler.holes_of(FIRST)[0].removed.cutter().own_box();
                let deep = own.reach[0].midpoint(own.reach[1]).with_z(own.reach[0].z);
                let bottom = own.frame.to_world(deep);
                let hole = hole_at(modeler, bottom, drawing.ways[2]).expect("a hole");
                assert!(hole.is_slot());
                let body = modeler.body(FIRST).expect("there");
                Digging::start(hole, &body.mesh, &body.contact)
            };
            // Shorter till it is a circle, then the other way across, and longer again.
            for [x, y] in [[12.0, 12.0], [12.0, 30.0], [14.0, 14.0], [50.0, 14.0]] {
                let mut digging = look(&mut modeler);
                let numbers = [Axis::X, Axis::Y].map(Number::Size);
                assert_eq!(digging.numbers()[2..4], numbers, "{degrees}");
                assert_eq!(digging.numbers().len(), 5, "never how wide a circle is");
                let near = digging.length(Number::Distance(Axis::X));
                digging.set(numbers[0], x);
                digging.set(numbers[1], y);
                do_all(&mut modeler, [digging.command().expect("a change")]);
                assert_taken(&modeler, whole, area([x, y]) * 7.5);
                let after = look(&mut modeler);
                assert!((after.length(Number::Distance(Axis::X)) - near).abs() < 1e-3);
            }
            let hole = look(&mut modeler).hole().clone();
            let row = HoleEdit::Repeat(HoleRow {
                more: 1,
                by: drawing.ways[1] * -20.0,
                only: None,
            });
            let gone = HoleEdit::Remove(hole.sites.clone());
            for (edit, count) in [(row, 2.0), (gone, 0.0)] {
                do_all(&mut modeler, [digging::asked_of(&hole, edit)]);
                assert_taken(&modeler, whole, count * area([50.0, 14.0]) * 7.5);
            }
        }
    }

    #[test]
    fn a_polygon_that_was_cut_is_changed_just_as_shown_however_its_board_lies() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: FIRST,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: FIRST,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![],
            vec![turn(Axis::Z, 90.0)],
            vec![flip(Axis::Y)],
            vec![turn(Axis::Z, 90.0), flip(Axis::X), turn(Axis::X, 90.0)],
            vec![turn(Axis::X, 30.0), flip(Axis::Z), turn(Axis::Z, 45.0)],
        ];
        let triangle = Polygon {
            sides: 3,
            across: 30.0,
            has_point_down: false,
        };
        for (index, later) in laters.into_iter().enumerate() {
            let mut modeler = boards(0.0);
            let off = DVec3::new(-15.3, -4.1, 0.0);
            let mut drawing = on_top(&modeler, off, Figure::Polygon(triangle), Pull::By(-7.5));
            // As on a board that had been turned half round before.
            if index % 2 == 0 {
                let [x, y, out] = drawing.ways;
                drawing.ways = [-x, -y, out];
            }
            do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
            do_all(&mut modeler, later.clone());
            let (digging, own) = started(&mut modeler);
            let numbers = digging.numbers();
            let is = |digging: &Digging, number| (digging.length(number) * 1e4).round() / 1e4;
            let lengths = numbers.iter().map(|number| is(&digging, *number));
            let mut lengths = lengths.collect::<Vec<_>>();
            lengths[..2].sort_by(f64::total_cmp);
            // To its true middle, which is not half way up.
            assert_eq!(lengths, [35.9, 44.7, 30.0, 34.641, 7.5], "{later:?}");
            assert_eq!(numbers[2..4], [Number::Across, Number::Side]);
            // It is taken hold of by its point as well.
            let point = own.middle_of(triangle) + DVec2::Y * 19.0;
            let level = own.reach[0].z + 7.5;
            let look = own.frame.direction(Axis::Z);
            let above = |x: f64, y: f64| Ray {
                origin: own.frame.to_world(DVec3::new(x, y, level)) + look * 100.0,
                direction: -look,
            };
            assert!(digging.grip_under(above(point.x, point.y)).is_some());
            assert!(digging.grip_under(above(point.x + 3.0, point.y)).is_none());

            for (sides, has_point_down) in [(3, true), (5, false), (6, true), (5, true)] {
                let what = format!("{sides} {has_point_down} {later:?}");
                let (mut digging, _) = started(&mut modeler);
                assert_eq!(digging.command(), None, "{what}");
                let polygon = digging.polygon().expect("still one");
                digging.set_polygon(Polygon {
                    sides,
                    has_point_down,
                    ..polygon
                });
                for number in &numbers[..2] {
                    digging.set(*number, digging.length(*number) + 0.5);
                }
                digging.set(Number::Side, digging.length(Number::Side) - 1.0);
                let shown = digging.outline(digging_eye(&own));
                do_all(&mut modeler, [digging.command().expect("changed")]);
                assert_eq!(shown.opening.len(), sides as usize, "{what}");
                assert_shown(&modeler, &shown, &what);
                let (again, _) = started(&mut modeler);
                for number in &numbers {
                    assert_eq!(is(&again, *number), is(&digging, *number), "{what}");
                }
            }
        }
    }

    /// Changing the polygon that was cut first, and what cut it.
    fn started(modeler: &mut Modeler) -> (Digging, OwnBox) {
        let own = modeler.holes_of(FIRST)[0].removed.cutter().own_box();
        let polygon = own.polygon.expect("still one");
        let bottom = own.middle_of(polygon).extend(own.reach[0].z);
        let out = own.frame.direction(Axis::Z);
        let hole = hole_at(modeler, own.frame.to_world(bottom), out).expect("a hole");
        let body = modeler.body(FIRST).expect("there");
        (Digging::start(hole, &body.mesh, &body.contact), own)
    }

    /// Whether every line that was shown goes from one corner of the board to another.
    fn assert_shown(modeler: &Modeler, shown: &Outline, what: &str) {
        let body = modeler.body(FIRST).expect("there");
        for at in shown.opening.iter().chain(&shown.inside).flatten() {
            let mut corners = body.mesh.vertices.iter();
            let is_there = corners.any(|corner| corner.position.as_dvec3().abs_diff_eq(*at, 1e-3));
            assert!(is_there, "{what}: {at}");
        }
    }

    #[test]
    fn a_polygon_over_the_edge_is_shown_only_as_far_as_there_is_wood() {
        for (sides, has_point_down) in [(3, false), (3, true), (5, false), (6, true)] {
            for reverse in [1.0, -1.0] {
                let what = format!("{sides} {has_point_down} {reverse}");
                let mut modeler = boards(0.0);
                let polygon = Polygon {
                    sides,
                    across: 30.0,
                    has_point_down,
                };
                let figure = Figure::Polygon(polygon);
                let mut drawing = on_top(&modeler, DVec3::ZERO, figure, Pull::By(-7.5));
                let [x, y, out] = drawing.ways;
                drawing.ways = [x * reverse, y * reverse, out];
                do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
                let (mut digging, own) = started(&mut modeler);
                let numbers = digging.numbers();
                // Its middle is still on the board, but not all of the rest.
                digging.set(numbers[1], 6.0);
                let shown = digging.outline(digging_eye(&own));
                do_all(&mut modeler, [digging.command().expect("changed")]);
                assert_shown(&modeler, &shown, &what);

                // It can be changed again, about the same middle.
                let (digging, before) = started(&mut modeler);
                assert_eq!(digging.command(), None, "{what}");
                let middle = |own: &OwnBox| {
                    let polygon = own.polygon.expect("still one");
                    own.frame
                        .to_world(own.middle_of(polygon).extend(own.reach[0].z))
                };
                for next in [
                    Polygon {
                        sides: 4,
                        ..polygon
                    },
                    Polygon {
                        across: 40.0,
                        ..polygon
                    },
                ] {
                    let (mut digging, own) = started(&mut modeler);
                    digging.set_polygon(next);
                    let shown = digging.outline(digging_eye(&own));
                    do_all(&mut modeler, [digging.command().expect("changed")]);
                    assert_shown(&modeler, &shown, &what);
                    let (_, after) = started(&mut modeler);
                    let [is, was] = [&after, &before].map(middle);
                    assert!(is.abs_diff_eq(was, 1e-6), "{what}: {is} {was}");
                }
            }
        }
    }

    /// Far out over the side that a cutter goes in at.
    fn digging_eye(own: &OwnBox) -> DVec3 {
        own.middle() + own.frame.direction(Axis::Z) * 900.0
    }

    /// What is left of a rectangle without one of its corners, about the middle of that.
    fn stepped() -> Traced {
        let corners = [
            [-30.0, -20.0],
            [30.0, -20.0],
            [30.0, 0.0],
            [-10.0, 0.0],
            [-10.0, 20.0],
            [-30.0, 20.0],
        ];
        Traced::new(corners.map(DVec2::from))
    }

    /// Changing the outline that was cut first, taken hold of at a corner that is well inside of it.
    fn started_outline(modeler: &mut Modeler, inside: DVec2) -> (Digging, OwnBox) {
        let own = modeler.holes_of(FIRST)[0].removed.cutter().own_box();
        let middle = own.reach[0].midpoint(own.reach[1]).truncate();
        let bottom = (middle + inside).extend(own.reach[0].z);
        let out = own.frame.direction(Axis::Z);
        let hole = hole_at(modeler, own.frame.to_world(bottom), out).expect("a hole");
        let body = modeler.body(FIRST).expect("there");
        (Digging::start(hole, &body.mesh, &body.contact), own)
    }

    #[test]
    fn an_outline_is_cut_whichever_way_round_it_was_drawn_and_changed_just_as_shown() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: FIRST,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: FIRST,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![],
            vec![turn(Axis::Z, 90.0)],
            vec![flip(Axis::Y)],
            vec![turn(Axis::Z, 90.0), flip(Axis::X), turn(Axis::X, 90.0)],
            vec![turn(Axis::X, 30.0), flip(Axis::Z), turn(Axis::Z, 45.0)],
        ];
        let whole = BOARD.element_product();
        let area = 60.0 * 20.0 + 20.0 * 20.0;
        for (index, later) in laters.into_iter().enumerate() {
            let mut modeler = boards(0.0);
            let mut outline = stepped();
            if index % 2 == 0 {
                outline.corners.reverse();
            }
            // One more that changes nothing.
            let outline = outline.split(1);
            let figure = Figure::Outline(outline);
            let off = DVec3::new(-15.3, -4.1, 0.0);
            let drawing = on_top(&modeler, off, figure, Pull::By(-7.5));
            do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
            assert_taken(&modeler, whole, area * 7.5);
            for (x, y, expected) in [(25.0, -5.0, true), (25.0, 5.0, false), (-15.0, 15.0, true)] {
                assert_eq!(
                    is_open(&modeler, &drawing, DVec3::new(x, y, -7.0)),
                    expected
                );
            }
            do_all(&mut modeler, later.clone());

            // The bottom of it reaches less far in one corner, wherever that has got to.
            let at = DVec2::new(-20.0, -10.0);
            let (mut digging, own) = started_outline(&mut modeler, at);
            let numbers = digging.numbers();
            let is = |digging: &Digging, number| (digging.length(number) * 1e4).round() / 1e4;
            let mut lengths = numbers.iter().map(|number| is(&digging, *number));
            let mut lengths = [(); 3].map(|()| lengths.next().expect("three numbers"));
            lengths[..2].sort_by(f64::total_cmp);
            assert_eq!(lengths, [14.7, 15.9, 7.5], "{later:?}");
            assert_eq!(numbers.len(), 3);
            assert_eq!(digging.command(), None);
            let middle = own.reach[0].midpoint(own.reach[1]);
            let look = own.frame.direction(Axis::Z);
            let above = |x: f64, y: f64| Ray {
                origin: own
                    .frame
                    .to_world(DVec3::new(middle.x + x, middle.y + y, 0.0))
                    + look * 100.0,
                direction: -look,
            };
            assert!(
                digging.grip_under(above(25.0, -10.0)).is_some(),
                "{later:?}"
            );
            assert!(digging.grip_under(above(25.0, 10.0)).is_none(), "{later:?}");

            let is_level = |number: &&Number| matches!(number, Number::Distance(_));
            // First only somewhere else, then deeper, and then over the edge.
            for (to, depth) in [(9.0, 7.5), (9.0, 11.0), (-8.0, 11.0)] {
                digging.set(numbers[0], to);
                digging.set(numbers[2], depth);
                let shown = digging.outline(digging_eye(&own));
                do_all(&mut modeler, [digging.command().expect("changed")]);
                assert_shown(&modeler, &shown, &format!("{to} {depth} {later:?}"));
                let (again, _) = started_outline(&mut modeler, at);
                assert_eq!(numbers.iter().filter(is_level).count(), 2);
                assert_eq!(again.numbers(), numbers, "{to} {later:?}");
                assert_eq!(
                    [is(&again, numbers[0]), is(&again, numbers[2])],
                    [to, depth]
                );
                assert_eq!(again.command(), None);
                digging = again;
            }
            let hole = digging.hole().clone();
            let gone = HoleEdit::Remove(hole.sites.clone());
            do_all(&mut modeler, [digging::asked_of(&hole, gone)]);
            assert_taken(&modeler, whole, 0.0);
        }
    }

    #[test]
    fn a_notch_flush_with_the_edges_leaves_no_skin() {
        let whole = BOARD.element_product();
        for pull in [Pull::Through, Pull::By(-7.5)] {
            let deep = if pull == Pull::Through { 18.0 } else { 7.5 };
            let mut modeler = boards(0.0);
            // In the corner of the board, as single precision has that.
            let near = |at: f64| f64::from(at as f32);
            let figure = Figure::Outline(stepped());
            let mut drawing = on_top(&modeler, DVec3::ZERO, figure, pull);
            drawing.middle = DVec3::new(
                near(MIN.x) + 30.0,
                near(MIN.y) + 20.0,
                near(MIN.z + BOARD.z),
            );
            do_all(&mut modeler, [cut(drawing, WHOLE)]);
            let left = whole - volume(&modeler);
            assert!((left - 1600.0 * deep).abs() < 0.01, "{left}");
            let body = modeler.body(FIRST).expect("there");
            let faces = body.shape.solid.iter_face().count();
            // Two sides of the notch are along the edges, and four are new.
            assert_eq!(faces, if pull == Pull::Through { 10 } else { 11 });
            let (digging, own) = started_outline(&mut modeler, DVec2::new(-20.0, -10.0));
            let numbers = digging.numbers();
            assert_eq!(digging.is_through(), pull == Pull::Through);
            assert_eq!(numbers.len(), if digging.is_through() { 2 } else { 3 });
            let shown = digging.outline(digging_eye(&own));
            assert_eq!(shown.opening.len(), 6);
            let edge = MIN.truncate();
            let is_on_edge = |at: &DVec3| (at.truncate() - edge).min_element().abs() < 1e-4;
            let on_edge = shown
                .opening
                .iter()
                .filter(|ends| ends.iter().all(is_on_edge));
            assert_eq!(on_edge.count(), 2);
            let gone = HoleEdit::Remove(digging.hole().sites.clone());
            do_all(&mut modeler, [digging::asked_of(digging.hole(), gone)]);
            assert_taken(&modeler, whole, 0.0);
        }
    }

    #[test]
    fn what_goes_round_nothing_is_refused_with_the_reason() {
        let mut modeler = boards(0.0);
        let cases = [
            (
                vec![[0.0, 0.0], [20.0, 0.0]],
                "An outline takes at least three corners.",
            ),
            (
                vec![[0.0, 0.0], [20.0, 0.0], [0.0, 10.0], [20.0, 10.0]],
                "Two of its sides cross.",
            ),
            (
                vec![[0.0, 0.0], [20.0, 0.0], [20.0, 0.0001], [0.0, 10.0]],
                "One of its sides is too short.",
            ),
        ];
        for (corners, reason) in cases {
            let corners = corners.into_iter().map(DVec2::from);
            let figure = Figure::Outline(Traced::new(corners.collect::<Vec<_>>()));
            let drawing = on_top(&modeler, DVec3::ZERO, figure, Pull::By(-5.0));
            match modeler.execute(cut(drawing, WHOLE)) {
                KernelResult::KernelError { message, .. } => assert_eq!(message, reason),
                other => panic!("{other:?}"),
            }
        }
    }

    #[test]
    fn a_polygon_cut_in_keeps_its_middle_whatever_becomes_of_it() {
        let whole = BOARD.element_product();
        let polygon = |sides, across, has_point_down| Polygon {
            sides,
            across,
            has_point_down,
        };
        for degrees in [0.0, 30.0] {
            let mut modeler = boards(degrees);
            let off = DVec3::new(-15.3, 4.1, 0.0);
            let first = polygon(3, 30.0, false);
            let drawing = on_top(&modeler, off, Figure::Polygon(first), Pull::By(-7.5));
            do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
            assert_taken(&modeler, whole, first.area() * 7.5);
            // Its foot is 10 mm from its middle, and the point opposite 20 mm.
            let places = [(-9.9, true), (-10.1, false), (19.8, true), (20.1, false)];
            for (y, expected) in places {
                let at = DVec3::new(0.0, y, -1.0);
                assert_eq!(is_open(&modeler, &drawing, at), expected, "{y}");
            }
            let bottom = drawing.middle - drawing.ways[2] * 7.5;
            let look =
                |modeler: &mut Modeler| hole_at(modeler, bottom, drawing.ways[2]).expect("a hole");
            // Pointing down it reaches further that way, and with more sides less far.
            let next = [(3, true), (5, true), (6, false), (12, true)];
            for (sides, has_point_down) in next {
                let next = polygon(sides, 30.0, has_point_down);
                let hole = look(&mut modeler);
                let edit = HoleEdit::Reshape(Reshape {
                    polygon: Some(next),
                    ..Reshape::default()
                });
                do_all(&mut modeler, [digging::asked_of(&hole, edit)]);
                assert_eq!(look(&mut modeler).polygon(), Some(next));
                assert_taken(&modeler, whole, next.area() * 7.5);
                let foot = -next.upright().bounds()[0].y;
                for (y, expected) in [(0.2 - foot, true), (-0.2 - foot, false)] {
                    let at = DVec3::new(0.0, y, -1.0);
                    assert_eq!(is_open(&modeler, &drawing, at), expected, "{next:?}");
                }
            }
            let hole = look(&mut modeler);
            let row = HoleEdit::Repeat(HoleRow {
                more: 1,
                by: drawing.ways[0] * 40.0,
                only: None,
            });
            let area = hole.polygon().expect("still one").area();
            // Then both change together, and go together.
            let next = polygon(5, 20.0, false);
            let both = HoleEdit::Reshape(Reshape {
                polygon: Some(next),
                ..Reshape::default()
            });
            let gone = HoleEdit::Remove(hole.sites.clone());
            for (edit, left) in [(row, 2.0 * area), (both, 2.0 * next.area()), (gone, 0.0)] {
                let hole = look(&mut modeler);
                do_all(&mut modeler, [digging::asked_of(&hole, edit)]);
                assert_taken(&modeler, whole, left * 7.5);
            }
        }
        let mut modeler = boards(0.0);
        for sides in [2, 13] {
            let figure = Figure::Polygon(polygon(sides, 30.0, false));
            let drawing = on_top(&modeler, DVec3::ZERO, figure, Pull::Through);
            let refused = modeler.execute(cut(drawing, WHOLE));
            assert!(matches!(refused, KernelResult::KernelError { .. }));
        }
    }

    #[test]
    fn a_shape_can_go_right_through_or_over_the_edge_but_not_miss() {
        let whole = BOARD.element_product();
        let mut modeler = boards(30.0);
        let circle = Figure::Circle { radius: 10.0 };
        let over = DVec3::X * 60.0;
        for (off, pull, taken) in [
            (DVec3::ZERO, Pull::Through, PI * 100.0 * 18.0),
            (over, Pull::Through, PI * 50.0 * 18.0),
            (over, Pull::By(-6.0), PI * 50.0 * 6.0),
        ] {
            let drawing = on_top(&modeler, off, circle.clone(), pull);
            do_all(&mut modeler, [cut(drawing.clone(), WHOLE)]);
            assert_taken(&modeler, whole, taken);
            do_all(&mut modeler, [KernelCommand::Undo]);
        }
        let refused = |modeler: &mut Modeler, off, pull| {
            let drawing = on_top(modeler, off, circle.clone(), pull);
            match modeler.execute(cut(drawing, WHOLE)) {
                KernelResult::KernelError { body, message, .. } => (body, message),
                other => panic!("{other:?}"),
            }
        };
        let missed = refused(&mut modeler, DVec3::X * 80.0, Pull::Through);
        assert_eq!(missed, (Some(FIRST), MISSED.into()));
        let flat = refused(&mut modeler, DVec3::ZERO, Pull::By(0.0));
        assert_eq!(flat, (Some(FIRST), FLAT.into()));
    }

    const MISSED: &str = "The shape misses the object.";

    #[test]
    fn what_goes_right_through_still_does_once_the_board_is_thicker() {
        let mut modeler = boards(0.0);
        let circle = Figure::Circle { radius: 10.0 };
        let drawing = on_top(&modeler, DVec3::ZERO, circle, Pull::Through);
        // The other way round, so that the side that it is on stays where it is.
        let [x, y, out] = drawing.ways;
        let below = Drawing {
            ways: [y, x, -out],
            middle: drawing.middle - out * BOARD.z,
            ..drawing
        };
        let thicker = |body| KernelCommand::ScaleBody { body, factor: 2.0 };
        do_all(&mut modeler, [thicker(FIRST)]);
        do_all(&mut modeler, [cut(below, WHOLE)]);
        assert_taken(&modeler, 8.0 * BOARD.element_product(), PI * 100.0 * 36.0);
    }

    #[test]
    fn only_the_board_drawn_on_is_cut_unless_others_are_chosen_too() {
        let mut modeler = boards(0.0);
        let join = KernelCommand::BooleanOp {
            body: FIRST,
            tools: vec![SECOND],
            operation: Boolean::Union,
        };
        // Half on one of them, and half on the other.
        let circle = Figure::Circle { radius: 10.0 };
        let drawing = on_top(&modeler, DVec3::X * 60.0, circle, Pull::Through);
        do_all(&mut modeler, [join]);
        let found = modeler.execute(KernelCommand::FindBoards { body: FIRST });
        let KernelResult::BoardsFound(FIRST, Boards { planks, .. }) = found else {
            panic!("{found:?}");
        };
        let named: Vec<_> = planks.iter().map(|plank| plank.named.0).collect();
        assert_eq!(named, [FIRST, SECOND]);
        let whole = 2.0 * BOARD.element_product();
        do_all(&mut modeler, [cut(drawing.clone(), planks[0].site)]);
        assert_taken(&modeler, whole, PI * 50.0 * 18.0);
        do_all(&mut modeler, [KernelCommand::Undo]);
        let KernelCommand::CutWith(mut both) = cut(drawing.clone(), planks[0].site) else {
            unreachable!()
        };
        both.from.push(planks[1].site);
        do_all(&mut modeler, [KernelCommand::CutWith(both)]);
        assert_taken(&modeler, whole, PI * 100.0 * 18.0);
        // A hole that is found belongs to the board that it is in.
        let side = drawing.middle + DVec3::new(-10.0, 0.0, -9.0);
        let hole = hole_at(&mut modeler, side, DVec3::X).expect("a hole");
        assert_eq!(hole.sites, [planks[0].site]);
    }
}
