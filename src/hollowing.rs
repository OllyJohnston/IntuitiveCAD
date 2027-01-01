//! Hollowing out a body, from asking for that until it is kept or put back.

use glam::DVec3;

use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
use crate::mover::nearest_on_line;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::blends::Border;
use crate::viewport::hollowing::{Hollowing, Limits, Opposite, ROOM, THINNEST};
use crate::viewport::mesh::{Mesh, bounds_of};
use crate::viewport::picking::Ray;

/// How thick walls are to begin with, in millimetres, where there is plenty of room.
const USUAL: f64 = 12.0;
/// The same as a share of the shortest way across a body where there is not.
const SHARE: f64 = 0.2;
/// The steps that a thickness on a small body is rounded down to, in millimetres.
const STEP: f64 = 0.5;
/// How far past a side counts as behind it, in millimetres.
const WITHIN: f64 = 1e-3;
/// How far from either end of an edge its arrow is, as a share of its length. That keeps it clear of
/// the arrow in the middle of the bottom.
const FROM_END: f64 = 0.25;

/// Something that there is an arrow for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Thickness {
    Walls,
    Bottom,
}

/// Why something did not come out as it was asked for.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Note {
    Thinnest,
    /// The most that fits, in millimetres.
    Thickest(f64),
    OneOpen,
    NotFlat,
}

impl Note {
    pub fn words(self, unit: LengthUnit) -> String {
        match self {
            Self::Thinnest => format!("The thinnest it can be is {}.", unit.describe(THINNEST)),
            Self::Thickest(most) => format!("The most that fits is {}.", unit.describe(most)),
            Self::OneOpen => "At least one side stays open, so open another one first.".to_owned(),
            Self::NotFlat => "Only a flat side can be open.".to_owned(),
        }
    }
}

/// Where something is measured and dragged.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Arrow {
    pub of: Thickness,
    /// The point on the outside that the thickness is measured from.
    pub from: DVec3,
    /// Which way it gets thicker.
    pub inwards: DVec3,
}

#[derive(Clone, Copy, Debug)]
struct Held {
    arrow: Arrow,
    /// Where it was taken hold of.
    at: DVec3,
    /// What to go back to.
    before: (f64, Option<f64>),
}

/// A body, which comes as it is when solid and with sharp edges wherever its `mesh` is asked for.
#[derive(Clone, Debug)]
pub struct Hollower {
    pub body: BodyId,
    /// The sides that it is open at, by number.
    open: Vec<u32>,
    /// Where the first of those was clicked.
    near: DVec3,
    /// In millimetres, like everything here.
    walls: f64,
    /// The same as the walls until something else is chosen.
    bottom: Option<f64>,
    limits: Option<Limits>,
    /// Which sides were open when the limits were last asked for.
    asked: Vec<u32>,
    /// Why it cannot be hollowed out from those sides at all.
    refused: Option<String>,
    note: Option<Note>,
    held: Option<Held>,
}

impl Hollower {
    /// Starts on the side that was clicked. `across` is the shortest way across the body.
    pub fn start(body: BodyId, face: u32, near: DVec3, across: f64) -> Self {
        let share = (across * SHARE / STEP).floor() * STEP;
        Self {
            body,
            open: vec![face],
            near,
            walls: share.clamp(THINNEST, USUAL),
            bottom: None,
            limits: None,
            asked: Vec::new(),
            refused: None,
            note: None,
            held: None,
        }
    }

    /// What to ask of the kernel, whenever other sides are open.
    pub fn follow(&mut self) -> Option<KernelCommand> {
        if self.asked == self.open {
            return None;
        }
        self.asked.clone_from(&self.open);
        Some(KernelCommand::CheckHollow {
            body: self.body,
            open: self.open.clone(),
        })
    }

    pub fn hear(&mut self, result: &KernelResult) {
        let KernelResult::HollowChecked { body, open, limits } = result else {
            return;
        };
        if *body != self.body || *open != self.open {
            return;
        }
        match limits {
            Ok(limits) => {
                self.limits = Some(*limits);
                self.refused = None;
                // What was chosen may be too much, now that another side is open.
                let before = (self.walls, self.bottom);
                self.make_fit();
                if before != (self.walls, self.bottom) {
                    let is_wall = before.0 != self.walls;
                    let most = if is_wall {
                        self.most_walls()
                    } else {
                        self.most_bottom()
                    };
                    self.note = Some(Note::Thickest(most));
                }
            }
            Err(reason) => self.refused = Some(reason.clone()),
        }
    }

