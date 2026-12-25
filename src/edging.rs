//! Rounding or bevelling the edges of a body, from asking for that until it is kept or put back.

use glam::DVec3;

use crate::kernel::protocol::BodyId;
use crate::mover::nearest_on_line;
use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::blends::{self, Blend, BlendRef, Blending, Border, EdgeRef, SharpEdge, Spot};
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::Ray;

/// How large to start, as a share of the shortest way across the body.
const USUAL: f64 = 0.1;
/// The cosine of the angle between two lines from which one is seen too nearly end-on along the
/// other to be followed.
const END_ON: f64 = 0.9;
/// How finely the most that fits is told, in millimetres. Less is said rather than more.
const FINENESS: [f64; 3] = [0.1, 0.01, 0.001];

/// Edges of a body, as they are going to be. What goes round its faces comes as `borders`, which are
/// those that [`Edging::borders`] finds.
#[derive(Clone, Debug)]
pub struct Edging {
    pub body: BodyId,
    /// What they were rounded or bevelled as, if that is to be changed.
    was: Option<(BlendRef, Blend, f64)>,
    edges: Vec<EdgeRef>,
    /// Where the last of those was chosen, for the dot to be near there.
    near: DVec3,
    blend: Blend,
    /// In millimetres.
    size: f64,
    held: Option<Held>,
}

/// The dot in the middle of the new surface being dragged.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The line that it is dragged along.
    from: DVec3,
    along: DVec3,
    /// How far along it each millimetre of the size goes.
    pace: f64,
    /// What to go back to.
    before: f64,
}

impl Edging {
    /// Starts on edges, if they can be rounded or bevelled, or with none chosen yet. `near` is where
    /// they were chosen, and `across` is the shortest way across the body.
    pub fn start(
        body: BodyId,
        borders: &[Border],
        edges: Vec<EdgeRef>,
        near: DVec3,
        blend: Blend,
        across: f64,
    ) -> Option<Self> {
        let is_there = |edge: &EdgeRef| blends::edge_at(borders, *edge).is_some();
        if !edges.iter().all(is_there) {
            return None;
        }
        let mut edging = Self {
            body,
            was: None,
            edges,
            near,
            blend,
            size: tidy(across * USUAL),
            held: None,
        };
        edging.make_fit(borders);
        Some(edging)
    }

    /// Starts on edges that were rounded or bevelled already, to change that. `near` is where that was
    /// clicked.
    pub fn change(body: BodyId, which: BlendRef, mesh: &Mesh, near: DVec3) -> Option<Self> {
        let blended = &mesh.blends[blends::blend_at(&mesh.blends, &which)?];
        let Blending { blend, size, .. } = blended.blending;
        Some(Self {
            body,
            was: Some((which, blend, size)),
            edges: blended.run.clone(),
            near,
            blend,
            size,
            held: None,
        })
    }

    /// What was rounded or bevelled before, if that is being changed.
    pub fn changes(&self) -> Option<&BlendRef> {
        self.was.as_ref().map(|(which, ..)| which)
    }

    /// Whether something that was rounded or bevelled before is still just the same.
    pub fn is_as_it_was(&self) -> bool {
        matches!(self.was, Some((_, blend, size)) if (blend, size) == (self.blend, self.size))
    }

