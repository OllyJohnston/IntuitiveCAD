//! Finding what made a hole, so that this can be changed.

use std::ptr;

use glam::DVec3;

use super::parts::{Assemblies, BoardOf, HoleMade};
use super::protocol::{
    Base, BoardRef, BodyId, CutSite, Feature, Fit, Hole, HoleSpot, Unchangeable,
};
use super::shape::{Outcome, Shape, explain};
use super::steps::{Bodies, Body};
use super::tessellator::{DETAIL, mesh_of};
use crate::viewport::axes::Axis;
use crate::viewport::frame::OwnBox;

/// How far a point of what is drawn can be from the surface that it stands in for, in millimetres.
const STRAY: f64 = 1.5 * DETAIL.deflection_linear;

const A_COPY: &str = "Change the original";
const NO_ORIGINAL: &str = "The original is gone";
const HAS_SIZES: &str = "Use Change size";
const STRETCHED: &str = "Scaled since";
/// Of something that stands out, where there is nothing left of the side below it.
const NOTHING_BELOW: &str = "Changed since";

/// The hole at some point of a body or what stands out of it there, or why that cannot be changed. A body
/// that stayed in the hole that it made stands for that.
pub fn find(
    spot: HoleSpot,
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Result<Option<Hole>, Unchangeable> {
    // Of all that was stretched there is no telling what is at that point, but they may all be alike.
    let holes = assemblies.holes(spot.body).iter();
    let mut stretched = holes
        .filter(|hole| hole.is_stretched)
        .map(HoleMade::feature);
    let first = stretched.next();
    let mut of = first
        .filter(|first| stretched.all(|other| other == *first))
        .unwrap_or_default();
    let found = found_at(spot, bodies, assemblies, &mut of);
    found.map_err(|reason| Unchangeable { reason, of })
}

/// The same with only the reason, and what it was that was found there.
fn found_at(
    HoleSpot { body, at, look }: HoleSpot,
    bodies: &Bodies,
    assemblies: &Assemblies,
    of: &mut Feature,
) -> Outcome<Option<Hole>> {
    let holes = assemblies.holes(body);
    // That is all of the body then, whatever became of its sides since.
    let piece = holes.iter().find(|hole| hole.is_piece);
    let piece = piece.filter(|_| !assemblies.is_merged(body));
    let is_piece = |hole: &HoleMade| piece.is_some_and(|piece| ptr::eq(piece, hole));
    let mut is_stretched = false;
    for hole in holes.iter().rev().filter(|hole| !is_piece(hole)) {
        // The surface of what stands out is that of the body, and round a hole it is the other way round.
        let look = if hole.is_raised { -look } else { look };
        if hole.is_stretched {
            is_stretched = true;
        } else if hole.removed.shape()?.is_met_at(at, look, STRAY) {
            *of = hole.feature();
            let mut found = about(body, hole, at, assemblies)?;
            found.base = match hole.feature() {
                Feature::Hole => None,
                Feature::Raised => Some(base_of(body, hole, bodies, assemblies)?),
                Feature::Piece => Some(base_of_piece(body, hole, bodies, assemblies)?),
            };
            return Ok(Some(found));
        }
    }
    let mut own: Vec<_> = assemblies
        .all_holes()
        .filter(|(_, hole)| hole.cutter == body && hole.is_first && !hole.is_copy && !hole.is_piece)
        .collect();
    own.sort_by_key(|(body, hole)| (hole.cut.0, *body));
    if let Some((within, hole)) = own.last() {
        *of = Feature::Hole;
        return if hole.is_stretched {
            Err(STRETCHED.into())
        } else {
            about(*within, hole, at, assemblies).map(Some)
        };
    }
    if let Some(piece) = piece {
        *of = Feature::Piece;
        let mut found = about(body, piece, at, assemblies)?;
        if piece.is_stretched {
            return Err(STRETCHED.into());
        }
        found.base = Some(base_of_piece(body, piece, bodies, assemblies)?);
        return Ok(Some(found));
    }
    if is_stretched {
        return Err(STRETCHED.into());
    }
    if assemblies.is_plain_piece(body) {
        *of = Feature::Piece;
        return Err(HAS_SIZES.into());
    }
    Ok(None)
}

/// What there is to say of a hole that was found at some point of its body, or near that.
fn about(body: BodyId, hole: &HoleMade, near: DVec3, assemblies: &Assemblies) -> Outcome<Hole> {
    let of_same_cut = |other: &HoleMade| other.cut == hole.cut;
    if hole.is_copy {
        let mut all = assemblies.all_holes();
        let has_original = all.any(|(_, own)| of_same_cut(own) && !own.is_copy);
        return Err(if has_original { A_COPY } else { NO_ORIGINAL }.into());
    }
    let cutter = Body::new(hole.removed.cutter())?;
    let others = assemblies.all_holes();
    let others = others.filter(|(other, own)| *other != body && of_same_cut(own));
    let mut others: Vec<_> = others.map(|(body, _)| body).collect();
    others.sort();
    others.dedup();
    let here = assemblies.holes(body).iter().filter(|own| of_same_cut(own));
    let first = here.clone().filter(|own| own.is_first);
    let mut sites: Vec<_> = first.flat_map(|own| own.sites.iter().copied()).collect();
    // Those of another body that this one was merged with are repeated in just the same way.
    let row = here.filter(|own| !own.is_copy && own.sites == hole.sites);
    let row = row.map(|own| hole.removed.to(&own.removed));
    let row = row.filter(|away| away.length() > STRAY).collect();

    let is_cut = |board: &BoardOf| sites.iter().any(|site| is_of(site, board));
    // What a piece was drawn on says nothing of the piece itself.
    let mut boards = match hole.is_piece {
        true => Vec::new(),
        false => assemblies.boards(body)?,
    };
    boards.retain(is_cut);
    let distance = |board: &BoardOf| {
        let distances = board.shapes.iter().map(|shape| shape.distance_to(near));
        distances.fold(f64::INFINITY, f64::min)
    };
    let nearest =
        (0..boards.len()).min_by(|a, b| distance(&boards[*a]).total_cmp(&distance(&boards[*b])));
    let board = nearest.map(|nearest| boards.remove(nearest));
    if let Some(board) = &board {
        sites.retain(|site| is_of(site, board));
    }
    let around = board.iter().flat_map(|board| &board.shapes).map(mesh_of);
    Ok(Hole {
        body,
        cut: hole.cut,
        cutter: hole.cutter,
        sites,
        beside: boards.into_iter().map(|board| board.named).collect(),
        others,
        row,
        place: hole.place,
        clearance: hole.clearance,
        turn: hole.removed.turn(),
        figure: hole.figure.clone(),
        mesh: cutter.mesh.clone(),
        contact: cutter.contact.clone(),
        around: around.collect::<Result<_, _>>().map_err(explain)?,
        board: board.map(|board| board.named),
        base: None,
        opens: None,
        is_piece: hole.is_piece,
    })
}

/// A body without what stands out of it here, nor any others that came of the same cut.
fn base_of(
    body: BodyId,
    raised: &HoleMade,
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Outcome<Base> {
    let whole = bodies.get(&body).ok_or(NOTHING_BELOW)?;
    let same = assemblies
        .holes(body)
        .iter()
        .filter(|own| own.cut == raised.cut && own.is_copy == raised.is_copy);
    let same = same.map(|own| own.removed.shape());
    let same: Vec<_> = same.collect::<Outcome<_>>()?;
    let own = raised.removed.shape()?;
    let mut nearest: Option<(Shape, u32, f64)> = None;
    // What stands on it comes loose without it, and the rest is what it stands on itself.
    for left in whole.shape.left_after(&same)? {
        let left = left.seamless()?;
        if let Some((side, off)) = left.side_under(&own)
            && nearest.as_ref().is_none_or(|(.., least)| off < *least)
        {
            nearest = Some((left, side, off));
        }
    }
    let (left, side, _) = nearest.ok_or(NOTHING_BELOW)?;
    let left = Body::new(left)?;
    Ok(Base {
        mesh: left.mesh.clone(),
        contact: left.contact.clone(),
        side,
        is_loose: false,
    })
}

/// What a piece was drawn on if it still stands on that, or else a stand-in.
fn base_of_piece(
    body: BodyId,
    piece: &HoleMade,
    bodies: &Bodies,
    assemblies: &Assemblies,
) -> Outcome<Base> {
    if assemblies.is_merged(body)
        && let Ok(base) = base_of(body, piece, bodies, assemblies)
    {
        return Ok(base);
    }
    let own = piece.removed.shape()?;
    let host = piece.sites.first();
    let host = host.and_then(|site| bodies.get(&assemblies.whole_with(site.body)));
    if let Some(host) = host
        && let Some((side, _)) = host.shape.side_under(&own)
        && Shape::fit(&[&host.shape, &own])? == Fit::Touching
    {
        return Ok(Base {
            mesh: host.mesh.clone(),
            contact: host.contact.clone(),
            side,
            is_loose: false,
        });
    }
    let own = Body::new(own)?;
    let OwnBox { frame, reach, .. } = OwnBox::of(&own.mesh, &own.contact);
    let height = reach[1].z - reach[0].z;
    let under = own.shape.moved_by(-frame.direction(Axis::Z) * height)?;
    let (side, _) = under.side_under(&own.shape).ok_or(NOTHING_BELOW)?;
    let under = Body::new(under)?;
    Ok(Base {
        mesh: under.mesh.clone(),
        contact: under.contact.clone(),
        side,
        is_loose: true,
    })
}

/// The hole itself among those of its body.
pub fn made_as<'a>(hole: &Hole, assemblies: &'a Assemblies) -> Option<&'a HoleMade> {
    let made = assemblies.holes(hole.body).iter();
    let mut made = made.filter(|made| made.cut == hole.cut && !made.is_copy);
    made.find(|made| made.place == hole.place)
}