    pub fn open(&self) -> &[u32] {
        &self.open
    }

    pub fn refused(&self) -> Option<&str> {
        self.refused.as_deref()
    }

    pub fn note(&self) -> Option<Note> {
        self.note
    }

    /// The side straight across from the first that is open, if there is just one such. Until that is
    /// known there is none.
    pub fn opposite(&self) -> Option<Opposite> {
        self.limits?.opposite
    }

    /// Whether it may have a side like that, as far as is known.
    pub fn may_have_bottom(&self) -> bool {
        self.limits.is_none_or(|limits| limits.opposite.is_some())
    }

    pub fn is_bottom_open(&self) -> bool {
        let opposite = self.opposite();
        opposite.is_some_and(|opposite| self.open.contains(&opposite.face))
    }

    fn most_walls(&self) -> f64 {
        self.limits.map_or(f64::INFINITY, |limits| limits.walls)
    }

    fn most_bottom(&self) -> f64 {
        self.opposite()
            .map_or(f64::INFINITY, |opposite| opposite.most)
    }

    pub fn walls(&self) -> f64 {
        self.walls
    }

    pub fn bottom(&self) -> f64 {
        self.bottom.unwrap_or(self.walls).min(self.most_bottom())
    }

    fn make_fit(&mut self) {
        self.walls = self.walls.min(self.most_walls()).max(THINNEST);
        let most = self.most_bottom();
        self.bottom = self.bottom.map(|bottom| bottom.min(most).max(THINNEST));
    }

    /// Gives something a thickness, or else the nearest that there can be. Returns whether it is just
    /// what was asked for.
    pub fn set(&mut self, of: Thickness, thickness: f64) -> bool {
        let most = match of {
            Thickness::Walls => self.most_walls(),
            Thickness::Bottom => self.most_bottom(),
        };
        self.note = if thickness < THINNEST {
            Some(Note::Thinnest)
        } else if thickness > most {
            Some(Note::Thickest(most))
        } else {
            None
        };
        let thickness = thickness.min(most).max(THINNEST);
        match of {
            Thickness::Walls => self.walls = thickness,
            Thickness::Bottom => self.bottom = Some(thickness),
        }
        self.note.is_none()
    }

    /// Opens a side, or closes it again.
    pub fn toggle(&mut self, mesh: &Mesh, face: u32) {
        self.note = None;
        if let Some(index) = self.open.iter().position(|open| *open == face) {
            if self.open.len() == 1 {
                self.note = Some(Note::OneOpen);
            } else {
                self.open.remove(index);
            }
        } else if look_of(mesh, face).is_some() {
            self.open.push(face);
        } else {
            self.note = Some(Note::NotFlat);
        }
    }

    /// The side that is clicked on along a ray, and how far along that is, given the solid body and the
    /// one on show. Through the first opening that is the side of which the inside is seen there, or that
    /// was there, unless it `is_by_edge` of the opening.
    pub fn side_under(
        &self,
        solid: &Mesh,
        shown: &Mesh,
        ray: Ray,
        is_by_edge: impl FnOnce(u32) -> bool,
    ) -> Option<(f64, u32)> {
        let (enters, face) = solid.face_under(ray)?;
        if self.open[0] != face || is_by_edge(face) {
            return Some((enters, face));
        }
        let within = enters + WITHIN;
        let onwards = Ray {
            origin: ray.at(within),
            ..ray
        };
        let (rest, behind) = solid.face_under(onwards)?;
        let leaves = within + rest;
        let seen = shown.surface_under(ray);
        let seen = seen.map(|(at, look)| ((at - ray.origin).dot(ray.direction), at, look));
        match seen {
            Some((distance, ..)) if distance < within => Some((enters, face)),
            Some((distance, at, look)) if distance < leaves => {
                let through_wall = Ray {
                    origin: at,
                    direction: -look,
                };
                let (_, outer) = solid.face_under(through_wall)?;
                Some((distance, outer))
            }
            _ => Some((leaves, behind)),
        }
    }

