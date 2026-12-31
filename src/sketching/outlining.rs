//! An outline that is drawn corner by corner: placing those, and changing it once it is closed.

use glam::{DVec2, DVec3};

use super::tracing::{Ground, Path, Pulled};
use super::{CLOSE, Hold, Kind, Sketching, State, Touch};
use crate::digging::Number;
use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::picking::Ray;
use crate::viewport::traced::{FEWEST, Fault, Holds, Traced};

/// How much of the sides beside a corner lights up along with it.
const BESIDE_CORNER: f64 = 0.25;

/// What was chosen of an outline, to change that by itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Pick {
    Corner(usize),
    Side(usize),
}

/// All that there is to an outline besides its shape.
#[derive(Clone, Debug, Default)]
pub(super) struct Outlining {
    /// The corners so far, for as long as it is not closed.
    pub path: Path,
    pub picked: Option<Pick>,
    holds: Holds,
    /// What is wrong with the outline as it is being dragged.
    pub fault: Option<Fault>,
    /// Why what was asked for last was not done.
    refused: Option<Fault>,
    /// What a place was pulled onto that is being dragged, and where that is.
    pulled: Option<(DVec2, Vec<Pulled>)>,
    /// How places are pulled and rounded, as it was last.
    steps: (Snap, LengthUnit),
    /// The number that is being typed, and what the outline was before that.
    typing: Option<(Number, Traced)>,
}

/// The side that would come next.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct NextSide {
    pub ends: [DVec3; 2],
    pub is_blocked: bool,
    pub length: f64,
    /// How wide the corner before it is, in degrees, unless there is none yet.
    pub turned: Option<f64>,
}

/// A place on an outline to say something about, and one that is further from the outline than that.
pub type Beside = [DVec3; 2];

/// What to draw of an outline besides itself.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Marks {
    /// The sides so far, and where the first one begins, for as long as it is not closed.
    pub placed: Vec<[DVec3; 2]>,
    pub start: Option<DVec3>,
    pub next: Option<NextSide>,
    /// From where there is something that a place is level with.
    pub level: Vec<[DVec3; 2]>,
    /// What is chosen, and which end of that stays where it is.
    pub chosen: Vec<[DVec3; 2]>,
    pub held: Option<Beside>,
    /// How long the sides are that are chosen or change.
    pub lengths: Vec<(Beside, f64)>,
    /// The sides that cross, and where.
    pub crossing: Vec<[DVec3; 2]>,
    pub meeting: Option<DVec3>,
}

/// What there is to say of an outline.
#[derive(Clone, Debug, PartialEq)]
pub struct Told {
    /// How many sides there are, or corners for as long as it is not closed.
    pub count: usize,
    pub is_closed: bool,
    /// How long the next side is and how wide the corner before it, and whether each of those was typed.
    pub length: (f64, bool),
    pub turned: (f64, bool),
    /// The way that the first side is turned from, while that is the next.
    pub turned_from: Option<Axis>,
    pub can_close: bool,
    pub picked: Option<Pick>,
    pub pulls: Vec<Pulled>,
    /// What is in the way.
    pub fault: Option<Fault>,
    /// Whether that is why what was asked for last was not done, and it is as it was.
    pub is_refused: bool,
    /// Which ways the side goes.
    pub ways: [Axis; 2],
}

/// Something to do to an outline.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Tracing {
    /// How long the next side is to be, or nothing for as long as the pointer is far.
    Length(Option<f64>),
    /// How wide the corner before it is to be, in degrees, the same way.
    Turn(Option<f64>),
    Place,
    GoBack,
    Close,
    AddCorner,
    RemoveCorner,
    HoldOther,
}

impl Sketching {
    /// Whether corners are being placed.
    pub fn is_tracing(&self) -> bool {
        self.manner.kind == Kind::Outline && self.state.shape.is_none()
    }

    /// Whether there is a side to come next, for which a length can be typed.
    pub fn has_next_side(&self) -> bool {
        self.is_tracing() && !self.outlining.path.placed().is_empty()
    }

    /// The outline by where its corners are on the side.
    pub(super) fn traced(&self) -> Option<Traced> {
        let [min, max] = self.state.shape?;
        Some(self.state.traced.as_ref()?.moved_by(min.midpoint(max)))
    }

    fn ground(&self) -> Ground {
        let (snap, unit) = self.outlining.steps;
        Ground {
            reach: self.side.reach,
            near: self.reach,
            snap,
            unit,
        }
    }

    pub(super) fn set_steps(&mut self, snap: Snap, unit: LengthUnit) {
        self.outlining.steps = (snap, unit);
    }

