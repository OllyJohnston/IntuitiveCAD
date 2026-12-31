//! Taking the room that one body has out of others, and finding out beforehand what that comes to.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::rc::Rc;
use std::slice;

use glam::{DMat3, DVec3, Vec3};

use super::drawn;
use super::parts::Assemblies;
use super::protocol::{
    Bite, Boards, BodyId, CutChecked, CutOut, CutPlan, CutSite, Plank, Reshape, StepId,
};
use super::raised;
use super::shape::{Outcome, Shape, explain};
use super::steps::{Bodies, Body, Made, draw};
use super::tessellator::mesh_of;
use super::timeline::Trouble;
use super::together;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::Figure;
use crate::viewport::frame::{Frame, OwnBox};
use crate::viewport::mesh::{Mesh, bounds_of};
use crate::viewport::picking::Part;
use crate::viewport::polygon::Polygon;
use crate::viewport::sizes::{Sizes, round_about};
use crate::viewport::stock::Stock;
use crate::viewport::traced::Traced;

const GONE: &str = "That object is no longer there.";
const BOARD_GONE: &str = "A part that it cuts is no longer there.";
const NOT_OVERLAPPING: &str = "The objects do not overlap any more.";
/// The same for something that was only drawn.
const MISSES: &str = "The shape misses the object.";
/// Lengths closer together than this many millimetres are the same. Meshes are in single precision.
const CLOSE: f64 = 1e-3;

/// Cuts all that there is to cut, or nothing if any of that is not possible.
pub fn carry_out((step, cut): (StepId, &CutOut), bodies: &Bodies, assemblies: &Assemblies) -> Made {
    if cut.is_raised() {
        return raised::carry_out((step, cut), bodies, assemblies);
    }
    let cutter = &cutter_of(cut, |body| bodies.get(&body))?;
    let mut jobs = Vec::new();
    for (id, sites) in by_body(&cut.from) {
        let body = bodies.get(&id).ok_or(Trouble::Resting)?;
        let room = room_of((step, cut), cutter).map_err(Trouble::Failed)?;
        let job = Job::new(room, body, id, &sites, assemblies).map_err(Trouble::Failed)?;
        jobs.push((id, body, job));
    }
    let (left_alone, jobs): (Vec<_>, Vec<_>) = jobs
        .into_iter()
        .map(|(id, body, job)| ((id, body), job))
        .unzip();
    let left = if Shape::are_apart(jobs.iter().map(Job::shapes)) {
        together::each(jobs, Job::carry_out)
    } else {
        jobs.into_iter().map(Job::carry_out).collect()
    };
    let mut made = Vec::new();
    let mut is_any_cut = false;
    for ((id, body), left) in left_alone.into_iter().zip(left) {
        let left = left.map_err(Trouble::Failed)?;
        is_any_cut |= left.is_some();
        let left = left.map_or_else(|| Rc::clone(body), Left::into_body);
        made.push((id, Some(left)));
    }
    if !is_any_cut && !cut.from.is_empty() {
        let reason = match cut.drawn {
            Some(_) => MISSES,
            None => NOT_OVERLAPPING,
        };
        return Err(Trouble::Failed(reason.into()));
    }
    let is_kept = cut.clearance.is_some();
    made.push((cut.cutter, is_kept.then(|| Rc::clone(cutter))));
    Ok(made)
}

/// Whether this is the reason that a cut gives if there is nothing where it would be.
pub fn is_miss(reason: &str) -> bool {
    [NOT_OVERLAPPING, MISSES].contains(&reason)
}

/// What cuts, as it is by then. One that was only drawn is made for that.
pub fn cutter_of<'a>(
    cut: &CutOut,
    body: impl Fn(BodyId) -> Option<&'a Rc<Body>>,
) -> Result<Rc<Body>, Trouble> {
    let cutter = match &cut.drawn {
        None => Rc::clone(body(cut.cutter).ok_or(Trouble::Resting)?),
        Some(drawing) => {
            let from = cut.from.iter().filter_map(|site| body(site.body));
            let from: Vec<_> = from.map(|body| &body.shape).collect();
            let tool = drawn::tool(drawing, &from).and_then(Body::new);
            tool.map_err(Trouble::Failed)?
        }
    };
    let figure = cut.drawn.as_ref().map(|drawing| drawing.figure.clone());
    reshaped(&cutter, &cut.reshaped, figure).map_err(Trouble::Failed)
}

/// All that is to be cut away by a cutter that is as it has to be, wherever there is anything. None of
/// it has any face in common with the cutter.
fn room_of((step, cut): (StepId, &CutOut), cutter: &Body) -> Outcome<Vec<Shape>> {
    let grown = cutter.shape.grown(cut.clearance.unwrap_or_default())?;
    let places = cut.places().into_iter().enumerate();
    let copy = |(nth, place)| Ok(grown.duplicate(place)?.marked(cut.mark(step, nth)));
    places.map(copy).collect()
}

