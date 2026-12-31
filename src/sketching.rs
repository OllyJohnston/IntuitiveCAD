//! Drawing a shape on a flat side of a body and pushing it in or pulling it out, from asking for that
//! until it is kept or given up.

pub mod changing;
pub mod outlining;
pub mod tracing;

use std::iter;

use glam::{DVec2, DVec3};

use self::changing::Original;
use self::outlining::{Outlining, Pick, Tracing};
use crate::digging::{Number, Outline};
use crate::kernel::protocol::{Boards, BodyId, CutOut, CutSite, KernelCommand, Plank};
use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::End;
use crate::viewport::drawing::{Drawing, Figure, Pull};
use crate::viewport::finish::Material;
use crate::viewport::measure::Measure;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::Ray;
use crate::viewport::polygon::{Polygon, Standing};
use crate::viewport::side::Side;
use crate::viewport::slot::{Slot, enters_box};
use crate::viewport::stock::Stock;
use crate::viewport::traced::Traced;

/// Lengths closer together than this many millimetres are the same. Meshes are in single precision.
const CLOSE: f64 = 1e-3;
/// How far in from its edges to look for what is behind a shape, as a share of it, so that what is
/// only beside it does not count.
const INSET: f64 = 1e-3;
/// How many places to look at along each side of a shape.
const LOOKS: usize = 5;
/// The most times that one line goes in or out of a body.
const MOST_CROSSINGS: usize = 64;
/// Into how many straight lines to draw a circle.
const ROUND: usize = 72;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Kind {
    #[default]
    Rectangle,
    Circle,
    /// A rectangle that is round at both ends of its longer way.
    Slot,
    /// One with equal sides.
    Polygon,
    /// Corner by corner.
    Outline,
}

/// How to draw, which is the same the next time.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Manner {
    pub kind: Kind,
    /// Whether anything but a circle or a polygon starts from its middle rather than from a corner.
    pub from_middle: bool,
    /// How many sides a polygon has, and whether there is a point at its foot rather than a flat side.
    pub sides: u32,
    pub has_point_down: bool,
}

impl Default for Manner {
    fn default() -> Self {
        Self {
            kind: Kind::default(),
            from_middle: false,
            // That of nuts and bolts.
            sides: 6,
            has_point_down: false,
        }
    }
}

impl Manner {
    /// Whether what is drawn this way always goes out from its middle.
    pub fn is_round_about(self) -> bool {
        matches!(self.kind, Kind::Circle | Kind::Polygon)
    }

    /// Whether it starts from its middle, and is measured to that.
    pub fn is_from_middle(self) -> bool {
        self.is_round_about() || (self.from_middle && self.kind != Kind::Outline)
    }

    /// The polygon this far across.
    pub fn polygon(self, across: f64) -> Polygon {
        Polygon {
            sides: self.sides,
            across,
            has_point_down: self.has_point_down,
        }
    }
}

/// What is behind a shape.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Behind {
    /// It has not been pushed in yet.
    Untouched,
    /// This much is left there.
    Leaves(f64),
    /// It comes out on the other side, but not everywhere.
    ThroughInPlaces,
    Through,
}

/// What becomes of the size of a piece that a shape stands out of, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Growth {
    /// It takes no larger piece than before.
    None,
    /// Only this has changed.
    Length(f64),
    Width(f64),
    Thickness(f64),
    /// More than one has: all of them, with the longest first.
    Sizes([f64; 3]),
}

/// A corner of the box around a shape, or for a circle or a polygon anywhere on it.
type Corner = [End; 2];

/// All of them, in order round it.
const CORNERS: [Corner; 4] = [
    [End::Min, End::Min],
    [End::Max, End::Min],
    [End::Max, End::Max],
    [End::Min, End::Max],
];

/// What the pointer is on.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Touch {
    /// Where a new shape would start.
    Blank,
    Shape,
    /// Something to change its size by, and the middle that it is moved away from or towards.
    Corner(DVec3, DVec3),
    /// A corner or a side of an outline.
    Edge(Pick),
}

/// What the pointer has hold of, with what there was before.
#[derive(Clone, Debug)]
struct Held {
    by: Hold,
    /// How far out from the side that was taken hold of, for what stands out to stay under the
    /// pointer.
    up: f64,
    before: State,
    /// What was cut then.
    chosen: Vec<CutSite>,
}

#[derive(Clone, Copy, Debug)]
enum Hold {
    /// A new shape that starts at `from`, once the pointer has gone from where it was pressed.
    New {
        from: DVec2,
        pressed: DVec2,
    },
    /// The shape itself, which was taken hold of here.
    Shape(DVec2),
    Corner(Corner),
    /// The next corner of an outline, which was pressed here.
    Place,
    /// A corner of an outline.
    Vertex(usize),
    /// A side of one, which was taken hold of here.
    Slide {
        side: usize,
        from: DVec2,
    },
    /// The arrow, this far out.
    Arrow(f64),
}

/// Where a ray meets the side, or what stands out of it.
#[derive(Clone, Copy, Debug)]
struct Met {
    /// What can be taken hold of there, unless that is where a new shape would start.
    hold: Option<Hold>,
    at: DVec2,
    /// How far out from the side that is.
    up: f64,
    /// How far along the ray.
    distance: f64,
}

/// All that is there to be changed.
#[derive(Clone, Debug, PartialEq)]
struct State {
    /// The lowest and the highest corner of the shape, once there is one. For a polygon they are those of
    /// a square about its middle, as wide as that is across.
    shape: Option<[DVec2; 2]>,
    /// The outline that is just as large, about the middle of that, if it is one.
    traced: Option<Traced>,
    /// Which corner each of those was before anything was changed, unless it was not there.
    origins: Vec<Option<usize>>,
    /// How far it goes out from the side, which is less than nothing into the body.
    pull: f64,
    /// Whether it is to stand out, as `pull` does not say that while there is none.
    is_out: bool,
    /// Whether it goes right through instead, however thick the body is there.
    is_through: bool,
    /// The edges that it is measured from.
    edges: [End; 2],
}

/// What there is of a body along a line that goes into it.
type Layers = Vec<[f64; 2]>;

pub struct Sketching {
    body: BodyId,
    /// The number of what will cut, for which there never is a body.
    cutter: BodyId,
    side: Side,
    /// Which way the foot of a polygon is on that.
    foot: DVec2,
    /// All of the body, as it was at the start.
    whole: Mesh,
    /// What that is made of, if it is all the same.
    pub made_of: Option<Material>,
    /// The boards that it was merged from, once the kernel has said.
    planks: Option<Vec<Plank>>,
    /// The piece that all of it takes, once it has said that too.
    stock: Option<Stock>,
    /// Those that are cut, starting with the one that is drawn on.
    chosen: Vec<CutSite>,
    /// Whether what stands out is a piece of its own.
    pub is_separate: bool,
    /// Where drawing began, or the menu was opened.
    near: DVec2,
    manner: Manner,
    state: State,
    held: Option<Held>,
    outlining: Outlining,
    /// Whether to start the other way than chosen for as long as something is held.
    is_swapped: bool,
    /// How near the pointer has to be to something, in millimetres on the side.
    reach: f64,
    /// What there is behind the shape, at several places on it.
    layers: Vec<Layers>,
    /// What there was before, unless this is a new shape.
    original: Option<Original>,
}

impl Sketching {
    /// Starts on a side of a body, near a place on that.
    pub fn start(
        (body, cutter): (BodyId, BodyId),
        side: Side,
        (whole, made_of): (Mesh, Option<Material>),
        near: DVec3,
        manner: Manner,
    ) -> Self {
        let [u, v, _] = side.ways();
        Self {
            body,
            cutter,
            near: DVec2::new(near.dot(u), near.dot(v)),
            foot: foot_of(&side),
            side,
            whole,
            made_of,
            planks: None,
            stock: None,
            chosen: Vec::new(),
            is_separate: false,
            manner,
            state: State {
                shape: None,
                traced: None,
                origins: Vec::new(),
                pull: 0.0,
                is_out: false,
                is_through: false,
                edges: [End::Min; 2],
            },
            held: None,
            outlining: Outlining::default(),
            is_swapped: false,
            reach: 0.0,
            layers: Vec::new(),
            original: None,
        }
    }

    pub fn body(&self) -> BodyId {
        self.body
    }

    pub fn side(&self) -> &Side {
        &self.side
    }

    /// Takes note of what the body was made from.
    pub fn hear(&mut self, boards: Boards) {
        self.stock = Some(boards.stock);
        self.planks = Some(boards.planks);
        self.choose_plank_at(self.near);
    }

    /// Takes note of how large something is on the side that the pointer can just be told apart from,
    /// and whether to start from the middle instead of a corner, or the other way round.
    pub fn look(&mut self, reach: f64, is_swapped: bool) {
        self.reach = reach;
        self.is_swapped = is_swapped;
    }

    /// Only cuts the board that is at a place on the side.
    fn choose_plank_at(&mut self, at: DVec2) {
        let whole = CutSite {
            body: self.body,
            board: None,
        };
        let under = self.plank_under(self.straight_at(at));
        // Without a board just there, the one that was drawn on before is as good as any.
        let site = match self.planks.as_deref() {
            None => None,
            Some([]) => Some(whole),
            Some([any, ..]) => {
                let any = self.chosen.is_empty().then_some(any);
                under.or(any).map(|plank| plank.site)
            }
        };
        if let Some(site) = site {
            self.chosen = vec![site];
        }
        self.look_behind();
    }

    fn plank_under(&self, ray: Ray) -> Option<&Plank> {
        let nearest = |plank: &Plank| {
            let hits = plank.meshes.iter().filter_map(|mesh| mesh.nearest_to(ray));
            hits.min_by(f64::total_cmp)
        };
        let planks = self.planks.iter().flatten();
        let hits = planks.filter_map(|plank| Some((plank, nearest(plank)?)));
        let first = hits.min_by(|(_, a), (_, b)| a.total_cmp(b));
        first.map(|(plank, _)| plank)
    }

    /// The boards that this is for. What stands out does so of only one.
    fn worked_on(&self) -> &[CutSite] {
        let count = if self.is_out() { 1 } else { usize::MAX };
        &self.chosen[..self.chosen.len().min(count)]
    }

    /// Cuts the board that a ray meets as well, or no longer does. The one drawn on stays.
    pub fn toggle(&mut self, ray: Ray) {
        if self.is_out() || self.is_tracing() {
            return;
        }
        let Some(site) = self.plank_under(ray).map(|plank| plank.site) else {
            return;
        };
        match self.chosen.iter().position(|other| *other == site) {
            Some(0) => return,
            Some(at) => _ = self.chosen.remove(at),
            None => self.chosen.push(site),
        }
        self.look_behind();
    }

    /// What the boards that this is for were made as, starting with the one drawn on. There are none unless
    /// the body was merged.
    pub fn named(&self) -> impl Iterator<Item = &(BodyId, Option<String>)> {
        self.worked_on().iter().filter_map(|site| {
            let mut planks = self.planks.iter().flatten();
            Some(&planks.find(|plank| plank.site == *site)?.named)
        })
    }