    /// Has the next side go to where the pointer is.
    pub fn aim(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        if !self.is_tracing() {
            return;
        }
        self.set_steps(snap, unit);
        if let Some((at, _)) = self.side.met(ray) {
            let ground = self.ground();
            self.outlining.path.aim(at, &ground);
        }
    }

    pub fn trace(&mut self, asked: Tracing) {
        let ground = self.ground();
        let path = &mut self.outlining.path;
        let closed = match asked {
            Tracing::Length(length) => {
                path.set_length(length, &ground);
                None
            }
            Tracing::Turn(turn) => {
                path.set_turn(turn, &ground);
                None
            }
            Tracing::GoBack => {
                path.go_back(&ground);
                None
            }
            Tracing::Place => path.place(),
            Tracing::Close => path.close(),
            Tracing::AddCorner | Tracing::RemoveCorner | Tracing::HoldOther => {
                self.change_picked(asked);
                None
            }
        };
        if let Some(traced) = closed {
            self.close_with(traced);
        }
    }

    fn close_with(&mut self, traced: Traced) {
        let heart = traced.heart();
        self.put_first(&traced);
        self.measure_from_nearest();
        self.near = heart;
        self.choose_plank_at(heart);
    }

    fn change_picked(&mut self, asked: Tracing) {
        self.outlining.typing = None;
        let Some((traced, picked)) = self.traced().zip(self.outlining.picked) else {
            return;
        };
        match (asked, picked) {
            (Tracing::HoldOther, Pick::Side(_)) => {
                self.outlining.holds = self.outlining.holds.other();
                self.outlining.refused = None;
            }
            (Tracing::AddCorner, Pick::Side(side)) => {
                if self.remake(&traced, traced.split(side)) {
                    self.state.origins.insert(side + 1, None);
                    self.pick(Some(Pick::Corner(side + 1)));
                }
            }
            (Tracing::RemoveCorner, Pick::Corner(corner)) => {
                let is_gone =
                    traced.count() > FEWEST && self.remake(&traced, traced.without(corner));
                if is_gone {
                    self.state.origins.remove(corner);
                    self.pick(None);
                }
            }
            _ => {}
        }
    }

    /// Goes on with something else of the outline.
    pub(super) fn pick(&mut self, picked: Option<Pick>) {
        if picked != self.outlining.picked {
            self.outlining.holds = Holds::default();
        }
        self.outlining.picked = picked;
        self.outlining.refused = None;
        self.outlining.typing = None;
    }

    /// Says which number is being typed, if any is. Each digit of that changes what there was before the
    /// first.
    pub fn note_typing(&mut self, number: Option<Number>) {
        let typing = &self.outlining.typing;
        if typing.as_ref().map(|(number, _)| *number) != number {
            self.outlining.typing = number.zip(self.traced());
        }
    }

    /// Goes back to what there was before a number was typed.
    pub(super) fn untype(&mut self, number: Number) {
        let typing = self.outlining.typing.take_if(|(typed, _)| *typed == number);
        if let Some((_, before)) = &typing {
            self.put(before);
            self.look_behind();
        }
        self.outlining.typing = typing;
    }

    pub(super) fn picked_corner(&self) -> Option<DVec2> {
        match self.outlining.picked? {
            Pick::Corner(corner) => Some(self.traced()?.corner(corner)),
            Pick::Side(_) => None,
        }
    }

    pub(super) fn picked_side(&self) -> Option<usize> {
        match self.outlining.picked? {
            Pick::Side(side) => Some(side),
            Pick::Corner(_) => None,
        }
    }

    /// Starts with an outline.
    fn put_first(&mut self, traced: &Traced) {
        self.put(traced);
        self.state.origins = (0..traced.count()).map(Some).collect();
    }

    fn put(&mut self, traced: &Traced) {
        let [min, max] = traced.bounds();
        self.state.shape = Some([min, max]);
        self.state.traced = Some(traced.moved_by(-min.midpoint(max)));
    }

    /// Makes the outline another one, unless something would be wrong with that.
    fn remake(&mut self, before: &Traced, after: Traced) -> bool {
        self.outlining.refused = after.fault_since(before, SIZE_LIMITS.0);
        let is_possible = self.outlining.refused.is_none();
        if is_possible {
            self.put(&after);
            self.look_behind();
        }
        is_possible
    }

    /// Gives the side or the corner that is chosen another number. Says whether that was for one of those.
    pub(super) fn set_picked(&mut self, way: Option<usize>, length: f64, by: f64) -> bool {
        self.outlining.refused = None;
        let Some((traced, picked)) = self.traced().zip(self.outlining.picked) else {
            return false;
        };
        let after = match (picked, way) {
            (Pick::Side(side), None) => traced.with_length(side, length, self.outlining.holds),
            (Pick::Corner(corner), Some(way)) => {
                let mut at = traced.corner(corner);
                at[way] += by;
                traced.with_corner(corner, at)
            }
            _ => return false,
        };
        self.remake(&traced, after);
        true
    }