/// The board that a hole was in, or all of its body, as if it had never been cut, if that is known.
pub fn uncut(hole: &Hole, made: &HoleMade, assemblies: &Assemblies) -> Option<Vec<Shape>> {
    let is_wanted = |at| hole.sites.iter().any(|site| is_at(site, at));
    assemblies.uncut(hole.body, &made.removed, is_wanted)
}

/// The same found in a body that never had it.
pub fn boards_of(hole: &Hole, body: &Body, without: &Assemblies) -> Option<Vec<Shape>> {
    let boards = without.boards(hole.body).ok()?.into_iter();
    let boards = boards.filter(|board| hole.sites.iter().any(|site| is_of(site, board)));
    let shapes: Vec<_> = boards.flat_map(|board| board.shapes).collect();
    Some(if shapes.is_empty() {
        vec![body.shape.same()]
    } else {
        shapes
    })
}

/// The one of those shapes that a hole was in, with the side that it opened at. There may be none level
/// with that any more.
pub fn opening(made: &HoleMade, shapes: Vec<Shape>) -> Option<Base> {
    let cutter = made.removed.cutter();
    // Edges that were rounded leave less of a side to measure from.
    let shapes = shapes.into_iter().map(|mut shape| {
        let blends = shape.blended.take();
        blends.map_or(shape, |blends| *blends.sharp)
    });
    let sides = shapes.filter_map(|shape| Some((shape.side_level_with(&cutter)?, shape)));
    let nearest = sides.min_by(|((_, one), _), ((_, other), _)| one.total_cmp(other));
    let ((side, _), shape) = nearest?;
    let left = Body::new(shape).ok()?;
    Some(Base {
        mesh: left.mesh.clone(),
        contact: left.contact.clone(),
        side,
        is_loose: false,
    })
}

/// Whether this is about the board, or about the body that this was before it was merged.
fn is_of(site: &CutSite, board: &BoardOf) -> bool {
    is_at(site, board.at)
}