    /// Finds out what there is of all that is cut, from the shape inwards.
    fn look_behind(&mut self) {
        let Some(shape) = self.state.shape else {
            self.layers.clear();
            return;
        };
        let [min, max] = self.extent(shape);
        let meshes: Vec<_> = if self.named().next().is_none() {
            vec![&self.whole]
        } else {
            let planks = self.planks.iter().flatten();
            let planks = planks.filter(|plank| self.worked_on().contains(&plank.site));
            planks.flat_map(|plank| &plank.meshes).collect()
        };
        // What is cut may be much narrower than the shape.
        let points = meshes.iter().flat_map(|mesh| &mesh.vertices);
        let points = points.map(|vertex| self.side.lay(vertex.position.as_dvec3()));
        let nowhere = [DVec2::INFINITY, DVec2::NEG_INFINITY];
        let around = points.fold(nowhere, |[min, max], at| [min.min(at), max.max(at)]);
        let (low, high) = (min.max(around[0]), max.min(around[1]));
        if low.cmpge(high).any() {
            self.layers.clear();
            return;
        }
        let places = match self.traced() {
            Some(traced) => places_in(&traced, [low, high]),
            None => {
                let mut places = places_across([low, high]);
                places.retain(|at| self.is_in(shape, *at));
                places
            }
        };
        let layers = places.into_iter().map(|at| {
            let ray = Ray {
                origin: self.side.place(at, 0.0),
                direction: -self.side.out(),
            };
            let layers = meshes.iter().flat_map(|mesh| layers_along(mesh, ray));
            layers.collect()
        });
        self.layers = layers.collect();
    }

    /// How deep the shape has to go to come out on the other side everywhere, if there is anything of
    /// the body behind it.
    fn thickness(&self) -> Option<f64> {
        let ends = self.layers.iter().flatten().map(|[_, end]| *end);
        ends.max_by(f64::total_cmp)
    }

    pub fn behind(&self) -> Behind {
        let depth = self.depth();
        let is_in = !self.is_out() && depth > 0.0;
        let Some(thickness) = self.thickness().filter(|_| is_in) else {
            return Behind::Untouched;
        };
        if depth + CLOSE >= thickness {
            return Behind::Through;
        }
        let there = self.layers.iter().filter(|layers| !layers.is_empty());
        let left = there.map(|layers| {
            let left = layers
                .iter()
                .map(|[start, end]| (end - start.max(depth)).max(0.0));
            left.sum::<f64>()
        });
        match left.min_by(f64::total_cmp) {
            Some(least) if least > CLOSE => Behind::Leaves(least),
            _ => Behind::ThroughInPlaces,
        }
    }

    pub fn manner(&self) -> Manner {
        self.manner
    }

    /// Draws another way from now on. What was drawn stays as it is, but for a circle being round and a
    /// polygon having as many sides.
    pub fn set_manner(&mut self, manner: Manner) {
        let kind = self.manner.kind;
        self.manner = Manner { kind, ..manner };
        self.set_kind(manner.kind);
        self.look_behind();
    }

    /// Which ways the side goes and looks, and its middle.
    pub fn facing(&self) -> ([DVec3; 3], DVec3) {
        (self.side.ways(), self.side.place(self.side.middle(), 0.0))
    }

    pub fn has_shape(&self) -> bool {
        self.state.shape.is_some()
    }

    /// Whether numbers are measured to the middle of the shape, and that stays where it is.
    fn is_from_middle(&self) -> bool {
        self.manner.is_from_middle()
    }

    /// Whether what is being dragged goes out from the middle.
    fn grows_from_middle(&self) -> bool {
        let is_swapped = self.is_swapped && self.manner.kind != Kind::Outline;
        self.manner.is_from_middle() != (is_swapped && !self.manner.is_round_about())
    }

    fn set_kind(&mut self, kind: Kind) {
        if self.manner.kind == kind {
            return;
        }
        let before = self.manner.kind;
        self.forget_outline();
        if kind == Kind::Outline {
            self.outline_from(before);
        }
        self.manner.kind = kind;
        if let Some([min, max]) = &mut self.state.shape
            && self.manner.is_round_about()
        {
            let middle = min.midpoint(*max);
            let radius = (*max - *min).min_element() / 2.0;
            (*min, *max) = (middle - radius, middle + radius);
        }
        self.look_behind();
    }

    /// The ways that the middle of the shape is exactly on the middle of the side.
    pub fn centred(&self) -> Vec<Axis> {
        let Some([min, max]) = self.state.shape.filter(|_| !self.is_loose()) else {
            return Vec::new();
        };
        let off = min.midpoint(max) - self.side.middle();
        let mut ways: Vec<_> = (0..2).filter(|way| off[*way].abs() < CLOSE).collect();
        ways.sort_by_key(|way| self.side.called[*way] as usize);
        ways.into_iter().map(|way| self.side.called[way]).collect()
    }

    /// What there is to say of the shape, in the order to say it.
    pub fn numbers(&self) -> Vec<Number> {
        let mut called = self.side.called;
        called.sort_by_key(|axis| *axis as usize);
        let sizes = match self.manner.kind {
            Kind::Rectangle | Kind::Slot => called.map(Number::Size).to_vec(),
            Kind::Circle => vec![Number::Diameter],
            Kind::Polygon => vec![Number::Across, Number::Side],
            Kind::Outline if self.is_tracing() => return Vec::new(),
            Kind::Outline => self
                .picked_side()
                .map(|_| Number::Side)
                .into_iter()
                .collect(),
        };
        let distances = called.map(Number::Distance).into_iter();
        let distances = distances.filter(|_| !self.is_loose());
        sizes.into_iter().chain(distances).collect()
    }

    /// Whether it is to stand out of the side instead of going into it.
    pub fn is_out(&self) -> bool {
        self.state.is_out
    }

    /// Has it go the other way, as far as it did this way if there is so much to go into.
    pub fn set_out(&mut self, is_out: bool) {
        if is_out != self.is_out() {
            let depth = self.depth();
            self.turn(is_out);
            let deepest = self.depth_limits().1;
            self.set_depth(depth.min(deepest));
        }
    }

    /// Goes one way or the other from now on, starting level with the side.
    fn turn(&mut self, is_out: bool) {
        self.state = State {
            pull: 0.0,
            is_out,
            is_through: false,
            ..self.state.clone()
        };
        self.look_behind();
    }

    /// How far it goes the way that it does, as a number by itself. Inwards that is never further than
    /// there is anything to cut.
    pub fn depth(&self) -> f64 {
        let depth = self.state.pull.abs();
        match self.thickness().filter(|_| !self.is_out()) {
            Some(thickness) if self.state.is_through || depth > thickness => thickness,
            _ => depth,
        }
    }

    /// The same, but less than nothing into the body.
    fn out(&self) -> f64 {
        if self.is_out() {
            self.depth()
        } else {
            -self.depth()
        }
    }

    pub fn depth_limits(&self) -> (f64, f64) {
        let thickness = self.thickness().filter(|_| !self.is_out());
        (SIZE_LIMITS.0, thickness.unwrap_or(SIZE_LIMITS.1))
    }

    pub fn set_depth(&mut self, depth: f64) {
        if self.is_out() {
            self.state.pull = depth;
            return;
        }
        self.state.pull = -depth;
        self.state.is_through = self
            .thickness()
            .is_some_and(|thickness| depth + CLOSE >= thickness);
    }

    /// Whether there is anything for it to go through.
    pub fn can_go_through(&self) -> bool {
        !self.is_out() && self.thickness().is_some()
    }

    pub fn go_through(&mut self) {
        if let Some(thickness) = self.thickness().filter(|_| !self.is_out()) {
            self.set_depth(thickness);
        }
    }

    /// What becomes of the size of what it is drawn on, if it stands out as part of that.
    pub fn growth(&self) -> Option<Growth> {
        let drawing = self
            .drawing()
            .filter(|_| self.is_out() && !self.is_separate)?;
        let [on] = self.worked_on() else {
            return None;
        };
        let mut planks = self.planks.iter().flatten();
        let plank = planks.find(|plank| plank.site == *on);
        let stock = plank.map(|plank| plank.stock).or(self.stock)?;
        let [before, after] = [stock, stock.with(&drawing)].map(|stock| {
            let mut size = stock.size().to_array();
            size.sort_by(|a, b| b.total_cmp(a));
            size
        });
        let has_grown = |way: usize| after[way] - before[way] > CLOSE;
        Some(match [0, 1, 2].map(has_grown) {
            [false, false, false] => Growth::None,
            [true, false, false] => Growth::Length(after[0]),
            [false, true, false] => Growth::Width(after[1]),
            [false, false, true] => Growth::Thickness(after[2]),
            _ => Growth::Sizes(after),
        })
    }

    fn way(&self, called: Axis) -> usize {
        usize::from(self.side.called[0] != called)
    }

    /// The edge that a way is measured from, and how the numbers go up from there.
    fn edge(&self, way: usize) -> (f64, f64) {
        match self.state.edges[way] {
            End::Min => (self.side.reach[0][way], 1.0),
            End::Max => (self.side.reach[1][way], -1.0),
        }
    }

    /// What the distance from an edge is measured to.
    fn target(&self, [min, max]: [DVec2; 2], way: usize) -> f64 {
        if let Some(corner) = self.picked_corner() {
            return corner[way];
        }
        match self.state.edges[way] {
            _ if self.is_from_middle() => min.midpoint(max)[way],
            End::Min => min[way],
            End::Max => max[way],
        }
    }

    /// In millimetres.
    pub fn length(&self, number: Number) -> f64 {
        let Some([min, max]) = self.state.shape else {
            return 0.0;
        };
        match number {
            Number::Size(axis) => (max - min)[self.way(axis)],
            Number::Distance(axis) => {
                let way = self.way(axis);
                let (edge, inwards) = self.edge(way);
                (self.target([min, max], way) - edge) * inwards
            }
            Number::Side if self.manner.kind == Kind::Outline => {
                let side = self.traced().zip(self.picked_side());
                side.map_or(0.0, |(traced, side)| traced.length(side))
            }
            Number::Side => self.manner.polygon((max - min).x).side(),
            _ => (max - min).x,
        }
    }

    /// The least and the most that a number can be.
    pub fn limits(&self, number: Number) -> (f64, f64) {
        let [min, max] = self.side.reach;
        match number {
            // It may go over an edge, but not miss the side.
            Number::Distance(axis) => {
                let size = self.length(Number::Size(axis));
                (-size, (max - min)[self.way(axis)] + size)
            }
            Number::Side if self.manner.kind == Kind::Outline => SIZE_LIMITS,
            Number::Across => self.manner.polygon(0.0).limits(SIZE_LIMITS).across,
            Number::Side => self.manner.polygon(0.0).limits(SIZE_LIMITS).side,
            _ => SIZE_LIMITS,
        }
    }

    /// Gives a number another value. The middle stays where it is if things are measured to that, and
    /// otherwise the side nearest the edge.
    pub fn set(&mut self, number: Number, length: f64) {
        if self.manner.kind == Kind::Outline {
            self.untype(number);
            let by = length - self.length(number);
            let (way, by) = match number {
                Number::Distance(axis) => {
                    let way = self.way(axis);
                    (Some(way), by * self.edge(way).1)
                }
                _ => (None, by),
            };
            if self.set_picked(way, length, by) || way.is_none() {
                return;
            }
        } else if number == Number::Side {
            let polygon = self.manner.polygon(0.0).with_side(length);
            return self.set(Number::Across, polygon.across);
        }
        let by = length - self.length(number);
        let is_from_middle = self.is_from_middle();
        let Some([min, max]) = &mut self.state.shape else {
            return;
        };
        let way = match number {
            Number::Size(axis) | Number::Distance(axis) => usize::from(self.side.called[0] != axis),
            _ => 0,
        };
        let edge = self.state.edges[way];
        match number {
            Number::Distance(_) => {
                let by = if edge == End::Min { by } else { -by };
                min[way] += by;
                max[way] += by;
            }
            Number::Size(_) if is_from_middle => {
                min[way] -= by / 2.0;
                max[way] += by / 2.0;
            }
            Number::Size(_) => match edge {
                End::Min => max[way] += by,
                End::Max => min[way] -= by,
            },
            _ => {
                *min -= by / 2.0;
                *max += by / 2.0;
            }
        }
        self.look_behind();
    }