    /// What goes round the faces of its body as they are without this.
    pub fn borders<'a>(&self, mesh: &'a Mesh) -> &'a [Border] {
        let Some(which) = self.changes() else {
            return &mesh.borders;
        };
        let index = blends::blend_at(&mesh.blends, which);
        index.map_or(&[], |index| &mesh.blends[index].before)
    }

    pub fn blend(&self) -> Blend {
        self.blend
    }

    pub fn size(&self) -> f64 {
        self.size
    }

    /// The edges chosen that are there, with those that they run on into.
    pub fn edges<'a>(&self, borders: &'a [Border]) -> Vec<SharpEdge<'a>> {
        let edges = self.edges.iter();
        let edges = edges.filter_map(|&edge| blends::edge_at(borders, edge));
        blends::with_runs(borders, edges.collect())
    }

    /// Adds an edge, or leaves out one that was chosen already, along with all that it runs on into.
    pub fn toggle(&mut self, borders: &[Border], edge: EdgeRef, near: DVec3) {
        let Some(at) = blends::edge_at(borders, edge) else {
            return;
        };
        let run = blends::with_runs(borders, vec![at]);
        let run = run
            .iter()
            .filter_map(|edge| blends::ref_to(borders, edge.number));
        let run: Vec<_> = run.collect();
        let before = self.edges.len();
        self.edges.retain(|other| !run.contains(other));
        if self.edges.len() == before {
            self.edges.push(edge);
            self.near = near;
        }
        self.make_fit(borders);
    }

    pub fn set_blend(&mut self, borders: &[Border], blend: Blend) {
        self.blend = blend;
        self.make_fit(borders);
    }

    /// Gives the edges a size, whether that is possible or not.
    pub fn set_size(&mut self, size: f64) {
        self.size = size;
    }

    fn make_fit(&mut self, borders: &[Border]) {
        self.size = self.size.min(self.most(borders)).max(SIZE_LIMITS.0);
    }

    /// The largest size that fits, if anything less than the largest of all does.
    pub fn most(&self, borders: &[Border]) -> f64 {
        let most = blends::most(borders, &self.edges(borders), self.blend);
        let shown = FINENESS.map(|fineness| (most / fineness).floor() * fineness);
        let shown = shown.into_iter().find(|shown| *shown > 0.0);
        shown.unwrap_or(most).min(SIZE_LIMITS.1)
    }

    /// Why the edges cannot have that size, in words for the user.
    pub fn objection(&self, borders: &[Border], unit: LengthUnit) -> Option<String> {
        let edges = self.edges(borders);
        if edges.is_empty() {
            return None;
        }
        let is_too_large = self.size > blends::most(borders, &edges, self.blend);
        is_too_large.then(|| {
            let most = unit.describe(self.most(borders));
            format!("There is no room for that. The most that fits is {most}.")
        })
    }

    /// What this does to the body, unless that is nothing or cannot be.
    pub fn blending(&self, borders: &[Border]) -> Option<Blending> {
        let edges = self.edges(borders);
        let is_possible = !edges.is_empty()
            && self.size >= SIZE_LIMITS.0
            && self.size <= blends::most(borders, &edges, self.blend);
        let edges = edges.iter();
        let edges = edges.filter_map(|edge| blends::ref_to(borders, edge.number));
        is_possible.then(|| Blending {
            edges: edges.collect(),
            blend: self.blend,
            size: self.size,
        })
    }

    /// The point of the edge chosen last that the dot belongs to.
    fn spot(&self, borders: &[Border]) -> Option<Spot> {
        let edge = blends::edge_at(borders, *self.edges.last()?)?;
        Some(edge.spot(self.near))
    }

    /// Where the new surface is at the edge chosen last, to drag it by.
    pub fn dot(&self, borders: &[Border]) -> Option<DVec3> {
        let spot = self.spot(borders)?;
        // Where there is no room for the size, it waits on what does fit.
        let size = self.size.min(self.most(borders));
        let deep = size * spot.depth(self.blend);
        Some(spot.at + spot.towards() * deep)
    }

    /// Takes hold of the dot.
    pub fn grab(&mut self, borders: &[Border], ray: Ray) {
        // That is where the dot is, whatever was typed.
        self.make_fit(borders);
        let Some((spot, dot)) = self.spot(borders).zip(self.dot(borders)) else {
            return;
        };
        // Along the way in, the pointer stays on the dot. Seen end-on that says nothing, and then one
        // of the faces beside the edge does better.
        let slant = |way: DVec3| way.dot(ray.direction).abs();
        let [inwards, first, second] = spot.ways(self.blend);
        let (along, pace) = if slant(inwards.0) < END_ON {
            inwards
        } else if slant(first.0) < slant(second.0) {
            first
        } else {
            second
        };
        self.held = Some(Held {
            from: nearest_on_line(dot, along, ray).unwrap_or(dot),
            along,
            pace,
            before: self.size,
        });
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Follows the pointer into the body, as far as there is room.
    pub fn drag(&mut self, borders: &[Border], ray: Ray, snap: Snap, unit: LengthUnit) {
        let Some(held) = self.held else {
            return;
        };
        let Some(aimed_at) = nearest_on_line(held.from, held.along, ray) else {
            return;
        };
        let by = (aimed_at - held.from).dot(held.along) / held.pace;
        self.size = snap.round(held.before + by, unit);
        self.make_fit(borders);
    }

    /// Lets go of the dot, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(held) = self.held.take().filter(|_| put_back) {
            self.size = held.before;
        }
    }
}