    /// Opens the side across from the first one, or closes it again.
    pub fn toggle_bottom(&mut self, mesh: &Mesh) {
        if let Some(opposite) = self.opposite() {
            self.toggle(mesh, opposite.face);
        }
    }

    /// What to call the side across from the first one.
    pub fn bottom_name(&self, mesh: &Mesh) -> &'static str {
        let look = look_of(mesh, self.open[0]).unwrap_or(DVec3::Z);
        side_name(-look)
    }

    pub fn hollowing(&self) -> Option<Hollowing> {
        // Without a side that it is of, it says nothing.
        let has_bottom = self.opposite().is_some() && !self.is_bottom_open();
        self.refused.is_none().then(|| Hollowing {
            open: self.open.clone(),
            walls: self.walls,
            bottom: if has_bottom {
                self.bottom()
            } else {
                self.walls
            },
        })
    }

    pub fn thickness(&self, of: Thickness) -> f64 {
        match of {
            Thickness::Walls => self.walls(),
            Thickness::Bottom => self.bottom(),
        }
    }

    /// Where the thicknesses are measured.
    pub fn arrows(&self, mesh: &Mesh) -> Vec<Arrow> {
        let walls = self.wall_arrow(mesh);
        walls.into_iter().chain(self.bottom_arrow(mesh)).collect()
    }

    /// The one on the rim of an open side, by the nearest wall.
    fn wall_arrow(&self, mesh: &Mesh) -> Option<Arrow> {
        let is_open = |face| self.open.contains(&face);
        let of_face = |face: &u32| {
            let borders = mesh.borders.iter().filter(|border| border.face == *face);
            let ends = borders.filter_map(|border| Some((border, border.beside?)));
            let walls = ends.filter(|(_, beside)| !is_open(*beside));
            let places = walls.filter_map(|(border, beside)| {
                let from = nearest_on(border, self.near)?;
                let inwards = match look_of(mesh, beside) {
                    Some(look) => -look,
                    None => {
                        let middle = border.round.as_ref()?.axis[0];
                        (middle - from).normalize_or_zero()
                    }
                };
                Some((from, inwards))
            });
            let far = |(from, _): &(DVec3, DVec3)| from.distance(self.near);
            places.min_by(|a, b| far(a).total_cmp(&far(b)))
        };
        let (from, inwards) = self.open.iter().find_map(of_face)?;
        Some(Arrow {
            of: Thickness::Walls,
            from,
            inwards,
        })
    }

    fn bottom_arrow(&self, mesh: &Mesh) -> Option<Arrow> {
        let Opposite { face, .. } = self.opposite()?;
        if self.is_bottom_open() {
            return None;
        }
        let look = look_of(mesh, face)?;
        Some(Arrow {
            of: Thickness::Bottom,
            from: inside_of(mesh, face, look)?,
            inwards: -look,
        })
    }

    /// Takes hold of an arrow.
    pub fn grab(&mut self, arrow: Arrow, ray: Ray) {
        let tail = arrow.from + arrow.inwards * self.thickness(arrow.of);
        self.held = Some(Held {
            arrow,
            at: nearest_on_line(tail, arrow.inwards, ray).unwrap_or(tail),
            before: (self.walls, self.bottom),
        });
    }

    pub fn held(&self) -> Option<Thickness> {
        self.held.map(|held| held.arrow.of)
    }

    /// Follows the pointer as far as there can be a wall.
    pub fn drag(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        let Some(Held { arrow, at, before }) = self.held else {
            return;
        };
        let Some(aimed_at) = nearest_on_line(at, arrow.inwards, ray) else {
            return;
        };
        let before = match arrow.of {
            Thickness::Walls => before.0,
            Thickness::Bottom => before.1.unwrap_or(before.0),
        };
        let by = (aimed_at - at).dot(arrow.inwards);
        self.set(arrow.of, snap.round(before + by, unit));
        // Anyone can see that it goes no further.
        self.note = None;
    }

    /// Lets go of the arrow, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(held) = self.held.take().filter(|_| put_back) {
            (self.walls, self.bottom) = held.before;
        }
    }
}

