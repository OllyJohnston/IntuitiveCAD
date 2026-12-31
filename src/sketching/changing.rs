//! Changing a shape that stands out of a body already or an outline that was cut into it, much like
//! drawing it.

use glam::{DVec2, DVec3};

use super::{Kind, Manner, Sketching, State};
use crate::digging::{asked_of, side_of};
use crate::kernel::protocol::{Feature, Hole, HoleEdit, KernelCommand, Reshape, Retraced};
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::{Figure, Pull};
use crate::viewport::frame::OwnBox;
use crate::viewport::side::Side;
use crate::viewport::traced::Traced;

/// Less than anybody would type, but more than what is lost by working things out.
const NOTHING: f64 = 1e-7;
/// The cosine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1.0 - 1e-9;
/// How far what goes right through comes out at the other side, in millimetres.
const BEYOND: f64 = 1.0;

/// A shape as it is there, before it is changed.
pub(super) struct Original {
    hole: Box<Hole>,
    /// The box of what was drawn, whose own Z goes out of the side.
    own: OwnBox,
    /// The lowest and the highest corner on the side, and how far it goes out or in.
    shape: [DVec2; 2],
    depth: f64,
    is_through: bool,
    /// The same as in a [`State`].
    traced: Option<Traced>,
}

/// How far up something is, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Height {
    /// That of its lowest point above the floor, which is less than nothing for one below that.
    pub above_floor: f64,
    /// Whether it can go up and down on the side that it is on.
    pub can_change: bool,
}

/// What is being changed, if it is there already.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Changing {
    Hole,
    /// Something that stands out, this high up.
    Shape(Height),
    /// The same for something that is a piece of its own.
    Piece(Height),
}

impl Sketching {
    /// Starts to change a shape that stands out, or a hole if that is an outline.
    pub fn change(hole: &Hole, from_middle: bool) -> Option<Self> {
        let is_out = hole.base.is_some();
        let base = hole.base.as_ref().or(hole.opens.as_ref())?;
        let side = side_of(hole, base)?;
        let whole = (base.mesh.clone(), None);
        let own = OwnBox::of(&hole.mesh, &hole.contact);
        let size = own.reach[1] - own.reach[0];
        let is_round = hole.round_about(&own) == Some(Axis::Z);
        let kind = if is_round {
            Kind::Circle
        } else if hole.is_slot() {
            Kind::Slot
        } else if hole.polygon().is_some() {
            Kind::Polygon
        } else if hole.is_traced() {
            Kind::Outline
        } else {
            Kind::Rectangle
        };
        let half = across(&own, &side).map(|(axis, _)| size[axis as usize] / 2.0);
        let half = if is_round {
            DVec2::splat(size.x / 2.0)
        } else {
            DVec2::from(half)
        };
        let (middle, half) = match hole.polygon() {
            Some(polygon) => {
                let middle = own.middle_of(polygon).extend(own.reach[0].z);
                let half = DVec2::splat(polygon.across / 2.0);
                (own.frame.to_world(middle), half)
            }
            None => (own.middle(), half),
        };
        let middle = side.lay(middle);
        let shape = [middle - half, middle + half];
        let traced = match &hole.figure {
            // With its corners in the order that they were drawn in, by which its sides are numbered.
            Some(Figure::Outline(outline)) => Some(laid(outline, &own, &side)),
            _ => None,
        };
        let origins = traced.iter().flat_map(|traced| 0..traced.count());
        let origins = origins.map(Some).collect();
        let depth = size.z;
        let mut manner = Manner {
            kind,
            from_middle,
            ..Manner::default()
        };
        if let Some(polygon) = hole.polygon() {
            manner.sides = polygon.sides;
            manner.has_point_down = polygon.has_point_down;
        }
        let ids = (hole.body, hole.cutter);
        let near = own.middle();
        let mut drawn = Self::start(ids, side, whole, near, manner);
        drawn.state = State {
            shape: Some(shape),
            traced: traced.clone(),
            origins,
            pull: if is_out { depth } else { -depth },
            is_out,
            ..drawn.state
        };
        // It lies the way that it was drawn, wherever that is by now.
        if kind == Kind::Polygon {
            let [u, v, _] = drawn.side.ways();
            let foot = -own.frame.direction(Axis::Y);
            drawn.foot = DVec2::new(foot.dot(u), foot.dot(v));
        }
        drawn.is_separate = hole.is_piece;
        drawn.measure_from_nearest();
        drawn.look_behind();
        // Whatever goes right through stays that where it is thicker.
        drawn.set_depth(depth);
        drawn.original = Some(Original {
            hole: hole.clone().into(),
            own,
            shape,
            depth,
            is_through: drawn.state.is_through,
            traced,
        });
        Some(drawn)
    }

    /// The shape that is being changed, unless this is a new one.
    pub fn changed(&self) -> Option<&Hole> {
        self.original.as_ref().map(|original| &*original.hole)
    }

    /// The same in a few words, for saying so.
    pub fn changing(&self) -> Option<Changing> {
        match self.changed()?.feature() {
            Feature::Hole => Some(Changing::Hole),
            Feature::Raised => self.height().map(Changing::Shape),
            Feature::Piece => self.height().map(Changing::Piece),
        }
    }

    /// Whether it is a piece that stands nowhere near where it was drawn, so that there is nothing to
    /// measure from.
    pub(super) fn is_loose(&self) -> bool {
        let base = self.changed().and_then(|hole| hole.base.as_ref());
        base.is_some_and(|base| base.is_loose)
    }

    /// Whether what there is to change can be like this.
    pub fn is_possible(&self) -> bool {
        self.drawing().is_some()
    }

    /// How high up the shape is.
    fn height(&self) -> Option<Height> {
        let [min, max] = self.state.shape?;
        let [u, v, _] = self.drawn_ways();
        // From its middle down to the lowest point of the outline, at the same distance from the side.
        let down = self.figure()?.reach_along(-DVec2::new(u.z, v.z));
        let ends = [0.0, self.out()].map(|out| self.side.place(min.midpoint(max), out).z);
        Some(Height {
            above_floor: ends[0].min(ends[1]) - down,
            can_change: self.upwards().is_some(),
        })
    }