/// The largest of 1, 2, 5, 10 and so on that is no larger than this.
fn tidy(size: f64) -> f64 {
    let power = 10_f64.powf(size.log10().floor());
    let steps = [5.0, 2.0, 1.0].map(|step| step * power);
    let tidy = steps.into_iter().find(|step| *step <= size * (1.0 + 1e-9));
    tidy.unwrap_or(power)
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use glam::DVec2;

    use super::*;
    use crate::snap::Step;
    use crate::viewport::blends::Blended;
    use crate::viewport::camera::Camera;

    const BODY: BodyId = BodyId(4);
    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const SIZE: DVec3 = DVec3::new(100.0, 40.0, 20.0);
    const FREE: Snap = Snap {
        is_on: false,
        step: Step::Preset(1),
    };

    /// All that goes round the sides of a box, with 0 for the edge at the front along the top.
    fn borders() -> Vec<Border> {
        blends::test_support::box_borders(SIZE)
    }

    /// The edge whose middle is there, by number.
    fn edge(middle: [f64; 3]) -> EdgeRef {
        let borders = borders();
        let mut edges = blends::sharp_edges(&borders);
        let edge = edges.find(|edge| edge.middle().at == DVec3::from(middle));
        let number = edge.expect("such an edge").number;
        blends::ref_to(&borders, number).expect("a name")
    }

    fn front() -> EdgeRef {
        edge([50.0, 0.0, 20.0])
    }

    fn started(blend: Blend) -> Edging {
        let near = DVec3::ZERO;
        Edging::start(BODY, &borders(), vec![front()], near, blend, 20.0).expect("can be done")
    }

    #[test]
    fn it_starts_small_on_the_edge_that_was_clicked() {
        for blend in Blend::ALL {
            let edging = started(blend);
            assert_eq!((edging.blend(), edging.size()), (blend, 2.0));
            let blending = edging.blending(&borders()).expect("possible");
            assert_eq!((blending.edges.len(), blending.size), (1, 2.0));
            assert_eq!(edging.objection(&borders(), UNIT), None);
        }
        for (across, size) in [(1.0, 0.1), (40.0, 2.0), (99.0, 5.0), (1000.0, 100.0)] {
            assert!((tidy(across * USUAL) - size).abs() < 1e-12, "{across}");
        }
        assert!(Edging::start(BODY, &[], vec![front()], DVec3::ZERO, Blend::Round, 20.0).is_none());
    }

    #[test]
    fn it_can_start_before_any_edge_is_chosen() {
        let borders = borders();
        let edging = Edging::start(BODY, &borders, Vec::new(), DVec3::ZERO, Blend::Bevel, 20.0);
        let mut edging = edging.expect("can be done");
        assert!(edging.blending(&borders).is_none());
        assert!(edging.dot(&borders).is_none());
        edging.toggle(&borders, front(), DVec3::ZERO);
        let blending = edging.blending(&borders).expect("possible");
        assert_eq!((blending.edges.len(), blending.size), (1, 2.0));
    }

    #[test]
    fn a_click_adds_an_edge_and_another_leaves_it_out() {
        let borders = borders();
        let mut edging = started(Blend::Round);
        edging.set_size(15.0);
        let back = edge([50.0, 40.0, 20.0]);
        edging.toggle(&borders, back, DVec3::ZERO);
        assert_eq!(edging.edges(&borders).len(), 2);
        assert_eq!(edging.size(), 15.0, "there is room for both");
        // The two along the bottom have to share the front and the back with those.
        edging.toggle(&borders, edge([50.0, 0.0, 0.0]), DVec3::ZERO);
        assert!((edging.size() - 9.9).abs() < 1e-9, "{}", edging.size());
        edging.toggle(&borders, front(), DVec3::ZERO);
        assert_eq!(edging.edges(&borders).len(), 2);
        edging.toggle(&borders, back, DVec3::ZERO);
        edging.toggle(&borders, edge([50.0, 0.0, 0.0]), DVec3::ZERO);
        assert!(edging.blending(&borders).is_none(), "nothing is chosen");
        assert!(edging.dot(&borders).is_none());
        assert_eq!(edging.objection(&borders, UNIT), None);
    }

    #[test]
    fn a_size_with_no_room_for_it_says_what_there_is_room_for() {
        let borders = borders();
        let mut edging = started(Blend::Round);
        assert!((edging.most(&borders) - 19.9).abs() < 1e-9);
        edging.set_size(edging.most(&borders));
        assert!(edging.blending(&borders).is_some());
        edging.set_size(20.0);
        assert!(edging.blending(&borders).is_none());
        assert_eq!(
            edging.objection(&borders, UNIT).as_deref(),
            Some("There is no room for that. The most that fits is 19.9 mm.")
        );
    }

    #[test]
    fn the_dot_goes_where_it_is_dragged_and_no_further_than_fits() {
        let borders = borders();
        // From in front, and from along the way in, where that cannot be followed.
        for eye in [[50.0, -300.0, 60.0], [50.0, -250.0, 270.0]].map(DVec3::from) {
            let camera = Camera::looking_at(DVec3::new(50.0, 0.0, 20.0), eye);
            let ray = |point: DVec3| {
                let pixel = camera.pixel_of(point, VIEWPORT).expect("in front");
                camera.ray(pixel, VIEWPORT)
            };
            for blend in Blend::ALL {
                let mut edging = started(blend);
                let dot = edging.dot(&borders).expect("a dot");
                edging.grab(&borders, ray(dot));
                edging.drag(&borders, ray(dot), FREE, UNIT);
                assert!((edging.size() - 2.0).abs() < 1e-6, "{blend:?} {eye}");
                let held = edging.held.expect("held");
                let mut to = |size: f64, snap| {
                    let at = held.from + held.along * held.pace * (size - 2.0);
                    edging.drag(&borders, ray(at), snap, UNIT);
                    edging.size()
                };
                assert!((to(7.3, FREE) - 7.3).abs() < 1e-6, "{blend:?} {eye}");
                assert_eq!(to(7.3, Snap::default()) % 1.0, 0.0);
                assert!((to(35.0, FREE) - 19.9).abs() < 1e-9);
                assert_eq!(to(-3.0, FREE), SIZE_LIMITS.0);
                edging.let_go(true);
                assert_eq!(edging.size(), 2.0);
                // Too large a size to be typed does not have to be dragged back all the way.
                edging.set_size(60.0);
                let dot = edging.dot(&borders).expect("a dot");
                edging.grab(&borders, ray(dot));
                let held = edging.held.expect("held");
                let back = dot - held.along * held.pace;
                edging.drag(&borders, ray(back), FREE, UNIT);
                assert!((edging.size() - 18.9).abs() < 1e-6, "{}", edging.size());
                edging.let_go(false);
                assert!(!edging.is_held());
            }
        }
    }

    #[test]
    fn the_dot_of_a_rim_is_where_that_was_clicked() {
        let rod = blends::test_support::rod_borders(10.0, 20.0);
        let rims: Vec<_> = blends::around(&rod, 1).collect();
        assert_eq!(rims.len(), 2, "both ends of the round side");
        let top = blends::ref_to(&rod, 7).expect("a name");
        let near = DVec3::new(0.0, -30.0, 25.0);
        let edging = Edging::start(BODY, &rod, vec![top], near, Blend::Bevel, 20.0);
        let mut edging = edging.expect("can be done");
        let dot = edging.dot(&rod).expect("a dot");
        assert!(dot.abs_diff_eq(DVec3::new(0.0, -9.0, 19.0), 1e-9), "{dot}");
        assert_eq!(edging.most(&rod), 9.9);
        let bottom = blends::ref_to(&rod, 6).expect("a name");
        edging.toggle(&rod, bottom, DVec3::X * 40.0);
        let dot = edging.dot(&rod).expect("a dot");
        assert!(dot.abs_diff_eq(DVec3::new(9.0, 0.0, 1.0), 1e-9), "{dot}");
        assert_eq!(edging.edges(&rod).len(), 2);
    }

    #[test]
    fn what_was_rounded_before_starts_out_as_it_is() {
        let edges = vec![front()];
        let mut mesh = Mesh::default();
        mesh.blends.push(Blended {
            blending: Blending {
                edges: edges.clone(),
                blend: Blend::Bevel,
                size: 3.0,
            },
            run: edges,
            faces: 6..7,
            before: Arc::new(borders()),
        });
        let which = blends::blend_ref(&mesh.blends, 0);
        let edging = Edging::change(BODY, which.clone(), &mesh, DVec3::ZERO);
        let mut edging = edging.expect("it is there");
        let borders = edging.borders(&mesh);
        assert_eq!(
            borders.len(),
            24,
            "from before, when the edge was still there"
        );
        assert_eq!((edging.blend(), edging.size()), (Blend::Bevel, 3.0));
        assert!(edging.is_as_it_was() && edging.dot(borders).is_some());
        edging.set_size(8.0);
        assert!(!edging.is_as_it_was());
        assert_eq!(edging.blending(borders).expect("room").size, 8.0);
        assert!(Edging::change(BODY, which, &Mesh::default(), DVec3::ZERO).is_none());
    }

    #[test]
    fn the_dot_is_on_the_new_surface() {
        let borders = borders();
        let mut edging = started(Blend::Round);
        edging.set_size(10.0);
        let middle = DVec3::new(50.0, 10.0, 10.0);
        let dot = edging.dot(&borders).expect("a dot");
        assert!((dot.distance(middle) - 10.0).abs() < 1e-9);
        edging.set_blend(&borders, Blend::Bevel);
        let dot = edging.dot(&borders).expect("a dot");
        assert!(dot.abs_diff_eq(DVec3::new(50.0, 5.0, 15.0), 1e-9));
        edging.set_size(60.0);
        let dot = edging.dot(&borders).expect("a dot");
        assert!(
            dot.abs_diff_eq(DVec3::new(50.0, 9.95, 10.05), 1e-9),
            "{dot}"
        );
    }
}
