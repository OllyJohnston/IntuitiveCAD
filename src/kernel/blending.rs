//! Rounding and bevelling edges, so that they keep their size whatever else becomes of the body.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ops::Range;
use std::sync::Arc;

use cadrum::Error;
use glam::{DMat3, DVec3};

use super::shape::{Outcome, Shape, check_length, explain};
use super::tessellator::{DETAIL, borders_of};
use crate::viewport::blends::{self, Blend, BlendRef, Blended, Blending, EdgeRef};
use crate::viewport::mesh::Mesh;

const NO_EDGE: &str = "That edge is no longer there.";
const TOO_LARGE: &str = "That is too large for these edges.";
const NO_ROOM: &str = "There would be no room left for its rounded or bevelled edges.";
const NO_BLEND: &str = "That rounding or bevel is no longer there.";
const NEEDED: &str = "Another rounding or bevel starts from this one. Remove that first.";
/// How far out, in millimetres, a surface may be without being wrong. The library is a little off
/// where surfaces of nearly the largest size run into one another.
const SLACK: f64 = 0.01;

/// What a body was before any of its edges were rounded or bevelled, and what was done to those.
pub struct Blends {
    pub sharp: Box<Shape>,
    /// In the order that they were done.
    pub all: Vec<Blended>,
}

impl Clone for Blends {
    fn clone(&self) -> Self {
        Self {
            sharp: Box::new(self.sharp.same()),
            all: self.all.clone(),
        }
    }
}

impl Blends {
    /// The same edges on a body that is only somewhere else, or `factor` times as big.
    pub fn on(
        &self,
        sharp: Shape,
        goes_to: impl Fn(DVec3) -> DVec3,
        turn: DMat3,
        factor: f64,
    ) -> Self {
        let all = self.all.iter().map(|blended| {
            let mut blended = blended.on(&goes_to, turn);
            blended.blending.size *= factor;
            blended
        });
        Self {
            sharp: Box::new(sharp),
            all: all.collect(),
        }
    }
}

/// Which one an edge was of those between the same faces, before these of them were taken.
fn place_at_first<'a>(edge: EdgeRef, taken: impl IntoIterator<Item = &'a u32>) -> u32 {
    let taken = taken.into_iter();
    taken.fold(edge.nth(), |place, taken| {
        place + u32::from(*taken <= place)
    })
}

/// What the edges and faces that something was done to are called, once other things are no longer
/// done before that.
#[derive(Default)]
struct Renames {
    /// The numbers of faces that are not there any more.
    gone: Vec<Range<u32>>,
    /// Which of the edges between two faces were no longer there by then, and which are not now. These
    /// are counted among all that there were at first.
    taken: HashMap<[u32; 2], [BTreeSet<u32>; 2]>,
}

impl Renames {
    /// Takes note of the edges that something was done to, as those were called then, or are now.
    fn take(&mut self, edges: &[EdgeRef], is_now: bool) {
        let at_first = edges.iter().map(|&edge| {
            let taken = self.taken.get(&edge.between());
            let taken = taken.map(|taken| &taken[usize::from(is_now)]);
            (
                edge.between(),
                place_at_first(edge, taken.into_iter().flatten()),
            )
        });
        for (between, place) in at_first.collect::<Vec<_>>() {
            self.taken.entry(between).or_default()[usize::from(is_now)].insert(place);
        }
    }

    /// What an edge is called now, unless it is not there any more.
    fn follow(&self, edge: EdgeRef) -> Option<EdgeRef> {
        let is_gone = |face: &u32| self.gone.iter().any(|gone| gone.contains(face));
        if edge.between().iter().any(is_gone) {
            return None;
        }
        let Some([then, now]) = self.taken.get(&edge.between()) else {
            return Some(edge);
        };
        let place = place_at_first(edge, then);
        let before = now.range(..place).count() as u32;
        (!now.contains(&place)).then(|| edge.with_nth(place - before))
    }
}

impl Blends {
    /// Does all of this again to a body with sharp edges, apart from what is to be done instead of one
    /// of them. Every face that comes out of it again keeps its number.
    fn again(&self, sharp: Shape, instead: Option<Instead>) -> Outcome<Shape> {
        // Those that came about by hollowing it out are numbered after all of these.
        let plain = sharp.hollowed.as_ref().map(|hollowed| &*hollowed.plain);
        let own_faces = plain.unwrap_or(&sharp).names.next_face();
        let ends = self.all.iter().map(|blended| blended.faces.end);
        let mut shape = sharp.same();
        shape.names.skip_faces(ends.max().unwrap_or(0));
        let mut renames = Renames::default();
        let mut all = Vec::new();
        for (index, was) in self.all.iter().enumerate() {
            let instead = instead.as_ref().filter(|instead| instead.index == index);
            let mut blending = was.blending.clone();
            match instead {
                Some(Instead { now: None, .. }) => {
                    renames.take(&was.run, false);
                    renames.gone.push(was.faces.clone());
                    continue;
                }
                Some(&Instead {
                    now: Some((blend, size)),
                    ..
                }) => {
                    blending = Blending {
                        blend,
                        size,
                        ..blending
                    }
                }
                None => {}
            }
            let edges = blending.edges.iter();
            blending.edges = edges.filter_map(|&edge| renames.follow(edge)).collect();
            if blending.edges.is_empty() {
                return Err(NEEDED.into());
            }
            let (mut next, mut blended) = shape.with_blend(&blending).map_err(|reason| {
                if instead.is_some() {
                    return reason;
                }
                log::debug!(reason; "Edges could not be blended again");
                NO_ROOM.into()
            })?;
            renames.take(&was.run, false);
            renames.take(&blended.run, true);
            if blended.faces.len() == was.faces.len() && was.faces.start >= own_faces {
                next.renumber(&blended.faces, was.faces.start);
                blended.faces = was.faces.clone();
            } else {
                renames.gone.push(was.faces.clone());
            }
            shape = next;
            all.push(blended);
        }
        if !all.is_empty() {
            let sharp = Box::new(sharp);
            shape.blended = Some(Self { sharp, all });
        }
        shape.check_walls()?;
        Ok(shape)
    }
}