/// Which way a side looks, if it is flat.
fn look_of(mesh: &Mesh, face: u32) -> Option<DVec3> {
    let border = mesh.borders.iter().find(|border| border.face == face)?;
    Some(border.look)
}

/// The point of a round edge nearest to another one, or a little way along a straight edge from the end
/// nearer to that.
fn nearest_on(border: &Border, near: DVec3) -> Option<DVec3> {
    let pieces = border.pieces().map(|[from, to]| {
        let along = to - from;
        let share = (near - from).dot(along) / along.length_squared();
        let is_straight = border.points.len() == 2;
        let share = match share {
            share if !is_straight => share.clamp(0.0, 1.0),
            ..0.5 => FROM_END,
            _ => 1.0 - FROM_END,
        };
        from + along * share
    });
    let far = |at: &DVec3| at.distance(near);
    pieces.min_by(|a, b| far(a).total_cmp(&far(b)))
}

/// A point well within a side: its middle, or that of its largest triangle where there is none of it
/// in the middle.
fn inside_of(mesh: &Mesh, face: u32, look: DVec3) -> Option<DVec3> {
    let borders = mesh.borders.iter().filter(|border| border.face == face);
    let points = borders.flat_map(|border| &border.points);
    let [low, high] = bounds_of(points.copied())?;
    let middle = low.midpoint(high);
    let below = Ray {
        origin: middle + look * ROOM,
        direction: -look,
    };
    let under = mesh.face_under(below);
    if under.is_some_and(|(distance, under)| under == face && distance < 2.0 * ROOM) {
        return Some(middle);
    }
    let corners = mesh.indices.as_chunks::<3>().0.iter();
    let own = corners.filter(|[corner, ..]| mesh.vertices[*corner as usize].face == face);
    let own = own
        .map(|triangle| triangle.map(|corner| mesh.vertices[corner as usize].position.as_dvec3()));
    let size = |[a, b, c]: &[DVec3; 3]| (b - a).cross(c - a).length();
    let largest = own.max_by(|one, other| size(one).total_cmp(&size(other)))?;
    Some(largest.iter().sum::<DVec3>() / 3.0)
}

/// What a side is called that looks most nearly that way, as the standard views are.
fn side_name(look: DVec3) -> &'static str {
    let furthest = Axis::ALL.into_iter().max_by(|a, b| {
        let along = |axis: &Axis| look[*axis as usize].abs();
        along(a).total_cmp(&along(b))
    });
    match (
        furthest,
        furthest.is_some_and(|axis| look[axis as usize] > 0.0),
    ) {
        (Some(Axis::X), true) => "Right",
        (Some(Axis::X), false) => "Left",
        (Some(Axis::Y), true) => "Back",
        (Some(Axis::Y), false) => "Front",
        (_, true) => "Top",
        (_, false) => "Bottom",
    }
}

#[cfg(test)]
mod tests {
    use glam::{DVec2, Vec3};

    use super::*;
    use crate::kernel::modeler::Modeler;
    use crate::snap::Step;
    use crate::viewport::camera::Camera;

    const BODY: BodyId = BodyId(4);
    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const SIZE: DVec3 = DVec3::new(400.0, 300.0, 150.0);
    const TOP: DVec3 = DVec3::new(170.0, 20.0, 150.0);

    struct Rig {
        modeler: Modeler,
        mesh: Mesh,
        hollower: Hollower,
    }

    impl Rig {
        fn of(make: KernelCommand, look: DVec3, near: DVec3) -> Self {
            let mut modeler = Modeler::default();
            let KernelResult::MeshUpdate { mesh, .. } = modeler.execute(make) else {
                panic!("it can be made");
            };
            let face = face_towards(&mesh, look);
            let hollower = Hollower::start(BODY, face, near, 150.0);
            let mut rig = Self {
                modeler,
                mesh: *mesh,
                hollower,
            };
            rig.settle();
            rig
        }

        /// The body as it is on show by now.
        fn shown(&self) -> Mesh {
            let mut modeler = Modeler::default();
            modeler.execute(block());
            let hollow = KernelCommand::HollowBody {
                body: BODY,
                hollowing: self.hollower.hollowing().expect("possible"),
            };
            let KernelResult::MeshUpdate { mesh, .. } = modeler.execute(hollow) else {
                panic!("it can be hollowed out");
            };
            *mesh
        }