    /// What there is to take hold of at a place, of an outline that can be changed.
    pub(super) fn edge_at(&self, at: DVec2, reach: f64) -> Option<Hold> {
        let traced = self.traced()?;
        let is_near = |(_, off): &(usize, f64)| *off <= reach;
        let corner = traced.nearest_corner(at).filter(is_near);
        let corner = corner.map(|(corner, _)| Hold::Vertex(corner));
        corner.or_else(|| {
            let (side, _) = traced.nearest_side(at).filter(is_near)?;
            Some(Hold::Slide { side, from: at })
        })
    }

    /// Follows the pointer with a corner or a side of the outline that there was before.
    pub(super) fn reshape(&mut self, by: Hold, before: &State, at: DVec2) {
        self.state = before.clone();
        let Some(traced) = self.traced() else {
            return;
        };
        let (after, to, pulls) = match by {
            Hold::Vertex(corner) => {
                let others = traced.corners.iter().copied().enumerate();
                let others = others.filter(|(number, _)| *number != corner);
                let (to, pulls) = self.ground().pull(others, at);
                (traced.with_corner(corner, to), to, pulls)
            }
            Hold::Slide { side, from } => {
                let (by, pulls) = self.slid_by(&traced, side, (at - from).dot(traced.look(side)));
                let after = traced.slid(side, by);
                let [one, other] = after.side(side);
                (after, one.midpoint(other), pulls)
            }
            _ => return,
        };
        self.outlining.fault = after.fault_since(&traced, SIZE_LIMITS.0);
        self.outlining.pulled = Some((to, pulls));
        self.put(&after);
        self.measure_from_nearest();
        self.look_behind();
    }

    /// How far a side goes that is to be slid about this far.
    fn slid_by(&self, traced: &Traced, side: usize, by: f64) -> (f64, Vec<Pulled>) {
        let look = traced.look(side);
        let Some(way) = (0..2).find(|way| look[1 - way].abs() < CLOSE / traced.length(side)) else {
            let (snap, unit) = self.outlining.steps;
            return (snap.round(by, unit), Vec::new());
        };
        let from = traced.corner(side)[way];
        let others = traced.corners.iter().copied().enumerate();
        let others = others.filter(|(_, corner)| (corner[way] - from).abs() > CLOSE);
        let (to, pulled) = self.ground().pull_along(others, way, from + by * look[way]);
        ((to - from) * look[way], pulled.into_iter().collect())
    }

    /// Whether what was being dragged cannot stay the way that it is.
    pub(super) fn end_reshaping(&mut self) -> bool {
        self.outlining.pulled = None;
        self.outlining.fault.take().is_some()
    }

    /// Drops all that there is of an outline, for something else to be drawn.
    pub(super) fn forget_outline(&mut self) {
        let steps = self.outlining.steps;
        self.outlining = Outlining {
            steps,
            ..Outlining::default()
        };
        self.state.traced = None;
    }

    /// The outline of what was drawn another way, if that has corners.
    pub(super) fn outline_from(&mut self, kind: Kind) {
        let corners = self.state.shape.and_then(|shape| {
            let middle = shape[0].midpoint(shape[1]);
            match kind {
                Kind::Rectangle => {
                    let [min, max] = shape;
                    let [low, high] = [DVec2::new(max.x, min.y), DVec2::new(min.x, max.y)];
                    Some(vec![min, low, max, high])
                }
                Kind::Polygon => {
                    let corners = self.polygon_in(shape).corners();
                    Some(corners.map(|at| at + middle).collect())
                }
                Kind::Circle | Kind::Slot | Kind::Outline => None,
            }
        });
        match corners {
            Some(corners) => self.put_first(&Traced::new(corners)),
            None => self.state.shape = None,
        }
    }