    /// Slides the shape up or down on its side, for it to be this high above the floor.
    pub fn set_height(&mut self, above_floor: f64) {
        let Some((height, up)) = self.height().zip(self.upwards()) else {
            return;
        };
        let by = up * (above_floor - height.above_floor);
        if let Some(shape) = &mut self.state.shape {
            shape.iter_mut().for_each(|end| *end += by);
        }
    }

    /// Where to go on the side to be a millimetre higher up, unless that is level.
    fn upwards(&self) -> Option<DVec2> {
        let [u, v, _] = self.side.ways();
        let up = DVec2::new(u.z, v.z);
        (up.length_squared() > NOTHING).then(|| up / up.length_squared())
    }

    /// What to ask of the kernel to have the shape like this, unless it already is.
    pub(super) fn asked_of(&self, original: &Original) -> Option<KernelCommand> {
        let [min, max] = self.state.shape?;
        let depth = match self.drawing()?.pull {
            Pull::By(by) => Some(by.abs()),
            Pull::Through => None,
        };
        let Original { hole, own, .. } = original;
        let before = original.shape[1] - original.shape[0];
        let after = max - min;
        let mut sizes = Vec::new();
        // How far the middle goes only because sides of it do.
        let mut grown = DVec3::ZERO;
        // The end that is on the side stays there.
        let far = if self.is_out() { End::Max } else { End::Min };
        match depth {
            Some(depth) if (depth - original.depth).abs() > NOTHING => {
                sizes.push((Size::Along(Axis::Z, far), depth));
            }
            None if !original.is_through => {
                sizes.push((Size::Along(Axis::Z, far), self.farthest() + BEYOND));
            }
            _ => {}
        }
        let is_wider = (after - before).x.abs() > NOTHING;
        let mut polygon = None;
        let mut traced = None;
        match self.manner.kind {
            Kind::Rectangle | Kind::Slot => {
                for (axis, way) in across(own, &self.side) {
                    let by = after[way] - before[way];
                    if by.abs() > NOTHING {
                        sizes.push((Size::Along(axis, End::Max), after[way]));
                        grown += own.frame.direction(axis) * by / 2.0;
                    }
                }
            }
            Kind::Circle if is_wider => sizes.push((Size::Diameter(Axis::Z), after.x)),
            Kind::Circle => {}
            Kind::Outline => traced = self.retraced(original),
            Kind::Polygon => {
                let now = hole.polygon().and_then(|old| {
                    let across = if is_wider { after.x } else { old.across };
                    let now = self.manner.polygon(across);
                    (now != old).then_some(now)
                });
                polygon = now;
            }
        }
        let was = original.shape[0].midpoint(original.shape[1]);
        let [was, now] = [was, min.midpoint(max)].map(|at| self.side.place(at, 0.0));
        let by = now - was - grown;
        let is_moved = by.abs().max_element() > NOTHING;
        if !is_moved && sizes.is_empty() && polygon.is_none() && traced.is_none() {
            return None;
        }
        let by = if is_moved { by } else { DVec3::ZERO };
        let reshape = Reshape {
            // It was drawn before it was turned.
            by: hole.turn.transpose() * by,
            sizes,
            polygon,
            traced: traced.map(Box::new),
            ..Reshape::default()
        };
        Some(asked_of(hole, HoleEdit::Reshape(reshape)))
    }

    /// How far in from the side there is anything of the body.
    fn farthest(&self) -> f64 {
        let points = self.whole.vertices.iter();
        let points = points.map(|vertex| vertex.position.as_dvec3());
        let level = self.side.place(DVec2::ZERO, 0.0);
        let depths = points.map(|at| (level - at).dot(self.side.out()));
        depths.fold(0.0, f64::max)
    }

    /// The corners of an outline by the ways that it was drawn, unless they all are where they were.
    fn retraced(&self, original: &Original) -> Option<Retraced> {
        let (now, was) = (self.state.traced.as_ref()?, original.traced.as_ref()?);
        let is_near = |(one, other): (&DVec2, &DVec2)| one.distance(*other) <= NOTHING;
        let are_same =
            now.count() == was.count() && now.corners.iter().zip(&was.corners).all(is_near);
        let origins = &self.state.origins;
        let turns = now.turns().map(|corner| origins[corner]);
        let has_other_sides = !turns.eq(was.turns().map(Some));
        if are_same && !has_other_sides {
            return None;
        }
        let ways = [Axis::X, Axis::Y].map(|axis| original.own.frame.direction(axis));
        let [u, v, _] = self.side.ways();
        let corners = now.corners.iter().map(|at| {
            let at = u * at.x + v * at.y;
            DVec2::from(ways.map(|way| way.dot(at)))
        });
        Some(Retraced {
            outline: Traced::new(corners.collect::<Vec<_>>()),
            has_other_sides,
        })
    }
}

/// An outline as it lies on a side, about the middle of the box around it.
fn laid(outline: &Traced, own: &OwnBox, side: &Side) -> Traced {
    let [low, high] = outline.bounds();
    let middle = low.midpoint(high);
    let [x, y] = [Axis::X, Axis::Y].map(|axis| own.frame.direction(axis));
    let [u, v, _] = side.ways();
    let corners = outline.corners.iter().map(|at| {
        let at = *at - middle;
        let at = x * at.x + y * at.y;
        DVec2::new(at.dot(u), at.dot(v))
    });
    Traced::new(corners.collect::<Vec<_>>())
}