        /// Clicks on what is seen at a point from above and in front, on the right.
        fn click(&mut self, at: DVec3, is_by_edge: bool) -> u32 {
            let eye = DVec3::new(900.0, -700.0, 900.0);
            let ray = Ray {
                origin: eye,
                direction: (at - eye).normalize(),
            };
            let shown = self.shown();
            let side = self
                .hollower
                .side_under(&self.mesh, &shown, ray, |_| is_by_edge);
            let (_, face) = side.expect("a side");
            self.hollower.toggle(&self.mesh, face);
            self.settle();
            face
        }

        /// A box, open at the top.
        fn of_box() -> Self {
            Self::of(block(), DVec3::Z, TOP)
        }

        fn settle(&mut self) {
            if let Some(check) = self.hollower.follow() {
                let answer = self.modeler.execute(check);
                self.hollower.hear(&answer);
            }
        }

        fn toggle(&mut self, look: DVec3) {
            let face = face_towards(&self.mesh, look);
            self.hollower.toggle(&self.mesh, face);
            self.settle();
        }

        fn thicknesses(&self) -> (f64, f64) {
            let hollowing = self.hollower.hollowing().expect("possible");
            (hollowing.walls, hollowing.bottom)
        }
    }

    fn block() -> KernelCommand {
        KernelCommand::CreateBox {
            body: BODY,
            min: DVec3::ZERO,
            size: SIZE,
            color: Vec3::ONE,
        }
    }

    fn face_towards(mesh: &Mesh, look: DVec3) -> u32 {
        let mut borders = mesh.borders.iter();
        let border = borders.find(|border| border.look.dot(look) > 0.999);
        border.expect("a side like that").face
    }

    #[test]
    fn it_starts_with_usual_walls_and_a_bottom_that_goes_with_them() {
        let mut rig = Rig::of_box();
        assert_eq!(rig.thicknesses(), (12.0, 12.0));
        assert!(rig.hollower.set(Thickness::Walls, 18.0));
        assert_eq!(rig.thicknesses(), (18.0, 18.0));
        assert!(rig.hollower.set(Thickness::Bottom, 6.0));
        assert!(rig.hollower.set(Thickness::Walls, 15.0));
        assert_eq!(rig.thicknesses(), (15.0, 6.0));
        for (across, walls) in [(1000.0, 12.0), (50.0, 10.0), (20.0, 4.0), (1.0, 0.5)] {
            assert_eq!(Hollower::start(BODY, 0, TOP, across).walls(), walls);
        }
    }

    #[test]
    fn a_thickness_that_there_cannot_be_becomes_the_nearest_with_a_note() {
        let mut rig = Rig::of_box();
        for (of, asked, comes_to, words) in [
            (
                Thickness::Walls,
                0.0,
                0.5,
                "The thinnest it can be is 0.5 mm.",
            ),
            (
                Thickness::Walls,
                500.0,
                149.5,
                "The most that fits is 149.5 mm.",
            ),
            (
                Thickness::Bottom,
                0.0,
                0.5,
                "The thinnest it can be is 0.5 mm.",
            ),
            (
                Thickness::Bottom,
                150.0,
                149.0,
                "The most that fits is 149 mm.",
            ),
        ] {
            assert!(!rig.hollower.set(of, asked));
            let thickness = rig.hollower.thickness(of);
            assert!((thickness - comes_to).abs() < 1e-6, "{of:?} {thickness}");
            let note = rig.hollower.note().expect("a note");
            assert_eq!(note.words(UNIT), words);
            assert!(rig.hollower.set(of, 12.0));
            assert_eq!(rig.hollower.note(), None);
        }
    }

    #[test]
    fn opening_the_bottom_and_closing_it_again_keeps_how_thick_it_was() {
        let mut rig = Rig::of_box();
        rig.hollower.set(Thickness::Bottom, 6.0);
        rig.hollower.toggle_bottom(&rig.mesh);
        rig.settle();
        assert!(rig.hollower.is_bottom_open());
        assert_eq!(rig.hollower.open().len(), 2);
        assert_eq!(rig.hollower.arrows(&rig.mesh).len(), 1);
        rig.hollower.toggle_bottom(&rig.mesh);
        rig.settle();
        assert!(!rig.hollower.is_bottom_open());
        assert_eq!(rig.thicknesses(), (12.0, 6.0));
    }