    /// What there is to say of an outline, if that is what is being drawn.
    pub fn told(&self) -> Option<Told> {
        if self.manner.kind != Kind::Outline {
            return None;
        }
        let Outlining {
            path,
            fault,
            refused,
            pulled,
            ..
        } = &self.outlining;
        let traced = self.traced();
        let [length, turn] = path.typed();
        let side = path.next_side();
        let next = path.next();
        let pulls = pulled.as_ref().map(|(_, pulls)| pulls);
        Some(Told {
            count: traced
                .as_ref()
                .map_or(path.placed().len(), |traced| traced.plain().count()),
            is_closed: traced.is_some(),
            length: (
                length
                    .or(side.map(|[from, to]| from.distance(to)))
                    .unwrap_or_default(),
                length.is_some(),
            ),
            turned: (turn.or(path.turned()).unwrap_or_default(), turn.is_some()),
            turned_from: (path.placed().len() < 2).then_some(self.side.called[0]),
            can_close: path.can_close(),
            picked: self.outlining.picked,
            pulls: pulls
                .or(next.map(|next| &next.pulls))
                .cloned()
                .unwrap_or_default(),
            fault: fault.or(*refused).or(next.and_then(|next| next.fault)),
            is_refused: fault.is_none() && refused.is_some(),
            ways: self.side.called,
        })
    }

    /// How far out the edges of the outline are that are seen from in front.
    fn level(&self) -> f64 {
        if self.is_out() { self.depth() } else { 0.0 }
    }

    /// The lines to light up for what can be taken hold of there.
    pub fn lit(&self, touch: Touch) -> Vec<[DVec3; 2]> {
        match touch {
            Touch::Edge(pick) => self.lines_of(pick),
            Touch::Blank | Touch::Shape | Touch::Corner(..) => Vec::new(),
        }
    }

    fn lines_of(&self, pick: Pick) -> Vec<[DVec3; 2]> {
        let Some(traced) = self.traced() else {
            return Vec::new();
        };
        let lines = match pick {
            Pick::Side(side) => vec![traced.side(side)],
            Pick::Corner(corner) => {
                let at = traced.corner(corner);
                let beside = [corner + traced.count() - 1, corner + 1];
                let beside = beside.map(|other| [at, at.lerp(traced.corner(other), BESIDE_CORNER)]);
                beside.to_vec()
            }
        };
        self.at_level(lines)
    }

    fn at_level(&self, lines: Vec<[DVec2; 2]>) -> Vec<[DVec3; 2]> {
        let level = self.level();
        let lines = lines.into_iter();
        lines
            .map(|ends| ends.map(|end| self.side.place(end, level)))
            .collect()
    }

    /// What to draw of an outline besides itself.
    pub fn marks(&self) -> Marks {
        let Outlining {
            path,
            picked,
            holds,
            fault,
            pulled,
            ..
        } = &self.outlining;
        let place = |at: DVec2| self.side.place(at, self.level());
        let traced = self.traced();
        let next = path.next();
        let corners = traced
            .as_ref()
            .map_or(path.placed(), |traced| &traced.corners);
        let pulled = pulled.as_ref().map(|(at, pulls)| (*at, pulls));
        let pulled = pulled.or(next.map(|next| (next.at, &next.pulls)));
        let level = pulled.into_iter().flat_map(|(at, pulls)| {
            let corners = pulls.iter().filter_map(|pulled| match pulled {
                Pulled::InLine(number) => corners.get(*number),
                _ => None,
            });
            corners.map(move |corner| [*corner, at])
        });
        let fault = fault.or(next.and_then(|next| next.fault));
        let side = |number: usize| match &traced {
            Some(traced) => Some(traced.side(number)),
            None if number + 1 == path.placed().len() => path.next_side(),
            None => Some([*path.placed().get(number)?, *path.placed().get(number + 1)?]),
        };
        let (crossing, meeting) = match fault {
            Some(Fault::Crosses { sides, at }) => (
                sides.into_iter().filter_map(side).collect(),
                Some(place(at)),
            ),
            _ => (Vec::new(), None),
        };
        // Those would only be in the way of what is wrong.
        let picked = picked.filter(|_| fault.is_none());
        let shown = traced.as_ref().filter(|_| fault.is_none());
        let held = shown.zip(self.picked_side()).map(|(traced, side)| {
            let ends = traced.side(side);
            let [held, other] = [*holds, holds.other()].map(|end| ends[end as usize]);
            [held, held * 2.0 - other]
        });
        let lengths = shown.map_or_else(Vec::new, |traced| self.side_lengths(traced));
        let lengths = lengths.into_iter();
        let placed = path.placed().windows(2).map(|ends| [ends[0], ends[1]]);
        Marks {
            placed: self.at_level(placed.collect()),
            start: path.placed().first().map(|start| place(*start)),
            next: path.next_side().map(|[from, to]| NextSide {
                ends: [from, to].map(place),
                is_blocked: next.is_some_and(|next| next.fault.is_some()),
                length: from.distance(to),
                turned: path.turned().filter(|_| path.placed().len() > 1),
            }),
            level: self.at_level(level.collect()),
            chosen: picked.map_or_else(Vec::new, |picked| self.lines_of(picked)),
            held: held.map(|beside| beside.map(place)),
            lengths: lengths
                .map(|(beside, length)| (beside.map(place), length))
                .collect(),
            crossing: self.at_level(crossing),
            meeting,
        }
    }

