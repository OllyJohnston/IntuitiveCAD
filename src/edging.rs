//! Rounding or bevelling the edges of a body, from asking for that until it is kept or put back.

use glam::DVec3;

use crate::kernel::protocol::BodyId;
use crate::mover::nearest_on_line;
use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::blends::{self, Blend, Blending, Border, EdgeRef, FlatEdge};
use crate::viewport::picking::Ray;

/// How large to start, as a share of the shortest way across the body.
const USUAL: f64 = 0.1;
/// The cosine of the angle between two lines from which one is seen too nearly end-on along the
/// other to be followed.
const END_ON: f64 = 0.9;
/// How finely the most that fits is told, in millimetres. Less is said rather than more.
const FINENESS: [f64; 3] = [0.1, 0.01, 0.001];

/// Edges of a body, as they are going to be. What goes round its faces comes as `borders`, each time
/// those of the body as it still is.
#[derive(Clone, Debug)]
pub struct Edging {
    pub body: BodyId,
    edges: Vec<EdgeRef>,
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
    /// Starts on one edge, if it can be rounded or bevelled, or with none chosen yet. `across` is the shortest way across the
    /// body.
    pub fn start(
        body: BodyId,
        borders: &[Border],
        edge: Option<EdgeRef>,
        blend: Blend,
        across: f64,
    ) -> Option<Self> {
        if let Some(edge) = edge {
            blends::edge_at(borders, edge)?;
        }
        let mut edging = Self {
            body,
            edges: edge.into_iter().collect(),
            blend,
            size: tidy(across * USUAL),
            held: None,
        };
        edging.make_fit(borders);
        Some(edging)
    }

    pub fn blend(&self) -> Blend {
        self.blend
    }

    pub fn size(&self) -> f64 {
        self.size
    }

    /// The edges chosen that are there, in the order that they were.
    pub fn edges(&self, borders: &[Border]) -> Vec<FlatEdge> {
        let edges = self.edges.iter();
        edges
            .filter_map(|&edge| blends::edge_at(borders, edge))
            .collect()
    }

    /// Adds an edge, or leaves out one that was chosen already.
    pub fn toggle(&mut self, borders: &[Border], edge: u32) {
        let Some(edge) = blends::ref_to(borders, edge) else {
            return;
        };
        let before = self.edges.len();
        self.edges.retain(|other| *other != edge);
        if self.edges.len() == before {
            self.edges.push(edge);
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
        is_possible.then(|| Blending {
            edges: self.edges.clone(),
            blend: self.blend,
            size: self.size,
        })
    }

    /// Where the new surface is halfway along the edge chosen last, to drag it by.
    pub fn dot(&self, borders: &[Border]) -> Option<DVec3> {
        let edge = blends::edge_at(borders, *self.edges.last()?)?;
        // Where there is no room for the size, it waits on what does fit.
        let size = self.size.min(self.most(borders));
        let deep = size * edge.depth(self.blend);
        Some(edge.middle() + edge.towards() * deep)
    }

    /// Takes hold of the dot.
    pub fn grab(&mut self, borders: &[Border], ray: Ray) {
        // That is where the dot is, whatever was typed.
        self.make_fit(borders);
        let edge = self.edges.last();
        let edge = edge.and_then(|&edge| blends::edge_at(borders, edge));
        let Some((edge, dot)) = edge.zip(self.dot(borders)) else {
            return;
        };
        // Along the way in, the pointer stays on the dot. Seen end-on that says nothing, and then one
        // of the faces beside the edge does better.
        let slant = |way: DVec3| way.dot(ray.direction).abs();
        let [inwards, first, second] = edge.ways(self.blend);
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
    use glam::DVec2;

    use super::*;
    use crate::snap::Step;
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
    fn edge(middle: [f64; 3]) -> u32 {
        let borders = borders();
        let mut edges = blends::flat_edges(&borders);
        let edge = edges.find(|edge| edge.middle() == DVec3::from(middle));
        edge.expect("such an edge").number
    }

    fn front() -> u32 {
        edge([50.0, 0.0, 20.0])
    }

    fn started(blend: Blend) -> Edging {
        let edge = blends::ref_to(&borders(), front()).expect("a name");
        Edging::start(BODY, &borders(), Some(edge), blend, 20.0).expect("can be done")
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
        let edge = blends::ref_to(&borders(), front()).expect("a name");
        assert!(Edging::start(BODY, &[], Some(edge), Blend::Round, 20.0).is_none());
    }

    #[test]
    fn it_can_start_before_any_edge_is_chosen() {
        let borders = borders();
        let edging = Edging::start(BODY, &borders, None, Blend::Bevel, 20.0);
        let mut edging = edging.expect("can be done");
        assert!(edging.blending(&borders).is_none());
        assert!(edging.dot(&borders).is_none());
        edging.toggle(&borders, front());
        let blending = edging.blending(&borders).expect("possible");
        assert_eq!((blending.edges.len(), blending.size), (1, 2.0));
    }

    #[test]
    fn a_click_adds_an_edge_and_another_leaves_it_out() {
        let borders = borders();
        let mut edging = started(Blend::Round);
        edging.set_size(15.0);
        let back = edge([50.0, 40.0, 20.0]);
        edging.toggle(&borders, back);
        assert_eq!(edging.edges(&borders).len(), 2);
        assert_eq!(edging.size(), 15.0, "there is room for both");
        // The two along the bottom have to share the front and the back with those.
        edging.toggle(&borders, edge([50.0, 0.0, 0.0]));
        assert!((edging.size() - 9.9).abs() < 1e-9, "{}", edging.size());
        edging.toggle(&borders, front());
        assert_eq!(edging.edges(&borders).len(), 2);
        edging.toggle(&borders, back);
        edging.toggle(&borders, edge([50.0, 0.0, 0.0]));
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