/// Which axis of what was drawn goes along each way of its side, with the number of that way.
fn across(own: &OwnBox, side: &Side) -> [(Axis, usize); 2] {
    let is_first = |way: usize| own.frame.direction(Axis::X).dot(side.ways()[way]).abs() > SAME_WAY;
    if is_first(0) {
        [(Axis::X, 0), (Axis::Y, 1)]
    } else {
        [(Axis::Y, 0), (Axis::X, 1)]
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use glam::Vec3;

    use super::*;
    use crate::digging::Number;
    use crate::digging::row::Drilling;
    use crate::kernel::modeler::Modeler;
    use crate::kernel::protocol::{BodyId, CutOut, CutSite, HoleRow, HoleSpot, KernelResult};
    use crate::repeating::Fit;
    use crate::shape_maker::SIZE_LIMITS;
    use crate::sketching::Behind;
    use crate::sketching::outlining::{Pick, Tracing};
    use crate::snap::Snap;
    use crate::units::LengthUnit;
    use crate::viewport::drawing::{Drawing, Figure};
    use crate::viewport::mirror::Mirror;
    use crate::viewport::picking::Ray;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::rotation::Rotation;

    const MM: LengthUnit = LengthUnit::Millimetre;
    const RAIL: BodyId = BodyId(0);
    const PIECE: BodyId = BodyId(8);
    const SIZE: DVec3 = DVec3::new(120.0, 80.0, 18.0);

    /// A rail 100 above the floor with a shape on its end that is 20 out, 25 from one edge and 9 up.
    fn rail(figure: Figure, later: impl IntoIterator<Item = KernelCommand>) -> Modeler {
        rail_with(figure, Pull::By(20.0), later)
    }

    /// The same with that going as far as this, which can be into it.
    fn rail_with(
        figure: Figure,
        pull: Pull,
        later: impl IntoIterator<Item = KernelCommand>,
    ) -> Modeler {
        let mut modeler = Modeler::default();
        let board = KernelCommand::CreateBox {
            body: RAIL,
            min: DVec3::Z * 100.0,
            size: SIZE,
            color: Vec3::ONE,
        };
        let drawing = Drawing {
            ways: [DVec3::Y, DVec3::Z, DVec3::X],
            middle: DVec3::new(120.0, 25.0, 109.0),
            figure,
            pull,
        };
        let shape = KernelCommand::CutWith(CutOut {
            cutter: BodyId(7),
            from: vec![CutSite {
                body: RAIL,
                board: None,
            }],
            clearance: None,
            drawn: Some(drawing.into()),
            is_separate: false,
            reshaped: Vec::new(),
            rows: Vec::new(),
        });
        for edit in [board, shape].into_iter().chain(later) {
            carry_out(&mut modeler, edit);
        }
        modeler
    }

    fn carry_out(modeler: &mut Modeler, edit: KernelCommand) {
        let done = modeler.execute(edit);
        let is_done = matches!(
            done,
            KernelResult::MeshUpdate { .. } | KernelResult::Rebuilt { .. }
        );
        assert!(is_done, "{done:?}");
    }

    /// The box of the shape that stands out, by its lowest and highest corner.
    fn shape_of(modeler: &Modeler) -> [DVec3; 2] {
        modeler.holes_of(RAIL)[0]
            .removed
            .cutter()
            .solid
            .bounding_box()
    }

    fn found(modeler: &mut Modeler) -> Hole {
        find(modeler, 0).expect("one")
    }

    /// Looks for the hole or the shape with this number, or says why that cannot be changed.
    fn find(modeler: &mut Modeler, number: usize) -> Result<Hole, String> {
        let made = &modeler.holes_of(RAIL)[number];
        let own = made.removed.cutter().own_box();
        let [min, max] = own.reach;
        let middle = min.midpoint(max);
        let (at, look) = match &made.figure {
            // One of its sides, close to the side that it goes into.
            Some(Figure::Outline(outline)) if !made.is_raised => {
                let [from, to] = outline.side(0);
                let at = middle.truncate() + from.midpoint(to);
                let look = outline.look(0) * outline.area().signum();
                (at.extend(max.z - 1.0), look.extend(0.0))
            }
            _ => (middle.with_z(max.z), DVec3::Z),
        };
        let spot = HoleSpot {
            body: RAIL,
            at: own.frame.to_world(at),
            look: own.frame.to_world(look) - own.frame.to_world(DVec3::ZERO),
        };
        match modeler.execute(KernelCommand::FindHole(spot)) {
            KernelResult::HoleFound(_, Ok(found)) => Ok(*found.expect("one")),
            KernelResult::HoleFound(_, Err(why)) => Err(why.reason),
            other => panic!("{other:?}"),
        }
    }

    fn middle_of(hole: &Hole) -> DVec3 {
        let own = OwnBox::of(&hole.mesh, &hole.contact);
        let Some(polygon) = hole.polygon() else {
            return own.middle();
        };
        let level = own.reach[0].z.midpoint(own.reach[1].z);
        let middle = own.middle_of(polygon).extend(level);
        own.frame.to_world(middle)
    }

    fn started(modeler: &mut Modeler) -> Sketching {
        let mut drawn = Sketching::change(&found(modeler), false).expect("a side");
        drawn.look(3.0, false);
        assert_eq!(drawn.command(), None, "nothing has changed yet");
        drawn
    }

    fn assert_shape(modeler: &Modeler, min: [f64; 3], max: [f64; 3]) {
        let shape = shape_of(modeler);
        for (is, expected) in shape.into_iter().zip([min, max]) {
            assert!(is.abs_diff_eq(expected.into(), 1e-4), "{shape:?}");
        }
    }

    const BLOCK: Figure = Figure::Rectangle([10.0, 6.0]);
    const SLOT: Figure = Figure::Slot([10.0, 6.0]);
    const TRIANGLE: Figure = Figure::Polygon(Polygon {
        sides: 3,
        across: 9.0,
        has_point_down: false,
    });

    /// Something like a hook around its middle, which nothing turns or flips onto itself.
    fn hook() -> Figure {
        let corners = [
            [-7., -6.],
            [7., -6.],
            [7., 4.],
            [4., 6.],
            [4., 1.],
            [-7., 1.],
        ];
        Figure::Outline(Traced::new(corners.map(DVec2::from)))
    }

    #[test]
    fn every_number_of_a_shape_can_be_typed() {
        let mut modeler = rail(BLOCK, []);
        assert_shape(&modeler, [120.0, 20.0, 106.0], [140.0, 30.0, 112.0]);
        let mut drawn = started(&mut modeler);
        let is = |drawn: &Sketching, number| (drawn.length(number) * 1e4).round() / 1e4;
        let told = [
            (Number::Size(Axis::Y), 10.0),
            (Number::Size(Axis::Z), 6.0),
            (Number::Distance(Axis::Y), 20.0),
            (Number::Distance(Axis::Z), 6.0),
        ];
        assert_eq!(drawn.numbers(), told.map(|(number, _)| number));
        for (number, length) in told {
            assert_eq!(is(&drawn, number), length, "{number:?}");
        }
        assert!((drawn.depth() - 20.0).abs() < 1e-4);
        let height = drawn.height().expect("one");
        assert!(height.can_change && (height.above_floor - 106.0).abs() < 1e-4);

        drawn.set(Number::Size(Axis::Y), 30.0);
        drawn.set(Number::Distance(Axis::Y), 5.0);
        drawn.set(Number::Size(Axis::Z), 8.0);
        drawn.set_depth(35.0);
        drawn.set_height(103.0);
        assert_eq!(is(&drawn, Number::Distance(Axis::Z)), 3.0);
        carry_out(&mut modeler, drawn.command().expect("changed"));
        assert_shape(&modeler, [120.0, 5.0, 103.0], [155.0, 35.0, 111.0]);
    }

    #[test]
    fn a_shape_ends_up_as_shown_however_its_body_was_turned_since() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: RAIL,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![turn(Axis::Z, 180.0)],
            vec![turn(Axis::Y, 90.0)],
            vec![flip(Axis::X)],
            vec![flip(Axis::Y), turn(Axis::X, 90.0)],
            vec![turn(Axis::X, 30.0), turn(Axis::Z, 45.0), flip(Axis::Z)],
        ];
        for later in laters {
            for figure in [
                BLOCK,
                Figure::Circle { radius: 4.0 },
                SLOT,
                TRIANGLE,
                hook(),
            ] {
                let what = format!("{figure:?} {later:?}");
                let mut modeler = rail(figure, later.clone());
                let mut drawn = started(&mut modeler);
                let first = drawn.numbers()[0];
                drawn.set(first, 12.0);
                let distance = drawn.numbers().pop().expect("some");
                drawn.set(distance, drawn.length(distance) + 1.5);
                drawn.set_depth(31.0);
                let [min, max] = drawn.state.shape.expect("one");
                let expected = drawn.side.place(min.midpoint(max), 15.5);
                carry_out(&mut modeler, drawn.command().expect("changed"));
                let made = found(&mut modeler);
                let is = middle_of(&made);
                assert!(is.abs_diff_eq(expected, 1e-3), "{what}: {is} {expected}");
                let again = started(&mut modeler);
                // A distance may be measured from the other edge by now.
                let is_size = !matches!(first, Number::Distance(_));
                assert!(
                    !is_size || (again.length(first) - 12.0).abs() < 1e-3,
                    "{what}"
                );
                assert!((again.depth() - 31.0).abs() < 1e-3, "{what}");
            }
        }
    }

    #[test]
    fn a_polygon_gets_other_sides_and_the_other_way_up_just_as_shown() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: RAIL,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![],
            vec![turn(Axis::X, 90.0)],
            vec![flip(Axis::Z), turn(Axis::X, 30.0)],
            vec![turn(Axis::Z, 45.0), flip(Axis::Y)],
        ];
        for later in laters {
            let mut modeler = rail(TRIANGLE, later.clone());
            for (sides, has_point_down) in [(3, true), (5, true), (5, false), (6, false)] {
                let what = format!("{sides} {has_point_down} {later:?}");
                let mut drawn = started(&mut modeler);
                assert_eq!(drawn.manner().kind, Kind::Polygon);
                drawn.set_manner(Manner {
                    sides,
                    has_point_down,
                    ..drawn.manner()
                });
                assert!((drawn.length(Number::Across) - 9.0).abs() < 1e-6, "{what}");
                let shown = drawn.outline(DVec3::X * 900.0);
                let shown: Vec<_> = shown.foot.iter().chain(&shown.inside).flatten().collect();
                carry_out(&mut modeler, drawn.command().expect("changed"));
                let made = found(&mut modeler);
                let corners = made.mesh.vertices.iter();
                let corners: Vec<_> = corners.map(|corner| corner.position.as_dvec3()).collect();
                let has = |all: &[DVec3], one: DVec3| {
                    all.iter().any(|other| other.abs_diff_eq(one, 1e-3))
                };
                assert!(shown.iter().all(|at| has(&corners, **at)), "{what}");
                let shown: Vec<_> = shown.into_iter().copied().collect();
                assert!(corners.iter().all(|at| has(&shown, *at)), "{what}");
            }
        }
    }

    #[test]
    fn an_outline_keeps_its_corners_wherever_it_is_moved_to() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: RAIL,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![],
            vec![flip(Axis::Y)],
            vec![flip(Axis::Z), turn(Axis::X, 30.0)],
            vec![turn(Axis::Z, 45.0), flip(Axis::X), turn(Axis::Y, 20.0)],
        ];
        for later in laters {
            let mut modeler = rail(hook(), later.clone());
            let mut drawn = started(&mut modeler);
            assert_eq!(drawn.manner().kind, Kind::Outline);
            assert_eq!(drawn.told().expect("an outline").count, 6);
            let numbers = drawn.numbers();
            assert_eq!(numbers.len(), 2, "{numbers:?}");
            let at = |drawn: &Sketching| drawn.length(numbers[0]);
            let to = at(&drawn) + 6.0;
            drawn.set(numbers[0], to);
            assert!((at(&drawn) - to).abs() < 1e-6);
            drawn.set_depth(12.0);
            let shown = drawn.outline(DVec3::X * 900.0);
            let shown: Vec<_> = shown
                .foot
                .into_iter()
                .chain(shown.inside)
                .flatten()
                .collect();
            carry_out(&mut modeler, drawn.command().expect("changed"));
            let made = found(&mut modeler);
            let corners = made.mesh.vertices.iter();
            let corners: Vec<_> = corners.map(|corner| corner.position.as_dvec3()).collect();
            let has =
                |all: &[DVec3], one: DVec3| all.iter().any(|other| other.abs_diff_eq(one, 1e-3));
            assert!(shown.iter().all(|at| has(&corners, *at)), "{later:?}");
            assert!(corners.iter().all(|at| has(&shown, *at)), "{later:?}");
        }
    }

    fn all_volume(modeler: &Modeler) -> f64 {
        modeler.body(RAIL).expect("there").shape.solid.volume()
    }

    /// Goes about this far straight from one place on the side to another.
    fn drag(drawn: &mut Sketching, from: DVec2, to: DVec2) {
        let level = drawn.out().max(0.0);
        let out = drawn.side.out();
        let ray = |at| Ray {
            origin: drawn.side.place(at, level) + out * 50.0,
            direction: -out,
        };
        let (from, to) = (ray(from), ray(to));
        let free = Snap {
            is_on: false,
            ..Snap::default()
        };
        drawn.grab(from, false, free, MM);
        drawn.drag(to, free, MM);
    }

    #[test]
    fn corners_and_sides_of_what_is_there_change_just_as_shown() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = |axis| KernelCommand::MirrorBody {
            body: RAIL,
            copy: None,
            mirror: Mirror { axis, by: 0.0 },
        };
        let laters = [
            vec![],
            vec![flip(Axis::Y)],
            vec![flip(Axis::Z), turn(Axis::X, 30.0)],
            vec![turn(Axis::Z, 45.0), flip(Axis::X), turn(Axis::Y, 20.0)],
        ];
        let whole = SIZE.element_product();
        for pull in [Pull::By(20.0), Pull::By(-20.0), Pull::Through] {
            for later in &laters {
                let what = format!("{pull:?} {later:?}");
                let mut modeler = rail_with(hook(), pull, later.clone());
                let mut drawn = started(&mut modeler);
                let depth = drawn.depth();
                let expected = if pull == Pull::Through { SIZE.x } else { 20.0 };
                assert!((depth - expected).abs() < 1e-3, "{what}: {depth}");
                assert_eq!(drawn.is_out(), pull == Pull::By(20.0));

                // A corner, then the length of the side before it, and then one more on that.
                let traced = drawn.traced().expect("one");
                let middle = traced.bounds()[0].midpoint(traced.bounds()[1]);
                let lowest = (0..6).max_by(|a, b| {
                    let off = |corner| traced.corner(corner).distance(middle);
                    off(*a).total_cmp(&off(*b))
                });
                let corner = lowest.expect("some");
                let from = traced.corner(corner);
                let to = from + (from - middle) * 0.1;
                drag(&mut drawn, from, to);
                drawn.let_go(false);
                assert_eq!(
                    drawn.told().expect("one").picked,
                    Some(Pick::Corner(corner))
                );
                let now = drawn.traced().expect("one");
                for (number, at) in now.corners.iter().enumerate() {
                    let was = if number == corner {
                        to
                    } else {
                        traced.corner(number)
                    };
                    assert!(at.abs_diff_eq(was, 1e-6), "{what}: {number} {at} {was}");
                }
                let [from, to] = now.side(corner);
                drag(&mut drawn, from.midpoint(to), from.midpoint(to));
                assert!(drawn.click());
                drawn.let_go(false);
                assert_eq!(drawn.numbers()[0], Number::Side);
                let longer = drawn.length(Number::Side) + 0.5;
                drawn.set(Number::Side, longer);
                assert!((drawn.length(Number::Side) - longer).abs() < 1e-6);
                drawn.trace(Tracing::AddCorner);
                let added = drawn.traced().expect("one");
                let at = added.corner(corner + 1);
                drag(&mut drawn, at, at.lerp(middle, -0.05));
                drawn.let_go(false);

                let shown = drawn.traced().expect("one");
                let ends = [0.0, drawn.out()];
                let shown_at = |out| shown.corners.iter().map(move |at| (*at, out));
                let shown_at: Vec<_> = ends.into_iter().flat_map(shown_at).collect();
                let shown_at = shown_at.iter().map(|(at, out)| drawn.side.place(*at, *out));
                let shown_at: Vec<_> = shown_at.collect();
                carry_out(&mut modeler, drawn.command().expect("changed"));
                let volume = whole + shown.area().abs() * drawn.out();
                let is = all_volume(&modeler);
                assert!((is - volume).abs() < 0.1, "{what}: {is} {volume}");
                let edges = &modeler.body(RAIL).expect("there").mesh.edges;
                let hollows = &modeler.body(RAIL).expect("there").mesh.hollows;
                let ends: Vec<_> = edges
                    .iter()
                    .chain(hollows)
                    .flat_map(|edge| edge.ends)
                    .collect();
                for at in shown_at {
                    let is_there = ends.iter().any(|end| end.abs_diff_eq(at, 1e-3));
                    assert!(is_there, "{what}: {at}");
                }
                let again = started(&mut modeler);
                assert_eq!(again.told().expect("one").count, 7);
                assert!((again.depth() - depth).abs() < 1e-3, "{what}");
            }
        }
    }

    #[test]
    fn it_is_where_it_shows_in_a_board_of_another_size_and_in_a_row() {
        let resized = |called, end, length| KernelCommand::ResizeBody {
            body: RAIL,
            size: Size::Along(called, end),
            called,
            length,
            keeps_raised: true,
        };
        let bigger = KernelCommand::ScaleBody {
            body: RAIL,
            factor: 2.0,
        };
        let laters = [
            resized(Axis::X, End::Min, 150.0),
            resized(Axis::Y, End::Max, 95.0),
            resized(Axis::Z, End::Min, 25.0),
        ];
        for pull in [Pull::By(20.0), Pull::By(-20.0), Pull::Through] {
            for later in &laters {
                let what = format!("{pull:?} {later:?}");
                let mut modeler = rail_with(hook(), pull, [later.clone()]);
                let row = HoleEdit::Repeat(HoleRow {
                    more: 1,
                    by: DVec3::Y * 30.0,
                    only: None,
                });
                let hole = match find(&mut modeler, 0) {
                    Ok(hole) => hole,
                    Err(reason) => {
                        // What went right through a board does not go along with its thickness.
                        assert_eq!(reason, "Scaled since");
                        let KernelCommand::ResizeBody { called, .. } = later else {
                            unreachable!()
                        };
                        assert!(pull == Pull::Through && *called == Axis::X, "{what}");
                        continue;
                    }
                };
                carry_out(&mut modeler, asked_of(&hole, row));
                for number in 0..2 {
                    let hole = find(&mut modeler, number).expect("one");
                    let mut drawn = Sketching::change(&hole, false).expect("a side");
                    drawn.look(3.0, false);
                    assert_eq!(drawn.command(), None, "{what}");
                    let traced = drawn.traced().expect("one");
                    let [low, high] = traced.bounds();
                    let shape = drawn.state.shape.expect("one");
                    assert!(low.abs_diff_eq(shape[0], 1e-6) && high.abs_diff_eq(shape[1], 1e-6));
                    // One corner of both of them, a little further out each time.
                    let from = traced.corner(0);
                    let to = from + (from - low.midpoint(high)) * 0.1;
                    drag(&mut drawn, from, to);
                    drawn.let_go(false);
                    let before = all_volume(&modeler);
                    let more = drawn.traced().expect("one").area().abs() - traced.area().abs();
                    let depth = drawn.depth() * drawn.out().signum();
                    carry_out(&mut modeler, drawn.command().expect("changed"));
                    let is = all_volume(&modeler);
                    let expected = before + 2.0 * more * depth;
                    assert!(
                        (is - expected).abs() < 0.1,
                        "{what} {number}: {is} {expected}"
                    );
                }
            }
            let mut modeler = rail_with(hook(), pull, [bigger.clone()]);
            assert_eq!(find(&mut modeler, 0).err().as_deref(), Some("Scaled since"));
        }
    }

    /// A hook that was drawn on the end of the rail as a piece of its own, and what became of it.
    fn piece(later: impl IntoIterator<Item = KernelCommand>) -> (Modeler, Hole) {
        let mut modeler = rail(hook(), []);
        carry_out(&mut modeler, KernelCommand::Undo);
        let drawing = Drawing {
            ways: [DVec3::Y, DVec3::Z, DVec3::X],
            middle: DVec3::new(120.0, 25.0, 109.0),
            figure: hook(),
            pull: Pull::By(20.0),
        };
        let shape = KernelCommand::CutWith(CutOut {
            cutter: PIECE,
            from: vec![CutSite {
                body: RAIL,
                board: None,
            }],
            clearance: None,
            drawn: Some(drawing.into()),
            is_separate: true,
            reshaped: Vec::new(),
            rows: Vec::new(),
        });
        for edit in [shape].into_iter().chain(later) {
            carry_out(&mut modeler, edit);
        }
        let hole = piece_in(&mut modeler);
        (modeler, hole)
    }

    fn piece_in(modeler: &mut Modeler) -> Hole {
        let spot = HoleSpot {
            body: PIECE,
            at: modeler.body(PIECE).expect("there").contact.middle(),
            look: DVec3::Z,
        };
        match modeler.execute(KernelCommand::FindHole(spot)) {
            KernelResult::HoleFound(_, Ok(Some(found))) => *found,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_piece_has_the_same_handles_wherever_it_has_gone_but_no_distances_from_nothing() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: PIECE,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = KernelCommand::MirrorBody {
            body: PIECE,
            copy: None,
            mirror: Mirror {
                axis: Axis::Y,
                by: 0.0,
            },
        };
        let away = KernelCommand::MoveBody {
            body: PIECE,
            by: DVec3::new(60.0, 0.0, 0.0),
        };
        let down = KernelCommand::SnapToFloor { body: PIECE };
        for (later, is_loose) in [
            (vec![], false),
            (vec![away.clone()], true),
            (
                vec![away, turn(Axis::Y, 60.0), flip, down, turn(Axis::X, 90.0)],
                true,
            ),
        ] {
            let what = format!("{later:?}");
            let (mut modeler, hole) = piece(later);
            let mut drawn = Sketching::change(&hole, false).expect("a side");
            drawn.look(3.0, false);
            assert_eq!(drawn.command(), None, "{what}");
            assert!(matches!(drawn.changing(), Some(Changing::Piece(_))));
            assert!(drawn.is_separate && drawn.growth().is_none());
            let count = if is_loose { 0 } else { 2 };
            assert_eq!(drawn.numbers().len(), count, "{what}");
            assert_eq!(drawn.measures().len(), count, "{what}");
            assert_eq!(drawn.paper(5.0).is_empty(), is_loose);
            assert_eq!(drawn.paper_edges().is_empty(), is_loose);
            assert_eq!(drawn.centred().is_empty(), is_loose);

            let before = drawn.traced().expect("one");
            let outwards = (before.corner(1) - before.corner(0)).normalize() * 6.0;
            drag(&mut drawn, before.corner(1), before.corner(1) + outwards);
            drawn.let_go(false);
            drawn.set_depth(25.0);
            let shown = drawn.traced().expect("one");
            let [low, high] = drawn.state.shape.expect("one");
            let middle = drawn.side.place(low.midpoint(high), 12.5);
            carry_out(&mut modeler, drawn.command().expect("changed"));
            let volume = modeler.body(PIECE).expect("there").shape.solid.volume();
            let expected = shown.area().abs() * 25.0;
            assert!(
                (volume - expected).abs() < 1e-2,
                "{what}: {volume} {expected}"
            );
            let again = piece_in(&mut modeler);
            assert!(middle_of(&again).abs_diff_eq(middle, 1e-3), "{what}");
            // It starts from there the next time.
            let drawn = Sketching::change(&again, false).expect("a side");
            assert_eq!(drawn.command(), None, "{what}");
            assert!((drawn.traced().expect("one").area() - shown.area()).abs() < 1e-3);
        }
    }

    #[test]
    fn what_would_cross_itself_cannot_be_kept_and_goes_back() {
        for pull in [Pull::By(20.0), Pull::By(-20.0), Pull::Through] {
            let mut modeler = rail_with(hook(), pull, []);
            let mut drawn = started(&mut modeler);
            assert!(drawn.is_possible());
            let before = drawn.traced().expect("one");
            // Over the side opposite.
            let to = before.corner(4) + DVec2::NEG_Y * 9.0;
            drag(&mut drawn, before.corner(4), to);
            assert!(drawn.told().expect("one").fault.is_some());
            assert!(!drawn.is_possible() && drawn.command().is_none());
            drawn.let_go(false);
            assert!(drawn.is_possible() && drawn.command().is_none());
            assert_eq!(drawn.traced(), Some(before));
        }
    }

    #[test]
    fn a_hole_can_be_deeper_or_go_right_through_but_never_come_out() {
        let whole = SIZE.element_product();
        let mut modeler = rail_with(hook(), Pull::By(-20.0), []);
        let Figure::Outline(outline) = hook() else {
            unreachable!()
        };
        let area = outline.area();
        for depth in [35.0, SIZE.x, 8.0] {
            let mut drawn = started(&mut modeler);
            assert!(drawn.can_go_through());
            drawn.set_depth(depth);
            carry_out(&mut modeler, drawn.command().expect("changed"));
            let left = all_volume(&modeler);
            assert!((left - whole + area * depth).abs() < 0.1, "{depth}");
            let again = started(&mut modeler);
            assert!((again.depth() - depth).abs() < 1e-3);
            let is_through = depth == SIZE.x;
            assert_eq!(again.behind() == Behind::Through, is_through);
            let [min, max] = shape_of(&modeler);
            assert_eq!(
                (max - min).x > SIZE.x + 0.5,
                is_through,
                "with no skin left"
            );
        }
        let mut drawn = started(&mut modeler);
        let free = Snap::default();
        drawn.pull_to(15.0, free, MM);
        assert!(!drawn.is_out() && (drawn.depth() - SIZE_LIMITS.0).abs() < 1e-9);
    }

    #[test]
    fn sides_only_count_differently_if_a_corner_is_new_or_gone() {
        let mut modeler = rail_with(hook(), Pull::Through, []);
        let has_others = |changes: &[(Pick, Tracing)], modeler: &mut Modeler| {
            let mut drawn = started(modeler);
            for (pick, change) in changes {
                drawn.pick(Some(*pick));
                drawn.trace(*change);
                assert!(!drawn.told().expect("one").is_refused);
                if *change == Tracing::AddCorner {
                    let Some(Pick::Corner(corner)) = drawn.told().expect("one").picked else {
                        panic!("the new one is chosen")
                    };
                    assert_eq!(corner, 2);
                    let across = Number::Distance(Axis::Y);
                    drawn.set(across, drawn.length(across) + 0.1);
                }
            }
            drawn
                .retraced(drawn.original.as_ref().expect("one"))
                .map(|now| now.has_other_sides)
        };
        let add = (Pick::Side(1), Tracing::AddCorner);
        assert_eq!(has_others(&[], &mut modeler), None);
        assert_eq!(has_others(&[add], &mut modeler), Some(true));
        let before = (Pick::Corner(1), Tracing::RemoveCorner);
        assert_eq!(has_others(&[add, before], &mut modeler), Some(true));
        let back = (Pick::Corner(2), Tracing::RemoveCorner);
        assert_eq!(has_others(&[add, back], &mut modeler), None);
        let other = (Pick::Corner(5), Tracing::RemoveCorner);
        assert_eq!(has_others(&[add, other], &mut modeler), Some(true));
        assert_eq!(has_others(&[other], &mut modeler), Some(true));
    }

    #[test]
    fn a_slot_can_become_a_circle_and_a_slot_again_the_other_way() {
        let turn = |axis, degrees| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        let flip = KernelCommand::MirrorBody {
            body: RAIL,
            copy: None,
            mirror: Mirror {
                axis: Axis::Y,
                by: 0.0,
            },
        };
        let laters = [vec![], vec![turn(Axis::X, 30.0), turn(Axis::Z, 45.0), flip]];
        for later in laters {
            let mut modeler = rail(SLOT, later);
            for [y, z] in [[8.0, 8.0], [20.0, 8.0], [6.0, 16.0], [16.0, 6.0]] {
                let mut drawn = started(&mut modeler);
                assert_eq!(drawn.manner().kind, Kind::Slot);
                let numbers = drawn.numbers();
                let [Number::Size(_), Number::Size(_), ..] = numbers[..] else {
                    panic!("{numbers:?}");
                };
                drawn.set(numbers[0], y);
                drawn.set(numbers[1], z);
                let [min, max] = drawn.state.shape.expect("one");
                let expected = drawn.side.place(min.midpoint(max), 10.0);
                carry_out(&mut modeler, drawn.command().expect("changed"));
                let made = found(&mut modeler);
                let is = OwnBox::of(&made.mesh, &made.contact).middle();
                assert!(is.abs_diff_eq(expected, 1e-3), "{y} × {z}: {is} {expected}");
                let cutter = modeler.holes_of(RAIL)[0].removed.cutter().solid.volume();
                let width = y.min(z);
                let area = (y - z).abs() * width + PI * width * width / 4.0;
                assert!((cutter - area * 20.0).abs() < 1e-3, "{y} × {z}: {cutter}");
                let body = modeler.body(RAIL).expect("there").shape.solid.volume();
                assert!((body - SIZE.element_product() - area * 20.0).abs() < 1e-3);
            }
        }
    }

    #[test]
    fn the_height_is_that_of_the_lowest_point_and_cannot_change_on_a_level_side() {
        let turned = |(axis, degrees)| KernelCommand::RotateBody {
            body: RAIL,
            rotation: Rotation::new(axis, degrees, None).expect("a turn"),
        };
        // On its edge, and with the shape sloping up and down.
        let turns = [(Axis::X, 45.0), (Axis::Y, -30.0), (Axis::Y, 30.0)];
        let figures = [
            BLOCK,
            Figure::Circle { radius: 4.0 },
            SLOT,
            TRIANGLE,
            hook(),
        ];
        for (figure, turn) in figures
            .iter()
            .flat_map(|on| turns.map(|turn| (on.clone(), turn)))
        {
            let mut modeler = rail(figure, [turned(turn)]);
            let mut drawn = started(&mut modeler);
            let lowest = shape_of(&modeler)[0].z;
            let height = drawn.height().expect("one");
            assert!(
                (height.above_floor - lowest).abs() < 0.02,
                "{height:?} {lowest}"
            );
            drawn.set_height(lowest + 1.0);
            carry_out(&mut modeler, drawn.command().expect("changed"));
            let now = shape_of(&modeler)[0].z;
            assert!((now - lowest - 1.0).abs() < 1e-3, "{now} {lowest}");
        }
        let mut modeler = rail(BLOCK, [turned((Axis::Y, -90.0))]);
        let mut drawn = started(&mut modeler);
        let height = drawn.height().expect("one");
        assert!(!height.can_change);
        assert!((height.above_floor - shape_of(&modeler)[0].z).abs() < 1e-3);
        drawn.set_height(5.0);
        assert_eq!(drawn.command(), None);
    }

    /// From straight in front of the end of the rail.
    fn onto_end(y: f64, z: f64) -> Ray {
        Ray {
            origin: DVec3::new(500.0, y, z),
            direction: DVec3::NEG_X,
        }
    }

    #[test]
    fn it_can_be_dragged_about_but_not_pushed_in_or_drawn_anew() {
        let snap = Snap::default();
        let mut modeler = rail(BLOCK, []);
        let mut drawn = started(&mut modeler);
        assert_eq!(drawn.touched(onto_end(60.0, 109.0)), None);
        drawn.grab(onto_end(60.0, 109.0), false, snap, MM);
        assert!(!drawn.is_held());

        drawn.grab(onto_end(25.0, 109.0), false, snap, MM);
        drawn.drag(onto_end(36.2, 109.0), snap, MM);
        drawn.let_go(false);
        let distance = drawn.length(Number::Distance(Axis::Y));
        assert!((distance - 31.0).abs() < 1e-6, "{distance}");

        // By its arrow, further than right back.
        let beside = |x: f64| Ray {
            origin: DVec3::new(x, 500.0, 109.0),
            direction: DVec3::NEG_Y,
        };
        drawn.grab(beside(140.0), true, snap, MM);
        drawn.drag(beside(90.0), snap, MM);
        assert!(drawn.is_out());
        assert_eq!(drawn.depth(), SIZE_LIMITS.0, "as little as there can be");
        drawn.drag(beside(165.0), snap, MM);
        drawn.let_go(false);
        assert!((drawn.depth() - 45.0).abs() < 1e-6);
        carry_out(&mut modeler, drawn.command().expect("changed"));
        assert_shape(&modeler, [120.0, 31.0, 106.0], [165.0, 41.0, 112.0]);
    }

    #[test]
    fn a_row_starts_with_no_more_than_there_is_room_for() {
        // There are 55 mm between the middle and the far edge.
        for (width, copies, gap) in [(10.0, 2, 20.0), (20.0, 2, 22.0), (30.0, 1, 35.0)] {
            let mut modeler = rail(Figure::Rectangle([width, 6.0]), []);
            let hole = found(&mut modeler);
            let made = modeler.body(RAIL).expect("there");
            let row = Drilling::start(hole, &made.mesh, &made.contact, MM);
            assert_eq!(row.row().number() - 1, copies);
            assert!((row.row().gap() - gap).abs() < 1e-6, "{}", row.row().gap());
            assert_eq!(row.fit(), Fit::Apart);
        }
    }

    #[test]
    fn a_row_goes_along_the_side_that_a_shape_stands_on() {
        let mut modeler = rail(BLOCK, []);
        let hole = found(&mut modeler);
        let made = modeler.body(RAIL).expect("there");
        let mut row = Drilling::start(hole, &made.mesh, &made.contact, MM);
        assert_eq!(row.ways(), [Axis::Y, Axis::Z], "not further out");
        assert_eq!(row.along(), Axis::Y);
        row.row_mut().set_number(3);
        row.row_mut().set_gap(20.0);
        // Anywhere on the last one, which stands out in front of the side.
        let last = Ray {
            origin: DVec3::new(130.0, 65.0, 500.0),
            direction: DVec3::NEG_Z,
        };
        let grip = row.grip_under(last).expect("it is there");
        assert!((grip - (500.0 - 112.0)).abs() < 1e-3, "{grip}");
        let outline = row.outline(DVec3::new(500.0, 40.0, 300.0));
        assert_eq!((outline.foot.len(), outline.inside.len()), (8, 16));
        assert!(outline.opening.is_empty(), "nothing opens there");
        let is_foot = |ends: &[DVec3; 2]| ends.iter().all(|end| (end.x - 120.0).abs() < 1e-3);
        assert!(outline.foot.iter().all(is_foot));
        carry_out(&mut modeler, row.command());
        let volume = modeler.body(RAIL).expect("there").shape.solid.volume();
        let expected = SIZE.element_product() + 3.0 * 10.0 * 6.0 * 20.0;
        assert!((volume - expected).abs() < 1e-3, "{volume}");
        let shown = started(&mut modeler).outline(DVec3::X * 500.0);
        assert_eq!(shown.foot.len(), 12, "all three of them");

        // Once more, of only the one that was pointed at.
        let hole = found(&mut modeler);
        let made = modeler.body(RAIL).expect("there");
        let mut row = Drilling::start(hole, &made.mesh, &made.contact, MM);
        row.set_along(Axis::Z);
        row.row_mut().set_number(2);
        row.row_mut().set_gap(6.0);
        let shown = row.outline(DVec3::X * 500.0);
        assert_eq!(shown.foot.len(), 4);
        carry_out(&mut modeler, row.command());
        let volume = modeler.body(RAIL).expect("there").shape.solid.volume();
        let expected = SIZE.element_product() + 4.0 * 10.0 * 6.0 * 20.0;
        assert!((volume - expected).abs() < 1e-3, "{volume}");
    }
}