    /// Where the ray meets the side or what stands out of it, if that is where anything can be taken
    /// hold of.
    fn under(&self, ray: Ray) -> Option<Met> {
        let raised = self.state.shape.filter(|_| self.is_out());
        if let Some(met) = raised.and_then(|shape| self.raised_under(shape, ray)) {
            return Some(met);
        }
        let (at, distance) = self.side.met(ray)?;
        if self.is_tracing() {
            // It may go over the edges.
            return Some(Met {
                hold: Some(Hold::Place),
                at,
                up: 0.0,
                distance,
            });
        }
        let hold = self.state.shape.and_then(|shape| {
            let line = self.line_at(shape, at);
            line.or_else(|| self.is_in(shape, at).then_some(Hold::Shape(at)))
        });
        // A slip beside an outline must not lose that.
        let can_start = self.original.is_none() && self.manner.kind != Kind::Outline;
        let is_new = can_start && self.side.has(at);
        (hold.is_some() || is_new).then_some(Met {
            hold,
            at,
            up: 0.0,
            distance,
        })
    }

    /// Where the ray first meets a shape that stands out.
    fn raised_under(&self, shape: [DVec2; 2], ray: Ray) -> Option<Met> {
        let top = self.depth();
        let (over, distance) = self.met_at(ray, top)?;
        if let Some(line) = self.line_at(shape, over) {
            return Some(Met {
                hold: Some(line),
                at: over,
                up: top,
                distance,
            });
        }
        let (foot, _) = self.side.met(ray)?;
        let up = top * (1.0 - self.enters(shape, [over, foot])?);
        let (at, distance) = self.met_at(ray, up)?;
        Some(Met {
            hold: Some(Hold::Shape(at)),
            at,
            up,
            distance,
        })
    }

    /// What there is to change its size by at a place.
    fn line_at(&self, shape: [DVec2; 2], at: DVec2) -> Option<Hold> {
        if self.manner.kind == Kind::Outline {
            return self.edge_at(at, self.reach_on(shape));
        }
        self.corner_at(shape, at).map(Hold::Corner)
    }

    /// Where the ray meets what is level with the side, but this far out, and how far along that is.
    fn met_at(&self, ray: Ray, up: f64) -> Option<(DVec2, f64)> {
        let origin = ray.origin - self.side.out() * up;
        self.side.met(Ray { origin, ..ray })
    }

    /// How much of the way from one place to another there is before the shape, if that is met at all.
    fn enters(&self, [min, max]: [DVec2; 2], [from, to]: [DVec2; 2]) -> Option<f64> {
        if self.is_in([min, max], from) {
            return Some(0.0);
        }
        let (middle, slot) = rounded([min, max]);
        let enter = match self.manner.kind {
            Kind::Rectangle => enters_box([min, max], [from, to]),
            Kind::Circle | Kind::Slot => slot.enters([from - middle, to - middle]),
            Kind::Polygon => self
                .polygon_in([min, max])
                .enters([from - middle, to - middle]),
            Kind::Outline => self.traced()?.enters([from, to]),
        };
        enter.filter(|enter| (0.0..=1.0).contains(enter))
    }

    /// The polygon in the square of one, about its middle.
    fn polygon_in(&self, [min, max]: [DVec2; 2]) -> Standing {
        Standing {
            polygon: self.manner.polygon((max - min).x),
            foot: self.foot,
        }
    }

    /// As far as a shape goes each way.
    fn extent(&self, shape: [DVec2; 2]) -> [DVec2; 2] {
        if self.manner.kind != Kind::Polygon {
            return shape;
        }
        let middle = shape[0].midpoint(shape[1]);
        self.polygon_in(shape).bounds().map(|end| middle + end)
    }

    fn is_in(&self, [min, max]: [DVec2; 2], at: DVec2) -> bool {
        let (middle, slot) = rounded([min, max]);
        match self.manner.kind {
            Kind::Rectangle => at.cmpge(min).all() && at.cmple(max).all(),
            Kind::Circle | Kind::Slot => slot.off(at - middle) <= 0.0,
            Kind::Polygon => self.polygon_in([min, max]).off(at - middle) <= 0.0,
            Kind::Outline => self.traced().is_some_and(|traced| traced.has(at)),
        }
    }

    /// The corner of the box around it that a place is on, or for a circle or a polygon the nearest if
    /// that is on its line.
    fn corner_at(&self, [min, max]: [DVec2; 2], at: DVec2) -> Option<Corner> {
        let middle = min.midpoint(max);
        let end = |way: usize| {
            if at[way] < middle[way] {
                End::Min
            } else {
                End::Max
            }
        };
        let corner = [end(0), end(1)];
        let off = match self.manner.kind {
            Kind::Rectangle | Kind::Slot => at.distance(place_of(corner, [min, max])),
            Kind::Circle => (at.distance(middle) - (max - min).x / 2.0).abs(),
            Kind::Polygon => self.polygon_in([min, max]).off(at - middle).abs(),
            Kind::Outline => return None,
        };
        (off <= self.reach_on([min, max])).then_some(corner)
    }

    /// How near is near enough to a line. Of a shape that is very small there has to be something left to
    /// move it by.
    fn reach_on(&self, [min, max]: [DVec2; 2]) -> f64 {
        self.reach.min((max - min).min_element() / 4.0)
    }

    /// How far along the ray there is something to take hold of, or to draw on.
    pub fn grip_under(&self, ray: Ray) -> Option<f64> {
        self.under(ray).map(|met| met.distance)
    }

    /// What the pointer would take hold of there.
    pub fn touched(&self, ray: Ray) -> Option<Touch> {
        let Met { hold, at, up, .. } = self.under(ray)?;
        let middle = self.state.shape.map(|[min, max]| min.midpoint(max));
        Some(match hold.zip(middle) {
            Some((Hold::Corner(_), middle)) => {
                Touch::Corner(self.side.place(at, up), self.side.place(middle, up))
            }
            Some((Hold::Vertex(corner), _)) => Touch::Edge(Pick::Corner(corner)),
            Some((Hold::Slide { side, .. }, _)) => Touch::Edge(Pick::Side(side)),
            Some(_) => Touch::Shape,
            None => Touch::Blank,
        })
    }

    /// Takes hold of the shape or its arrow, or starts a new one.
    pub fn grab(&mut self, ray: Ray, is_on_arrow: bool, snap: Snap, unit: LengthUnit) {
        let by = if is_on_arrow {
            self.out_at(ray).map(|out| (Hold::Arrow(out), 0.0))
        } else {
            self.under(ray).map(|Met { hold, at, up, .. }| {
                let new = || Hold::New {
                    from: self.start_at(at, snap, unit),
                    pressed: at,
                };
                (hold.unwrap_or_else(new), up)
            })
        };
        self.state.pull = self.out();
        self.set_steps(snap, unit);
        self.aim(ray, snap, unit);
        match by {
            Some((Hold::Vertex(corner), _)) => self.pick(Some(Pick::Corner(corner))),
            Some((Hold::Slide { side, .. }, _)) => self.pick(Some(Pick::Side(side))),
            Some((Hold::Shape(_), _)) => self.pick(None),
            _ => {}
        }
        self.held = by.map(|(by, up)| Held {
            by,
            up,
            before: self.state.clone(),
            chosen: self.chosen.clone(),
        });
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Whether a new shape is being drawn, or the next corner of one placed.
    pub fn is_starting(&self) -> bool {
        let held = self.held.as_ref();
        held.is_some_and(|held| match held.by {
            Hold::New { .. } => held.before != self.state,
            Hold::Place => true,
            _ => false,
        })
    }

    /// Says that what was taken hold of was only clicked on, and returns whether there is a number to type
    /// next.
    pub fn click(&mut self) -> bool {
        match self.held.as_ref().map(|held| held.by) {
            Some(Hold::New { pressed, .. }) => {
                self.let_go(true);
                self.toggle(self.straight_at(pressed));
                false
            }
            Some(Hold::Place) => {
                self.let_go(false);
                true
            }
            Some(Hold::Vertex(_) | Hold::Slide { .. }) => true,
            _ => false,
        }
    }

    pub fn is_pulling(&self) -> bool {
        let held = self.held.as_ref();
        held.is_some_and(|held| matches!(held.by, Hold::Arrow(_)))
    }

    /// Whether a shape is being given another size, rather than moved.
    fn is_sizing(&self) -> bool {
        let by = self.held.as_ref().map(|held| held.by);
        matches!(by, Some(Hold::New { .. } | Hold::Corner(_)))
    }

    /// Where on the side the arrow goes out from, which is always on the shape.
    fn foot_of_arrow(&self, [min, max]: [DVec2; 2]) -> DVec2 {
        let traced = self.traced();
        traced.map_or_else(|| min.midpoint(max), |traced| traced.heart())
    }

    /// How far out along the arrow the ray comes nearest to that.
    fn out_at(&self, ray: Ray) -> Option<f64> {
        let [min, max] = self.state.shape?;
        let foot = self.side.place(self.foot_of_arrow([min, max]), 0.0);
        let out = self.side.out();
        let along = ray.direction.dot(out);
        let apart = 1.0 - along * along;
        let from = ray.origin - foot;
        let at = (from.dot(out) - from.dot(ray.direction) * along) / apart;
        (apart > CLOSE).then_some(at)
    }

    /// Where a shape starts that is begun at a place: on the middle or an edge of the side if that is
    /// near, or else in whole steps from its corner.
    fn start_at(&self, at: DVec2, snap: Snap, unit: LengthUnit) -> DVec2 {
        let [min, max] = self.side.reach;
        let middle = self.side.middle();
        let way = |way: usize| {
            let marks = [middle[way], min[way], max[way]];
            let step = min[way] + snap.round(at[way] - min[way], unit);
            self.pulled(at[way], &marks, snap).unwrap_or(step)
        };
        DVec2::new(way(0), way(1))
    }

    /// The nearest of these marks if that is near.
    fn pulled(&self, at: f64, marks: &[f64], snap: Snap) -> Option<f64> {
        let marks = marks.iter().copied().filter(|_| snap.is_on);
        let nearest = marks.min_by(|a, b| (a - at).abs().total_cmp(&(b - at).abs()))?;
        ((nearest - at).abs() <= self.reach).then_some(nearest)
    }

    /// Follows the pointer.
    pub fn drag(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        let Some(Held { by, up, before, .. }) = self.held.clone() else {
            return;
        };
        if let Hold::Arrow(from) = by {
            if let Some(out) = self.out_at(ray) {
                self.pull_to(before.pull + out - from, snap, unit);
            }
            return;
        }
        if let Hold::Place = by {
            self.aim(ray, snap, unit);
            return;
        }
        let Some((at, _)) = self.met_at(ray, up) else {
            return;
        };
        if let Hold::Vertex(_) | Hold::Slide { .. } = by {
            self.set_steps(snap, unit);
            self.reshape(by, &before, at);
            return;
        }
        let shape = match (by, before.shape) {
            (Hold::Shape(from), Some(shape)) => Some(self.moved(shape, at - from, snap, unit)),
            (Hold::Corner(corner), Some([min, max])) => {
                let opposite = corner.map(End::opposite);
                let from = if self.grows_from_middle() {
                    min.midpoint(max)
                } else {
                    place_of(opposite, [min, max])
                };
                self.sized(from, at, snap, unit)
            }
            (Hold::New { from, pressed }, _) if at.distance(pressed) > self.reach / 2.0 => {
                self.sized(from, at, snap, unit)
            }
            _ => None,
        };
        // Until there is any of a new one, the last stays.
        let shape = shape.or(before.shape);
        if shape == self.state.shape {
            return;
        }
        self.state = State { shape, ..before };
        self.measure_from_nearest();
        match by {
            // It may be another board that it is on now.
            Hold::New { pressed, .. } if self.worked_on().len() < 2 => {
                self.near = pressed;
                self.choose_plank_at(pressed);
            }
            _ => self.look_behind(),
        }
    }

    /// Has it go this far out, or in if that is less than nothing.
    fn pull_to(&mut self, out: f64, snap: Snap, unit: LengthUnit) {
        let by = snap.round(out, unit);
        // What is there already would no longer be the same thing if it went the other way.
        let can_turn = self.original.is_none();
        if can_turn && by != 0.0 && (by > 0.0) != self.is_out() {
            self.turn(by > 0.0);
        }
        let (least, farthest) = self.depth_limits();
        let least = if can_turn { 0.0 } else { least };
        let depth = if self.is_out() { out } else { -out };
        let through = self.pulled(depth, &[farthest], snap);
        let depth = through.unwrap_or(if self.is_out() { by } else { -by });
        self.set_depth(depth.clamp(least, farthest.max(least)));
    }

    /// A shape from one of its corners, or its middle, to where the pointer is. There is none of it if
    /// that is still the same.
    fn sized(&self, from: DVec2, to: DVec2, snap: Snap, unit: LengthUnit) -> Option<[DVec2; 2]> {
        let share = if self.grows_from_middle() { 2.0 } else { 1.0 };
        let [low, high] = self.side.reach;
        let across = |way: usize| {
            let marks = [low[way], high[way], self.side.middle()[way]];
            let off = match self.pulled(to[way], &marks, snap) {
                Some(mark) if (mark - from[way]).abs() > CLOSE => (mark - from[way]) * share,
                _ => snap.round((to - from)[way] * share, unit),
            };
            off.clamp(-SIZE_LIMITS.1, SIZE_LIMITS.1)
        };
        let round = match self.manner.kind {
            Kind::Circle => Some((from.distance(to) * 2.0, SIZE_LIMITS)),
            // The pointer stays on its outline.
            Kind::Polygon => {
                let polygon = self.polygon_in([DVec2::ZERO; 2]).through(to - from);
                Some((polygon.across, polygon.limits(SIZE_LIMITS).across))
            }
            Kind::Rectangle | Kind::Slot | Kind::Outline => None,
        };
        if let Some((across, (least, most))) = round {
            let across = snap.round(across, unit).min(most);
            let half = DVec2::splat(across / 2.0);
            return (across >= least).then_some([from - half, from + half]);
        }
        let size = DVec2::new(across(0), across(1));
        if size.abs().min_element() < SIZE_LIMITS.0 {
            return None;
        }
        Some(if self.grows_from_middle() {
            let half = size.abs() / 2.0;
            [from - half, from + half]
        } else {
            [from.min(from + size), from.max(from + size)]
        })
    }

    /// A shape moved about this far: onto the middle of the side or up to an edge if it comes near, or
    /// else for its distances to be whole steps.
    fn moved(&self, shape: [DVec2; 2], by: DVec2, snap: Snap, unit: LengthUnit) -> [DVec2; 2] {
        let [low, high] = self.side.reach;
        let [min, max] = shape.map(|end| end + by);
        let ends = self.extent([min, max]);
        let on = |way: usize| {
            let middle = min.midpoint(max)[way];
            let pulls = [
                (self.side.middle()[way], middle),
                (low[way], ends[0][way]),
                (high[way], ends[1][way]),
            ];
            let near = pulls.iter().filter_map(|(mark, own)| {
                let mark = self.pulled(*own, &[*mark], snap)?;
                Some(mark - own)
            });
            let near = near.min_by(|a, b| a.abs().total_cmp(&b.abs()));
            let (edge, inwards) = self.edge(way);
            let distance = (self.target([min, max], way) - edge) * inwards;
            near.unwrap_or_else(|| (snap.round(distance, unit) - distance) * inwards)
        };
        let on = DVec2::new(on(0), on(1));
        [min + on, max + on]
    }

    /// Measures from whichever edges are nearest by now.
    fn measure_from_nearest(&mut self) {
        if let Some([min, max]) = self.state.shape {
            let [low, high] = self.side.reach;
            self.state.edges = [0, 1].map(|way| {
                if (min - low)[way] <= (high - max)[way] + CLOSE {
                    End::Min
                } else {
                    End::Max
                }
            });
        }
    }

    /// Lets go of whatever is held, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        let held = self.held.take();
        if let Some(Hold::Place) = held.as_ref().map(|held| held.by) {
            if !put_back {
                self.trace(Tracing::Place);
            }
            return;
        }
        let is_wrong = self.end_reshaping();
        if let Some(Held { before, chosen, .. }) = held.filter(|_| put_back || is_wrong) {
            self.state = before;
            self.chosen = chosen;
            self.look_behind();
        }
    }