    #[test]
    fn at_least_one_side_stays_open() {
        let mut rig = Rig::of_box();
        rig.toggle(DVec3::Z);
        assert_eq!(rig.hollower.note(), Some(Note::OneOpen));
        assert_eq!(rig.hollower.open().len(), 1);
        rig.toggle(-DVec3::Y);
        rig.toggle(DVec3::Z);
        assert_eq!(rig.hollower.note(), None);
        // What is across from the one that is left is the back.
        assert_eq!(rig.hollower.bottom_name(&rig.mesh), "Back");
        assert!(rig.hollower.hollowing().is_some());
    }

    #[test]
    fn every_side_that_is_seen_opens_and_closes_again_where_it_was_clicked() {
        let inner = |x, y, z| DVec3::new(x, y, z);
        for (at, look) in [
            (inner(200.0, 0.0, 75.0), -DVec3::Y),
            (inner(400.0, 150.0, 75.0), DVec3::X),
            // The others are only seen from the inside, through the top.
            (inner(200.0, 288.0, 110.0), DVec3::Y),
            (inner(12.0, 150.0, 110.0), -DVec3::X),
            (inner(150.0, 200.0, 12.0), -DVec3::Z),
        ] {
            let mut rig = Rig::of_box();
            let side = face_towards(&rig.mesh, look);
            for sides in [2, 1, 2] {
                assert_eq!(rig.click(at, false), side, "{look}");
                assert_eq!(rig.hollower.open().len(), sides, "{look}");
                assert_eq!(rig.hollower.note(), None);
            }
        }
    }

    #[test]
    fn the_first_opening_is_clicked_on_its_rim_or_by_its_edge() {
        let top = face_towards(&Rig::of_box().mesh, DVec3::Z);
        let (rim, wall) = (
            DVec3::new(200.0, 294.0, 150.0),
            DVec3::new(200.0, 288.0, 140.0),
        );
        for (at, is_by_edge) in [(rim, false), (wall, true)] {
            let mut rig = Rig::of_box();
            assert_eq!(rig.click(at, is_by_edge), top);
            assert_eq!(rig.hollower.note(), Some(Note::OneOpen));
            rig.toggle(DVec3::X);
            assert_eq!(rig.click(at, is_by_edge), top);
            assert!(!rig.hollower.open().contains(&top));
        }
    }

    #[test]
    fn walls_that_are_too_thick_once_another_side_is_open_become_thinner() {
        let mut rig = Rig::of_box();
        rig.hollower.set(Thickness::Walls, 140.0);
        rig.toggle(DVec3::Z);
        rig.toggle(DVec3::X);
        rig.toggle(DVec3::Z);
        // Between the top and the bottom there is less room.
        assert_eq!(rig.hollower.open().len(), 1);
        assert!((rig.hollower.walls() - 74.5).abs() < 1e-6);
        assert!(matches!(rig.hollower.note(), Some(Note::Thickest(_))));
    }

    #[test]
    fn what_is_opposite_is_called_after_the_way_it_looks() {
        for (look, name) in [
            (DVec3::Z, "Bottom"),
            (-DVec3::Z, "Top"),
            (-DVec3::Y, "Back"),
            (DVec3::Y, "Front"),
            (DVec3::X, "Left"),
            (-DVec3::X, "Right"),
        ] {
            let rig = Rig::of(block(), look, TOP);
            assert_eq!(rig.hollower.bottom_name(&rig.mesh), name);
            assert!(rig.hollower.may_have_bottom());
        }
    }

    #[test]
    fn a_slope_has_nothing_across_from_it() {
        let wedge = KernelCommand::CreatePrism {
            body: BODY,
            outline: vec![DVec3::ZERO, DVec3::X * 400.0, DVec3::Z * 300.0],
            sweep: DVec3::Y * 150.0,
            color: Vec3::ONE,
        };
        let slope = DVec3::new(3.0, 0.0, 4.0).normalize();
        let rig = Rig::of(wedge, slope, DVec3::new(200.0, 75.0, 150.0));
        assert!(!rig.hollower.may_have_bottom());
        assert_eq!(rig.thicknesses(), (12.0, 12.0));
        assert_eq!(rig.hollower.arrows(&rig.mesh).len(), 1);
    }