/// Whether one of several holes took nothing out of any body, given what those were before and what
/// was made of them.
pub fn has_idle_holes(
    cut: &CutOut,
    from: &[Option<Rc<Body>>],
    made: &[(BodyId, Option<Rc<Body>>)],
) -> bool {
    let made = made.iter().filter_map(|(_, made)| made.as_ref());
    // One that was left alone can still have holes of an earlier cut.
    let changed = made.filter(|made| {
        let mut from = from.iter().flatten();
        !from.any(|from| Rc::ptr_eq(from, made))
    });
    let busy: HashSet<_> = changed.flat_map(|made| &made.cut_by).collect();
    (0..cut.places().len()).any(|hole| !busy.contains(&hole))
}

/// What a cutter is like by the time it cuts, which is the very same if nothing is to change, given what
/// it was drawn as.
fn reshaped(
    cutter: &Rc<Body>,
    changes: &[Reshape],
    mut figure: Option<Figure>,
) -> Outcome<Rc<Body>> {
    let mut cutter = Rc::clone(cutter);
    for reshape in changes {
        let Reshape { by, sizes, .. } = reshape;
        match &mut figure {
            _ if !reshape.is_remade() => {}
            Some(Figure::Slot(_)) => cutter = Body::new(slot_of(&cutter, sizes)?)?,
            Some(Figure::Polygon(polygon)) => {
                let after = reshape.polygon.unwrap_or(*polygon);
                cutter = Body::new(polygon_of(&cutter, [*polygon, after], sizes)?)?;
                *polygon = after;
            }
            Some(Figure::Outline(_)) if let Some(after) = &reshape.traced => {
                cutter = Body::new(traced_of(&cutter, &after.outline, sizes)?)?;
            }
            Some(Figure::Rectangle(_) | Figure::Circle { .. } | Figure::Outline(_)) | None => {
                for &(size, length) in sizes {
                    cutter = Body::new(resized(&cutter, size, length)?)?;
                }
            }
        }
        if *by != DVec3::ZERO {
            cutter = Body::new(cutter.shape.moved_by(*by)?)?;
        }
    }
    Ok(cutter)
}

fn resized(cutter: &Body, size: Size, length: f64) -> Outcome<Shape> {
    let own = OwnBox::of(&cutter.mesh, &cutter.contact).all_one();
    let shape = cutter.shape.resize(&own, size, length)?;
    // There is no floor under it that it would have to stay on.
    shape.moved_by(-size.lift(&own, length))
}

/// A slot of other sizes, which is made anew as it can become a circle or have been one, and go the other
/// way across.
fn slot_of(cutter: &Body, sizes: &[(Size, f64)]) -> Outcome<Shape> {
    let now = box_with(cutter, sizes);
    let slot = Shape::slot(now.reach, Vec3::ONE)?;
    Ok(put_in(&slot, now.frame))
}

/// What a polygon is to become, made anew about the same middle. Its depth is the only one of its sizes
/// that a change gives by itself.
fn polygon_of(
    cutter: &Body,
    [before, after]: [Polygon; 2],
    sizes: &[(Size, f64)],
) -> Outcome<Shape> {
    let now = box_with(cutter, sizes);
    let [min, max] = now.reach;
    let middle = min.truncate() - before.upright().bounds()[0];
    let shape = Shape::polygon(after, middle.extend(min.z), max.z - min.z, Vec3::ONE)?;
    Ok(put_in(&shape, now.frame))
}

/// What an outline is to become, made anew about the same middle.
fn traced_of(cutter: &Body, outline: &Traced, sizes: &[(Size, f64)]) -> Outcome<Shape> {
    let now = box_with(cutter, sizes);
    let [min, max] = now.reach;
    let [low, high] = outline.bounds();
    let foot = min.midpoint(max).truncate() - low.midpoint(high);
    let shape = Shape::traced(outline, foot.extend(min.z), max.z - min.z, Vec3::ONE)?;
    Ok(put_in(&shape, now.frame))
}

/// The box that a cutter with these sizes is in.
fn box_with(cutter: &Body, sizes: &[(Size, f64)]) -> OwnBox {
    let own = OwnBox::of(&cutter.mesh, &cutter.contact);
    sizes.iter().fold(own, |own, (size, length)| match *size {
        Size::Along(axis, end) | Size::Stretched(axis, end) => own.with_length(axis, end, *length),
        Size::Diameter(_) | Size::Across(_) => own,
    })
}

/// A shape that was made the way that a frame has it.
fn put_in(shape: &Shape, frame: Frame) -> Shape {
    let [x, y, z] = frame.directions();
    shape.carried(DMat3::from_cols(x, y, z), frame.to_world(DVec3::ZERO))
}

/// The places to cut, by the body that they are in, in the same order.
fn by_body(sites: &[CutSite]) -> Vec<(BodyId, Vec<CutSite>)> {
    let mut all: Vec<(BodyId, Vec<CutSite>)> = Vec::new();
    for site in sites {
        match all.iter_mut().find(|(body, _)| *body == site.body) {
            Some((_, sites)) => sites.push(*site),
            None => all.push((site.body, vec![*site])),
        }
    }
    all
}