/// What to do with something that was done to the edges of a body, instead of doing the same again.
struct Instead {
    index: usize,
    /// What to make of them, unless they are to be left sharp.
    now: Option<(Blend, f64)>,
}

impl Shape {
    /// Rounds edges by the numbers that they have now.
    pub fn fillet(&self, edges: &[u32], radius: f64) -> Outcome<Self> {
        let borders = borders_of(self);
        let edges = edges.iter();
        let edges = edges.map(|&edge| blends::ref_to(&borders, edge).ok_or(NO_EDGE));
        self.blend(&Blending {
            edges: edges.collect::<Result<_, _>>()?,
            blend: Blend::Round,
            size: radius,
        })
    }

    pub fn blend(&self, blending: &Blending) -> Outcome<Self> {
        let (shape, blended) = self.with_blend(blending)?;
        let mut blends = self.blended.clone().unwrap_or_else(|| Blends {
            sharp: Box::new(self.same()),
            all: Vec::new(),
        });
        blends.all.push(blended);
        let shape = Self {
            blended: Some(blends),
            ..shape
        };
        shape.check_walls()?;
        Ok(shape)
    }

    /// Gives edges that were rounded or bevelled another shape or size.
    pub fn reblend(&self, which: &BlendRef, blend: Blend, size: f64) -> Outcome<Self> {
        self.blended_anew(which, Some((blend, size)))
    }

    /// Makes edges that were rounded or bevelled sharp again.
    pub fn sharpen(&self, which: &BlendRef) -> Outcome<Self> {
        self.blended_anew(which, None)
    }

    fn blended_anew(&self, which: &BlendRef, now: Option<(Blend, f64)>) -> Outcome<Self> {
        let blends = self.blended.as_ref().ok_or(NO_BLEND)?;
        let index = blends::blend_at(&blends.all, which).ok_or(NO_BLEND)?;
        blends.again(blends.sharp.same(), Some(Instead { index, now }))
    }

    /// Changes the body as it was with all of its edges sharp, and then rounds and bevels those again.
    pub fn on_sharp(&self, change: impl FnOnce(&Self) -> Outcome<Self>) -> Outcome<Self> {
        match &self.blended {
            Some(blends) => blends.again(change(&blends.sharp)?, None),
            None => change(self),
        }
    }

    fn with_blend(&self, blending: &Blending) -> Outcome<(Self, Blended)> {
        let &Blending { blend, size, .. } = blending;
        check_length(size)?;
        if blending.edges.is_empty() {
            return Err("No edges were chosen.".into());
        }
        let borders = borders_of(self);
        let edges = blending.edges.iter();
        let edges = edges.map(|&at| blends::edge_at(&borders, at).ok_or(NO_EDGE));
        let edges = blends::with_runs(&borders, edges.collect::<Result<_, _>>()?);
        if size > blends::most(&borders, &edges, blend) {
            return Err(TOO_LARGE.into());
        }
        let names = edges.iter();
        let run = names.filter_map(|edge| blends::ref_to(&borders, edge.number));
        let run = run.collect();
        let edges = edges.iter().map(|edge| self.edge(edge.number));
        let edges = edges.collect::<Outcome<Vec<_>>>()?;
        let solid = match blend {
            Blend::Round => self.solid.fillet_edges(size, edges),
            Blend::Bevel => self.solid.chamfer_edges(size, edges),
        };
        let solid = solid.map_err(|error| match error {
            Error::Fillet(_) | Error::Chamfer(_) => TOO_LARGE.into(),
            error => explain(error),
        })?;
        let shape = self.becomes(solid);
        let kept: HashSet<_> = shape.names.faces.values().collect();
        // It may have taken all of a face away and still come out as something.
        if !self.names.faces.values().all(|face| kept.contains(face)) {
            return Err(TOO_LARGE.into());
        }
        let blended = Blended {
            blending: blending.clone(),
            run,
            faces: self.names.next_face()..shape.names.next_face(),
            before: Arc::new(borders),
        };
        Ok((shape, blended))
    }