    #[test]
    fn the_arrows_are_by_the_nearest_wall_and_over_the_bottom() {
        let rig = Rig::of_box();
        let arrows = rig.hollower.arrows(&rig.mesh);
        let expected = [
            Arrow {
                of: Thickness::Walls,
                from: DVec3::new(100.0, 0.0, 150.0),
                inwards: DVec3::Y,
            },
            Arrow {
                of: Thickness::Bottom,
                from: DVec3::new(200.0, 150.0, 0.0),
                inwards: DVec3::Z,
            },
        ];
        assert_eq!(arrows, expected);
        let rod = KernelCommand::CreateCylinder {
            body: BODY,
            base: DVec3::ZERO,
            height: DVec3::Z * 100.0,
            radius: 50.0,
            color: Vec3::ONE,
        };
        let rig = Rig::of(rod, DVec3::Z, DVec3::new(30.0, 0.0, 100.0));
        let arrows = rig.hollower.arrows(&rig.mesh);
        assert!(arrows[0].from.distance(DVec3::new(50.0, 0.0, 100.0)) < 1.5);
        assert!(arrows[0].inwards.distance(-DVec3::X) < 0.1);
        // The middle of an L is not in it.
        let corners = [
            [0, 0],
            [400, 0],
            [400, 100],
            [100, 100],
            [100, 300],
            [0, 300],
        ];
        let bracket = KernelCommand::CreatePrism {
            body: BODY,
            outline: corners
                .map(|[x, y]| DVec3::new(x.into(), y.into(), 0.0))
                .to_vec(),
            sweep: DVec3::Z * 150.0,
            color: Vec3::ONE,
        };
        let rig = Rig::of(bracket, DVec3::Z, DVec3::new(50.0, 50.0, 150.0));
        let DVec3 { x, y, z } = rig.hollower.arrows(&rig.mesh)[1].from;
        assert!(z == 0.0 && (x < 100.0 || y < 100.0), "{x} {y} {z}");
    }

    #[test]
    fn dragging_an_arrow_stops_at_either_limit_and_can_be_put_back() {
        const FREE: Snap = Snap {
            is_on: false,
            step: Step::Preset(1),
        };
        let mut rig = Rig::of_box();
        let camera = Camera::looking_at(SIZE / 2.0, DVec3::new(900.0, -700.0, 900.0));
        let aimed = |at| {
            let pixel = camera.pixel_of(at, VIEWPORT).expect("in front");
            camera.ray(pixel, VIEWPORT)
        };
        for arrow in rig.hollower.arrows(&rig.mesh) {
            let at = |thick: f64| aimed(arrow.from + arrow.inwards * thick);
            rig.hollower.grab(arrow, at(20.0));
            for (to, expected) in [(28.0, 20.0), (1.0, 0.5), (33.0, 25.0)] {
                rig.hollower.drag(at(to), FREE, UNIT);
                let thickness = rig.hollower.thickness(arrow.of);
                assert!((thickness - expected).abs() < 1e-6, "{thickness}");
                assert_eq!(rig.hollower.note(), None);
            }
            assert_eq!(rig.hollower.held(), Some(arrow.of));
            rig.hollower.let_go(true);
            assert_eq!(rig.thicknesses(), (12.0, 12.0));
        }
    }

    #[test]
    fn an_answer_about_other_sides_is_left_out() {
        let mut rig = Rig::of_box();
        let face = face_towards(&rig.mesh, DVec3::X);
        rig.hollower.toggle(&rig.mesh, face);
        let check = rig.hollower.follow().expect("to ask");
        rig.hollower.toggle(&rig.mesh, face);
        let refusal = KernelResult::HollowChecked {
            body: BODY,
            open: match check {
                KernelCommand::CheckHollow { open, .. } => open,
                other => panic!("{other:?}"),
            },
            limits: Err("No.".into()),
        };
        rig.hollower.hear(&refusal);
        assert_eq!(rig.hollower.refused(), None);
    }
}