/// All that it takes to cut one body.
struct Job {
    cutters: Vec<Shape>,
    whole: Shape,
    /// The only parts of it to cut, unless that is all of it.
    boards: Option<Vec<Shape>>,
}

/// What a cut leaves of a body, and which of the cutters took something out of it.
struct Left {
    shape: Shape,
    cut_by: HashSet<usize>,
}

impl Left {
    fn into_body(self) -> Rc<Body> {
        Body::left(self.shape, self.cut_by)
    }
}

impl Job {
    fn new(
        cutters: Vec<Shape>,
        body: &Body,
        id: BodyId,
        sites: &[CutSite],
        assemblies: &Assemblies,
    ) -> Outcome<Self> {
        let is_whole = sites.iter().any(|site| site.board.is_none());
        let boards = (!is_whole).then(|| {
            let mut boards = assemblies.boards(id)?;
            let mut shapes = Vec::new();
            for site in sites {
                let board = boards.iter_mut().find(|board| Some(board.at) == site.board);
                shapes.append(&mut board.ok_or(BOARD_GONE)?.shapes);
            }
            Outcome::Ok(shapes)
        });
        Ok(Self {
            cutters,
            whole: body.shape.same(),
            boards: boards.transpose()?,
        })
    }

    fn shapes(&self) -> Vec<&Shape> {
        let boards = self.boards.iter().flatten();
        let shapes = self.cutters.iter().chain([&self.whole]);
        shapes.chain(boards).collect()
    }

    /// Cuts the body, unless there is nothing of it where any of the cutters are.
    fn carry_out(self) -> Outcome<Option<Left>> {
        let mut pieces = Vec::new();
        let mut cut_by = HashSet::new();
        let whole = slice::from_ref(&self.whole);
        for part in self.boards.as_deref().unwrap_or(whole) {
            for (cutters, piece) in Shape::shared_by_all(&self.cutters, part)? {
                cut_by.extend(cutters);
                pieces.push(piece.looking_like(part));
            }
        }
        if pieces.is_empty() {
            return Ok(None);
        }
        let shape = self.whole.without(&pieces)?;
        Ok(Some(Left { shape, cut_by }))
    }
}

/// Finds all that a body overlaps, and whether that could be cut the way that is planned.
pub fn check(plan: CutPlan, bodies: &Bodies, assemblies: &Assemblies) -> Outcome<CutChecked> {
    let cutter = bodies.get(&plan.cutter).ok_or(GONE)?;
    let clearance = plan.clearance.unwrap_or_default();
    let grown = cutter.shape.grown(clearance)?;
    let mut others: Vec<_> = bodies
        .iter()
        .filter(|(id, _)| **id != plan.cutter)
        .collect();
    others.sort_by_key(|(id, _)| **id);
    let mut bites = Vec::new();
    let mut refused = None;
    for (&id, body) in others {
        if !are_near(cutter, body) {
            continue;
        }
        let found = bites_of((cutter, &grown, clearance), (id, body), assemblies)?;
        let sites = found.iter().map(|bite| bite.site);
        let sites: Vec<_> = sites.filter(|site| !plan.left_out.contains(site)).collect();
        if refused.is_none() && !sites.is_empty() {
            let job = Job::new(vec![grown.same()], body, id, &sites, assemblies);
            let cut = job.and_then(Job::carry_out).and_then(|left| {
                let left = left.map(Left::into_body);
                draw(left.iter().map(|left| (&id, left))).map_err(|(_, reason)| reason)
            });
            refused = cut.err().map(|reason| (id, reason));
        }
        bites.extend(found);
    }
    Ok(CutChecked {
        plan,
        bites,
        refused,
    })
}

/// Finds what a body was made from, and the boards that it was merged from if it was.
pub fn boards_of(id: BodyId, bodies: &Bodies, assemblies: &Assemblies) -> Outcome<Boards> {
    let body = bodies.get(&id).ok_or(GONE)?;
    let itself = || Stock::of(&OwnBox::of(&body.mesh, &body.contact));
    Ok(Boards {
        stock: assemblies.stock(id).unwrap_or_else(itself),
        planks: planks_of(id, assemblies)?,
    })
}

fn planks_of(body: BodyId, assemblies: &Assemblies) -> Outcome<Vec<Plank>> {
    let boards = assemblies.boards(body)?.into_iter().map(|board| {
        let meshes = board.shapes.iter().map(mesh_of).collect::<Result<_, _>>();
        Ok(Plank {
            site: CutSite {
                body,
                board: Some(board.at),
            },
            named: board.named,
            meshes: meshes.map_err(explain)?,
            stock: board.stock,
        })
    });
    boards.collect()
}

/// Whether the boxes around two bodies overlap, without which they cannot either.
fn are_near(one: &Body, other: &Body) -> bool {
    let ([min, max], [low, high]) = (one.contact.bounds, other.contact.bounds);
    min.cmplt(high).all() && low.cmplt(max).all()
}

