//! Changing a shape that stands out of a body already, much like drawing it.

use glam::{DVec2, DVec3};

use super::{Kind, Manner, Sketching, State};
use crate::digging::{asked_of, side_below};
use crate::kernel::protocol::{Hole, HoleEdit, KernelCommand, Reshape};
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::drawing::Pull;
use crate::viewport::frame::OwnBox;
use crate::viewport::picking::Part;
use crate::viewport::side::Side;
use crate::viewport::traced::Traced;

/// Less than anybody would type, but more than what is lost by working things out.
const NOTHING: f64 = 1e-7;
/// The cosine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1.0 - 1e-9;

/// A shape as it is there, before it is changed.
pub(super) struct Original {
    hole: Box<Hole>,
    /// The box of what was drawn, whose own Z goes out of the side.
    own: OwnBox,
    /// The lowest and the highest corner on the side, and how far out it goes.
    shape: [DVec2; 2],
    out: f64,
}

/// How far up something is, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Height {
    /// That of its lowest point above the floor, which is less than nothing for one below that.
    pub above_floor: f64,
    /// Whether it can go up and down on the side that it is on.
    pub can_change: bool,
}

impl Sketching {
    /// Starts to change a shape that stands out, if it is one.
    pub fn change(hole: Hole, from_middle: bool) -> Option<Self> {
        let side = side_below(&hole)?;
        let base = hole.base.as_ref()?;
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
        // Round its foot, about the middle of that.
        let traced = hole.is_traced().then(|| {
            let is_foot =
                |point: &DVec3| own.frame.to_own(*point).z < own.reach[0].z + size.z / 2.0;
            let edges = hole.mesh.pieces_of(Part::Whole);
            let edges = edges.filter(|ends| ends.iter().all(is_foot));
            Traced::round(edges.map(|ends| ends.map(|end| side.lay(end) - middle)))
        });
        let traced = traced.flatten();
        let out = size.z;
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
            traced,
            pull: out,
            is_out: true,
            ..drawn.state
        };
        // It lies the way that it was drawn, wherever that is by now.
        if kind == Kind::Polygon {
            let [u, v, _] = drawn.side.ways();
            let foot = -own.frame.direction(Axis::Y);
            drawn.foot = DVec2::new(foot.dot(u), foot.dot(v));
        }
        drawn.measure_from_nearest();
        drawn.original = Some(Original {
            hole: hole.into(),
            own,
            shape,
            out,
        });
        Some(drawn)
    }

    /// The shape that is being changed, unless this is a new one.
    pub fn changed(&self) -> Option<&Hole> {
        self.original.as_ref().map(|original| &*original.hole)
    }

    /// How high up the shape is.
    pub fn height(&self) -> Option<Height> {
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
        let Pull::By(out) = self.drawing()?.pull else {
            return None;
        };
        let Original { hole, own, .. } = original;
        let before = original.shape[1] - original.shape[0];
        let after = max - min;
        let mut sizes = Vec::new();
        // How far the middle goes only because sides of it do.
        let mut grown = DVec3::ZERO;
        let mut set = |axis, length: f64, by: f64| {
            if by.abs() > NOTHING {
                sizes.push((Size::Along(axis, End::Max), length));
                grown += own.frame.direction(axis) * by / 2.0;
            }
        };
        set(Axis::Z, out, out - original.out);
        let is_wider = (after - before).x.abs() > NOTHING;
        let mut polygon = None;
        match self.manner.kind {
            Kind::Rectangle | Kind::Slot => {
                for (axis, way) in across(own, &self.side) {
                    set(axis, after[way], after[way] - before[way]);
                }
            }
            Kind::Circle if is_wider => sizes.push((Size::Diameter(Axis::Z), after.x)),
            Kind::Circle | Kind::Outline => {}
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
        let was = self.side.place(was, original.out / 2.0);
        let by = self.side.place(min.midpoint(max), out / 2.0) - was - grown;
        let is_moved = by.abs().max_element() > NOTHING;
        if !is_moved && sizes.is_empty() && polygon.is_none() {
            return None;
        }
        let by = if is_moved { by } else { DVec3::ZERO };
        let reshape = Reshape {
            // It was drawn before it was turned.
            by: hole.turn.transpose() * by,
            sizes,
            polygon,
            ..Reshape::default()
        };
        Some(asked_of(hole, HoleEdit::Reshape(reshape)))
    }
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
    use crate::kernel::protocol::{BodyId, CutOut, CutSite, HoleSpot, KernelResult};
    use crate::repeating::Fit;
    use crate::shape_maker::SIZE_LIMITS;
    use crate::snap::Snap;
    use crate::units::LengthUnit;
    use crate::viewport::drawing::{Drawing, Figure};
    use crate::viewport::mirror::Mirror;
    use crate::viewport::picking::Ray;
    use crate::viewport::polygon::Polygon;
    use crate::viewport::rotation::Rotation;

    const MM: LengthUnit = LengthUnit::Millimetre;
    const RAIL: BodyId = BodyId(0);
    const SIZE: DVec3 = DVec3::new(120.0, 80.0, 18.0);

    /// A rail 100 above the floor with a shape on its end that is 20 out, 25 from one edge and 9 up.
    fn rail(figure: Figure, later: impl IntoIterator<Item = KernelCommand>) -> Modeler {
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
            pull: Pull::By(20.0),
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
        let own = modeler.holes_of(RAIL)[0].removed.cutter().own_box();
        let look = own.frame.direction(Axis::Z);
        let at = own.middle() + look * (own.reach[1] - own.reach[0]).z / 2.0;
        let spot = HoleSpot {
            body: RAIL,
            at,
            look,
        };
        match modeler.execute(KernelCommand::FindHole(spot)) {
            KernelResult::HoleFound(_, found) => *found.expect("known").expect("one"),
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
        let mut drawn = Sketching::change(found(modeler), false).expect("it stands out");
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
            assert_eq!(drawn.told(), None, "its corners stay as they are");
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