fn is_at(site: &CutSite, at: BoardRef) -> bool {
    match site.board {
        Some(own) => own == at,
        None => site.body == at.id.body,
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use glam::Vec3;

    use super::super::modeler::Modeler;
    use super::super::protocol::{
        Boolean, CutPlan, HoleChange, HoleEdit, HoleRow, KernelCommand, KernelResult, PartId,
        Reshape,
    };
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::changes::{End, Size};
    use crate::viewport::mesh::Mesh;
    use crate::viewport::mirror::Mirror;
    use crate::viewport::rotation::Rotation;

    const TOOL: BodyId = BodyId(0);
    const FIRST: BodyId = BodyId(1);
    const SECOND: BodyId = BodyId(2);
    const COPY: BodyId = BodyId(9);
    const BOARD: DVec3 = DVec3::new(120.0, 80.0, 18.0);
    /// What a drill of 20 mm takes out of a board.
    const HOLE: f64 = PI * 100.0 * 18.0;

    fn cuboid(body: BodyId, min: DVec3, size: DVec3) -> KernelCommand {
        KernelCommand::CreateBox {
            body,
            min,
            size,
            color: Vec3::splat(0.4),
        }
    }

    /// Two boards, one on the other.
    fn boards() -> [KernelCommand; 2] {
        [(FIRST, 0.0), (SECOND, 18.0)].map(|(body, up)| cuboid(body, DVec3::Z * up, BOARD))
    }

    fn drill(from: f64, to: f64) -> KernelCommand {
        KernelCommand::CreateCylinder {
            body: TOOL,
            base: DVec3::new(30.0, 25.0, from),
            height: DVec3::Z * (to - from),
            radius: 10.0,
            color: Vec3::X,
        }
    }

    fn turn(body: BodyId, axis: Axis) -> KernelCommand {
        KernelCommand::RotateBody {
            body,
            rotation: Rotation::new(axis, 90.0, None).expect("a turn"),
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

    /// Cuts with the tool all that it overlaps.
    fn cut(modeler: &mut Modeler, clearance: Option<f64>) {
        let plan = CutPlan {
            cutter: TOOL,
            clearance,
            left_out: Vec::new(),
        };
        let KernelResult::CutChecked(checked) = modeler.execute(KernelCommand::CheckCut(plan))
        else {
            panic!("not checked");
        };
        let from = checked.bites.iter().map(|bite| bite.site).collect();
        let cut = super::super::protocol::CutOut {
            cutter: TOOL,
            from,
            clearance,
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        };
        do_all(modeler, [KernelCommand::CutWith(cut)]);
    }

    fn found(
        modeler: &mut Modeler,
        body: BodyId,
        at: [f64; 3],
        look: DVec3,
    ) -> Result<Option<Box<Hole>>, Unchangeable> {
        let spot = HoleSpot {
            body,
            at: at.into(),
            look,
        };
        match modeler.execute(KernelCommand::FindHole(spot)) {
            KernelResult::HoleFound(of, found) if of == spot => found,
            other => panic!("{other:?}"),
        }
    }

    fn of_hole(reason: &str) -> Unchangeable {
        Unchangeable {
            reason: reason.into(),
            of: Feature::Hole,
        }
    }

    fn hole(modeler: &mut Modeler, body: BodyId, at: [f64; 3], look: DVec3) -> Hole {
        *found(modeler, body, at, look).expect("known").expect("one")
    }

    fn change(hole: &Hole, edit: HoleEdit) -> KernelCommand {
        KernelCommand::ChangePart {
            whole: hole.body,
            part: PartId {
                merge: hole.cut,
                body: hole.cutter,
            },
            edit: Box::new(KernelCommand::ChangeHole(HoleChange::new(
                hole.cut,
                hole.cutter,
                edit,
            ))),
        }
    }

    fn repeated(more: u32, by: DVec3) -> HoleEdit {
        HoleEdit::Repeat(HoleRow {
            more,
            by,
            only: None,
        })
    }

    fn moved(by: DVec3) -> HoleEdit {
        HoleEdit::Reshape(Reshape {
            by,
            ..Reshape::default()
        })
    }

    fn volume(modeler: &Modeler, body: BodyId) -> f64 {
        modeler.body(body).expect("there").shape.solid.volume()
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-3, "{a} is not {b}");
    }

    fn bounds(modeler: &Modeler, body: BodyId) -> [DVec3; 2] {
        modeler.body(body).expect("there").contact.bounds
    }

    /// A drilled board or two.
    fn drilled(from: f64, to: f64) -> Modeler {
        let mut modeler = Modeler::default();
        do_all(&mut modeler, boards().into_iter().chain([drill(from, to)]));
        cut(&mut modeler, None);
        modeler
    }

    #[test]
    fn a_hole_can_go_somewhere_else_and_be_larger_in_one_step() {
        let mut modeler = drilled(-5.0, 45.0);
        let whole = BOARD.element_product();
        // On its side, looking to the middle of it. Beside it there is none.
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        assert_eq!((on.cutter, &*on.others), (TOOL, &[SECOND][..]));
        let top = found(&mut modeler, SECOND, [60.0, 40.0, 36.0], DVec3::Z);
        assert!(top.expect("known").is_none());
        let edit = HoleEdit::Reshape(Reshape {
            by: DVec3::new(50.0, 0.0, 0.0),
            sizes: vec![(Size::Diameter(Axis::Z), 30.0)],
            ..Reshape::default()
        });
        let steps = modeler.past().rows.len();
        // Trying it changes nothing.
        let tried = modeler.execute(KernelCommand::Try(change(&on, edit.clone()).into()));
        assert!(matches!(tried, KernelResult::Tried(Ok(_))), "{tried:?}");
        assert_close(volume(&modeler, FIRST), whole - HOLE);
        do_all(&mut modeler, [change(&on, edit)]);
        assert_eq!(modeler.past().rows.len(), steps + 1);
        for body in [FIRST, SECOND] {
            assert_close(volume(&modeler, body), whole - HOLE * 2.25);
        }
        assert!(modeler.body(TOOL).is_none());
        let there = hole(&mut modeler, SECOND, [95.0, 25.0, 27.0], -DVec3::X);
        assert_eq!(there.cut, on.cut);
        // Once more, which goes on from there.
        do_all(&mut modeler, [change(&there, moved(DVec3::Y * 20.0))]);
        hole(&mut modeler, SECOND, [95.0, 45.0, 27.0], -DVec3::X);
        do_all(&mut modeler, [KernelCommand::Undo, KernelCommand::Undo]);
        assert_close(volume(&modeler, FIRST), whole - HOLE);
        hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
    }

    #[test]
    fn a_hole_that_would_miss_is_refused() {
        let mut modeler = drilled(8.0, 45.0);
        let on = hole(&mut modeler, SECOND, [40.0, 25.0, 27.0], -DVec3::X);
        let refused = |modeler: &mut Modeler, by| match modeler.execute(change(&on, moved(by))) {
            KernelResult::PartRefused { body, reason } => (body, reason),
            other => panic!("{other:?}"),
        };
        let before = modeler.past();
        let missed = refused(&mut modeler, DVec3::X * 500.0);
        assert_eq!(missed, (SECOND, "The hole would miss the object.".into()));
        assert_eq!(modeler.past(), before);
    }

    fn move_hole(modeler: &mut Modeler, body: BodyId, by: DVec3) {
        change_first(modeler, body, moved(by));
    }

    /// Changes the first hole of a body, without looking for it.
    fn change_first(modeler: &mut Modeler, body: BodyId, edit: HoleEdit) {
        let own = &modeler.holes_of(body)[0];
        let step = change(
            &Hole {
                body,
                cut: own.cut,
                cutter: own.cutter,
                sites: Vec::new(),
                others: Vec::new(),
                row: Vec::new(),
                place: DVec3::ZERO,
                clearance: None,
                turn: own.removed.turn(),
                figure: own.figure.clone(),
                mesh: Mesh::default(),
                contact: modeler.body(body).expect("there").contact.clone(),
                around: Vec::new(),
                board: None,
                beside: Vec::new(),
                base: None,
                opens: None,
                is_piece: false,
            },
            edit,
        );
        do_all(modeler, [step]);
    }

    fn assert_stays(modeler: &Modeler, body: BodyId, before: [DVec3; 2], what: &str) {
        let after = bounds(modeler, body);
        let is_same = |end: usize| after[end].abs_diff_eq(before[end], 1e-5);
        assert!(is_same(0) && is_same(1), "{what}: {before:?} {after:?}");
    }

    #[test]
    fn bodies_that_were_turned_after_they_were_cut_stay_where_they_are() {
        let turn = |body, axis, degrees, pivot| KernelCommand::RotateBody {
            body,
            rotation: Rotation::new(axis, degrees, pivot).expect("a turn"),
        };
        let turns = [
            vec![turn(FIRST, Axis::Z, 90.0, None)],
            vec![turn(FIRST, Axis::Y, 30.0, None)],
            vec![turn(
                FIRST,
                Axis::Z,
                30.0,
                Some(DVec3::new(60.0, 40.0, 0.0)),
            )],
            vec![
                turn(FIRST, Axis::Z, 30.0, None),
                turn(FIRST, Axis::X, 45.0, None),
                turn(SECOND, Axis::Z, 90.0, None),
            ],
        ];
        for turns in turns {
            let what = format!("{turns:?}");
            let mut modeler = drilled(-5.0, 45.0);
            do_all(&mut modeler, turns);
            let before = [FIRST, SECOND].map(|body| bounds(&modeler, body));
            // The second one goes on from the first.
            for by in [DVec3::X * 40.0, DVec3::Y * 20.0] {
                move_hole(&mut modeler, FIRST, by);
                assert_stays(&modeler, FIRST, before[0], &what);
                assert_stays(&modeler, SECOND, before[1], &what);
                // What is known of the hole goes along with it.
                let removed = &modeler.holes_of(FIRST)[0].removed;
                // The bolt goes on through the other board, so its own middle is not in this one.
                let down = removed.turn() * DVec3::Z * 11.0;
                let middle = removed.cutter().solid.center() - down;
                let own = modeler.body(FIRST).expect("there");
                let is_empty = !own.shape.solid.contains(middle);
                let [min, max] = own.contact.bounds;
                let is_inside = middle.cmpge(min).all() && middle.cmple(max).all();
                assert!(is_empty && is_inside, "{what}: {middle}");
            }
            do_all(&mut modeler, [KernelCommand::Undo, KernelCommand::Undo]);
            assert_stays(&modeler, FIRST, before[0], &what);
        }
    }

    #[test]
    fn a_turned_copy_in_a_row_stays_where_it_is_and_has_the_hole_moved_too() {
        let mut modeler = drilled(-5.0, 45.0);
        let row = KernelCommand::RepeatBody {
            body: FIRST,
            copies: vec![BodyId(8), COPY],
            by: DVec3::Y * 200.0,
        };
        let turned = KernelCommand::RotateBody {
            body: COPY,
            rotation: Rotation::new(Axis::Z, 30.0, None).expect("a turn"),
        };
        do_all(&mut modeler, [row, turned]);
        let before = bounds(&modeler, COPY);
        let in_copy = found(&mut modeler, BodyId(8), [40.0, 225.0, 9.0], -DVec3::X);
        assert_eq!(in_copy.expect_err("only a copy"), of_hole(A_COPY));
        let removed = |modeler: &Modeler| modeler.holes_of(COPY)[0].removed.cutter();
        let was = removed(&modeler).solid.center();
        move_hole(&mut modeler, FIRST, DVec3::X * 40.0);
        assert_stays(&modeler, COPY, before, "turned");
        assert!((removed(&modeler).solid.center() - was).length() > 39.0);
    }

    fn mirrored(copy: Option<BodyId>, axis: Axis, by: f64) -> KernelCommand {
        KernelCommand::MirrorBody {
            body: FIRST,
            copy,
            mirror: Mirror { axis, by },
        }
    }

    #[test]
    fn a_hole_in_a_mirrored_body_can_still_be_changed_and_goes_the_way_that_it_is_shown() {
        for axis in Axis::ALL {
            let mut modeler = drilled(-5.0, 45.0);
            do_all(&mut modeler, [mirrored(None, axis, 0.0)]);
            let place = |modeler: &Modeler| modeler.holes_of(FIRST)[0].removed.cutter();
            let was = place(&modeler).solid.center();
            let middle = DVec3::new(30.0, 25.0, 9.0);
            let mut at = middle;
            at[axis as usize] = BOARD[axis as usize] - middle[axis as usize];
            assert!(
                was.with_z(9.0).abs_diff_eq(at, 1e-6),
                "{axis:?}: {was} {at}"
            );
            // It really is not there any more on the other side.
            let own = modeler.body(FIRST).expect("there");
            assert!(!own.shape.solid.contains(at), "{axis:?}");
            assert_close(volume(&modeler, FIRST), BOARD.element_product() - HOLE);
            let on = hole(
                &mut modeler,
                FIRST,
                (at + DVec3::X * 10.0).to_array(),
                -DVec3::X,
            );
            assert!((on.contact.middle() - was).length() < 1e-6, "{axis:?}");
            let by = DVec3::new(7.0, 4.0, 0.0);
            let reshape = Reshape {
                by: on.turn.transpose() * by,
                sizes: vec![(Size::Diameter(Axis::Z), 16.0)],
                ..Reshape::default()
            };
            do_all(&mut modeler, [change(&on, HoleEdit::Reshape(reshape))]);
            let now = place(&modeler).solid.center();
            assert!(now.abs_diff_eq(was + by, 1e-6), "{axis:?}: {now}");
            assert_close(
                volume(&modeler, FIRST),
                BOARD.element_product() - 0.64 * HOLE,
            );
        }
    }

    #[test]
    fn a_mirrored_copy_has_its_hole_on_the_other_side_and_that_follows_the_original() {
        let mut modeler = drilled(-5.0, 45.0);
        let copy = mirrored(Some(COPY), Axis::X, 200.0);
        do_all(&mut modeler, [copy, turn(COPY, Axis::Z)]);
        let before = bounds(&modeler, COPY);
        let removed = |modeler: &Modeler| modeler.holes_of(COPY)[0].removed.cutter();
        let was = removed(&modeler).solid.center();
        let is_there = |modeler: &Modeler| {
            let copy = modeler.body(COPY).expect("there");
            !copy
                .shape
                .solid
                .contains(removed(modeler).solid.center().with_z(9.0))
        };
        assert!(is_there(&modeler));
        let at = was + DVec3::X * 10.0;
        let in_copy = found(&mut modeler, COPY, at.with_z(9.0).to_array(), -DVec3::X);
        assert_eq!(in_copy.expect_err("only a copy"), of_hole(A_COPY));
        move_hole(&mut modeler, FIRST, DVec3::X * 40.0);
        assert_stays(&modeler, COPY, before, "turned");
        // What went to the right goes to the left in the image, which was turned from there.
        let now = removed(&modeler).solid.center();
        assert!(now.abs_diff_eq(was - DVec3::Y * 40.0, 1e-6), "{was} {now}");
        assert!(is_there(&modeler));
    }

    #[test]
    fn a_turned_body_still_goes_along_with_a_move_that_is_switched_off() {
        let mut modeler = drilled(-5.0, 45.0);
        let shift = DVec3::new(300.0, 0.0, 0.0);
        let shifted = KernelCommand::MoveBody {
            body: FIRST,
            by: shift,
        };
        do_all(&mut modeler, [shifted, turn(FIRST, Axis::Z)]);
        let before = bounds(&modeler, FIRST);
        move_hole(&mut modeler, FIRST, DVec3::X * 40.0);
        let rows = modeler.past().rows;
        let is_move = |command: &KernelCommand| matches!(command, KernelCommand::MoveBody { .. });
        let step = rows
            .iter()
            .find(|row| is_move(&row.command))
            .expect("one")
            .step;
        do_all(
            &mut modeler,
            [KernelCommand::SwitchStep { step, on: false }],
        );
        assert_stays(&modeler, FIRST, before.map(|end| end - shift), "moved");
    }

    #[test]
    fn a_shelf_that_stayed_goes_along_with_its_slot_and_its_room_can_change() {
        let shelf = DVec3::new(100.0, 80.0, 10.0);
        let mut modeler = Modeler::default();
        let side = cuboid(FIRST, DVec3::ZERO, DVec3::new(18.0, 80.0, 200.0));
        let min = DVec3::new(12.0, 0.0, 50.0);
        do_all(&mut modeler, [side, cuboid(TOOL, min, shelf)]);
        cut(&mut modeler, Some(0.0));
        let slot = |modeler: &Modeler| 18.0 * 80.0 * 200.0 - volume(modeler, FIRST);
        assert_close(slot(&modeler), 6.0 * 80.0 * 10.0);
        // The slot is full, so that it is found by the shelf.
        let on = hole(&mut modeler, TOOL, [60.0, 0.0, 55.0], -DVec3::Y);
        assert_eq!((on.body, on.clearance), (FIRST, Some(0.0)));
        let edit = HoleEdit::Reshape(Reshape {
            by: DVec3::Z * 30.0,
            sizes: vec![(Size::Along(Axis::Z, End::Max), 12.0)],
            clearance: Some(0.5),
            ..Reshape::default()
        });
        do_all(&mut modeler, [change(&on, edit)]);
        assert_close(slot(&modeler), 6.5 * 80.0 * 13.0);
        let [low, high] = bounds(&modeler, TOOL);
        assert_eq!((low.z, high.z), (80.0, 92.0));
        // Taking the slot away leaves the shelf where it was.
        let on = hole(&mut modeler, TOOL, [60.0, 0.0, 85.0], -DVec3::Y);
        let gone = HoleEdit::Remove(on.sites.clone());
        do_all(&mut modeler, [change(&on, gone)]);
        assert_close(slot(&modeler), 0.0);
        assert_eq!(bounds(&modeler, TOOL)[0].z, 80.0);
        let none = found(&mut modeler, TOOL, [60.0, 0.0, 85.0], -DVec3::Y);
        assert!(none.expect("known").is_none());
    }

    #[test]
    fn a_hole_is_removed_from_one_body_and_its_drill_does_not_come_back() {
        let mut modeler = drilled(-5.0, 45.0);
        for (body, up) in [(FIRST, 9.0), (SECOND, 27.0)] {
            let on = hole(&mut modeler, body, [40.0, 25.0, up], -DVec3::X);
            let gone = HoleEdit::Remove(on.sites.clone());
            do_all(&mut modeler, [change(&on, gone)]);
            assert_close(volume(&modeler, body), BOARD.element_product());
            assert!(modeler.body(TOOL).is_none());
            if body == FIRST {
                assert_close(volume(&modeler, SECOND), BOARD.element_product() - HOLE);
            }
        }
    }

    #[test]
    fn a_hole_is_known_after_merging_and_resizing_but_not_in_a_copy() {
        let mut modeler = drilled(-5.0, 45.0);
        let merge = KernelCommand::BooleanOp {
            body: FIRST,
            tools: vec![SECOND],
            operation: Boolean::Union,
        };
        let copy = KernelCommand::DuplicateBody {
            body: COPY,
            of: FIRST,
            by: DVec3::Y * 200.0,
        };
        let longer = KernelCommand::ResizeBody {
            body: FIRST,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 150.0,
            keeps_raised: true,
        };
        do_all(&mut modeler, [merge, copy, longer]);
        let in_copy = found(&mut modeler, COPY, [40.0, 225.0, 9.0], -DVec3::X);
        assert_eq!(in_copy.expect_err("not here"), of_hole(A_COPY));
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        // Once it was resized there is no telling its boards apart.
        assert_eq!((on.sites.len(), &*on.others), (2, &[COPY][..]));
        assert!(on.board.is_none());
        let gone = HoleEdit::Remove(on.sites.clone());
        do_all(&mut modeler, [change(&on, gone)]);
        assert_close(volume(&modeler, FIRST), 150.0 * 80.0 * 36.0);
        do_all(&mut modeler, [KernelCommand::Undo]);
        let scaled = KernelCommand::ScaleBody {
            body: FIRST,
            factor: 2.0,
        };
        do_all(&mut modeler, [scaled]);
        let lost = found(&mut modeler, FIRST, [80.0, 50.0, 18.0], -DVec3::X);
        assert_eq!(lost.expect_err("not any more"), of_hole(STRETCHED));
    }

    #[test]
    fn a_slot_in_a_case_is_that_of_the_nearest_board() {
        let side = DVec3::new(18.0, 80.0, 200.0);
        let shelf = DVec3::new(200.0, 80.0, 10.0);
        let mut modeler = Modeler::default();
        let foot = cuboid(COPY, DVec3::ZERO, DVec3::new(212.0, 80.0, 10.0));
        let sides = [(FIRST, 0.0), (SECOND, 194.0)];
        let sides = sides.map(|(body, x)| cuboid(body, DVec3::new(x, 0.0, 10.0), side));
        let merge = KernelCommand::BooleanOp {
            body: FIRST,
            tools: vec![SECOND, COPY],
            operation: Boolean::Union,
        };
        let shelf = cuboid(TOOL, DVec3::new(6.0, 0.0, 50.0), shelf);
        do_all(&mut modeler, sides.into_iter().chain([foot, merge, shelf]));
        cut(&mut modeler, Some(0.0));
        let whole = volume(&modeler, FIRST);
        let on = hole(&mut modeler, TOOL, [180.0, 0.0, 55.0], -DVec3::Y);
        let named = |named: &(BodyId, Option<String>)| named.0;
        assert_eq!(on.board.as_ref().map(named), Some(SECOND));
        assert_eq!(on.beside.iter().map(named).collect::<Vec<_>>(), [FIRST]);
        assert_eq!((on.sites.len(), on.around.len()), (1, 1));
        // Only that one goes, and the other one stays.
        let gone = HoleEdit::Remove(on.sites.clone());
        do_all(&mut modeler, [change(&on, gone)]);
        assert_close(volume(&modeler, FIRST), whole + 12.0 * 80.0 * 10.0);
    }
    #[test]
    fn a_row_of_holes_is_made_in_one_step_and_is_one_hole_from_then_on() {
        let mut modeler = drilled(-5.0, 45.0);
        let whole = BOARD.element_product();
        let steps = modeler.past().rows.len();
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        assert!(on.row.is_empty());
        do_all(&mut modeler, [change(&on, repeated(2, DVec3::X * 30.0))]);
        assert_eq!(modeler.past().rows.len(), steps + 1);
        for body in [FIRST, SECOND] {
            assert_close(volume(&modeler, body), whole - 3.0 * HOLE);
        }
        // Any of them stands for them all.
        let last = hole(&mut modeler, SECOND, [100.0, 25.0, 27.0], -DVec3::X);
        assert_eq!((last.cut, &*last.others), (on.cut, &[FIRST][..]));
        assert_eq!(last.row, [DVec3::X * -60.0, DVec3::X * -30.0]);
        assert!((last.contact.middle().x - 90.0).abs() < 1e-6);
        let edit = HoleEdit::Reshape(Reshape {
            by: DVec3::Y * 10.0,
            sizes: vec![(Size::Diameter(Axis::Z), 10.0)],
            ..Reshape::default()
        });
        do_all(&mut modeler, [change(&last, edit)]);
        for body in [FIRST, SECOND] {
            assert_close(volume(&modeler, body), whole - 0.75 * HOLE);
        }
        // They can be repeated once more, all of them together.
        let next = hole(&mut modeler, FIRST, [65.0, 35.0, 9.0], -DVec3::X);
        do_all(&mut modeler, [change(&next, repeated(1, DVec3::Y * 25.0))]);
        assert_close(volume(&modeler, FIRST), whole - 1.5 * HOLE);
        let one = hole(&mut modeler, FIRST, [95.0, 60.0, 9.0], -DVec3::X);
        assert_eq!(one.row.len(), 5);
        do_all(
            &mut modeler,
            [change(&one, HoleEdit::Remove(one.sites.clone()))],
        );
        assert_close(volume(&modeler, FIRST), whole);
        assert_close(volume(&modeler, SECOND), whole - 1.5 * HOLE);
        do_all(&mut modeler, vec![KernelCommand::Undo; 4]);
        assert_close(volume(&modeler, FIRST), whole - HOLE);
    }

    #[test]
    fn a_row_repeated_by_its_own_spacing_only_gets_longer() {
        let mut modeler = drilled(-5.0, 45.0);
        for more in [2, 1] {
            let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
            let further = change(&on, repeated(more, DVec3::X * 20.0));
            do_all(&mut modeler, [further]);
        }
        // Those in between are where there was one already.
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        assert_eq!(on.row.len(), 3);
        let radius: f64 = 10.0;
        let whole = BOARD.element_product();
        assert_close(
            volume(&modeler, FIRST),
            whole - 4.0 * PI * radius.powi(2) * 18.0,
        );
    }

    #[test]
    fn only_the_hole_that_was_pointed_at_is_repeated_however_its_board_lies_by_now() {
        for turned in [false, true] {
            let mut modeler = drilled(-5.0, 45.0);
            let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
            do_all(&mut modeler, [change(&on, repeated(2, DVec3::X * 30.0))]);
            // The one in the middle, whose copy is above it.
            let mut at = [70.0, 25.0, 9.0];
            let mut look = -DVec3::X;
            if turned {
                do_all(&mut modeler, [turn(FIRST, Axis::Z)]);
                let first = modeler.holes_of(FIRST);
                let middle = first[1].removed.cutter().solid.center();
                look = -DVec3::Y;
                at = (middle.with_z(9.0) - look * 10.0).to_array();
            }
            let middle = hole(&mut modeler, FIRST, at, look);
            assert!(middle.place.abs_diff_eq(DVec3::X * 30.0, 1e-9));
            let row = HoleRow {
                more: 1,
                by: DVec3::Y * 30.0,
                only: Some(middle.place),
            };
            do_all(&mut modeler, [change(&middle, HoleEdit::Repeat(row))]);
            for body in [FIRST, SECOND] {
                assert_close(volume(&modeler, body), BOARD.element_product() - 4.0 * HOLE);
            }
            let holes = modeler.holes_of(FIRST).iter();
            let places: Vec<_> = holes.map(|hole| hole.place).collect();
            let expected = [[0.0, 0.0], [30.0, 0.0], [60.0, 0.0], [30.0, 30.0]];
            assert_eq!(places, expected.map(|[x, y]| DVec3::new(x, y, 0.0)));
        }
    }

    #[test]
    fn a_long_row_is_drawn_quickly_while_it_is_tried_and_finely_once_it_is_kept() {
        let mut modeler = drilled(-5.0, 45.0);
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        let smaller = HoleEdit::Reshape(Reshape {
            sizes: vec![(Size::Diameter(Axis::Z), 4.0)],
            ..Reshape::default()
        });
        do_all(&mut modeler, [change(&on, smaller)]);
        let on = hole(&mut modeler, FIRST, [32.0, 25.0, 9.0], -DVec3::X);
        let row = change(&on, repeated(9, DVec3::X * 6.0));
        let KernelResult::Tried(Ok(tried)) =
            modeler.execute(KernelCommand::Try(row.clone().into()))
        else {
            panic!("possible");
        };
        do_all(&mut modeler, [row]);
        let kept = |body| modeler.body(body).expect("there").mesh.indices.len();
        for (tried, body) in [(&tried.mesh, FIRST), (&tried.others[0].mesh, SECOND)] {
            assert!(3 * tried.indices.len() < 2 * kept(body), "drawn again");
        }
        let sides = |mesh: &Mesh| {
            let holes = mesh.rounds.iter().filter(|round| round.is_hole).count();
            assert_eq!(holes, 10);
            mesh.outline.len() / 2 / (2 * holes)
        };
        let [first, second] = [FIRST, SECOND].map(|body| {
            let body = modeler.body(body).expect("there");
            sides(&body.mesh)
        });
        assert_eq!(first, second);
        assert!((30..40).contains(&first), "{first}");
        let others = tried.others.iter().map(|other| &other.mesh);
        for tried in [&tried.mesh].into_iter().chain(others) {
            assert!((14..20).contains(&sides(tried)), "{}", sides(tried));
        }
    }

    #[test]
    fn holes_of_any_shape_can_touch_and_overlap_in_a_row() {
        let slot = cuboid(
            TOOL,
            DVec3::new(20.0, 15.0, -5.0),
            DVec3::new(20.0, 20.0, 50.0),
        );
        // How much more there is of a row for each hole that is so far from the one before it.
        let more_of_slot = |step: f64| 20.0 * step;
        let more_of_round = |step: f64| {
            let half = step / 2.0;
            let shared = 200.0 * (half / 10.0).acos() - step * (100.0 - half * half).sqrt();
            PI * 100.0 - shared
        };
        let round = drill(-5.0, 45.0);
        for (tool, first, more) in [
            (slot, 400.0, &more_of_slot as &dyn Fn(f64) -> f64),
            (round, PI * 100.0, &more_of_round),
        ] {
            for step in [20.0, 12.0, 6.0] {
                let mut modeler = Modeler::default();
                do_all(&mut modeler, boards().into_iter().chain([tool.clone()]));
                cut(&mut modeler, None);
                let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
                do_all(&mut modeler, [change(&on, repeated(3, DVec3::X * step))]);
                let whole = BOARD.element_product();
                for body in [FIRST, SECOND] {
                    let gone = 18.0 * (first + 3.0 * more(step));
                    assert_close(volume(&modeler, body), whole - gone);
                }
            }
        }
    }

    #[test]
    fn a_row_is_refused_if_any_of_it_would_miss() {
        let mut modeler = drilled(-5.0, 45.0);
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        let refused = |modeler: &mut Modeler, hole: &Hole, edit| {
            let before = modeler.past();
            let KernelResult::PartRefused { reason, .. } = modeler.execute(change(hole, edit))
            else {
                panic!("not refused");
            };
            assert_eq!(modeler.past(), before);
            reason
        };
        let some = "Some of the holes would miss the object.";
        let too_long = repeated(3, DVec3::X * 50.0);
        assert_eq!(refused(&mut modeler, &on, too_long), some);
        do_all(&mut modeler, [change(&on, repeated(1, DVec3::X * 60.0))]);
        // Nor can one of them be moved off it later.
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 9.0], -DVec3::X);
        assert_eq!(refused(&mut modeler, &on, moved(DVec3::X * 50.0)), some);
        let missed = refused(&mut modeler, &on, moved(DVec3::X * 500.0));
        assert_eq!(missed, "The hole would miss the object.");
    }

    #[test]
    fn a_row_goes_along_with_its_body_however_that_was_turned() {
        let tilted = |axis, degrees| KernelCommand::RotateBody {
            body: FIRST,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let edits = [
            vec![turn(FIRST, Axis::Y)],
            vec![tilted(Axis::Z, 30.0), tilted(Axis::X, 45.0)],
            vec![mirrored(None, Axis::X, 0.0), tilted(Axis::Z, 30.0)],
        ];
        for edits in edits {
            let what = format!("{edits:?}");
            let mut modeler = drilled(-5.0, 45.0);
            do_all(&mut modeler, edits);
            let before = bounds(&modeler, FIRST);
            let first = &modeler.holes_of(FIRST)[0];
            let turn = first.removed.turn();
            let was = first.removed.cutter().solid.center();
            change_first(&mut modeler, FIRST, repeated(2, DVec3::X * 30.0));
            assert_stays(&modeler, FIRST, before, &what);
            assert_close(
                volume(&modeler, FIRST),
                BOARD.element_product() - 3.0 * HOLE,
            );
            let centres = |modeler: &Modeler| {
                let holes = modeler.holes_of(FIRST).iter();
                let centres = holes.map(|hole| hole.removed.cutter().solid.center());
                centres.collect::<Vec<_>>()
            };
            let now = centres(&modeler);
            assert_eq!(now.len(), 3);
            for (nth, now) in (0..).zip(&now) {
                let there = was + turn * DVec3::X * 30.0 * f64::from(nth);
                assert!(now.abs_diff_eq(there, 1e-6), "{what}: {now} {there}");
            }
            // Moving one of them moves them all.
            move_hole(&mut modeler, FIRST, DVec3::Y * 12.0);
            for (now, was) in centres(&modeler).iter().zip(now) {
                assert!(
                    now.abs_diff_eq(was + turn * DVec3::Y * 12.0, 1e-6),
                    "{what}"
                );
            }
        }
    }

    #[test]
    fn a_dowel_stays_in_the_first_hole_only_and_all_have_room_for_it() {
        let mut modeler = Modeler::default();
        do_all(&mut modeler, boards().into_iter().chain([drill(8.0, 28.0)]));
        cut(&mut modeler, Some(0.0));
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, 13.0], -DVec3::X);
        do_all(&mut modeler, [change(&on, repeated(2, DVec3::X * 30.0))]);
        let whole = BOARD.element_product();
        assert_close(volume(&modeler, FIRST), whole - 3.0 * PI * 1000.0);
        assert_close(volume(&modeler, TOOL), PI * 2000.0);
        let on = hole(&mut modeler, TOOL, [40.0, 25.0, 18.0], DVec3::X);
        assert_eq!(on.row, [DVec3::X * 30.0, DVec3::X * 60.0]);
        let edit = HoleEdit::Reshape(Reshape {
            clearance: Some(1.0),
            ..Reshape::default()
        });
        do_all(&mut modeler, [change(&on, edit)]);
        let wider = 3.0 * PI * 121.0 * 11.0;
        assert_close(volume(&modeler, SECOND), whole - wider);
        assert_close(volume(&modeler, TOOL), PI * 2000.0);
    }

    #[test]
    fn a_row_in_one_board_of_a_merged_body_leaves_the_others_alone() {
        let mut modeler = Modeler::default();
        let merge = KernelCommand::BooleanOp {
            body: FIRST,
            tools: vec![SECOND],
            operation: Boolean::Union,
        };
        do_all(
            &mut modeler,
            boards().into_iter().chain([merge, drill(-5.0, 45.0)]),
        );
        let plan = CutPlan {
            cutter: TOOL,
            clearance: None,
            left_out: Vec::new(),
        };
        let KernelResult::CutChecked(checked) = modeler.execute(KernelCommand::CheckCut(plan))
        else {
            panic!("not checked");
        };
        let sites: Vec<_> = checked.bites.iter().map(|bite| bite.site).collect();
        assert_eq!(sites.len(), 2);
        let cut = super::super::protocol::CutOut {
            cutter: TOOL,
            from: sites[..1].to_vec(),
            clearance: None,
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        };
        do_all(&mut modeler, [KernelCommand::CutWith(cut)]);
        let whole = 2.0 * BOARD.element_product();
        assert_close(volume(&modeler, FIRST), whole - HOLE);
        let is_low = sites[0].board.is_some_and(|board| board.id.body == FIRST);
        let up = if is_low { 9.0 } else { 27.0 };
        let on = hole(&mut modeler, FIRST, [40.0, 25.0, up], -DVec3::X);
        do_all(&mut modeler, [change(&on, repeated(2, DVec3::X * 30.0))]);
        assert_close(volume(&modeler, FIRST), whole - 3.0 * HOLE);
        let last = hole(&mut modeler, FIRST, [100.0, 25.0, up], -DVec3::X);
        assert_eq!((last.sites.len(), last.row.len()), (1, 2));
    }

    #[test]
    fn an_edge_round_the_last_hole_stays_rounded_when_they_all_change() {
        use crate::viewport::blends::{self, Blend, Blending, Border};
        let mut modeler = drilled(-5.0, 45.0);
        let on = hole(&mut modeler, SECOND, [40.0, 25.0, 27.0], -DVec3::X);
        do_all(&mut modeler, [change(&on, repeated(2, DVec3::X * 30.0))]);
        let borders = &modeler.body(SECOND).expect("there").mesh.borders;
        let rim = DVec3::new(100.0, 25.0, 36.0);
        let near = |border: &&Border| border.points.iter().any(|at| at.distance(rim) < 1e-3);
        let ring = borders.iter().find(near).expect("a rim").edge;
        let ring = blends::ref_to(borders, ring).expect("sharp");
        let blending = Blending {
            blend: Blend::Round,
            size: 2.0,
            edges: vec![ring],
        };
        do_all(
            &mut modeler,
            [KernelCommand::BlendEdges {
                body: SECOND,
                blending,
            }],
        );
        let is_round_at = |modeler: &Modeler, x: f64| {
            let own = modeler.body(SECOND).expect("there");
            !own.shape.solid.contains(DVec3::new(x, 25.0, 35.9))
        };
        assert!(is_round_at(&modeler, 100.5) && !is_round_at(&modeler, 70.5));
        let edit = HoleEdit::Reshape(Reshape {
            by: DVec3::ZERO,
            sizes: vec![(Size::Diameter(Axis::Z), 16.0)],
            ..Reshape::default()
        });
        do_all(&mut modeler, [change(&on, edit)]);
        assert!(is_round_at(&modeler, 98.5) && !is_round_at(&modeler, 68.5));
    }
}