/// What a body loses to a cutter, for each of its boards if it was merged. Whether that is anything
/// goes by the cutter itself: what is only beside that must not be shaved to make room for it.
fn bites_of(
    (cutter, grown, clearance): (&Body, &Shape, f64),
    (id, body): (BodyId, &Body),
    assemblies: &Assemblies,
) -> Outcome<Vec<Bite>> {
    let shared = cutter.shape.shared_with(&body.shape)?;
    if shared.is_empty() {
        return Ok(Vec::new());
    }
    let grown_shared = (clearance > 0.0).then(|| grown.shared_with(&body.shape));
    let grown_shared = grown_shared.transpose()?;
    let taken = grown_shared.as_ref().unwrap_or(&shared);
    let tool = OwnBox::of(&cutter.mesh, &cutter.contact);
    let about = round_about(&cutter.mesh, &cutter.contact, &tool);
    let [min, max] = tool.reach;
    let reach = [min - clearance, max + clearance];
    let bite = |board, named, pieces: Vec<Shape>, meshes: Vec<Mesh>| {
        let pieces = pieces.into_iter().map(Body::new);
        let pieces: Vec<_> = pieces.collect::<Outcome<_>>()?;
        let is_through = |piece: &Rc<Body>| {
            let taken = OwnBox::of(&piece.mesh, &piece.contact).reach;
            goes_through(taken, reach, reach_in(tool.frame, &meshes), about)
        };
        Outcome::Ok(Bite {
            site: CutSite { body: id, board },
            named,
            is_all_of_it: board.is_none() && assemblies.is_merged(id),
            is_through: pieces.iter().all(is_through),
            outline: pieces
                .iter()
                .flat_map(|piece| piece.mesh.pieces_of(Part::Whole))
                .collect(),
            pieces: pieces
                .iter()
                .map(|piece| Sizes::of(&piece.mesh, &piece.contact).listed())
                .collect(),
            meshes,
        })
    };
    let boards = assemblies.boards(id)?;
    if boards.is_empty() {
        let given = assemblies.names.given.get(&id).cloned();
        let taken = taken.iter().map(Shape::same).collect();
        return Ok(vec![bite(
            None,
            (id, given),
            taken,
            vec![body.mesh.clone()],
        )?]);
    }
    let within = |pieces: &[Shape], board: &[Shape]| -> Outcome<Vec<Shape>> {
        let pairs = pieces
            .iter()
            .flat_map(|piece| board.iter().map(move |board| (piece, board)));
        let pieces = pairs.map(|(piece, board)| piece.shared_with(board));
        Ok(pieces
            .collect::<Outcome<Vec<_>>>()?
            .into_iter()
            .flatten()
            .collect())
    };
    let mut bites = Vec::new();
    for board in boards {
        if within(&shared, &board.shapes)?.is_empty() {
            continue;
        }
        let meshes = board.shapes.iter().map(mesh_of).collect::<Result<_, _>>();
        let taken = within(taken, &board.shapes)?;
        bites.push(bite(
            Some(board.at),
            board.named,
            taken,
            meshes.map_err(explain)?,
        )?);
    }
    Ok(bites)
}

/// How far a body reaches in all of its pieces, as seen in a frame.
fn reach_in(frame: Frame, meshes: &[Mesh]) -> [DVec3; 2] {
    let points = meshes.iter().flat_map(|mesh| &mesh.vertices);
    let points = points.map(|vertex| frame.to_own(vertex.position.as_dvec3()));
    bounds_of(points).unwrap_or_default()
}