    /// The line onto a place on the side from just in front of that.
    fn straight_at(&self, at: DVec2) -> Ray {
        Ray {
            origin: self.side.place(at, 1.0),
            direction: -self.side.out(),
        }
    }

    /// What the shape looks like from straight ahead.
    fn figure(&self) -> Option<Figure> {
        let [min, max] = self.state.shape?;
        let size = max - min;
        Some(match self.manner.kind {
            Kind::Rectangle => Figure::Rectangle(size.to_array()),
            Kind::Circle => Figure::Circle {
                radius: size.x / 2.0,
            },
            Kind::Slot => Figure::Slot(size.to_array()),
            Kind::Polygon => Figure::Polygon(self.manner.polygon(size.x)),
            Kind::Outline => Figure::Outline(self.state.traced.clone()?),
        })
    }

    /// The slot that it is, if it is one.
    pub fn slot(&self) -> Option<Slot> {
        match self.figure()? {
            Figure::Slot(size) => Some(Slot::of(size.into())),
            Figure::Rectangle(_)
            | Figure::Circle { .. }
            | Figure::Polygon(_)
            | Figure::Outline(_) => None,
        }
    }

    /// Which ways the shape itself goes, which for a polygon is by its foot.
    fn drawn_ways(&self) -> [DVec3; 3] {
        let [u, v, out] = self.side.ways();
        if self.manner.kind != Kind::Polygon {
            return [u, v, out];
        }
        let up = -(u * self.foot.x + v * self.foot.y);
        [up.cross(out), up, out]
    }

    /// The shape as it is to be cut or added, once it goes anywhere at all.
    fn drawing(&self) -> Option<Drawing> {
        let [min, max] = self.state.shape.filter(|_| !self.is_wrong())?;
        let depth = self.depth();
        let pull = match self.behind() {
            Behind::Through => Pull::Through,
            _ if depth >= SIZE_LIMITS.0 => Pull::By(self.out()),
            _ => return None,
        };
        Some(Drawing {
            ways: self.drawn_ways(),
            middle: self.side.place(min.midpoint(max), 0.0),
            figure: self.figure()?,
            pull,
        })
    }

    /// What to ask of the kernel to have it cut or added, as soon as there is anything of it.
    pub fn command(&self) -> Option<KernelCommand> {
        if let Some(original) = &self.original {
            return self.asked_of(original);
        }
        if self.chosen.is_empty() {
            return None;
        }
        Some(KernelCommand::CutWith(CutOut {
            cutter: self.cutter,
            from: self.worked_on().to_vec(),
            clearance: None,
            drawn: Some(self.drawing()?.into()),
            is_separate: self.is_out() && self.is_separate,
            reshaped: Vec::new(),
            rows: Vec::new(),
        }))
    }

    /// Where to have the arrow, which way that is from the far end of the shape, and what that way is
    /// called.
    pub fn tip(&self) -> Option<(DVec3, DVec3, Axis)> {
        let [min, max] = self.state.shape?;
        let out = self.side.out();
        let across = Axis::ALL.into_iter();
        let mut across = across.filter(|axis| !self.side.called.contains(axis));
        let foot = self.side.place(self.foot_of_arrow([min, max]), self.out());
        Some((foot, out, across.next()?))
    }

    /// The side as graph paper with squares of this size, but for where the shape is.
    pub fn paper(&self, apart: f64) -> Vec<[DVec3; 2]> {
        if self.is_loose() {
            return Vec::new();
        }
        let lines = self.side.ruled(apart).into_iter();
        let lines = lines.flat_map(|(across, line)| self.beside_shape(across, line));
        lines.map(|ends| self.on_side(ends)).collect()
    }

    /// The edges of that.
    pub fn paper_edges(&self) -> Vec<[DVec3; 2]> {
        if self.is_loose() {
            return Vec::new();
        }
        self.side.edges()
    }

    /// The lines through the middle of the side that the shape is exactly on, or that there are to start
    /// it from.
    pub fn middle_lines(&self) -> Vec<[DVec3; 2]> {
        let centred = self.centred();
        let is_to_start = !self.has_shape() && self.grows_from_middle();
        let ways = (0..2).filter(|way| is_to_start || centred.contains(&self.side.called[*way]));
        let lines = ways.flat_map(|way| self.side.line(way, self.side.middle()[way]));
        lines.map(|ends| self.on_side(ends)).collect()
    }

    fn on_side(&self, ends: [DVec2; 2]) -> [DVec3; 2] {
        ends.map(|end| self.side.place(end, 0.0))
    }

    /// What there is of a line across one way on both sides of the shape.
    fn beside_shape(&self, across: usize, line: [DVec2; 2]) -> Vec<[DVec2; 2]> {
        let along = 1 - across;
        let covered = self.state.shape.map_or_else(Vec::new, |shape| {
            self.covered(shape, along, line[0][across])
        });
        let [start, end] = line.map(|end| end[along]);
        let at = |place: f64| {
            let mut at = line[0];
            at[along] = place;
            at
        };
        let from = iter::once(start).chain(covered.iter().map(|[_, to]| to.max(start)));
        let to = covered.iter().map(|[from, _]| from.min(end));
        let left = from.zip(to.chain([end])).filter(|(from, to)| from < to);
        left.map(|(from, to)| [from, to].map(at)).collect()
    }

    /// Where the shape is on a line along one way, this far `across` that.
    fn covered(&self, [min, max]: [DVec2; 2], along: usize, across: f64) -> Vec<[f64; 2]> {
        let (middle, slot) = rounded([min, max]);
        let half = (max - min) / 2.0;
        let off = across - middle[1 - along];
        let reach = |reach: f64| [-reach, reach];
        let covered = match self.manner.kind {
            Kind::Rectangle => (off.abs() < half[1 - along]).then_some(reach(half[along])),
            Kind::Circle | Kind::Slot => slot.half_at(along, off).map(reach),
            Kind::Polygon => self.polygon_in([min, max]).span(along, off),
            Kind::Outline => {
                let traced = self.traced();
                return traced.map_or_else(Vec::new, |traced| traced.spans(along, across));
            }
        };
        let covered = covered.map(|ends| ends.map(|end| middle[along] + end));
        covered.into_iter().collect()
    }

    /// The edges of the shape, and of all that it goes into or that stands out, along with any others
    /// that change with it.
    pub fn outline(&self, eye: DVec3) -> Outline {
        let row = self.changed().map_or(&[][..], |hole| &hole.row);
        let row = row.iter().copied();
        let outline = self.shape_outline(eye);
        Outline {
            around: self.box_around(),
            ..outline.at_each(iter::once(DVec3::ZERO).chain(row))
        }
    }