    /// Checks that a body with blended edges is a proper one, by how it is drawn. The library can go
    /// wrong without saying so.
    pub fn check_blends(&self, mesh: &Mesh) -> Outcome<()> {
        let (Some(sharp), Some(reach)) = (&mesh.sharp, mesh.reach) else {
            return Ok(());
        };
        let [low, high] = sharp.contact.bounds;
        let is_inside = reach[0].cmpge(low - SLACK).all() && reach[1].cmple(high + SLACK).all();
        // As seen from close by, or little would be left of the difference.
        let from = low.midpoint(high);
        let volume: f64 = mesh
            .triangles()
            .map(|corners| corners.map(|corner| corner - from))
            .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
            .sum();
        let is_closed = (volume - self.solid.volume()).abs()
            <= self.solid.area() * (DETAIL.deflection_linear + SLACK);
        if is_inside && is_closed {
            return Ok(());
        }
        log::warn!(is_inside, is_closed; "Blended body came out wrong");
        Err(TOO_LARGE.into())
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::{PI, TAU};

    use cadrum::SurfaceKind;

    use super::super::protocol::Boolean;
    use super::super::shape::test_support::*;
    use super::super::tessellator::mesh_of;
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends::{Border, EdgeRef, sharp_edges};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::mirror::reflection;
    use crate::viewport::rotation::Rotation;

    const SIZE: DVec3 = DVec3::new(100.0, 40.0, 20.0);

    fn board() -> Shape {
        Shape::cuboid(DVec3::ZERO, SIZE, GREY).expect("a good box")
    }

    /// The edges whose middle passes a test, by name.
    fn edges(shape: &Shape, passes: impl Fn(DVec3) -> bool) -> Vec<EdgeRef> {
        let borders = borders_of(shape);
        let chosen = sharp_edges(&borders).filter(|edge| passes(edge.middle().at));
        let names = chosen.map(|edge| blends::ref_to(&borders, edge.number));
        names.collect::<Option<_>>().expect("all have names")
    }

    fn front(middle: DVec3) -> bool {
        middle.y == 0.0 && middle.z == SIZE.z
    }

    fn blending(edges: Vec<EdgeRef>, blend: Blend, size: f64) -> Blending {
        Blending { edges, blend, size }
    }

    fn blended(shape: &Shape, blend: Blend, size: f64, on: impl Fn(DVec3) -> bool) -> Shape {
        let blended = shape.blend(&blending(edges(shape, on), blend, size));
        let blended = blended.unwrap_or_else(|why| panic!("{blend:?} {size}: {why}"));
        let mesh = mesh_of(&blended).expect("can be drawn");
        assert_eq!(blended.check_blends(&mesh), Ok(()), "{blend:?} {size}");
        blended
    }

    fn assert_volume(shape: &Shape, expected: f64) {
        let volume = shape.solid.volume();
        let is_same = (volume - expected).abs() < expected * 1e-9;
        assert!(is_same, "{volume} instead of {expected}");
    }

    fn radii(shape: &Shape) -> Vec<f64> {
        let surfaces = shape.solid.iter_face().filter_map(|face| face.surface());
        let mut radii: Vec<_> = surfaces
            .filter_map(|surface| match surface.kind {
                SurfaceKind::Cylinder { radius } => Some((radius * 1e6).round() / 1e6),
                _ => None,
            })
            .collect();
        radii.sort_by(f64::total_cmp);
        radii
    }

    /// What a square edge loses for each millimetre of its length.
    fn lost(blend: Blend, size: f64) -> f64 {
        match blend {
            Blend::Round => size * size * (1.0 - PI / 4.0),
            Blend::Bevel => size * size / 2.0,
        }
    }

    #[test]
    fn one_edge_can_go_until_nothing_is_left_of_a_face_beside_it() {
        for blend in Blend::ALL {
            for size in [0.01, 5.0, 19.99] {
                let shape = blended(&board(), blend, size, front);
                assert_volume(&shape, 80_000.0 - 100.0 * lost(blend, size));
                assert_eq!(shape.names.faces.len(), 7, "{blend:?} {size}");
            }
            for size in [0.0, 20.0, 25.0, f64::NAN] {
                let refused = board().blend(&blending(edges(&board(), front), blend, size));
                assert!(refused.is_err(), "{blend:?} {size}");
            }
        }
    }

    #[test]
    fn all_the_edges_of_a_box_can_go_half_way_and_no_further() {
        let all = |_| true;
        for blend in Blend::ALL {
            let shape = blended(&board(), blend, 9.9, all);
            // Six sides, twelve edges and eight corners.
            assert_eq!(shape.names.faces.len(), 26, "{blend:?}");
            // This once came out larger than the box, without a word from the library.
            let refused = board().blend(&blending(edges(&board(), all), blend, 19.9));
            assert_eq!(refused.err().as_deref(), Some(TOO_LARGE), "{blend:?}");
        }
    }

    #[test]
    fn a_wedge_can_be_blended_as_far_as_its_angle_leaves_room_for() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[x, z]| DVec3::new(x, 0.0, z));
        let wedge = Shape::prism(&outline, DVec3::Y * 20.0, GREY).expect("a good wedge");
        let tip = |middle: DVec3| middle.x == 0.0;
        let borders = borders_of(&wedge);
        let edge: Vec<_> = sharp_edges(&borders)
            .filter(|edge| tip(edge.middle().at))
            .collect();
        // Half of the tip has a tangent of a third.
        for (blend, expected) in [(Blend::Round, 40.0 / 3.0), (Blend::Bevel, 40.0)] {
            let most = blends::most(&borders, &edge, blend);
            assert!((most - expected).abs() < 0.01, "{blend:?} {most}");
            blended(&wedge, blend, most - 0.01, tip);
        }
        assert_volume(&blended(&wedge, Blend::Bevel, 10.0, tip), 12_000.0 - 600.0);
    }

    #[test]
    fn the_inside_corner_of_a_bracket_is_filled_in() {
        let upright = DVec3::new(10.0, 40.0, 50.0);
        let upright = Shape::cuboid(DVec3::Z * 20.0, upright, GREY).expect("a good box");
        let bracket = board().combine(&[&upright], Boolean::Union);
        let bracket = bracket.expect("they touch");
        let inside = |middle: DVec3| middle.x == 10.0 && middle.z == 20.0;
        for blend in Blend::ALL {
            let filled = blended(&bracket, blend, 8.0, inside);
            assert_volume(&filled, 100_000.0 + 40.0 * lost(blend, 8.0));
        }
    }

    fn rod(middle: [f64; 3], radius: f64, height: f64) -> Shape {
        let rod = Shape::cylinder(DVec3::from(middle), DVec3::Z * height, radius, GREY);
        rod.expect("a good cylinder")
    }

    /// A square plate, 40 by 40 and 10 high, together with something else.
    fn plate(other: &Shape, operation: Boolean) -> Shape {
        let corner = DVec3::new(-20.0, -20.0, 0.0);
        let plate = Shape::cuboid(corner, DVec3::new(40.0, 40.0, 10.0), GREY);
        let plate = plate.expect("a good box");
        plate.combine(&[other], operation).expect("they fit")
    }

    #[test]
    fn rims_can_go_until_something_is_in_the_way_and_no_further() {
        let on = |height: f64| move |at: DVec3| at.z == height && at.truncate().length() < 10.1;
        let rims = |low: f64, high: f64| move |at: DVec3| on(low)(at) || on(high)(at);
        let hole = || plate(&rod([0.0, 0.0, -5.0], 10.0, 20.0), Boolean::Subtract);
        let boss = plate(&rod([0.0, 0.0, 5.0], 10.0, 20.0), Boolean::Union);
        let bump = plate(&rod([20.0, 0.0, 0.0], 10.0, 10.0), Boolean::Union);
        type On<'a> = &'a dyn Fn(DVec3) -> bool;
        let cases: [(&str, &Shape, On, usize, f64); 8] = [
            ("top", &rod([0.0; 3], 10.0, 20.0), &on(20.0), 1, 10.0),
            (
                "both",
                &rod([0.0; 3], 10.0, 20.0),
                &rims(0.0, 20.0),
                2,
                10.0,
            ),
            ("disc", &rod([0.0; 3], 10.0, 5.0), &rims(0.0, 5.0), 2, 2.5),
            ("foot of a boss", &boss, &on(10.0), 1, 10.0),
            ("hole", &hole(), &on(10.0), 1, 10.0),
            ("both ends of a hole", &hole(), &rims(0.0, 10.0), 2, 5.0),
            ("all round a bump", &bump, &|at| at.z == 10.0, 6, 5.0),
            ("bump", &bump, &|at| at.z == 10.0 && at.x > 21.0, 1, 10.0),
        ];
        for (what, shape, on, count, expected) in cases {
            let names = edges(shape, on);
            assert_eq!(names.len(), count, "{what}");
            let borders = borders_of(shape);
            let edges = names.iter().map(|at| blends::edge_at(&borders, *at));
            let edges: Vec<_> = edges.collect::<Option<_>>().expect("all there");
            for blend in Blend::ALL {
                let most = blends::most(&borders, &edges, blend);
                assert!((most - expected).abs() < 0.002, "{what} {blend:?}: {most}");
                // The library bulges out by the corners of a bump that has all but gone.
                let share = if what == "all round a bump" { 0.9 } else { 1.0 };
                let size = (most * share * 10.0).floor() / 10.0;
                let made = blended(shape, blend, size, on).names.faces.len();
                let least = shape.names.faces.len() + count;
                assert!(made >= least, "{what} {blend:?}: {made}");
                let refused = shape.blend(&blending(names.clone(), blend, most + 0.01));
                assert_eq!(refused.err().as_deref(), Some(TOO_LARGE), "{what}");
            }
        }
    }

    #[test]
    fn a_rounded_rim_takes_off_just_what_it_should() {
        let rod = rod([5.0, 6.0, 7.0], 10.0, 20.0);
        let whole = PI * 100.0 * 20.0;
        let top = |at: DVec3| at.z == 27.0;
        // What is under a slope or a quarter circle, all the way round where its middle goes.
        let bevel = lost(Blend::Bevel, 3.0) * TAU * (10.0 - 1.0);
        assert_volume(&blended(&rod, Blend::Bevel, 3.0, top), whole - bevel);
        let quarter = PI * 9.0 / 4.0 * TAU * (7.0 + 4.0 / PI);
        let square = 9.0 * TAU * 8.5;
        assert_volume(
            &blended(&rod, Blend::Round, 3.0, top),
            whole - square + quarter,
        );
    }

    #[test]
    fn an_edge_takes_along_what_it_runs_smoothly_on_into() {
        let slot = |height: f64| {
            let bar = Shape::cuboid(DVec3::ZERO, DVec3::new(30.0, 20.0, height), GREY);
            let end = rod([30.0, 10.0, 0.0], 10.0, height);
            bar.expect("a good box")
                .combine(&[&end], Boolean::Union)
                .expect("they touch")
        };
        let slot = slot(40.0);
        let one = |at: DVec3| at.z == 40.0 && at.y == 0.0;
        let all = |at: DVec3| at.z == 40.0 && at.x > 0.0;
        for blend in Blend::ALL {
            let from_one = blended(&slot, blend, 4.0, one);
            let from_all = blended(&slot, blend, 4.0, all);
            assert_volume(&from_one, from_all.solid.volume());
            let refused = slot.blend(&blending(edges(&slot, one), blend, 10.0));
            assert_eq!(refused.err().as_deref(), Some(TOO_LARGE));
        }
        assert_eq!(edges(&slot, one).len(), 1);
        assert_eq!(edges(&slot, all).len(), 3);
    }

    #[test]
    fn a_rim_keeps_its_size_and_its_name_whatever_becomes_of_the_body() {
        let rod = rod([0.0; 3], 10.0, 20.0);
        let shape = blended(&rod, Blend::Bevel, 3.0, |at| at.z == 20.0);
        let size = |size| shape.resize(&shape.own_box(), size, 50.0).expect("resized");
        let longer = size(Size::Along(Axis::Z, End::Max));
        assert_volume(&longer, PI * 100.0 * 50.0 - 4.5 * TAU * 9.0);
        let wider = size(Size::Diameter(Axis::Z));
        assert_volume(&wider, PI * 625.0 * 20.0 - 4.5 * TAU * 24.0);
        let turned = shape.rotated(
            Rotation {
                axis: Axis::X,
                degrees: 70.0,
                pivot: None,
                held: None,
                lifted: None,
            },
            shape.solid.center(),
        );
        let turned = turned.expect("turned");
        let longer = turned.resize(&turned.own_box(), Size::Along(Axis::Z, End::Min), 50.0);
        assert_volume(
            &longer.expect("resized"),
            PI * 100.0 * 50.0 - 4.5 * TAU * 9.0,
        );
    }

    #[test]
    fn a_leaning_body_is_just_as_high_as_its_rounded_or_bevelled_rims_let_it_be() {
        let rod = rod([0.0, 0.0, -10.0], 10.0, 20.0);
        for blend in Blend::ALL {
            let shape = blended(&rod, blend, 3.0, |at| at.z.abs() == 10.0);
            for degrees in [0.0, 20.0, 45.0, 71.3, 90.0, 133.0] {
                let turned = shape.rotated(
                    Rotation {
                        axis: Axis::X,
                        degrees,
                        pivot: None,
                        held: None,
                        lifted: None,
                    },
                    shape.solid.center(),
                );
                let mesh = mesh_of(&turned.expect("rotated")).expect("can be drawn");
                let (sin, cos) = f64::to_radians(degrees).sin_cos();
                let [across, along] = [sin.abs(), cos.abs()];
                let expected = match blend {
                    Blend::Round => (across + along) * 7.0 + 3.0,
                    Blend::Bevel => (across * 10.0 + along * 7.0).max(across * 7.0 + along * 10.0),
                };
                let contact = FloorContact::of(&mesh).expect("a body");
                let [low, high] = contact.bounds.map(|end| end.z);
                assert!((low + expected).abs() < 1e-6, "{blend:?} {degrees}: {low}");
                assert!(
                    (high - expected).abs() < 1e-6,
                    "{blend:?} {degrees}: {high}"
                );
                // It can lie on its slope as well as on its side.
                let lies_on_slope = blend == Blend::Bevel && degrees == 45.0;
                assert_eq!(mesh.undersides.iter().any(|[a, b]| a != b), lies_on_slope);
            }
        }
    }

    #[test]
    fn parts_of_one_rim_are_told_apart_however_the_body_is_turned() {
        // A slot across the top leaves two parts of the rim, between the same two faces.
        let slot = Shape::cuboid(
            DVec3::new(-2.0, -20.0, 15.0),
            DVec3::new(4.0, 40.0, 10.0),
            GREY,
        );
        let slotted =
            rod([0.0; 3], 10.0, 20.0).combine(&[&slot.expect("a box")], Boolean::Subtract);
        let slotted = slotted.expect("still one");
        let arcs = |at: DVec3| (at.z - 20.0).abs() < 1e-9 && at.x.abs() > 2.1;
        let names = edges(&slotted, arcs);
        // The library cuts one of them in two where it starts to go round the cylinder.
        assert_eq!(names.len(), 3);
        let borders = borders_of(&slotted);
        let turn = Rotation {
            axis: Axis::Z,
            degrees: 130.0,
            pivot: None,
            held: None,
            lifted: None,
        };
        let turned = slotted
            .rotated(turn, slotted.solid.center())
            .expect("turned");
        let after = borders_of(&turned);
        for name in names {
            let [before, after] = [&borders, &after]
                .map(|borders| blends::edge_at(borders, name).expect("there").middle().at);
            let middle = slotted.solid.center();
            let expected = middle + turn.matrix() * (before - middle);
            assert!(after.abs_diff_eq(expected, 1e-6), "{after} {expected}");
        }
    }

    fn resized(shape: &Shape, axis: Axis, end: End, length: f64) -> Shape {
        let resized = shape.resize(&shape.own_box(), Size::Along(axis, end), length);
        resized.unwrap_or_else(|why| panic!("{axis:?} {end:?}: {why}"))
    }

    #[test]
    fn every_side_can_still_be_moved_and_the_edge_stays_its_size() {
        for blend in Blend::ALL {
            let shape = blended(&board(), blend, 5.0, front);
            for (index, axis) in Axis::ALL.into_iter().enumerate() {
                for end in End::ALL {
                    let resized = resized(&shape, axis, end, 60.0);
                    let mut size = SIZE;
                    size[index] = 60.0;
                    let [min, max] = resized.reach();
                    assert!((max - min).abs_diff_eq(size, 1e-6), "{axis:?} {end:?}");
                    let lost = size.x * lost(blend, 5.0);
                    assert_volume(&resized, size.element_product() - lost);
                    // Nothing has a new number.
                    assert_eq!(numbers(&resized), numbers(&shape));
                }
            }
            let refused = shape.resize(&shape.own_box(), Size::Along(Axis::Z, End::Max), 4.0);
            assert_eq!(refused.err().as_deref(), Some(NO_ROOM));
        }
    }

    #[test]
    fn it_stays_so_after_moving_turning_scaling_and_copying() {
        let shape = blended(&board(), Blend::Round, 5.0, front);
        let turn = Rotation {
            axis: Axis::X,
            degrees: 30.0,
            pivot: None,
            held: None,
            lifted: None,
        };
        let by = DVec3::new(7.0, -90.0, 3.0);
        let turned = shape.rotated(turn, shape.solid.center()).expect("turned");
        let moved = turned.moved_by(by).expect("moved");
        let copy = moved.duplicate(by).expect("copied");
        let bounds = copy.reach();
        let scaled = copy.scaled(bounds, bounds[0], 2.0).expect("scaled");
        for (shape, factor) in [
            (shape, 1.0),
            (turned, 1.0),
            (moved, 1.0),
            (copy, 1.0),
            (scaled, 2.0),
        ] {
            assert_eq!(radii(&shape), [5.0 * factor]);
            let own = shape.own_box();
            let [min, max] = own.reach;
            assert!((max - min).abs_diff_eq(SIZE * factor, 1e-6));
            let after = resized(&shape, Axis::Y, End::Min, 70.0);
            assert_eq!(radii(&after), [5.0 * factor]);
            let volume = 100.0 * factor * (70.0 * 20.0 * factor - lost(Blend::Round, 5.0 * factor));
            assert_volume(&after, volume);
            // The far side has not moved.
            let far = |own: &crate::viewport::frame::OwnBox| own.corner([End::Max; 3]);
            assert!(far(&after.own_box()).abs_diff_eq(far(&own), 1e-6));
        }
    }

    #[test]
    fn edges_blended_one_after_the_other_all_come_back() {
        let first = blended(&board(), Blend::Bevel, 5.0, front);
        // An edge of the bevel itself, and one that ends at it.
        let second = blended(&first, Blend::Round, 1.0, |at| at.y == 0.0 && at.z == 15.0);
        let third = blended(&second, Blend::Round, 3.0, |at| {
            at.y == 40.0 && at.z == 20.0
        });
        let faces = third.names.faces.len();
        assert_eq!(faces, 9);
        assert_eq!(radii(&third), [1.0, 3.0]);
        let longer = resized(&third, Axis::X, End::Max, 150.0);
        let higher = resized(&longer, Axis::Z, End::Max, 30.0);
        assert_eq!(radii(&higher), [1.0, 3.0]);
        assert_eq!(higher.names.faces.len(), faces);
    }

    fn numbers(shape: &Shape) -> Vec<u32> {
        let mut numbers: Vec<_> = shape.names.faces.values().copied().collect();
        numbers.sort_unstable();
        numbers
    }

    /// The name of one of all the blends of a body.
    fn nth(shape: &Shape, index: usize) -> BlendRef {
        blends::blend_ref(&shape.blended.as_ref().expect("blended").all, index)
    }

    #[test]
    fn a_blend_gets_another_size_or_shape_in_its_place() {
        let first = blended(&board(), Blend::Bevel, 5.0, front);
        // The edge at the lower end of the bevel.
        let lower = |at: DVec3| at.y == 0.0 && at.z == 15.0;
        let both = blended(&first, Blend::Round, 1.0, lower);
        let larger = both
            .reblend(&nth(&both, 0), Blend::Bevel, 8.0)
            .expect("room");
        let expected = blended(&board(), Blend::Bevel, 8.0, front);
        let lower = |at: DVec3| at.y == 0.0 && at.z == 12.0;
        let expected = blended(&expected, Blend::Round, 1.0, lower);
        assert_volume(&larger, expected.solid.volume());
        assert_eq!(numbers(&larger), numbers(&both));
        let round = first
            .reblend(&nth(&first, 0), Blend::Round, 5.0)
            .expect("room");
        assert_volume(&round, 80_000.0 - 100.0 * lost(Blend::Round, 5.0));
        // Not larger than there is room for, nor if there is none left for the others.
        let refused = |size| both.reblend(&nth(&both, 0), Blend::Bevel, size).err();
        assert_eq!(refused(25.0).as_deref(), Some(TOO_LARGE));
        assert_eq!(refused(19.9).as_deref(), Some(NO_ROOM));
        // It stays so after another change.
        let longer = resized(&larger, Axis::X, End::Max, 150.0);
        assert_eq!(numbers(&longer), numbers(&both));
    }

    #[test]
    fn a_blend_can_be_taken_away_again() {
        let shape = blended(&board(), Blend::Round, 5.0, front);
        let made = shape.blended.as_ref().expect("blended").all[0]
            .faces
            .clone();
        let sharp = shape.sharpen(&nth(&shape, 0)).expect("sharp again");
        assert_volume(&sharp, 80_000.0);
        assert!(sharp.blended.is_none());
        assert!(shape.sharpen(&nth(&shape, 0)).is_ok(), "it is a new one");
        assert_eq!(
            sharp.sharpen(&nth(&shape, 0)).err().as_deref(),
            Some(NO_BLEND)
        );
        // A number that something had once is never given to anything else.
        let again = blended(&sharp, Blend::Round, 5.0, front);
        assert!(numbers(&again).iter().all(|face| !made.contains(face)));
    }

    #[test]
    fn one_that_others_start_from_cannot_be_taken_away_before_them() {
        let first = blended(&board(), Blend::Bevel, 5.0, front);
        let second = blended(&first, Blend::Round, 1.0, |at| at.y == 0.0 && at.z == 15.0);
        let back = blended(&second, Blend::Round, 3.0, |at| {
            at.y == 40.0 && at.z == 20.0
        });
        assert_eq!(back.sharpen(&nth(&back, 0)).err().as_deref(), Some(NEEDED));
        let without = back.sharpen(&nth(&back, 1)).expect("nothing needs it");
        assert_eq!(radii(&without), [3.0]);
        // What came after it still goes by the same number.
        let left: Vec<_> = numbers(&back)
            .into_iter()
            .filter(|face| *face != 7)
            .collect();
        assert_eq!(numbers(&without), left);
        let without = without
            .sharpen(&nth(&without, 0))
            .expect("not needed any more");
        assert_volume(&without, 80_000.0 - 100.0 * lost(Blend::Round, 3.0));
    }

    #[test]
    fn what_ran_round_a_rounded_corner_runs_round_a_sharp_one_instead() {
        let upright = |at: DVec3| at.z == 10.0;
        let top = |at: DVec3| at.z == SIZE.z;
        let shape = blended(&board(), Blend::Round, 5.0, upright);
        let shape = blended(&shape, Blend::Bevel, 3.0, top);
        let sharp = shape.sharpen(&nth(&shape, 0)).expect("sharp");
        assert_volume(
            &sharp,
            blended(&board(), Blend::Bevel, 3.0, top).solid.volume(),
        );
        let larger = shape
            .reblend(&nth(&shape, 0), Blend::Round, 9.0)
            .expect("room");
        let expected = blended(&board(), Blend::Round, 9.0, upright);
        let expected = blended(&expected, Blend::Bevel, 3.0, top);
        assert_volume(&larger, expected.solid.volume());
    }

    #[test]
    fn edges_with_the_same_name_in_turn_are_not_mistaken_for_one_another() {
        // The notch leaves two pieces of the edge at the front along the top.
        let notch = DVec3::new(40.0, -10.0, 15.0);
        let notch = Shape::cuboid(notch, DVec3::new(30.0, 20.0, 10.0), GREY).expect("a box");
        let notched = board()
            .combine(&[&notch], Boolean::Subtract)
            .expect("one body");
        let one = |at: DVec3| front(at) && at.x == 85.0;
        let other = |at: DVec3| front(at) && at.x == 20.0;
        let both = |first: f64, second: f64| {
            let shape = blended(&notched, Blend::Bevel, first, one);
            blended(&shape, Blend::Bevel, second, other)
        };
        let shape = both(2.0, 3.0);
        assert_eq!(
            edges(&notched, one),
            edges(&blended(&notched, Blend::Bevel, 2.0, one), other)
        );
        let volume = notched.solid.volume();
        let without = |index| shape.sharpen(&nth(&shape, index)).expect("sharp");
        assert_volume(&without(0), volume - 40.0 * 4.5);
        assert_volume(&without(1), volume - 30.0 * 2.0);
        let changed = |index| shape.reblend(&nth(&shape, index), Blend::Bevel, 4.0);
        assert_volume(&changed(0).expect("room"), both(4.0, 3.0).solid.volume());
        assert_volume(&changed(1).expect("room"), both(2.0, 4.0).solid.volume());
        // Once the first is gone, the second is where the first had been.
        let after = without(0).reblend(&nth(&without(0), 0), Blend::Bevel, 2.0);
        assert_volume(&after.expect("room"), volume - 40.0 * 2.0);
    }

    #[test]
    fn each_of_several_edges_between_the_same_faces_is_still_the_one_it_was_in_an_image() {
        let notch = Shape::cuboid(
            DVec3::new(40.0, -5.0, 5.0),
            DVec3::new(30.0, 60.0, 30.0),
            GREY,
        );
        let notched = board().combine(&[&notch.expect("a box")], Boolean::Subtract);
        let notched = notched.expect("one body");
        let slot = Shape::cuboid(
            DVec3::new(-2.0, -20.0, 15.0),
            DVec3::new(4.0, 40.0, 10.0),
            GREY,
        );
        let slotted =
            rod([0.0; 3], 10.0, 20.0).combine(&[&slot.expect("a box")], Boolean::Subtract);
        let slotted = slotted.expect("still one");
        let left = |at: DVec3| front(at) && at.x == 20.0;
        let right = |at: DVec3| front(at) && at.x == 85.0;
        let top = |at: DVec3| (at.z - 20.0).abs() < 1e-9;
        let one = |at: DVec3| top(at) && at.x > 2.1;
        let other = |at: DVec3| top(at) && at.x < -2.1;
        let shapes = [
            (
                &notched,
                [2.0, 3.0],
                [&left as &dyn Fn(DVec3) -> bool, &right],
                2.5,
            ),
            (&slotted, [2.0, 1.0], [&one, &other], 1.5),
        ];
        let shapes = shapes.map(|(shape, sizes, edges, size)| {
            let first = blended(shape, Blend::Bevel, sizes[0], edges[0]);
            (blended(&first, Blend::Round, sizes[1], edges[1]), size)
        });
        for (shape, size) in &shapes {
            for axis in Axis::ALL {
                let image = shape.mirrored(axis, 12.0).expect("not far");
                let changed = |shape: &Shape, index: usize| {
                    let which = nth(shape, index);
                    let sharp = shape.sharpen(&which).expect("sharp");
                    let larger = shape.reblend(&which, Blend::Bevel, *size).expect("room");
                    [sharp, larger]
                };
                for index in 0..2 {
                    let of_image = changed(&image, index).into_iter();
                    for (one, other) in of_image.zip(changed(shape, index)) {
                        assert_volume(&one, other.solid.volume());
                        let expected = other.mirrored(axis, 12.0).expect("not far").reach();
                        for (one, other) in one.reach().into_iter().zip(expected) {
                            assert!(one.abs_diff_eq(other, 1e-6), "{one} {other}");
                        }
                        assert_eq!(numbers(&one), numbers(&other));
                        let middle = |shape: &Shape| shape.solid.center();
                        let turn = reflection(axis);
                        let expected = turn * middle(&other) + axis.direction() * 24.0;
                        let found = middle(&one);
                        assert!(found.abs_diff_eq(expected, 1e-6), "{found} {expected}");
                    }
                }
            }
        }
    }

    #[test]
    fn edges_that_meet_can_be_blended_in_turn() {
        for blend in Blend::ALL {
            let top = blended(&board(), blend, 4.0, front);
            // What is left of the edge starts where the bevel ends.
            for size in [2.0, 3.9] {
                let both = blended(&top, blend, size, |at| at.x == 100.0 && at.y == 0.0);
                assert!(both.solid.volume() < top.solid.volume(), "{blend:?} {size}");
            }
        }
    }

    /// The lines round what came of one of the times that edges of a body were blended.
    fn outline(shape: &Shape, which: usize) -> Vec<[DVec3; 2]> {
        let faces = &shape.blended.as_ref().expect("blended").all[which].faces;
        let borders = borders_of(shape);
        let around = blends::around_all(&borders, faces);
        around.flat_map(Border::pieces).collect()
    }

    #[test]
    fn only_the_new_surface_is_outlined() {
        let size = 5.0;
        for (blend, end) in [(Blend::Round, PI / 2.0), (Blend::Bevel, 2.0_f64.sqrt())] {
            let lines = outline(&blended(&board(), blend, size, front), 0);
            let length: f64 = lines.iter().map(|[from, to]| from.distance(*to)).sum();
            let expected = 2.0 * (SIZE.x + end * size);
            assert!((length - expected).abs() < 0.1, "{blend:?}: {length}");
        }
    }

    #[test]
    fn each_surface_is_outlined_as_far_as_the_others_leave_it() {
        let rounded = blended(&board(), Blend::Round, 5.0, front);
        let end = |middle: DVec3| middle.x == SIZE.x && middle.z == SIZE.z;
        let both = blended(&rounded, Blend::Bevel, 3.0, end);
        let is_long = |[from, to]: &[DVec3; 2]| (from.x - to.x).abs() > SIZE.x / 2.0;
        assert!(!outline(&both, 1).iter().any(is_long), "that is the first");
        let first = outline(&both, 0);
        assert_eq!(first.iter().filter(|line| is_long(line)).count(), 2);
        // The bevel took something off the end of it, where there is nothing left to outline.
        for point in first.iter().flatten() {
            let off = (point.x - SIZE.x + 3.0) + (point.z - SIZE.z);
            assert!(off < 1e-6, "{point}");
        }
    }

    #[test]
    fn a_new_side_is_made_of_what_the_body_is() {
        let oak = Coat {
            material: Material::Oak,
            along: Axis::X,
            called: Axis::X,
        };
        let coated = |shape: &Shape| shape.coated(&shape.own_box(), oak).expect("coated");
        for blend in Blend::ALL {
            let before = blended(&coated(&board()), blend, 5.0, front);
            let after = coated(&blended(&board(), blend, 5.0, front));
            for shape in [before, after] {
                assert_eq!(shape.finishes.len(), 7, "{blend:?}");
                assert!(shape.is_of_a_piece());
                let resized = resized(&shape, Axis::X, End::Max, 60.0);
                assert_eq!(resized.finishes.len(), 7);
            }
        }
    }
}