/// Whether what is `taken` out of a body comes out at the other side of it, all as seen in the frame
/// of the `tool`. Along some way the tool has to stick out at both ends, or just reach them. A round
/// one goes through along its own axis, and any other has to have the body all round it: a groove is
/// open along its length, but that is not what anyone means by going through.
fn goes_through(
    taken: [DVec3; 2],
    tool: [DVec3; 2],
    body: [DVec3; 2],
    about: Option<Axis>,
) -> bool {
    let outwards = |end: End, axis: Axis, of: [DVec3; 2]| {
        let at = of[end as usize][axis as usize];
        if end == End::Max { at } else { -at }
    };
    // How the end of one thing is to that of another.
    let beyond = |end, axis, one, other| {
        let by = outwards(end, axis, one) - outwards(end, axis, other);
        if by.abs() < CLOSE {
            Ordering::Equal
        } else {
            by.total_cmp(&0.0)
        }
    };
    let is_out = |axis| {
        End::ALL.into_iter().all(|end| {
            beyond(end, axis, tool, taken).is_gt() || beyond(end, axis, tool, body).is_ge()
        })
    };
    let is_enclosed = |axis| {
        End::ALL.into_iter().all(|end| {
            beyond(end, axis, tool, taken).is_eq() && beyond(end, axis, tool, body).is_lt()
        })
    };
    if let Some(about) = about {
        return is_out(about);
    }
    Axis::ALL.into_iter().any(|along| {
        let mut others = Axis::ALL.into_iter().filter(|axis| *axis != along);
        is_out(along) && others.all(is_enclosed)
    })
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use glam::Vec3;

    use super::super::modeler::Modeler;
    use super::super::protocol::{Boolean, KernelCommand, KernelResult, RowState};
    use super::*;
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::mirror::Mirror;
    use crate::viewport::rotation::Rotation;

    const TOOL: BodyId = BodyId(0);
    const FIRST: BodyId = BodyId(1);
    const SECOND: BodyId = BodyId(2);
    const COPY: BodyId = BodyId(9);
    const LAYER: DVec3 = DVec3::new(100.0, 100.0, 18.0);
    /// What a drill of 20 mm takes out of one layer.
    const HOLE: f64 = PI * 100.0 * 18.0;

    fn cuboid(body: BodyId, min: DVec3, size: DVec3) -> KernelCommand {
        KernelCommand::CreateBox {
            body,
            min,
            size,
            color: Vec3::splat(0.4),
        }
    }

    /// Something 20 mm across, standing upright.
    fn drill(at: DVec3, length: f64) -> KernelCommand {
        KernelCommand::CreateCylinder {
            body: TOOL,
            base: at,
            height: DVec3::Z * length,
            radius: 10.0,
            color: Vec3::X,
        }
    }

    fn layer(number: u32) -> KernelCommand {
        let up = f64::from(number - 1) * LAYER.z;
        cuboid(BodyId(number), DVec3::Z * up, LAYER)
    }

    fn merge(tools: &[BodyId]) -> KernelCommand {
        KernelCommand::BooleanOp {
            body: FIRST,
            tools: tools.into(),
            operation: Boolean::Union,
        }
    }

    fn modeler(edits: impl IntoIterator<Item = KernelCommand>) -> Modeler {
        let mut modeler = Modeler::default();
        for edit in edits {
            assert_done(&modeler.execute(edit));
        }
        modeler
    }

    fn assert_done(result: &KernelResult) {
        let is_refused = matches!(
            result,
            KernelResult::KernelError { .. } | KernelResult::PartRefused { .. }
        );
        assert!(!is_refused, "{result:?}");
    }

    fn checked(modeler: &mut Modeler, clearance: Option<f64>, left_out: &[CutSite]) -> CutChecked {
        let plan = CutPlan {
            cutter: TOOL,
            clearance,
            left_out: left_out.into(),
        };
        match modeler.execute(KernelCommand::CheckCut(plan)) {
            KernelResult::CutChecked(checked) => *checked,
            other => panic!("{other:?}"),
        }
    }

    /// Cuts all that was found, but for what is left out.
    fn cut(modeler: &mut Modeler, clearance: Option<f64>, left_out: &[usize]) {
        let bites = checked(modeler, clearance, &[])
            .bites
            .into_iter()
            .enumerate();
        let kept = bites.filter(|(index, _)| !left_out.contains(index));
        let cut = KernelCommand::CutWith(CutOut {
            cutter: TOOL,
            from: kept.map(|(_, bite)| bite.site).collect(),
            clearance,
            drawn: None,
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        });
        assert_done(&modeler.execute(cut));
    }

    fn volume(modeler: &Modeler, body: BodyId) -> f64 {
        modeler.body(body).expect("there").shape.solid.volume()
    }

    fn assert_close(a: f64, b: f64) {
        assert!((a - b).abs() < 1e-6 * b.abs().max(1.0), "{a} {b}");
    }

    #[test]
    fn a_drill_goes_through_two_boards_in_one_step_and_is_used_up() {
        let beside = cuboid(BodyId(3), DVec3::X * 100.0, LAYER);
        let drill = drill(DVec3::new(50.0, 50.0, -5.0), 60.0);
        let mut modeler = modeler([layer(1), layer(2), beside, drill]);
        let found = checked(&mut modeler, None, &[]);
        let sites: Vec<_> = found.bites.iter().map(|bite| bite.site.body).collect();
        assert_eq!(sites, [FIRST, SECOND]);
        assert_eq!(found.refused, None);
        for bite in &found.bites {
            let sizes = bite.pieces[0].iter().flatten().map(|size| size.length);
            assert!(sizes.map(f64::round).eq([20.0, 18.0]), "{:?}", bite.pieces);
            assert!(bite.is_through && !bite.outline.is_empty());
        }
        let whole = volume(&modeler, FIRST);
        cut(&mut modeler, None, &[]);
        let volumes = |modeler: &Modeler| [FIRST, SECOND].map(|body| volume(modeler, body));
        for left in volumes(&modeler) {
            assert_close(left, whole - HOLE);
        }
        assert!(modeler.body(TOOL).is_none());
        // The hole looks like the board, not like the drill.
        let vertices = &modeler.body(FIRST).expect("there").mesh.vertices;
        assert!(
            vertices
                .iter()
                .all(|vertex| vertex.color == vertices[0].color)
        );
        assert_done(&modeler.execute(KernelCommand::Undo));
        assert_eq!(volumes(&modeler), [whole; 2]);
        assert!(modeler.body(TOOL).is_some());
        assert_done(&modeler.execute(KernelCommand::Redo));
        assert_close(volumes(&modeler)[1], whole - HOLE);
    }

    #[test]
    fn a_shelf_that_stays_has_room_on_each_side_and_shaves_nothing_that_it_only_touches() {
        let side = cuboid(FIRST, DVec3::ZERO, DVec3::new(18.0, 300.0, 400.0));
        let shelf = |body, up: f64| {
            let min = DVec3::new(12.0, 10.0, up);
            cuboid(body, min, DVec3::new(300.0, 280.0, 18.0))
        };
        let post = cuboid(BodyId(3), DVec3::new(18.0, 0.0, 118.0), DVec3::splat(50.0));
        let mut modeler = modeler([side, shelf(TOOL, 100.0), post]);
        let whole = [TOOL, FIRST, BodyId(3)].map(|body| volume(&modeler, body));
        let found = checked(&mut modeler, Some(0.2), &[]);
        assert_eq!(found.bites.len(), 1);
        assert!(!found.bites[0].is_through, "it stops in the board");
        let mut sizes: Vec<_> = found.bites[0].pieces[0]
            .iter()
            .flatten()
            .map(|size| size.length)
            .collect();
        sizes.sort_by(f64::total_cmp);
        for (size, expected) in sizes.into_iter().zip([6.2, 18.4, 280.4]) {
            assert!((size - expected).abs() < 1e-4, "{size} {expected}");
        }
        cut(&mut modeler, Some(0.2), &[]);
        assert_close(volume(&modeler, TOOL), whole[0]);
        assert_close(volume(&modeler, FIRST), whole[1] - 6.2 * 280.4 * 18.4);
        assert_close(volume(&modeler, BodyId(3)), whole[2]);
    }

    #[test]
    fn what_fills_a_slot_is_not_part_of_the_board_any_more() {
        const BACK: BodyId = BodyId(4);
        let side = cuboid(FIRST, DVec3::ZERO, DVec3::new(18.0, 100.0, 100.0));
        let back = cuboid(BACK, DVec3::Y * 100.0, DVec3::new(18.0, 18.0, 100.0));
        let min = DVec3::new(12.0, 0.0, 40.0);
        let shelf = cuboid(TOOL, min, DVec3::new(100.0, 100.0, 18.0));
        let turned = KernelCommand::RotateBody {
            body: FIRST,
            rotation: Rotation::new(Axis::Z, 90.0, None).expect("a turn"),
        };
        // A slot in a side on its own, or in one that is merged with the back already. Then the shelf is
        // merged into its slot, and a bolt goes through the side into the end of the shelf.
        for tools in [&[][..], &[BACK]] {
            let first = (!tools.is_empty()).then(|| merge(tools));
            let edits = [side.clone(), back.clone(), shelf.clone()];
            let mut modeler = modeler(edits.into_iter().chain(first));
            cut(&mut modeler, Some(0.0), &[]);
            assert_done(&modeler.execute(merge(&[TOOL])));
            let bolt = |across: DVec3, along: DVec3| KernelCommand::CreateCylinder {
                body: TOOL,
                base: across - along * 5.0,
                height: along * 35.0,
                radius: 5.0,
                color: Vec3::X,
            };
            assert_done(&modeler.execute(bolt(DVec3::new(0.0, 50.0, 49.0), DVec3::X)));
            let deep = |bite: &Bite| {
                let sizes = bite.pieces[0].iter().flatten();
                let round = |size: &crate::viewport::sizes::Listed| size.length.round();
                let mut sizes: Vec<_> = sizes.map(round).collect();
                sizes.sort_by(|a, b| b.total_cmp(a));
                sizes
            };
            let found = checked(&mut modeler, None, &[]).bites;
            let sizes: Vec<_> = found.iter().map(deep).collect();
            assert_eq!(sizes, [[12.0, 10.0], [18.0, 10.0]], "{tools:?}");
            // Without the shelf, only what is left of the side is cut.
            let whole = volume(&modeler, FIRST);
            cut(&mut modeler, None, &[1]);
            assert_close(volume(&modeler, FIRST), whole - PI * 25.0 * 12.0);
            // The slot goes along with the side.
            assert_done(&modeler.execute(turned.clone()));
            let bounds = modeler.body(FIRST).expect("there").contact.bounds;
            let middle = bounds[0].midpoint(bounds[1]);
            // Clear of the hole that there is already.
            let at = DVec3::new(middle.x + 25.0, bounds[0].y, 49.0);
            assert_done(&modeler.execute(bolt(at, DVec3::Y)));
            let found = checked(&mut modeler, None, &[]).bites;
            assert_eq!(deep(&found[0]), [12.0, 10.0]);
        }
    }

    #[test]
    fn any_board_of_a_merged_body_can_be_left_out_however_that_was_turned_or_copied() {
        let turn = |body, axis, degrees| KernelCommand::RotateBody {
            body,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let layers = (1..=3).map(layer);
        let mut modeler = modeler(layers.chain([
            merge(&[SECOND, BodyId(3)]),
            turn(FIRST, Axis::Z, 30.0),
            KernelCommand::DuplicateBody {
                body: COPY,
                of: FIRST,
                by: DVec3::X * 400.0,
            },
            drill(DVec3::new(50.0, 50.0, -5.0), 70.0),
        ]));
        let whole = volume(&modeler, FIRST);
        cut(&mut modeler, None, &[0, 2]);
        assert_close(volume(&modeler, FIRST), whole - HOLE);

        assert_done(&modeler.execute(drill(DVec3::new(450.0, 50.0, -5.0), 70.0)));
        // Lying on its side, the drill meets the layers one beside the other.
        for body in [TOOL, COPY] {
            assert_done(&modeler.execute(turn(body, Axis::X, 90.0)));
        }
        cut(&mut modeler, None, &[1]);
        assert_close(volume(&modeler, COPY), whole - 2.0 * HOLE);
    }

    #[test]
    fn one_board_of_a_mirrored_merged_body_can_be_cut_where_the_mirror_put_it() {
        // The middle layer sticks out to one side, so that it matters which way round they are.
        let middle = cuboid(
            SECOND,
            DVec3::new(0.0, 0.0, 18.0),
            DVec3::new(160.0, 100.0, 18.0),
        );
        for copy in [None, Some(COPY)] {
            let mirror = KernelCommand::MirrorBody {
                body: FIRST,
                copy,
                mirror: Mirror {
                    axis: Axis::X,
                    by: 400.0,
                },
            };
            let edits = [
                layer(1),
                middle.clone(),
                layer(3),
                merge(&[SECOND, BodyId(3)]),
            ];
            let drills = drill(DVec3::new(510.0, 50.0, -5.0), 70.0);
            let mut modeler = modeler(edits.into_iter().chain([mirror, drills]));
            let body = copy.unwrap_or(FIRST);
            let whole = volume(&modeler, body);
            let found = checked(&mut modeler, None, &[]).bites;
            assert_eq!(found.len(), 3, "{copy:?}");
            cut(&mut modeler, None, &[0, 2]);
            assert_close(volume(&modeler, body), whole - HOLE);
            // Only the middle one goes as far as this.
            assert_done(&modeler.execute(drill(DVec3::new(420.0, 50.0, -5.0), 70.0)));
            let found = checked(&mut modeler, None, &[]).bites;
            assert_eq!(found.len(), 1, "{copy:?}");
        }
    }

    #[test]
    fn a_hole_through_boards_of_different_wood_looks_like_each_of_them_inside() {
        let coat = |body, material| KernelCommand::SetMaterial {
            body,
            coat: Coat {
                material,
                along: Axis::X,
                called: Axis::X,
            },
        };
        let mut modeler = modeler([
            layer(1),
            layer(2),
            coat(FIRST, Material::Oak),
            coat(SECOND, Material::Pine),
            merge(&[SECOND]),
            drill(DVec3::new(50.0, 50.0, -5.0), 60.0),
        ]);
        cut(&mut modeler, None, &[]);
        let mesh = &modeler.body(FIRST).expect("there").mesh;
        let inside = mesh.vertices.iter().filter(|vertex| {
            let off = vertex.position.truncate() - glam::Vec2::splat(50.0);
            (off.length() - 10.0).abs() < 0.1 && vertex.normal.z.abs() < 0.1
        });
        let mut looks = [0; 2];
        for vertex in inside {
            let is_low = vertex.position.z < 17.9;
            let is_high = vertex.position.z > 18.1;
            let material = mesh.finishes[&vertex.face].material;
            assert!(!is_low || material == Material::Oak);
            assert!(!is_high || material == Material::Pine);
            looks[0] += usize::from(is_low);
            looks[1] += usize::from(is_high);
        }
        assert!(looks.iter().all(|count| *count > 0));
    }

    #[test]
    fn what_cannot_be_cut_says_why_and_leaves_everything_alone() {
        let whole = |body, min: f64, size: f64| cuboid(body, DVec3::splat(min), DVec3::splat(size));
        let slab = cuboid(
            TOOL,
            DVec3::new(-5.0, -5.0, 8.0),
            DVec3::new(120.0, 120.0, 2.0),
        );
        for (tool, reason) in [
            (slab, "separate pieces"),
            (whole(TOOL, -5.0, 200.0), "Nothing"),
        ] {
            let mut modeler = modeler([layer(1), tool]);
            let found = checked(&mut modeler, None, &[]);
            let (body, why) = found.refused.expect("not possible");
            assert!(body == FIRST && why.contains(reason), "{why}");
            let site = found.bites[0].site;
            let cut = KernelCommand::CutWith(CutOut {
                cutter: TOOL,
                from: vec![site],
                clearance: None,
                drawn: None,
                is_separate: false,
                reshaped: Vec::new(),
                rows: Vec::new(),
            });
            let result = modeler.execute(cut);
            assert!(matches!(result, KernelResult::KernelError { .. }));
            assert!(modeler.body(TOOL).is_some());
            // There is nothing wrong with cutting nothing.
            assert_eq!(checked(&mut modeler, None, &[site]).refused, None);
        }
        // Side by side is not overlapping.
        let mut modeler = modeler([layer(1), whole(TOOL, 100.0, 20.0)]);
        assert!(checked(&mut modeler, Some(5.0), &[]).bites.is_empty());
    }

    #[test]
    fn a_cut_is_done_again_after_a_change_before_it_and_rests_when_it_misses() {
        let slide = KernelCommand::MoveBody {
            body: TOOL,
            by: DVec3::ZERO,
        };
        let mut modeler = modeler([
            layer(1),
            layer(2),
            merge(&[SECOND]),
            drill(DVec3::new(50.0, 50.0, -5.0), 60.0),
            slide,
        ]);
        cut(&mut modeler, None, &[0]);
        let part = modeler.past().merged[&FIRST].parts[0].id;
        let wider = KernelCommand::ResizeBody {
            body: FIRST,
            size: crate::viewport::changes::Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 150.0,
            keeps_raised: true,
        };
        let change = |edit: KernelCommand| KernelCommand::ChangePart {
            whole: FIRST,
            part,
            edit: edit.into(),
        };
        assert_done(&modeler.execute(change(wider)));
        assert_close(volume(&modeler, FIRST), 250.0 * 100.0 * 18.0 - HOLE);

        let away = KernelCommand::MoveBody {
            body: FIRST,
            by: DVec3::Y * 500.0,
        };
        // Switching off what moved the board under the drill leaves nothing to cut.
        let far = drill(DVec3::new(50.0, 550.0, -5.0), 60.0);
        let mut modeler = super::tests::modeler([layer(1), away, far]);
        cut(&mut modeler, None, &[]);
        let step = modeler.past().rows[1].step;
        assert_done(&modeler.execute(KernelCommand::SwitchStep { step, on: false }));
        let state = &modeler.past().rows[3].state;
        assert!(
            matches!(state, RowState::Failed(why) if why.contains("overlap")),
            "{state:?}"
        );
        assert!(modeler.body(TOOL).is_some());
    }

    #[test]
    fn what_a_board_is_cut_from_is_as_large_as_before() {
        // It takes a corner of the end away all the way across.
        let end = cuboid(
            TOOL,
            DVec3::new(90.0, -5.0, -5.0),
            DVec3::new(20.0, 120.0, 60.0),
        );
        let mut modeler = modeler([layer(1), end]);
        cut(&mut modeler, None, &[]);
        assert_close(volume(&modeler, FIRST), 90.0 * 100.0 * 18.0);
        let past = modeler.past();
        let [board] = &*past.merged[&FIRST].boards else {
            panic!("one board");
        };
        assert!(board.size.abs_diff_eq(LAYER, 1e-6), "{}", board.size);
        assert!(
            past.merged[&FIRST].parts.is_empty(),
            "there is nothing to list"
        );
    }

    #[test]
    fn a_board_that_is_resized_after_it_was_cut_is_cut_from_its_new_size() {
        let mut modeler = modeler([layer(1), drill(DVec3::new(50.0, 50.0, -5.0), 70.0)]);
        cut(&mut modeler, None, &[]);
        assert_done(&modeler.execute(KernelCommand::ResizeBody {
            body: FIRST,
            size: Size::Along(Axis::X, End::Max),
            called: Axis::X,
            length: 140.0,
            keeps_raised: true,
        }));
        // The hole stays as it is. What it is cut from is told by the body itself from then on.
        assert_close(volume(&modeler, FIRST), 140.0 * 100.0 * 18.0 - HOLE);
        assert!(modeler.past().merged[&FIRST].is_resized);
        modeler.execute(KernelCommand::Undo);
        let past = modeler.past();
        let merged = &past.merged[&FIRST];
        assert!(!merged.is_resized && merged.boards[0].size.abs_diff_eq(LAYER, 1e-6));
    }

    #[test]
    fn only_a_hole_goes_through_and_a_groove_does_not() {
        let through = |tool: KernelCommand| {
            let mut modeler = modeler([layer(1), tool]);
            checked(&mut modeler, None, &[]).bites[0].is_through
        };
        assert!(through(drill(DVec3::new(50.0, 50.0, 0.0), 18.0)), "flush");
        assert!(
            !through(drill(DVec3::new(50.0, 50.0, 1.0), 40.0)),
            "1 mm left"
        );
        let slot = |min, size| cuboid(TOOL, min, size);
        let peg = slot(DVec3::new(40.0, 40.0, -5.0), DVec3::new(10.0, 10.0, 30.0));
        assert!(through(peg));
        for up in [8.0, 12.0] {
            let groove = slot(DVec3::new(-5.0, 40.0, up), DVec3::new(120.0, 10.0, 10.0));
            assert!(!through(groove), "a groove {up} mm up");
        }
    }
}