    /// The box with the corners that a slot is taken hold of by, which it does not have itself.
    fn box_around(&self) -> Vec<[DVec3; 2]> {
        let shape = self.state.shape.filter(|_| self.manner.kind == Kind::Slot);
        let corners = shape.map(|shape| CORNERS.map(|corner| place_of(corner, shape)));
        let level = if self.is_out() { self.depth() } else { 0.0 };
        corners.map_or(Vec::new(), |corners| self.closed(&corners, level))
    }

    /// Lines from each of these places to the next and back to the first, this far out from the side.
    fn closed(&self, places: &[DVec2], out: f64) -> Vec<[DVec3; 2]> {
        let from = places.iter().map(|at| self.side.place(*at, out));
        let to = from.clone().cycle().skip(1);
        from.zip(to).map(|(from, to)| [from, to]).collect()
    }

    fn shape_outline(&self, eye: DVec3) -> Outline {
        let Some(shape) = self.state.shape else {
            return Outline::default();
        };
        let (middle, slot) = rounded(shape);
        let corners = CORNERS.map(|corner| place_of(corner, shape));
        let placed =
            |places: Vec<DVec2>| -> Vec<_> { places.into_iter().map(|at| at + middle).collect() };
        // All round it, and where there are lines down from there.
        let (ring, down) = match self.manner.kind {
            Kind::Rectangle => (corners.to_vec(), corners.to_vec()),
            Kind::Circle => (placed(slot.ring(ROUND)), Vec::new()),
            Kind::Slot => (placed(slot.ring(ROUND)), placed(slot.corners().to_vec())),
            Kind::Polygon => {
                let corners = placed(self.polygon_in(shape).corners().collect());
                (corners.clone(), corners)
            }
            Kind::Outline => {
                let corners = self.traced().map_or_else(Vec::new, |traced| traced.corners);
                (corners.clone(), corners)
            }
        };
        let near = self.closed(&ring, 0.0);
        let pull = self.out();
        if pull == 0.0 {
            let (foot, opening) = if self.is_out() {
                (near, Vec::new())
            } else {
                (Vec::new(), near)
            };
            return Outline {
                foot,
                opening,
                ..Outline::default()
            };
        }
        let far = self.closed(&ring, pull);
        let down = down.iter();
        let down = down.map(|at| [0.0, pull].map(|out| self.side.place(*at, out)));
        let down: Vec<_> = down.collect();
        if self.is_out() {
            return Outline {
                foot: near,
                inside: [far, down].concat(),
                ..Outline::default()
            };
        }
        // Seen from the other side of the body, it opens there.
        let middle = self.side.place(shape[0].midpoint(shape[1]), pull / 2.0);
        let is_behind = (eye - middle).dot(self.side.out()) < 0.0;
        let (opening, other) = if is_behind && self.behind() == Behind::Through {
            (far, near)
        } else {
            (near, far)
        };
        Outline {
            opening,
            inside: [other, down].concat(),
            ..Outline::default()
        }
    }

    /// The distances from the edges, and how large it is for as long as that is being dragged.
    pub fn measures(&self) -> Vec<Measure> {
        // They would only be in the way of what is wrong.
        let Some(shape) = self.state.shape.filter(|_| !self.is_wrong()) else {
            return Vec::new();
        };
        let [min, max] = shape;
        let middle = min.midpoint(max);
        let place = |way: usize, along: f64, beside: f64| {
            let mut at = DVec2::splat(beside);
            at[way] = along;
            self.side.place(at, 0.0)
        };
        let ways = if self.is_loose() { 0..0 } else { 0..2 };
        let distances = ways.map(|way| {
            let (edge, _) = self.edge(way);
            let beside = self.picked_corner().unwrap_or(middle)[1 - way];
            Measure {
                along: self.side.called[way],
                ends: [edge, self.target(shape, way)].map(|at| place(way, at, beside)),
                length: self.length(Number::Distance(self.side.called[way])).abs(),
                out: None,
                name: None,
            }
        });
        let sized = match self.manner.kind {
            _ if !self.is_sizing() => 0..0,
            Kind::Rectangle | Kind::Slot => 0..2,
            Kind::Circle => 0..1,
            Kind::Polygon | Kind::Outline => 0..0,
        };
        let sizes = sized.map(|way| {
            let other = 1 - way;
            // Out of the way of the distances, which go the other way.
            let beside = match self.state.edges[other] {
                End::Min => max[other],
                End::Max => min[other],
            };
            Measure {
                along: self.side.called[way],
                ends: [min[way], max[way]].map(|at| place(way, at, beside)),
                length: (max - min)[way],
                out: Some([middle[other], beside].map(|at| place(way, middle[way], at))),
                name: None,
            }
        });
        // One that is right on the edge has no way to go to it.
        let there = |measure: &Measure| measure.length > CLOSE;
        let sizes = sizes.chain(self.polygon_measures(shape));
        distances.chain(sizes).filter(there).collect()
    }

    /// How far a polygon is across, beside it, and how long one of its sides is, both on the far side of
    /// the distances.
    fn polygon_measures(&self, shape: [DVec2; 2]) -> impl Iterator<Item = Measure> {
        let is_shown = self.manner.kind == Kind::Polygon && self.is_sizing();
        let middle = shape[0].midpoint(shape[1]);
        let away = DVec2::from(self.state.edges.map(|edge| match edge {
            End::Min => 1.0,
            End::Max => -1.0,
        }));
        let measures = is_shown.then(|| {
            let seen = self.polygon_in(shape);
            let across = seen.across();
            let along = (across[1] - across[0]).normalize();
            let beside = along.perp() * along.perp().dot(away).signum();
            // Round the corner from there, for the two lines not to meet.
            let side = seen.side_towards(along * along.dot(away).signum() - beside * 0.1);
            let beside = beside * seen.reach_along(beside);
            [
                (
                    seen.polygon.across_name(),
                    across.map(|end| end + beside),
                    beside,
                ),
                ("Side", side, side[0].midpoint(side[1])),
            ]
        });
        let measures = measures.into_iter().flatten();
        measures.map(move |(name, ends, beside)| {
            let along = ends[1] - ends[0];
            let way = usize::from(along.y.abs() > along.x.abs());
            let place = |at: DVec2| self.side.place(middle + at, 0.0);
            Measure {
                along: self.side.called[way],
                ends: ends.map(place),
                length: along.length(),
                out: Some([DVec2::ZERO, beside].map(place)),
                name: Some(name),
            }
        })
    }
}

/// Which way the foot of a polygon is that is drawn on a side: down, or on a level one towards lower Y.
fn foot_of(side: &Side) -> DVec2 {
    let is_up = |axis| side.called.iter().position(|called| *called == axis);
    let up = is_up(Axis::Z).or_else(|| is_up(Axis::Y));
    -DVec2::AXES[up.unwrap_or(1)]
}

/// Where a corner of a box is.
fn place_of(corner: Corner, ends: [DVec2; 2]) -> DVec2 {
    DVec2::new(ends[corner[0] as usize].x, ends[corner[1] as usize].y)
}

/// The middle of a box, and the slot in it, which is a circle if the box is square.
fn rounded([min, max]: [DVec2; 2]) -> (DVec2, Slot) {
    (min.midpoint(max), Slot::of(max - min))
}

/// Places evenly all over a box, but for right along its edges.
fn places_across([low, high]: [DVec2; 2]) -> Vec<DVec2> {
    let levels = looks([low.y, high.y]);
    let places = levels.flat_map(|y| looks([low.x, high.x]).map(move |x| DVec2::new(x, y)));
    places.collect()
}

/// The same for what there is of an outline in a box, with some in each part of it.
fn places_in(traced: &Traced, [low, high]: [DVec2; 2]) -> Vec<DVec2> {
    let levels = traced.levels([low, high], LOOKS).into_iter();
    let places = levels.flat_map(|y| {
        let spans = traced.spans(0, y).into_iter();
        let spans = spans.map(|[from, to]| [from.max(low.x), to.min(high.x)]);
        let spans = spans.filter(|[from, to]| from < to);
        spans.flat_map(move |span| looks(span).map(move |x| DVec2::new(x, y)))
    });
    places.collect()
}

fn looks([from, to]: [f64; 2]) -> impl Iterator<Item = f64> {
    let (middle, half) = (from.midpoint(to), (to - from) / 2.0 * (1.0 - INSET));
    let steps = (0..LOOKS).map(|step| 2.0 * step as f64 / (LOOKS - 1) as f64 - 1.0);
    steps.map(move |step| middle + half * step)
}