    /// How long the sides are that are chosen or change, and where that goes.
    fn side_lengths(&self, traced: &Traced) -> Vec<([DVec2; 2], f64)> {
        let count = traced.count();
        let before = |number: usize| (number + count - 1) % count;
        let sides = match self.held.as_ref().map(|held| held.by) {
            Some(Hold::Vertex(corner)) => vec![before(corner), corner],
            Some(Hold::Slide { side, .. }) if count > FEWEST => {
                vec![before(side), side, (side + 1) % count]
            }
            Some(Hold::Slide { .. }) => (0..count).collect(),
            _ => self.picked_side().into_iter().collect(),
        };
        let outwards = -traced.area().signum();
        let lengths = sides.into_iter().map(|number| {
            let [from, to] = traced.side(number);
            let (middle, length) = (from.midpoint(to), traced.length(number));
            let out = middle + traced.look(number) * outwards * length;
            ([middle, out], length)
        });
        lengths.collect()
    }

    /// Whether the way that it is being dragged to is not possible.
    pub(super) fn is_wrong(&self) -> bool {
        self.outlining.fault.is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::super::tests::{FREE, MM, down_at, drag, on_top};
    use super::*;
    use crate::kernel::protocol::KernelCommand;
    use crate::viewport::drawing::{Figure, Pull};

    /// Clicks at each of these places on the top of a board of 200 × 100.
    fn click(drawn: &mut Sketching, places: &[[f64; 2]]) {
        for at in places {
            drag(drawn, *at, *at, Snap::default());
        }
    }

    fn closed(corners: &[[f64; 2]]) -> Sketching {
        closed_from(corners, 2.0)
    }

    /// The same seen from nearer by, where the pointer can be told apart from less.
    fn closed_from(corners: &[[f64; 2]], reach: f64) -> Sketching {
        let mut drawn = on_top(Kind::Outline, false);
        drawn.look(reach, false);
        click(&mut drawn, corners);
        click(&mut drawn, &corners[..1]);
        assert_eq!(corners_of(&drawn), corners);
        drawn
    }

    fn corners_of(drawn: &Sketching) -> Vec<[f64; 2]> {
        let corners = drawn.traced().expect("closed").corners.into_iter();
        let round = |at: DVec2| (at * 1e6).round() / 1e6 + 0.0;
        corners.map(|at| round(at).to_array()).collect()
    }

    /// A step with a slope at its end.
    const STEP: [[f64; 2]; 5] = [[20., 20.], [120., 20.], [150., 50.], [60., 50.], [20., 80.]];

    fn held(drawn: &Sketching) -> Option<DVec3> {
        drawn.marks().held.map(|[at, _]| at)
    }

    fn cuts(drawn: &Sketching) -> bool {
        drawn.command().is_some()
    }

    #[test]
    fn clicks_place_the_corners_and_the_first_one_closes_it() {
        let mut drawn = on_top(Kind::Outline, true);
        drawn.look(2.0, false);
        assert!(drawn.is_tracing() && !drawn.has_next_side());
        click(&mut drawn, &[[20.0, 20.0]]);
        assert!(drawn.has_next_side());
        // With a slip of the hand it is placed as well, and over an edge.
        drag(&mut drawn, [120.0, 20.0], [121.0, 20.0], Snap::default());
        click(&mut drawn, &[[121.0, 130.0], [20.0, 130.0]]);
        assert_eq!(drawn.told().expect("one").count, 4);
        assert!(drawn.command().is_none() && !drawn.has_shape());
        // Letting go of it any other way does not place one.
        drawn.grab(down_at(60.0, 60.0), false, FREE, MM);
        drawn.let_go(true);
        assert_eq!(drawn.told().expect("one").count, 4);
        drawn.trace(Tracing::GoBack);
        click(&mut drawn, &[[50.0, 90.0], [20.0, 20.0]]);
        assert!(drawn.has_shape() && !drawn.is_tracing());
        let corners = [[20., 20.], [121., 20.], [121., 130.], [50., 90.]];
        assert_eq!(corners_of(&drawn), corners);
        assert!(!cuts(&drawn));
        drawn.set_depth(6.0);
        let Some(KernelCommand::CutWith(cut)) = drawn.command() else {
            panic!("nothing to cut");
        };
        let drawing = cut.drawn.expect("drawn");
        assert_eq!(drawing.pull, Pull::By(-6.0));
        assert_eq!(drawing.middle, DVec3::new(70.5, 75.0, 18.0));
        let Figure::Outline(outline) = &drawing.figure else {
            panic!("{:?}", drawing.figure);
        };
        assert_eq!(
            outline.bounds(),
            [DVec2::new(-50.5, -55.0), DVec2::new(50.5, 55.0)]
        );
        // A slip beside it does not lose it.
        drag(&mut drawn, [180.0, 80.0], [190.0, 90.0], Snap::default());
        assert_eq!(corners_of(&drawn), corners);
    }

    #[test]
    fn a_length_and_an_angle_can_be_typed_and_placed() {
        let mut drawn = on_top(Kind::Outline, false);
        click(&mut drawn, &[[20.0, 20.0]]);
        drawn.aim(down_at(80.0, 21.0), Snap::default(), MM);
        for (length, turn) in [(120.0, None), (50.0, Some(90.0)), (30.0, Some(135.0))] {
            drawn.trace(Tracing::Length(Some(length)));
            drawn.trace(Tracing::Turn(turn));
            let told = drawn.told().expect("one");
            assert_eq!(told.length, (length, true));
            drawn.trace(Tracing::Place);
            drawn.aim(down_at(100.0, 90.0), Snap::default(), MM);
        }
        drawn.trace(Tracing::Close);
        let slope = 30.0 * 0.5_f64.sqrt();
        let last = [140.0 - slope, 70.0 + slope];
        let round = last.map(|at| (at * 1e6).round() / 1e6);
        let corners = [[20., 20.], [140., 20.], [140., 70.], round];
        assert_eq!(corners_of(&drawn), corners);
    }

    #[test]
    fn a_corner_a_side_or_all_of_it_can_be_dragged() {
        let mut drawn = closed(&STEP);
        drag(&mut drawn, [120.0, 20.0], [130.0, 10.0], Snap::default());
        assert_eq!(corners_of(&drawn)[1], [130.0, 10.0]);
        assert_eq!(drawn.told().expect("one").picked, Some(Pick::Corner(1)));
        // Level with another one.
        drag(&mut drawn, [130.0, 10.0], [120.0, 21.4], Snap::default());
        assert_eq!(corners_of(&drawn), STEP);

        // A side goes along with its neighbours, which turn no more than it does.
        drag(&mut drawn, [100.0, 50.0], [103.0, 60.0], Snap::default());
        let taller = [
            [20., 20.],
            [120., 20.],
            [160., 60.],
            [46.666667, 60.],
            [20., 80.],
        ];
        assert_eq!(corners_of(&drawn), taller);
        assert_eq!(drawn.told().expect("one").picked, Some(Pick::Side(2)));
        drag(&mut drawn, [100.0, 60.0], [100.0, 50.0], Snap::default());
        drag(&mut drawn, [135.0, 35.0], [139.0, 31.0], FREE);
        let wider = [[20., 20.], [128., 20.], [158., 50.], [60., 50.], [20., 80.]];
        assert_eq!(corners_of(&drawn), wider);

        drag(&mut drawn, [40.0, 40.0], [60.0, 30.0], Snap::default());
        let moved = wider.map(|[x, y]| [x + 20.0, y - 10.0]);
        assert_eq!(corners_of(&drawn), moved);
        assert_eq!(drawn.told().expect("one").picked, None);
        let distance = Number::Distance(Axis::X);
        assert_eq!(drawn.length(distance), 22.0);
        drawn.set(distance, 42.0);
        assert_eq!(corners_of(&drawn), wider.map(|[x, y]| [x, y - 10.0]));
    }

    #[test]
    fn typing_the_length_of_a_side_holds_one_end_and_turns_none() {
        let mut drawn = closed(&STEP);
        click(&mut drawn, &[[135.0, 35.0]]);
        assert_eq!(drawn.numbers()[0], Number::Side);
        assert_eq!(held(&drawn), Some(DVec3::new(120.0, 20.0, 18.0)));
        assert_eq!(
            drawn.marks().chosen,
            [[[120., 20., 18.], [150., 50., 18.]].map(DVec3::from)]
        );
        let ([middle, out], length) = drawn.marks().lengths[0];
        assert_eq!(
            (middle, length),
            (DVec3::new(135.0, 35.0, 18.0), drawn.length(Number::Side))
        );
        assert!(out.x > middle.x && out.y < middle.y, "outside of it: {out}");
        let half = drawn.length(Number::Side) / 2.0;
        drawn.set(Number::Side, half);
        let first = [[20., 20.], [120., 20.], [135., 35.], [80., 35.], [20., 80.]];
        assert_eq!(corners_of(&drawn), first);
        drawn.set(Number::Side, 2.0 * half);
        assert_eq!(corners_of(&drawn), STEP);
        drawn.trace(Tracing::HoldOther);
        assert_eq!(held(&drawn), Some(DVec3::new(150.0, 50.0, 18.0)));
        drawn.set(Number::Side, half);
        let second = [[20., 35.], [135., 35.], [150., 50.], [60., 50.], [20., 80.]];
        assert_eq!(corners_of(&drawn), second);
        // The next one starts with its first end again.
        click(&mut drawn, &[[100.0, 50.0]]);
        assert_eq!(held(&drawn), Some(DVec3::new(150.0, 50.0, 18.0)));
        drawn.trace(Tracing::AddCorner);
        assert_eq!(drawn.told().expect("one").picked, Some(Pick::Corner(3)));
        assert_eq!(corners_of(&drawn)[3], [105.0, 50.0]);
        assert_eq!(
            drawn.told().expect("one").count,
            5,
            "it is not one to look at yet"
        );
        // A corner that is chosen goes by its own distances.
        assert_eq!(drawn.length(Number::Distance(Axis::Y)), 50.0);
        drawn.set(Number::Distance(Axis::Y), 60.0);
        assert_eq!(corners_of(&drawn)[3], [105.0, 40.0]);
        drawn.trace(Tracing::RemoveCorner);
        assert_eq!(corners_of(&drawn), second);
        assert_eq!(drawn.told().expect("one").picked, None);
    }

    #[test]
    fn nothing_that_is_changed_can_make_it_cross_itself() {
        let triangle = [[20.0, 20.0], [120.0, 20.0], [20.0, 80.0]];
        let notch = [
            [20., 20.],
            [150., 20.],
            [150., 50.],
            [60., 50.],
            [60., 90.],
            [20., 90.],
        ];
        // What is dragged, and to where: over another side, or onto one.
        for (corners, from, to) in [
            (&STEP[..], [150.0, 50.0], [90.0, 10.0]),
            (&STEP[..], [60.0, 50.0], [60.0, 20.0]),
            (&notch[..], [60.0, 50.0], [10.0, 50.0]),
            (&triangle[..], [20.0, 80.0], [70.0, 20.0]),
            // Sides that go on past the one opposite.
            (&notch[..], [100.0, 50.0], [100.0, 5.0]),
            (&triangle[..], [70.0, 20.0], [70.0, 95.0]),
        ] {
            let mut drawn = closed(corners);
            drawn.set_depth(5.0);
            assert!(cuts(&drawn));
            drawn.grab(down_at(from[0], from[1]), false, FREE, MM);
            drawn.drag(down_at(to[0], to[1]), FREE, MM);
            let told = drawn.told().expect("one");
            assert!(told.fault.is_some() && !told.is_refused, "{from:?} {to:?}");
            assert!(!cuts(&drawn), "there is nothing to keep");
            let marks = drawn.marks();
            assert!(
                marks.lengths.is_empty() && drawn.measures().is_empty(),
                "in the way"
            );
            if let Some(Fault::Crosses { .. }) = told.fault {
                assert!(marks.meeting.is_some() && marks.crossing.len() == 2);
            }
            // It can go on to where it is possible again.
            drawn.drag(down_at(from[0] + 1.0, from[1] + 1.0), FREE, MM);
            assert!(cuts(&drawn));
            drawn.drag(down_at(to[0], to[1]), FREE, MM);
            drawn.let_go(false);
            assert_eq!(corners_of(&drawn), corners, "it goes back");
            assert!(cuts(&drawn) && drawn.told().expect("one").fault.is_none());
        }

        let mut drawn = closed(&notch);
        drawn.set_depth(5.0);
        click(&mut drawn, &[[60.0, 50.0]]);
        // The edge at the top is nearer.
        drawn.set(Number::Distance(Axis::Y), 85.0);
        let told = drawn.told().expect("one");
        assert!(told.is_refused && matches!(told.fault, Some(Fault::Crosses { .. })));
        assert_eq!(corners_of(&drawn), notch);
        drawn.set(Number::Distance(Axis::Y), 40.0);
        assert!(!drawn.told().expect("one").is_refused);
        assert_eq!(corners_of(&drawn)[3], [60.0, 60.0]);

        // Neither do the digits on the way to a number that is not possible.
        let mut drawn = closed(&notch);
        click(&mut drawn, &[[100.0, 50.0]]);
        for length in [1.0, 14.0, 140.0] {
            drawn.note_typing(Some(Number::Side));
            drawn.set(Number::Side, length);
        }
        assert!(drawn.told().expect("one").is_refused);
        assert_eq!(corners_of(&drawn), notch);

        // A side can take all of the next but one, and then no more.
        let mut drawn = closed(&notch);
        click(&mut drawn, &[[60.0, 70.0]]);
        drawn.set(Number::Side, 80.0);
        assert_eq!(corners_of(&drawn)[4], [60.0, 130.0]);
        click(&mut drawn, &[[100.0, 50.0]]);
        drawn.set(Number::Side, 140.0);
        let told = drawn.told().expect("one");
        assert!(told.is_refused && told.fault.is_some(), "{told:?}");
        assert_eq!(corners_of(&drawn)[4], [60.0, 130.0]);

        // Without its inner corner, a side would go across another.
        let hook = [
            [20., 20.],
            [150., 20.],
            [150., 90.],
            [60., 90.],
            [60., 60.],
            [100., 60.],
            [100., 40.],
            [20., 40.],
        ];
        let mut drawn = closed(&hook);
        click(&mut drawn, &[[60.0, 90.0]]);
        drawn.trace(Tracing::RemoveCorner);
        assert_eq!(corners_of(&drawn).len(), 7);
        let mut drawn = closed(&triangle);
        click(&mut drawn, &[[20.0, 20.0]]);
        drawn.trace(Tracing::RemoveCorner);
        assert_eq!(corners_of(&drawn), triangle, "it needs three");
    }

    #[test]
    fn it_goes_on_with_the_corners_of_what_was_drawn_another_way() {
        let mut drawn = on_top(Kind::Rectangle, false);
        drag(&mut drawn, [20.0, 30.0], [60.0, 60.0], Snap::default());
        drawn.set_depth(5.0);
        drawn.set_kind(Kind::Outline);
        let corners = [[20., 30.], [60., 30.], [60., 60.], [20., 60.]];
        assert_eq!(corners_of(&drawn), corners);
        assert!(cuts(&drawn));
        drawn.set_kind(Kind::Circle);
        assert_eq!(drawn.length(Number::Diameter), 30.0);
        // That has none, so this starts afresh.
        drawn.set_kind(Kind::Outline);
        assert!(drawn.is_tracing() && !cuts(&drawn));
        click(&mut drawn, &[[20.0, 20.0], [90.0, 20.0]]);
        drawn.set_kind(Kind::Rectangle);
        drawn.set_kind(Kind::Outline);
        assert_eq!(drawn.told().expect("one").count, 0);
    }

    #[test]
    fn a_thin_or_hollow_outline_is_still_seen_to_be_in_front_of_wood() {
        // All that is in the middle of its box is not in it.
        let corner = [
            [20., 20.],
            [150., 20.],
            [150., 21.],
            [21., 21.],
            [21., 90.],
            [20., 90.],
        ];
        let sliver = [[20., 20.], [150., 88.], [150., 90.]];
        // Only a little of the last one is on the board.
        let beside = [[199., 20.], [260., 90.], [260., 20.]];
        for corners in [&corner[..], &sliver[..], &beside[..]] {
            let mut drawn = closed_from(corners, 0.3);
            assert_eq!(drawn.depth_limits().1, 18.0, "{corners:?}");
            drawn.go_through();
            assert_eq!(drawn.behind(), super::super::Behind::Through);
            let (tip, _, _) = drawn.tip().expect("an arrow");
            assert!(drawn.traced().expect("one").has(tip.truncate()));
        }
    }

    #[test]
    fn one_that_stands_out_is_taken_hold_of_by_its_top() {
        let mut drawn = closed(&STEP);
        drawn.set_out(true);
        drawn.set_depth(40.0);
        let touched = |drawn: &Sketching, x, y| drawn.touched(down_at(x, y));
        assert_eq!(
            touched(&drawn, 121.0, 20.0),
            Some(Touch::Edge(Pick::Corner(1)))
        );
        assert_eq!(
            touched(&drawn, 100.0, 50.5),
            Some(Touch::Edge(Pick::Side(2)))
        );
        assert_eq!(touched(&drawn, 40.0, 40.0), Some(Touch::Shape));
        assert_eq!(touched(&drawn, 140.0, 80.0), None);
        let lit = drawn.lit(Touch::Edge(Pick::Side(2)));
        assert_eq!(lit, [[[150., 50., 58.], [60., 50., 58.]].map(DVec3::from)]);
        // From the side, its wall is what the pointer is on.
        let origin = DVec3::new(300.0, 30.0, 100.0);
        let level = Ray {
            origin,
            direction: (DVec3::new(130.0, 30.0, 40.0) - origin).normalize(),
        };
        let along = drawn.grip_under(level).expect("on its slope");
        assert!(
            (level.at(along).x - 130.0).abs() < 0.1,
            "{}",
            level.at(along)
        );
    }
}