/// Where a line is inside of a body, from its start on.
fn layers_along(mesh: &Mesh, ray: Ray) -> Layers {
    let mut layers = Vec::new();
    // Just past the side that it starts on.
    let mut along = CLOSE;
    let mut entered = None;
    for crossing in 0..MOST_CROSSINGS {
        let from = Ray {
            origin: ray.at(along),
            ..ray
        };
        let Some((at, look)) = mesh.surface_under(from) else {
            break;
        };
        let here = (at - ray.origin).dot(ray.direction);
        let here_exactly = (here / CLOSE).round() * CLOSE;
        if look.dot(ray.direction) > 0.0 {
            let start = entered.take().or((crossing == 0).then_some(0.0));
            layers.extend(start.map(|start| [start, here_exactly]));
        } else {
            entered = Some(here_exactly);
        }
        along = here + CLOSE;
    }
    layers
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::kernel::protocol::{BoardRef, PartId, StepId};
    use crate::shape_maker::Placed;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::frame::OwnBox;

    pub const MM: LengthUnit = LengthUnit::Millimetre;
    pub const FREE: Snap = Snap {
        is_on: false,
        step: crate::snap::Step::Preset(0),
    };

    fn board(min: [f64; 3], size: [f64; 3]) -> Mesh {
        Placed::Box {
            min: DVec3::from(min),
            size: DVec3::from(size),
        }
        .preview()
    }

    fn stock_of(mesh: &Mesh) -> Stock {
        let contact = FloorContact::of(mesh).expect("not empty");
        Stock::of(&OwnBox::of(mesh, &contact))
    }

    fn drawing_on(mesh: Mesh, out: DVec3, manner: Manner) -> Sketching {
        let contact = FloorContact::of(&mesh).expect("not empty");
        let stock = stock_of(&mesh);
        let numbers = mesh.vertices.iter().map(|vertex| vertex.face);
        let mut sides = numbers.filter_map(|face| Side::new(&mesh, &contact, face));
        let side = sides.find(|side| side.out().dot(out) > 0.999);
        let ids = (BodyId(1), BodyId(9));
        let near = side.as_ref().expect("a side").place(DVec2::ZERO, 0.0);
        let mut drawn = Sketching::start(ids, side.expect("a side"), (mesh, None), near, manner);
        drawn.look(4.0, false);
        drawn.hear(Boards {
            stock,
            planks: Vec::new(),
        });
        drawn
    }

    /// The top of a board of 200 × 100 mm, 18 mm thick, with its corner at the origin.
    pub fn on_top(kind: Kind, from_middle: bool) -> Sketching {
        let mesh = board([0.0; 3], [200.0, 100.0, 18.0]);
        drawing_on(
            mesh,
            DVec3::Z,
            Manner {
                kind,
                from_middle,
                ..Manner::default()
            },
        )
    }

    pub fn down_at(x: f64, y: f64) -> Ray {
        Ray {
            origin: DVec3::new(x, y, 500.0),
            direction: DVec3::NEG_Z,
        }
    }

    pub fn drag(drawn: &mut Sketching, from: [f64; 2], to: [f64; 2], snap: Snap) {
        drawn.grab(down_at(from[0], from[1]), false, snap, MM);
        if from == to {
            drawn.click();
        }
        drawn.drag(down_at(to[0], to[1]), snap, MM);
        drawn.let_go(false);
    }

    fn box_of(drawn: &Sketching) -> [[f64; 2]; 2] {
        let shape = drawn.state.shape.expect("a shape");
        shape
            .map(|end| (end * 1e6).round() / 1e6)
            .map(|end| end.to_array())
    }

    fn values(drawn: &Sketching) -> Vec<f64> {
        let numbers = drawn.numbers().into_iter();
        let values = numbers.map(|number| drawn.length(number));
        values.map(|value| (value * 1e6).round() / 1e6).collect()
    }

    #[test]
    fn a_rectangle_goes_from_a_corner_or_from_its_middle_in_whole_steps() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.3, 29.8], [60.2, 60.4], snap);
        assert_eq!(box_of(&drawn), [[20.0, 30.0], [60.0, 60.0]]);
        assert_eq!(values(&drawn), [40.0, 30.0, 20.0, 30.0]);

        // It does not matter which corner comes first, and it is measured from the nearest edges.
        drag(&mut drawn, [180.0, 90.0], [130.0, 70.0], snap);
        assert_eq!(box_of(&drawn), [[130.0, 70.0], [180.0, 90.0]]);
        assert_eq!(values(&drawn), [50.0, 20.0, 20.0, 10.0]);

        // The other way for once, by a key.
        drawn.look(4.0, true);
        drag(&mut drawn, [60.0, 30.0], [80.0, 40.0], snap);
        assert_eq!(box_of(&drawn), [[40.0, 20.0], [80.0, 40.0]]);
        assert!(
            !drawn.is_from_middle(),
            "that does not change what was chosen"
        );
        drawn.look(4.0, false);
        drawn.manner.from_middle = true;
        assert_eq!(box_of(&drawn), [[40.0, 20.0], [80.0, 40.0]]);
        assert_eq!(
            values(&drawn),
            [40.0, 20.0, 60.0, 30.0],
            "now to its middle"
        );

        // Freely, wherever the pointer is.
        drag(&mut drawn, [101.3, 78.0], [105.55, 81.0], FREE);
        assert_eq!(box_of(&drawn), [[97.05, 75.0], [105.55, 81.0]]);
    }

    #[test]
    fn the_middle_and_the_edges_of_the_side_pull_what_comes_near() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Rectangle, true);
        drag(&mut drawn, [102.6, 47.5], [120.0, 60.0], snap);
        let middle = drawn.state.shape.map(|[min, max]| min.midpoint(max));
        assert_eq!(middle, Some(DVec2::new(100.0, 50.0)));
        assert_eq!(drawn.centred(), [Axis::X, Axis::Y]);

        // Moved along, it stays in the middle the other way.
        drag(&mut drawn, [100.0, 50.0], [130.0, 51.5], snap);
        assert_eq!(drawn.centred(), [Axis::Y]);

        // An own edge comes up to that of the side, though the step would leave a gap.
        let mesh = board([0.0; 3], [200.5, 100.0, 18.0]);
        let mut drawn = drawing_on(mesh, DVec3::Z, Manner::default());
        drag(&mut drawn, [20.0, 20.0], [60.0, 40.0], snap);
        drag(&mut drawn, [40.0, 30.0], [179.0, 70.0], snap);
        assert_eq!(box_of(&drawn), [[160.5, 60.0], [200.5, 80.0]]);
        // So does a corner that is dragged.
        drag(&mut drawn, [20.0, 20.0], [198.0, 40.0], snap);
        assert_eq!(box_of(&drawn), [[20.0, 20.0], [200.5, 40.0]]);
        assert!(drawn.centred().is_empty());
    }

    #[test]
    fn a_typed_number_keeps_the_middle_or_the_side_nearest_the_edge() {
        let [x, y] = [Axis::X, Axis::Y];
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [130.0, 20.0], [180.0, 40.0], Snap::default());
        drawn.set(Number::Size(x), 70.0);
        drawn.set(Number::Size(y), 25.0);
        assert_eq!(box_of(&drawn), [[110.0, 20.0], [180.0, 45.0]]);
        drawn.set(Number::Distance(x), 5.0);
        assert_eq!(box_of(&drawn), [[125.0, 20.0], [195.0, 45.0]]);

        drawn.manner.from_middle = true;
        drawn.set(Number::Distance(x), 100.0);
        drawn.set(Number::Distance(y), 50.0);
        assert_eq!(drawn.centred(), [x, y]);
        drawn.set(Number::Size(x), 40.0);
        assert_eq!(drawn.centred(), [x, y]);
        assert_eq!(box_of(&drawn), [[80.0, 37.5], [120.0, 62.5]]);

        // As a circle it is as wide as it was the narrower way.
        drawn.set_kind(Kind::Circle);
        assert_eq!(values(&drawn), [25.0, 100.0, 50.0]);
        drawn.set(Number::Diameter, 30.0);
        assert_eq!(box_of(&drawn), [[85.0, 35.0], [115.0, 65.0]]);
    }

    #[test]
    fn a_circle_goes_outwards_and_is_taken_hold_of_by_its_line() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Circle, false);
        drag(&mut drawn, [40.0, 40.0], [50.0, 40.0], snap);
        assert_eq!(values(&drawn), [20.0, 40.0, 40.0]);
        drag(&mut drawn, [40.0, 30.5], [40.0, 25.0], snap);
        assert_eq!(values(&drawn), [30.0, 40.0, 40.0]);
        drag(&mut drawn, [42.0, 40.0], [62.0, 40.0], snap);
        assert_eq!(values(&drawn), [30.0, 60.0, 40.0]);
        // Next to it, another one begins, and a click there does not.
        drag(&mut drawn, [120.0, 70.0], [121.0, 70.0], snap);
        assert_eq!(values(&drawn), [30.0, 60.0, 40.0]);
        drag(&mut drawn, [120.0, 70.0], [130.0, 70.0], snap);
        assert_eq!(values(&drawn), [20.0, 80.0, 30.0]);
    }

    #[test]
    fn a_slot_is_drawn_like_a_rectangle_and_is_a_circle_while_that_is_square() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Slot, false);
        drag(&mut drawn, [20.0, 30.0], [100.0, 50.0], snap);
        assert_eq!(values(&drawn), [80.0, 20.0, 20.0, 30.0]);
        assert_eq!(drawn.slot().map(Slot::between), Some(60.0));
        drawn.set_depth(12.0);
        let figure = |drawn: &Sketching| drawn.drawing().expect("deep enough").figure;
        assert_eq!(figure(&drawn), Figure::Slot([80.0, 20.0]));
        // It is moved by any of it, and gets another size by the corners of the box around.
        let touched = |drawn: &Sketching, x, y| drawn.touched(down_at(x, y));
        drawn.look(1.0, false);
        assert_eq!(touched(&drawn, 22.5, 40.0), Some(Touch::Shape));
        assert_eq!(touched(&drawn, 22.5, 47.5), Some(Touch::Blank));
        let corner = touched(&drawn, 20.5, 49.5);
        assert!(matches!(corner, Some(Touch::Corner(..))), "{corner:?}");
        let outline = drawn.outline(DVec3::Z * 900.0);
        assert_eq!((outline.opening.len(), outline.around.len()), (74, 4));
        assert_eq!(outline.inside.len(), 74 + 4);

        drag(&mut drawn, [100.0, 50.0], [40.0, 50.0], snap);
        let slot = drawn.slot().expect("still one");
        assert!(slot.is_circle() && slot.radius() == 10.0);
        assert_eq!(figure(&drawn), Figure::Slot([20.0, 20.0]));
        assert_eq!(drawn.numbers().len(), 4, "to be made longer again");
        drawn.set(Number::Size(Axis::Y), 50.0);
        let slot = drawn.slot().expect("still one");
        assert_eq!((slot.between(), slot.radius()), (30.0, 10.0));
        assert_eq!(box_of(&drawn), [[20.0, 30.0], [40.0, 80.0]]);

        // What was a circle can become one too.
        let mut drawn = on_top(Kind::Circle, false);
        drag(&mut drawn, [50.0, 50.0], [70.0, 50.0], snap);
        assert!(drawn.slot().is_none() && drawn.outline(DVec3::Z).around.is_empty());
        drawn.set_kind(Kind::Slot);
        assert_eq!(drawn.slot().map(Slot::is_circle), Some(true));
    }

    fn polygon_on(mesh: &Mesh, out: DVec3, sides: u32) -> Sketching {
        let manner = Manner {
            kind: Kind::Polygon,
            sides,
            ..Manner::default()
        };
        drawing_on(mesh.clone(), out, manner)
    }

    #[test]
    fn a_polygon_is_drawn_from_its_middle_and_stands_on_a_flat_side() {
        let mesh = board([0.0; 3], [200.0, 100.0, 150.0]);
        let middle = DVec3::new(100.0, 50.0, 75.0);
        for (out, down) in [
            (DVec3::NEG_Y, DVec3::NEG_Z),
            (DVec3::Y, DVec3::NEG_Z),
            (DVec3::X, DVec3::NEG_Z),
            (DVec3::NEG_X, DVec3::NEG_Z),
            (DVec3::Z, DVec3::NEG_Y),
            (DVec3::NEG_Z, DVec3::NEG_Y),
        ] {
            for sides in [3, 5, 6] {
                let what = format!("{sides} on {out}");
                let mut drawn = polygon_on(&mesh, out, sides);
                let on = middle * (DVec3::ONE - out.abs()) + middle * (out + out.abs());
                let to = on + down.cross(out) * 21.0 + down * 6.0;
                let onto = |at: DVec3| Ray {
                    origin: at + out * 400.0,
                    direction: -out,
                };
                drawn.grab(onto(on), false, FREE, MM);
                drawn.drag(onto(to), FREE, MM);
                drawn.let_go(false);
                drawn.set_depth(10.0);

                let drawing = drawn.drawing().expect("deep enough");
                let [x, y, z] = drawing.ways;
                assert!(y.abs_diff_eq(-down, 1e-9), "{what}: {y}");
                assert!(x.cross(y).abs_diff_eq(z, 1e-9), "{what}");
                assert!(drawing.middle.abs_diff_eq(on, 1e-6), "{what}");
                let Figure::Polygon(polygon) = drawing.figure else {
                    panic!("{what}: {:?}", drawing.figure);
                };
                let lies = |at: DVec3| {
                    let off = at - on;
                    polygon.upright().off(DVec2::new(off.dot(x), off.dot(y)))
                };
                assert!(lies(to).abs() < 1e-6, "{what}: goes through the pointer");
                // It is shown just as it is going to be, with a flat side at the bottom.
                let opening = drawn.outline(on + out * 400.0).opening;
                assert_eq!(opening.len(), sides as usize);
                let ends = opening.iter().flatten();
                assert!(ends.clone().all(|at| lies(*at).abs() < 1e-6), "{what}");
                let lowest = ends.map(|at| (*at - on).dot(down)).fold(0.0, f64::max);
                assert!((lowest - polygon.to_flat()).abs() < 1e-6, "{what}");
            }
        }
    }

    #[test]
    fn the_numbers_of_a_polygon_go_together_about_its_middle() {
        let snap = Snap::default();
        let mesh = board([0.0; 3], [200.0, 100.0, 18.0]);
        let mut drawn = polygon_on(&mesh, DVec3::Z, 6);
        drag(&mut drawn, [60.0, 40.0], [60.3, 60.2], snap);
        let told = [
            Number::Across,
            Number::Side,
            Number::Distance(Axis::X),
            Number::Distance(Axis::Y),
        ];
        assert_eq!(drawn.numbers(), told);
        assert_eq!(values(&drawn), [40.0, 23.094011, 60.0, 40.0]);
        drawn.set(Number::Side, 30.0);
        assert_eq!(values(&drawn), [51.961524, 30.0, 60.0, 40.0]);
        drawn.set(Number::Distance(Axis::X), 100.0);
        drawn.set(Number::Distance(Axis::Y), 50.0);
        assert_eq!(drawn.centred(), [Axis::X, Axis::Y]);

        // Neither how many sides it has nor which way up it is changes that, or how far it is across.
        drawn.set(Number::Across, 45.0);
        for (sides, has_point_down) in [(3, false), (3, true), (12, true), (5, false)] {
            drawn.set_manner(Manner {
                sides,
                has_point_down,
                ..drawn.manner()
            });
            drawn.set_depth(5.0);
            let drawing = drawn.drawing().expect("deep enough");
            let polygon = Polygon {
                sides,
                across: 45.0,
                has_point_down,
            };
            assert_eq!(drawing.figure, Figure::Polygon(polygon));
            assert_eq!(drawing.middle, DVec3::new(100.0, 50.0, 18.0));
            assert_eq!(drawn.length(Number::Side), polygon.side());
            assert_eq!(drawn.centred(), [Axis::X, Axis::Y]);
        }
        // Neither of its sizes goes past what there can be of any.
        let (least, most) = SIZE_LIMITS;
        for number in [Number::Across, Number::Side] {
            let (low, high) = drawn.limits(number);
            for length in [low, high] {
                drawn.set(number, length);
                let sizes = [Number::Across, Number::Side].map(|number| drawn.length(number));
                let is_in = |size: f64| (least - 1e-9..=most + 1e-9).contains(&size);
                assert!(sizes.into_iter().all(is_in), "{number:?}: {sizes:?}");
            }
        }
    }

    #[test]
    fn a_triangle_is_taken_hold_of_and_pulled_to_an_edge_by_where_it_is_itself() {
        let snap = Snap::default();
        let mesh = board([0.0; 3], [200.0, 100.0, 18.0]);
        let mut drawn = polygon_on(&mesh, DVec3::Z, 3);
        // Its foot is 10 below its middle, and its point 20 above.
        drag(&mut drawn, [60.0, 50.0], [60.0, 40.0], FREE);
        assert_eq!(values(&drawn)[0], 30.0);
        drawn.look(1.0, false);
        let touched = |drawn: &Sketching, x, y| drawn.touched(down_at(x, y));
        assert_eq!(touched(&drawn, 60.0, 65.0), Some(Touch::Shape));
        assert_eq!(touched(&drawn, 73.0, 63.0), Some(Touch::Blank));
        for (x, y) in [(60.0, 69.5), (50.0, 40.2)] {
            let corner = touched(&drawn, x, y);
            assert!(matches!(corner, Some(Touch::Corner(..))), "{corner:?}");
        }
        // Moved along, its point comes up to the edge and then its foot does.
        drawn.look(4.0, false);
        drag(&mut drawn, [60.0, 50.0], [60.0, 79.0], snap);
        assert_eq!(values(&drawn)[3], 20.0);
        drag(&mut drawn, [60.0, 80.0], [60.0, 11.0], snap);
        assert_eq!(values(&drawn)[3], 10.0);

        // The paper shows right up to it and nowhere in it.
        let seen = drawn.polygon_in(drawn.state.shape.expect("a shape"));
        let middle = DVec2::new(60.0, 10.0);
        let paper = drawn.paper(5.0);
        let ends = paper.iter().flatten().map(|at| at.truncate() - middle);
        let offs = ends.map(|at| seen.off(at)).collect::<Vec<_>>();
        assert!(offs.iter().all(|off| *off > -1e-6));
        assert!(offs.iter().filter(|off| off.abs() < 1e-6).count() > 6);

        // Standing out, it is met where it is and not beside that.
        drawn.set_out(true);
        drawn.set_depth(30.0);
        let from = |x: f64, y: f64| Ray {
            origin: DVec3::new(x, y, 500.0),
            direction: DVec3::NEG_Z,
        };
        assert_eq!(drawn.grip_under(from(60.0, 25.0)), Some(452.0));
        assert_eq!(drawn.touched(from(73.0, 24.0)), Some(Touch::Blank));
    }

    #[test]
    fn both_sizes_of_a_polygon_show_while_it_is_dragged() {
        let mesh = board([0.0; 3], [200.0, 100.0, 18.0]);
        let mut drawn = polygon_on(&mesh, DVec3::Z, 6);
        drawn.grab(down_at(60.0, 40.0), false, FREE, MM);
        drawn.drag(down_at(60.0, 60.0), FREE, MM);
        let named = |drawn: &Sketching| -> Vec<_> {
            let named = drawn.measures().into_iter();
            named
                .filter_map(|measure| Some((measure.name?, measure.length.round())))
                .collect()
        };
        assert_eq!(named(&drawn), [("Flat to flat", 40.0), ("Side", 23.0)]);
        for measure in drawn.measures() {
            let [from, to] = measure.ends;
            assert!((from.distance(to) - measure.length).abs() < 1e-9);
            assert!([from, to].iter().all(|end| (end.z - 18.0).abs() < 1e-9));
        }
        drawn.let_go(false);
        assert_eq!(named(&drawn), []);
        assert_eq!(drawn.measures().len(), 2, "only from the edges");
    }

    #[test]
    fn what_is_dragged_can_be_put_back_as_it_was() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Rectangle, false);
        drawn.grab(down_at(20.0, 20.0), false, snap, MM);
        drawn.drag(down_at(60.0, 60.0), snap, MM);
        assert!(drawn.is_held() && drawn.has_shape());
        drawn.let_go(true);
        assert!(!drawn.is_held() && !drawn.has_shape());
        assert_eq!(drawn.command(), None);
        assert!(
            drawn.grip_under(down_at(300.0, 20.0)).is_none(),
            "past its edge"
        );
    }

    #[test]
    fn the_arrow_pushes_it_in_as_far_as_the_other_side() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.0, 20.0], [60.0, 40.0], snap);
        assert_eq!((drawn.behind(), drawn.command()), (Behind::Untouched, None));
        let across = |z: f64| Ray {
            origin: DVec3::new(40.0, -300.0, z),
            direction: DVec3::Y,
        };
        let pull = |drawn: &mut Sketching, [from, to]: [f64; 2]| {
            drawn.grab(across(from), true, snap, MM);
            drawn.drag(across(to), snap, MM);
            drawn.let_go(false);
        };
        drawn.look(1.0, false);
        pull(&mut drawn, [30.0, 17.7]);
        assert_eq!((drawn.depth(), drawn.behind()), (12.0, Behind::Leaves(6.0)));
        let Some(KernelCommand::CutWith(cut)) = drawn.command() else {
            panic!("nothing to cut")
        };
        let shape = cut.drawn.expect("drawn");
        assert_eq!(shape.pull, Pull::By(-12.0));
        assert_eq!(shape.middle, DVec3::new(40.0, 30.0, 18.0));
        assert_eq!(shape.figure, Figure::Rectangle([40.0, 20.0]));
        let site = CutSite {
            body: BodyId(1),
            board: None,
        };
        assert_eq!((cut.cutter, cut.from), (BodyId(9), vec![site]));

        // No further than there is anything.
        pull(&mut drawn, [30.0, -90.0]);
        assert_eq!((drawn.depth(), drawn.behind()), (18.0, Behind::Through));
        assert_eq!(drawn.drawing().map(|shape| shape.pull), Some(Pull::Through));
        drawn.set_depth(4.5);
        assert_eq!(drawn.behind(), Behind::Leaves(13.5));
    }

    #[test]
    fn the_same_drag_goes_through_the_side_and_pulls_it_out() {
        let snap = Snap::default();
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.0, 20.0], [60.0, 40.0], snap);
        drawn.look(1.0, false);
        drawn.go_through();
        let across = |z: f64| Ray {
            origin: DVec3::new(40.0, -300.0, z),
            direction: DVec3::Y,
        };
        drawn.grab(across(30.0), true, snap, MM);
        drawn.drag(across(48.0), snap, MM);
        assert_eq!((drawn.depth(), drawn.command()), (0.0, None));
        drawn.drag(across(77.7), snap, MM);
        assert_eq!((drawn.is_out(), drawn.depth()), (true, 30.0));
        assert!(!drawn.can_go_through() && drawn.behind() == Behind::Untouched);
        assert_eq!(
            drawn.drawing().map(|shape| shape.pull),
            Some(Pull::By(30.0))
        );
        assert_eq!(drawn.growth(), Some(Growth::Thickness(48.0)));
        let tip = drawn.tip().map(|(tip, out, _)| (tip, out));
        assert_eq!(tip, Some((DVec3::new(40.0, 30.0, 48.0), DVec3::Z)));
        let outline = drawn.outline(DVec3::splat(500.0));
        let level = |lines: &[[DVec3; 2]], z: f64| lines.iter().all(|[a, b]| a.z == z && b.z == z);
        assert!(level(&outline.foot, 18.0) && outline.foot.len() == 4);
        assert!(outline.opening.is_empty() && level(&outline.inside[..4], 48.0));

        // Back in with the same drag, and as it was if that is given up.
        drawn.drag(across(36.0), snap, MM);
        assert_eq!(drawn.behind(), Behind::Leaves(6.0));
        drawn.let_go(true);
        assert_eq!(drawn.behind(), Behind::Through);

        // By its button, which keeps the number if there is as much to go into.
        drawn.set_out(true);
        assert_eq!((drawn.is_out(), drawn.depth()), (true, 18.0));
        drawn.set_depth(500.0);
        drawn.set_out(false);
        assert_eq!((drawn.is_out(), drawn.depth()), (false, 18.0));
    }

    #[test]
    fn what_stands_out_is_taken_hold_of_where_it_is_seen() {
        for kind in [Kind::Rectangle, Kind::Circle, Kind::Slot] {
            let mut drawn = on_top(kind, true);
            drag(&mut drawn, [40.0, 30.0], [60.0, 50.0], FREE);
            drawn.set_out(true);
            drawn.set_depth(30.0);
            drawn.look(1.0, false);
            let middle = |drawn: &Sketching| {
                let [min, max] = drawn.state.shape.expect("a shape");
                min.midpoint(max)
            };
            assert!(middle(&drawn).abs_diff_eq(DVec2::new(40.0, 30.0), 1e-9));
            // Slanting down along Y, onto this place.
            let onto = |at: DVec3| Ray {
                origin: at - DVec3::new(0.0, 3.0, -4.0) * 100.0,
                direction: DVec3::new(0.0, 0.6, -0.8),
            };
            let half = drawn.state.shape.map(|[min, max]| (max - min).x / 2.0);
            let front = 30.0 - half.expect("a shape");
            let on_top = DVec3::new(40.0, 30.0, 48.0);
            let on_side = DVec3::new(40.0, front, 40.0);
            for from in [on_top, on_side] {
                let grip = drawn.grip_under(onto(from)).expect("something there");
                assert!((grip - 500.0).abs() < 1e-6, "{kind:?}: {grip}");
                assert_eq!(drawn.touched(onto(from)), Some(Touch::Shape));
                drawn.grab(onto(from), false, FREE, MM);
                drawn.drag(onto(from + DVec3::new(30.0, 20.0, 0.0)), FREE, MM);
                let moved = middle(&drawn);
                assert!(moved.abs_diff_eq(DVec2::new(70.0, 50.0), 1e-6), "{moved}");
                drawn.let_go(true);
            }
            // Its furthest edge, as seen on top.
            let edge = DVec3::new(40.0 + half.expect("a shape"), 30.0, 48.0);
            let corner = match kind {
                Kind::Rectangle | Kind::Slot => edge + DVec3::Y * 20.0,
                Kind::Circle | Kind::Polygon | Kind::Outline => edge,
            };
            assert!(
                matches!(drawn.touched(onto(corner)), Some(Touch::Corner(at, _)) if at.z == 48.0)
            );
            // Beside it there is only the side.
            let beside = onto(DVec3::new(120.0, 30.0, 18.0));
            assert_eq!(drawn.touched(beside), Some(Touch::Blank));
        }
    }

    #[test]
    fn it_says_which_of_the_sizes_becomes_larger() {
        // On the end of a board that lies along X, 100 mm wide and 18 mm thick.
        let mesh = board([0.0; 3], [200.0, 100.0, 18.0]);
        let mut drawn = drawing_on(mesh, DVec3::X, Manner::default());
        let at = |y: f64, z: f64| Ray {
            origin: DVec3::new(500.0, y, z),
            direction: DVec3::NEG_X,
        };
        drawn.look(1.0, false);
        drawn.grab(at(20.0, 4.0), false, FREE, MM);
        drawn.drag(at(80.0, 14.0), FREE, MM);
        drawn.let_go(false);
        assert_eq!(drawn.growth(), None, "not before it stands out");
        drawn.set_out(true);
        drawn.set_depth(30.0);
        assert_eq!(drawn.growth(), Some(Growth::Length(230.0)));
        let Some(KernelCommand::CutWith(cut)) = drawn.command() else {
            panic!("nothing to add")
        };
        assert!(cut.is_raised() && !cut.is_separate);
        // Over the edge, which makes it wider as well.
        drawn.set(Number::Distance(Axis::Y), -10.0);
        let sizes = [230.0, 110.0, 18.0];
        assert_eq!(drawn.growth(), Some(Growth::Sizes(sizes)));
        drawn.is_separate = true;
        assert_eq!(drawn.growth(), None);
        let Some(KernelCommand::CutWith(cut)) = drawn.command() else {
            panic!("nothing to add")
        };
        assert!(cut.adds_body());
    }

    #[test]
    fn right_through_stays_that_where_it_is_thicker() {
        // Its underside slopes: 30 mm thick at one end and nothing at the other.
        let outline = [
            DVec3::ZERO,
            DVec3::new(100.0, 0.0, -30.0),
            DVec3::new(100.0, 0.0, 0.0),
        ];
        let wedge = Mesh::prism(&outline, DVec3::NEG_Y * 80.0, glam::Vec3::ONE);
        let mut drawn = drawing_on(wedge, DVec3::Z, Manner::default());
        drag(&mut drawn, [20.0, -60.0], [40.0, -20.0], FREE);
        drawn.go_through();
        assert!((drawn.depth() - 12.0).abs() < 0.05, "{}", drawn.depth());
        drag(&mut drawn, [30.0, -40.0], [70.0, -40.0], FREE);
        assert_eq!(drawn.behind(), Behind::Through);
        assert!((drawn.depth() - 24.0).abs() < 0.05, "{}", drawn.depth());
        drawn.set_depth(20.0);
        assert_eq!(drawn.behind(), Behind::ThroughInPlaces);
        drawn.set_depth(10.0);
        let Behind::Leaves(left) = drawn.behind() else {
            panic!("{:?}", drawn.behind())
        };
        assert!(
            (left - 8.0).abs() < 0.05,
            "the least there is of it: {left}"
        );
    }

    #[test]
    fn over_an_edge_it_cuts_a_notch_and_beside_it_there_is_nothing() {
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.0, 20.0], [60.0, 40.0], Snap::default());
        drawn.set(Number::Distance(Axis::X), -10.0);
        drawn.set_depth(8.0);
        assert_eq!(drawn.behind(), Behind::Leaves(10.0));
        assert!(drawn.drawing().is_some());
        drawn.set(Number::Distance(Axis::X), -50.0);
        assert!(!drawn.can_go_through());
        assert_eq!(drawn.behind(), Behind::Untouched);
    }

    #[test]
    fn a_narrow_edge_under_a_wide_shape_is_not_missed() {
        for kind in [Kind::Rectangle, Kind::Circle] {
            let mesh = board([0.0; 3], [600.0, 18.0, 300.0]);
            let manner = Manner {
                kind,
                ..Manner::default()
            };
            let mut drawn = drawing_on(mesh, DVec3::Z, manner);
            drag(&mut drawn, [200.0, 0.0], [230.0, 10.0], FREE);
            drawn.set(Number::Size(Axis::X), 160.0);
            drawn.set(Number::Size(Axis::Y), 160.0);
            drawn.set(Number::Diameter, 160.0);
            drawn.set(
                Number::Distance(Axis::Y),
                if kind == Kind::Circle { 30.0 } else { -50.0 },
            );
            drawn.set_depth(40.0);
            assert_eq!(drawn.behind(), Behind::Leaves(260.0), "{kind:?}");
        }
    }

    #[test]
    fn of_a_merged_body_only_the_boards_chosen_are_cut() {
        // Two boards end to end, and one beneath both.
        let boards = [
            board([0.0, 0.0, 0.0], [100.0, 100.0, 18.0]),
            board([100.0, 0.0, 0.0], [100.0, 100.0, 18.0]),
            board([0.0, 0.0, -20.0], [200.0, 100.0, 20.0]),
        ];
        let site = |id| CutSite {
            body: BodyId(1),
            board: Some(BoardRef {
                id: PartId {
                    merge: StepId(1),
                    body: BodyId(id),
                },
                nth: 0,
            }),
        };
        let planks = boards.into_iter().zip(0..).map(|(mesh, board)| Plank {
            site: site(board),
            named: (BodyId(board + 20), None),
            stock: stock_of(&mesh),
            meshes: vec![mesh],
        });
        let mut drawn = on_top(Kind::Rectangle, false);
        drawn.planks = None;
        drawn.chosen.clear();
        drag(&mut drawn, [120.0, 20.0], [160.0, 60.0], Snap::default());
        drawn.go_through();
        assert_eq!(drawn.command(), None, "not before it is known which");
        drawn.hear(Boards {
            stock: drawn.stock.expect("known"),
            planks: planks.collect(),
        });
        assert_eq!(drawn.chosen, [site(1)]);
        drawn.go_through();
        assert_eq!(drawn.depth(), 18.0);

        // The one beneath as well, which makes it all thicker.
        drawn.toggle(Ray {
            origin: DVec3::new(150.0, 50.0, -500.0),
            direction: DVec3::Z,
        });
        assert_eq!(drawn.chosen, [site(1), site(2)]);
        assert_eq!((drawn.depth(), drawn.behind()), (38.0, Behind::Through));
        assert_eq!(drawn.named().count(), 2);
        // Only the one drawn on can have it stand out.
        drawn.set_out(true);
        let Some(KernelCommand::CutWith(cut)) = drawn.command() else {
            panic!("nothing to add")
        };
        assert_eq!((cut.from, drawn.named().count()), (vec![site(1)], 1));
        assert_eq!(
            drawn.growth(),
            Some(Growth::Thickness(18.0 + drawn.depth()))
        );
        drawn.set_out(false);
        assert_eq!(drawn.named().count(), 2);
        // A click on the side does that too, and undoes it, but never for the one that is drawn on.
        drag(&mut drawn, [50.0, 50.0], [50.0, 50.0], Snap::default());
        assert_eq!(drawn.chosen, [site(1), site(2), site(0)]);
        drag(&mut drawn, [50.0, 50.0], [50.0, 50.0], Snap::default());
        drag(&mut drawn, [180.0, 80.0], [180.0, 80.0], Snap::default());
        assert_eq!(drawn.chosen, [site(1), site(2)]);

        // With one, a new shape is about the board that it is on.
        drawn.toggle(Ray {
            origin: DVec3::new(150.0, 50.0, -500.0),
            direction: DVec3::Z,
        });
        drag(&mut drawn, [20.0, 20.0], [60.0, 60.0], Snap::default());
        assert_eq!(drawn.chosen, [site(0)]);
    }

    #[test]
    fn the_far_end_is_not_drawn_as_the_opening() {
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.0, 20.0], [60.0, 40.0], Snap::default());
        let heights = |lines: &[[DVec3; 2]]| -> Vec<f64> {
            let mut heights: Vec<_> = lines.iter().flatten().map(|end| end.z).collect();
            heights.dedup();
            heights
        };
        let above = DVec3::Z * 900.0;
        assert_eq!(heights(&drawn.outline(above).opening), [18.0]);
        assert!(drawn.outline(above).inside.is_empty());
        drawn.set_depth(12.0);
        assert_eq!(drawn.outline(above).inside.len(), 4 + 4);
        assert_eq!(heights(&drawn.outline(-above).opening), [18.0]);
        drawn.go_through();
        assert_eq!(heights(&drawn.outline(-above).opening), [0.0]);
        let (foot, out, called) = drawn.tip().expect("an arrow");
        assert_eq!((foot.z, out, called), (0.0, DVec3::Z, Axis::Z));
        assert_eq!(
            drawn.measures().len(),
            2,
            "its size only while that changes"
        );
        drawn.set(Number::Distance(Axis::X), 0.0);
        assert_eq!(drawn.measures().len(), 1);
    }

    #[test]
    fn the_paper_leaves_the_shape_free() {
        let mut drawn = on_top(Kind::Rectangle, true);
        assert_eq!(drawn.paper(50.0).len(), 3 + 1);
        assert_eq!(drawn.middle_lines().len(), 2, "to start from");
        drag(&mut drawn, [100.0, 50.0], [120.0, 60.0], Snap::default());
        // Both lines through the middle are in two now.
        assert_eq!(drawn.paper(50.0).len(), 2 + 2 + 2);
        assert_eq!(drawn.middle_lines().len(), 2);
        drawn.set(Number::Distance(Axis::X), 70.0);
        assert_eq!(
            drawn.middle_lines(),
            [[DVec3::new(0.0, 50.0, 18.0), DVec3::new(200.0, 50.0, 18.0)]]
        );
        drawn.set_kind(Kind::Circle);
        drawn.set(Number::Diameter, 50.0);
        // 25 mm from its middle one is just beside it, and 20 mm away it covers 30 mm.
        drawn.set(Number::Distance(Axis::X), 80.0);
        let covered = |line: &[DVec3; 2]| line[0].distance(line[1]);
        let lines = drawn.paper(100.0);
        assert_eq!(lines.iter().map(covered).sum::<f64>(), 100.0 - 30.0);
        let touched = |x, y| drawn.touched(down_at(x, y));
        assert_eq!(touched(80.0, 50.0), Some(Touch::Shape));
        assert_eq!(touched(10.0, 50.0), Some(Touch::Blank));
        assert!(matches!(touched(106.0, 50.0), Some(Touch::Corner(..))));
        // Longer, but round at the end where that line crosses it.
        drawn.set_kind(Kind::Slot);
        drawn.set(Number::Size(Axis::X), 80.0);
        drawn.set(Number::Distance(Axis::X), 78.0);
        let lines = drawn.paper(100.0);
        assert_eq!(lines.iter().map(covered).sum::<f64>(), 100.0 - 48.0);
    }
}
