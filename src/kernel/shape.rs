//! One exact solid, and the operations that make a new one out of it.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::{Range, RangeInclusive};
use std::{mem, slice};

use cadrum::{Color, Edge, Error, Face, Solid, SurfaceKind};
use glam::{DMat3, DQuat, DVec2, DVec3, Vec3};

use super::blending::Blends;
use super::distance::smallest_gap;
use super::hollow::{Hollowed, WALLS_IN_THE_WAY, Wall};
use super::protocol::{Boolean, Fit};
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size, rise};
use crate::viewport::finish::{Coat, Finish};
use crate::viewport::frame::{Frame, OwnBox};
use crate::viewport::mirror::{is_reflected, reflection};
use crate::viewport::polygon::{Polygon, SIDES};
use crate::viewport::rotation::Rotation;
use crate::viewport::slot::Slot;
use crate::viewport::stretch::Stretch;
use crate::viewport::timber::{Reseat, TOO_SHORT, Timber};
use crate::viewport::traced::{Fault, Traced};

/// The smallest and largest lengths, in millimetres, that the library can be trusted with.
const LENGTHS: RangeInclusive<f64> = 1e-3..=1e7;

/// Bodies that overlap by less than this many millimetres only touch.
const THINNEST: f64 = 1e-4;

/// The cosine of how far off two sides can be, for the flat triangles that stand in for a round one,
/// and still look opposite ways.
const OPPOSED: f64 = 0.97;

/// Lengths closer together than this many millimetres are the same.
const PRECISION: f64 = 1e-6;

const NOT_TOUCHING: &str = "The objects do not touch face to face.";
const ALL_GONE: &str = "Nothing would be left of it.";
const CUT_IN_TWO: &str = "It would fall into separate pieces.";
const NO_CLEARANCE: &str = "There is no making room all round an object of this shape.";
pub const IN_THE_WAY: &str = "Another part of the object is in the way.";

/// Why an operation could not be done, in words for the user.
pub type Outcome<T> = Result<T, String>;

pub struct Shape {
    pub solid: Solid,
    pub names: Names,
    /// Which way its own sides look, seen from the origin.
    pub frame: Frame,
    /// What each face is made of, by its number. Those that are missing are plain.
    pub finishes: BTreeMap<u32, Finish>,
    /// What it was before any of its edges were rounded or bevelled, if some are.
    pub blended: Option<Blends>,
    /// What it was before it was hollowed out, if it was. Once its edges are blended, only what is
    /// known of it from before that says so.
    pub hollowed: Option<Hollowed>,
}

impl Shape {
    pub fn cuboid(min: DVec3, size: DVec3, color: Vec3) -> Outcome<Self> {
        check_point(min)?;
        size.to_array().into_iter().try_for_each(check_length)?;
        Ok(Self::painted(Solid::cube(min, min + size), color))
    }

    pub fn cylinder(base: DVec3, height: DVec3, radius: f64, color: Vec3) -> Outcome<Self> {
        check_point(base)?;
        check_length(height.length())?;
        check_length(radius)?;
        let solid = Solid::cylinder(radius, height).translate(base);
        Ok(Self::painted(solid, color))
    }

    /// A flat piece with round ends that just fits inside a box. As wide as it is long, that is a
    /// cylinder.
    pub fn slot([min, max]: [DVec3; 2], color: Vec3) -> Outcome<Self> {
        let size = max - min;
        let slot = Slot::of(size.truncate());
        let foot = min.midpoint(max).with_z(min.z);
        let height = DVec3::Z * size.z;
        if slot.is_circle() {
            return Ok(Self::cylinder(foot, height, slot.radius(), color)?.all_round());
        }
        check_point(min)?;
        size.to_array().into_iter().try_for_each(check_length)?;
        let place = |at: DVec2| foot + at.extend(0.0);
        let [one, two, three, four] = slot.corners().map(place);
        let [back, front] = slot.tips().map(place);
        let edges = [
            Edge::line(one, two),
            Edge::arc_3pts(two, back, three),
            Edge::line(three, four),
            Edge::arc_3pts(four, front, one),
        ];
        let edges = edges.into_iter().collect::<Result<Vec<_>, _>>();
        let solid = swept(&edges.map_err(explain)?, height)?;
        Ok(Self::painted(solid, color).all_round())
    }

    /// Marks all that goes round a slot as one side, as there can be any number of faces to that.
    fn all_round(mut self) -> Self {
        for face in self.solid.iter_face() {
            let (_, look) = face.project(face.center());
            let number = self.names.faces[&face.id()];
            let mark = look.z.round() as i8;
            self.names.marks.insert(number, mark_of(mark));
        }
        self
    }

    /// The same body with faces that can be told from all others, whatever those are given.
    pub fn marked(&self, by: impl Hash) -> Self {
        let mut same = self.same();
        let numbers = self.names.faces.values();
        let marks = numbers.map(|&face| (face, mark_of((&by, self.names.mark(face)))));
        same.names.marks = marks.collect();
        same
    }

    /// A flat piece with equal sides around the Z axis, moved by `foot`.
    pub fn polygon(polygon: Polygon, foot: DVec3, height: f64, color: Vec3) -> Outcome<Self> {
        if !SIDES.contains(&polygon.sides) {
            return Err(format!("{} sides are not possible.", polygon.sides));
        }
        [polygon.across, polygon.side()]
            .into_iter()
            .try_for_each(check_length)?;
        let corners = polygon.upright().corners();
        let corners: Vec<_> = corners.map(|at| foot + at.extend(0.0)).collect();
        let mut shape = Self::prism(&corners, DVec3::Z * height, color)?;
        shape.names.polygon = Some(polygon);
        Ok(shape)
    }

    /// A flat piece with straight sides from each corner to the next, moved by `foot`.
    pub fn traced(outline: &Traced, foot: DVec3, height: f64, color: Vec3) -> Outcome<Self> {
        let least = *LENGTHS.start();
        // Checked first, as the library stops the whole program if it cannot do this.
        match outline.fault(least) {
            Some(Fault::Crosses { .. }) => return Err("Two of its sides cross.".into()),
            Some(Fault::Short(_)) => return Err("One of its sides is too short.".into()),
            Some(Fault::Open) => return Err("An outline takes at least three corners.".into()),
            None => {}
        }
        let outline = outline.plain().anticlockwise();
        let corners = outline.corners.iter().map(|at| foot + at.extend(0.0));
        Self::prism(&corners.collect::<Vec<_>>(), DVec3::Z * height, color)
    }

    pub fn prism(outline: &[DVec3], sweep: DVec3, color: Vec3) -> Outcome<Self> {
        outline.iter().copied().try_for_each(check_point)?;
        check_length(sweep.length())?;
        let solid = Edge::polygon(outline)
            .map_err(explain)
            .and_then(|edges| swept(&edges, sweep))?;
        if solid.volume().abs() < PRECISION {
            return Err("The outline has no area.".into());
        }
        Ok(Self::painted(solid, color))
    }

    /// A new body of one colour, which each face keeps when the body is worked into another.
    fn painted(solid: Solid, color: Vec3) -> Self {
        // The solid's own colour is for the faces that later operations add to it.
        let mut solid = solid.color(to_paint(color));
        paint_faces(&mut solid, to_paint(color));
        Self {
            names: Names::default().carried_to(&solid, &Origins::of(&solid), &[]),
            frame: Frame::default(),
            finishes: BTreeMap::new(),
            blended: None,
            hollowed: None,
            solid,
        }
    }

    /// The same body after a change to it.
    pub(super) fn becomes(&self, solid: Solid) -> Self {
        self.becomes_with(&[], solid)
    }

    /// The same body with parts of others in it, which keep what they are made of.
    fn becomes_with(&self, others: &[&Self], solid: Solid) -> Self {
        let origins = Origins::of(&solid);
        let others_names: Vec<_> = others.iter().map(|other| &other.names).collect();
        let mut names = self.names.carried_to(&solid, &origins, &others_names);
        let made_of = |id: &u64| {
            let mut parts = [self].into_iter().chain(others.iter().copied());
            parts.find_map(|part| {
                let number = part.names.faces.get(id)?;
                Some(part.finishes.get(number).copied())
            })
        };
        let finishes = names.faces.iter().filter_map(|(id, &number)| {
            // A new face shows what is inside the body.
            let finish = origins.before(id).iter().find_map(made_of);
            Some((number, finish.unwrap_or_else(|| self.finish())?))
        });
        let finishes = finishes.collect();
        let raised = others.iter();
        let raised = raised.flat_map(|other| names.raised_since(&other.names, &origins));
        let raised: Vec<_> = raised.collect();
        names.raised.extend(raised);
        Self {
            finishes,
            names,
            frame: self.frame,
            blended: None,
            hollowed: None,
            solid,
        }
    }

    /// What the body is made of, or the oldest part of it if that is not all the same.
    pub fn finish(&self) -> Option<Finish> {
        let oldest = self.names.faces.values().min()?;
        self.finishes.get(oldest).copied()
    }

    /// Whether the body could be one piece of one material, whatever it was joined up from.
    pub fn is_of_a_piece(&self) -> bool {
        let first = self.finish();
        self.names
            .faces
            .values()
            .all(|face| match (self.finishes.get(face), first) {
                (Some(finish), Some(first)) => finish.runs_on_into(&first),
                (finish, first) => finish.is_none() && first.is_none(),
            })
    }

    /// The same body made of one thing all over.
    fn made_of(mut self, finish: Option<Finish>) -> Outcome<Self> {
        let was_of_a_piece = self.is_of_a_piece();
        let faces = self.names.faces.values();
        let finishes = faces.filter_map(|&face| Some((face, finish?)));
        self.finishes = finishes.collect();
        // There is nothing between its parts to see any more.
        if was_of_a_piece {
            Ok(self)
        } else {
            self.seamless()
        }
    }

    /// Makes a body that just fits inside a box of its own look different.
    pub fn coated(&self, own: &OwnBox, coat: Coat) -> Outcome<Self> {
        self.on_plain(|plain| plain.same().made_of(Finish::new(coat, own)))
    }

    /// Whether nothing in one of these groups has a face or an edge in common with anything in another.
    /// The library keeps what it works out with those, where only one thread may write.
    pub fn are_apart<'a>(groups: impl IntoIterator<Item = Vec<&'a Self>>) -> bool {
        let mut taken = HashSet::new();
        groups.into_iter().all(|group| {
            let ids = group.into_iter().flat_map(|shape| {
                let faces = shape.solid.iter_face().map(Face::id);
                faces.chain(shape.solid.iter_edge().map(Edge::id))
            });
            let own: HashSet<_> = ids.collect();
            let is_apart = taken.is_disjoint(&own);
            taken.extend(own);
            is_apart
        })
    }

    pub(super) fn same(&self) -> Self {
        Self {
            blended: self.blended.clone(),
            hollowed: self.hollowed.clone(),
            ..self.placed(self.solid.shallow(), |finish| finish)
        }
    }

    /// The same body somewhere else, for which the library uses the very same faces and edges.
    fn placed(&self, solid: Solid, goes: impl Fn(Finish) -> Finish) -> Self {
        // It still has the history of the change before, which must not be gone through again.
        Self {
            names: self.names.clone(),
            frame: self.frame,
            finishes: self.finishes_after(goes),
            blended: None,
            hollowed: None,
            solid,
        }
    }

    pub(super) fn finishes_after(&self, goes: impl Fn(Finish) -> Finish) -> BTreeMap<u32, Finish> {
        let finishes = self.finishes.iter();
        finishes
            .map(|(face, finish)| (*face, goes(*finish)))
            .collect()
    }

    /// Whether everything beside these flat faces runs the way that they look.
    pub(super) fn runs_straight_out(&self, faces: &[&Face], outwards: DVec3) -> bool {
        let beside = self.faces_beside_edges();
        let mut edges = faces.iter().flat_map(|face| face.iter_edge());
        edges.all(|edge| {
            beside[&edge.id()]
                .iter()
                .filter(|other| faces.iter().all(|face| face.id() != other.id()))
                .all(|other| {
                    let (_, normal) = other.project(edge.start_point());
                    normal.dot(outwards).abs() < 1e-9
                })
        })
    }

    /// The body with flat faces that run straight out moved straight out, if nothing else is in their
    /// way. Unlike adding or cutting away a part, this leaves every face its number.
    fn moved(&self, faces: &[&Face], outwards: DVec3, distance: f64) -> Option<Solid> {
        let looks_out = |face: &&Face| face.project(face.center()).1.dot(outwards) > 0.0;
        debug_assert!(faces.iter().all(looks_out));
        let area: f64 = faces.iter().map(|face| face.area()).sum();
        self.with_faces_offset(faces, distance, area * distance)
    }

    /// The body with some faces moved outwards, if it gains just as much as it should. It comes out
    /// differently when they run into another part of it on their way.
    pub(super) fn with_faces_offset(
        &self,
        faces: &[&Face],
        distance: f64,
        gain: f64,
    ) -> Option<Solid> {
        let moved = self.solid.offset(distance, faces.iter().copied()).ok()?;
        let gained = moved.volume() - self.solid.volume();
        let largest = moved.volume().max(self.solid.volume());
        let is_same = (gained - gain).abs() < 1e-9 * largest;
        (is_same && moved.volume() > 0.0).then_some(moved)
    }

    /// The faces on either side of each edge, by the identity of the edge.
    pub fn faces_beside_edges(&self) -> HashMap<u64, Vec<&Face>> {
        let mut beside: HashMap<_, Vec<_>> = HashMap::new();
        for face in self.solid.iter_face() {
            for edge in face.iter_edge() {
                beside.entry(edge.id()).or_default().push(face);
            }
        }
        beside
    }

    /// Gives faces that are numbered in a row other numbers, and makes theirs free again.
    pub fn renumber(&mut self, faces: &Range<u32>, first: u32) {
        let renumbered = |face: u32| {
            if faces.contains(&face) {
                face - faces.start + first
            } else {
                face
            }
        };
        for face in self.names.faces.values_mut() {
            *face = renumbered(*face);
        }
        let marks = mem::take(&mut self.names.marks).into_iter();
        self.names.marks = marks.map(|(face, mark)| (renumbered(face), mark)).collect();
        let finishes = mem::take(&mut self.finishes).into_iter();
        self.finishes = finishes
            .map(|(face, finish)| (renumbered(face), finish))
            .collect();
        self.names.next_face = faces.start;
    }

    /// Merges the faces and edges that carry straight on into one another.
    pub(super) fn seamless(&self) -> Outcome<Self> {
        Ok(self.becomes(self.solid.clean().map_err(explain)?))
    }

    /// Gives a body that just fits inside a box of its own one new size.
    pub fn resize(&self, own: &OwnBox, size: Size, length: f64) -> Outcome<Self> {
        check_length(length)?;
        let kept = size.kept(own);
        if let Some(reason) = kept.objection(length, *LENGTHS.start(), LengthUnit::Millimetre) {
            return Err(reason);
        }
        if self.has_only_walls() {
            return self.resized_with_walls(own, size, length);
        }
        self.on_plain(|sharp| match size {
            Size::Along(axis, end) if own.mitres.is_some() => {
                sharp.reseated(own, &own.with_length(axis, end, length))
            }
            Size::Along(axis, end) if kept.below.is_some() => {
                sharp.with_round_ends_wider(own, (axis, end), length)
            }
            Size::Along(axis, end) if own.kept_at(axis, end) > 0.0 => {
                sharp.with_end_moved(own, axis, end, length)
            }
            Size::Along(axis, end) => sharp.with_side_moved(own, axis, end, length),
            Size::Stretched(axis, end) => sharp.remade(&Stretch::new(own, axis, end, length)),
            Size::Diameter(axis) => sharp.with_diameter(own, axis, length),
            Size::Across(_) => sharp.with_even_sides_moved(own, size, length),
        })
    }

    /// Moves the corners of a timber from where they are in one box to where they are in another.
    pub fn reseated(&self, from: &OwnBox, to: &OwnBox) -> Outcome<Self> {
        let Some(reseat) = Reseat::new(from, to) else {
            // Square ends that stay square.
            return Ok(self.same());
        };
        let is_long_enough = |along| Timber::new(to, along).shortest() >= *LENGTHS.start();
        if !to.mitres.is_none_or(|mitres| is_long_enough(mitres.along)) {
            return Err(TOO_SHORT.into());
        }
        if self.has_only_walls() {
            return Err(WALLS_IN_THE_WAY.into());
        }
        self.on_plain(|plain| plain.remade(&reseat))
    }

    pub(super) fn with_side_moved(
        &self,
        own: &OwnBox,
        axis: Axis,
        end: End,
        length: f64,
    ) -> Outcome<Self> {
        let outwards = own.frame.outwards(axis, end);
        let across = |point: DVec3| point[axis as usize];
        let side = across(own.reach[end as usize]);
        let is_on_side = |face: &&Face| {
            matches!(face.surface(), Some(surface)
                if surface.kind == SurfaceKind::Plane
                    && is_along(surface.axis_z, outwards)
                    && is_same(across(own.frame.to_own(surface.origin)), side))
        };
        let faces: Vec<_> = self.solid.iter_face().filter(is_on_side).collect();
        if faces.is_empty() || !self.runs_straight_out(&faces, outwards) {
            return Err("A side that slopes cannot be moved.".into());
        }
        let by = length - Size::Along(axis, end).within(own);
        let moved = self.moved(&faces, outwards, by);
        Ok(self.becomes(moved.ok_or(IN_THE_WAY)?))
    }

    fn with_diameter(&self, own: &OwnBox, axis: Axis, diameter: f64) -> Outcome<Self> {
        let radius = Size::Diameter(axis).within(own) / 2.0;
        let (middle, along) = (own.middle(), own.frame.direction(axis));
        let is_outside = |face: &&Face| {
            matches!(face.surface(), Some(surface)
                if matches!(surface.kind, SurfaceKind::Cylinder { radius: own } if is_same(own, radius))
                    && is_along(surface.axis_z, along)
                    && is_same((surface.origin - middle).cross(along).length(), 0.0))
        };
        let faces: Vec<_> = self.solid.iter_face().filter(is_outside).collect();
        if faces.is_empty() {
            return Err("Only a round object has a diameter.".into());
        }
        let area: f64 = faces.iter().map(|face| face.area()).sum();
        let grown = diameter / 2.0 - radius;
        let gain = area * grown * (1.0 + grown / (2.0 * radius));
        let resized = self.with_faces_offset(&faces, grown, gain);
        let resized = self.becomes(resized.ok_or(IN_THE_WAY)?);
        // It stays on whatever is under it.
        resized.moved_by(rise(along, grown))
    }

    /// Makes a body that just fits inside `bounds` this many times as big, seen from `about`.
    pub fn scaled(&self, bounds: [DVec3; 2], about: DVec3, factor: f64) -> Outcome<Self> {
        let to = bounds.map(|corner| about + (corner - about) * factor);
        // Checked first, as the library stops the whole program if it cannot do this.
        to.into_iter().try_for_each(check_point)?;
        (to[1] - to[0])
            .to_array()
            .into_iter()
            .try_for_each(check_length)?;
        let solid = self.solid.scale(about, factor);
        // The library does not say what became of each part, but it keeps them in order.
        let faces = solid.iter_face().zip(self.solid.iter_face());
        let faces = faces.map(|(new, old)| (new.id(), self.names.faces[&old.id()]));
        let edges = solid.iter_edge().zip(self.solid.iter_edge());
        let edges = edges.map(|(new, old)| (new.id(), self.names.edges[&old.id()]));
        let names = self.names.on(faces.collect(), edges.collect());
        let sharp = |blended: &Blends| {
            let sharp = blended.sharp.scaled(bounds, about, factor)?;
            let goes_to = |point| about + (point - about) * factor;
            Outcome::Ok(blended.on(sharp, goes_to, DMat3::IDENTITY, factor))
        };
        let hollowed = |hollowed: &Hollowed| {
            let plain = hollowed.plain.scaled(bounds, about, factor)?;
            hollowed.scaled(plain, factor)
        };
        Ok(Self {
            blended: self.blended.as_ref().map(sharp).transpose()?,
            hollowed: self.hollowed.as_ref().map(hollowed).transpose()?,
            solid,
            names,
            frame: self.frame,
            finishes: self.finishes_after(|finish| finish.scaled(about, factor)),
        })
    }

    /// Turns a body about a line through the point `pivot`.
    pub fn rotated(&self, rotation: Rotation, pivot: DVec3) -> Outcome<Self> {
        let degrees = rotation.degrees;
        check_point(pivot)?;
        if !degrees.is_finite() {
            return Err(format!("{degrees}° is not an angle to turn by."));
        }
        Ok(self.turned(rotation, pivot))
    }

    fn turned(&self, rotation: Rotation, pivot: DVec3) -> Self {
        let Rotation { axis, degrees, .. } = rotation;
        let solid = self.solid.shallow();
        let solid = solid.rotate(pivot, axis.direction(), degrees.to_radians());
        let turn = rotation.matrix();
        let sharp = |blended: &Blends| {
            let sharp = blended.sharp.turned(rotation, pivot);
            blended.on(sharp, |point| pivot + turn * (point - pivot), turn, 1.0)
        };
        Self {
            frame: self.frame.tipped(turn),
            blended: self.blended.as_ref().map(sharp),
            hollowed: self.hollowed_on(|plain| plain.turned(rotation, pivot)),
            ..self.placed(solid, |finish| finish.turned(turn, pivot))
        }
    }

    pub fn moved_by(&self, by: DVec3) -> Outcome<Self> {
        check_point(by)?;
        Ok(self.shifted(by))
    }

    fn shifted(&self, by: DVec3) -> Self {
        let solid = self.solid.shallow().translate(by);
        let sharp = |blended: &Blends| {
            let sharp = blended.sharp.shifted(by);
            blended.on(sharp, |point| point + by, DMat3::IDENTITY, 1.0)
        };
        Self {
            blended: self.blended.as_ref().map(sharp),
            hollowed: self.hollowed_on(|plain| plain.shifted(by)),
            ..self.placed(solid, |finish| finish.moved(by))
        }
    }

    /// Another body like this one, so far away from it. The two have no face or edge in common, for
    /// otherwise there would be no telling them apart once they were joined.
    pub fn duplicate(&self, by: DVec3) -> Outcome<Self> {
        check_point(by)?;
        let solid = self.solid.clone();
        let sharp = |blended: &Blends| {
            let sharp = blended.sharp.duplicate(by)?;
            Outcome::Ok(blended.on(sharp, |point| point + by, DMat3::IDENTITY, 1.0))
        };
        let hollowed =
            |hollowed: &Hollowed| Outcome::Ok(hollowed.on(hollowed.plain.duplicate(by)?));
        Ok(Self {
            blended: self.blended.as_ref().map(sharp).transpose()?,
            hollowed: self.hollowed.as_ref().map(hollowed).transpose()?,
            names: self.names.handed_over(&self.solid, &solid),
            frame: self.frame,
            finishes: self.finishes_after(|finish| finish.moved(by)),
            solid: solid.translate(by),
        })
    }

    /// The image of the body in a mirror square to an axis, which is this far along that. It has no
    /// face or edge in common with the body either.
    pub fn mirrored(&self, axis: Axis, at: f64) -> Outcome<Self> {
        // Checked first, as the library stops the whole program if it cannot do this.
        check_point(axis.direction() * at)?;
        Ok(self.image(axis, at))
    }

    fn image(&self, axis: Axis, at: f64) -> Self {
        let pivot = axis.direction() * at;
        let turn = reflection(axis);
        let solid = self.solid.mirror(pivot, axis.direction());
        let sharp = |blended: &Blends| {
            let sharp = blended.sharp.image(axis, at);
            blended.on(sharp, |point| pivot + turn * (point - pivot), turn, 1.0)
        };
        Self {
            blended: self.blended.as_ref().map(sharp),
            hollowed: self.hollowed_on(|plain| plain.image(axis, at)),
            names: self.names.handed_over(&self.solid, &solid),
            frame: self.frame.tipped(turn),
            finishes: self.finishes_after(|finish| finish.turned(turn, pivot)),
            solid,
        }
    }

    /// Works all the tools in at once, so that it does not matter in what order they are.
    pub fn combine(&self, tools: &[&Self], operation: Boolean) -> Outcome<Self> {
        let body = cadrum::Boolean::from(&self.solid);
        let solids = tools.iter().map(|tool| &tool.solid);
        let combined = solids.fold(body, |body, tool| match operation {
            Boolean::Union => body + tool,
            Boolean::Subtract => body - tool,
            Boolean::Intersect => body * tool,
        });
        let combined = combined.build().map_err(|error| match error {
            Error::NotOne(2..) if operation == Boolean::Union => NOT_TOUCHING.into(),
            error => explain(error),
        });
        // Only what is added brings along what it is made of.
        let added = if operation == Boolean::Union {
            tools
        } else {
            &[]
        };
        self.becomes_with(added, combined?).worked().tidied()
    }

    /// Takes note that the body is not as it was made any more.
    fn worked(mut self) -> Self {
        self.names.is_worked = true;
        self
    }

    /// Merges the faces that carry on into one another, if the body looks the same all over.
    fn tidied(self) -> Outcome<Self> {
        if !self.is_of_a_piece() {
            // Parts that look different would take on the looks of whatever they carry on into.
            return Ok(self);
        }
        let finish = self.finish();
        self.made_of(finish)?.seamless()
    }

    /// The body without any of these pieces, which leave their looks behind on the faces that they
    /// were cut out along.
    pub fn without(&self, pieces: &[Self]) -> Outcome<Self> {
        let body = cadrum::Boolean::from(&self.solid);
        let solids = pieces.iter().map(|piece| &piece.solid);
        let left = solids.fold(body, |body, piece| body - piece);
        let left = left.build().map_err(|error| match error {
            Error::NotOne(0) => ALL_GONE.into(),
            Error::NotOne(_) => CUT_IN_TWO.into(),
            error => explain(error),
        })?;
        let pieces: Vec<_> = pieces.iter().collect();
        self.becomes_with(&pieces, left).worked().tidied()
    }

    /// What this has in common with another body, in as many pieces as that is, seen the way that this
    /// one looks. Where they only touch, there is nothing.
    pub fn shared_with(&self, other: &Self) -> Outcome<Vec<Self>> {
        self.in_pieces(cadrum::Boolean::from(&self.solid) * &other.solid)
    }

    /// What several copies of one body have in common with another, which takes hardly longer than for
    /// one of them. Each piece comes with the copies that it is of, which can be more than one where
    /// those overlap.
    pub fn shared_by_all(copies: &[Self], other: &Self) -> Outcome<Vec<(Vec<usize>, Self)>> {
        let Some(first) = copies.first() else {
            return Ok(Vec::new());
        };
        let solids = copies.iter().map(|copy| &copy.solid);
        let all = solids.fold(cadrum::Boolean::default(), |all, solid| all + solid);
        let pieces = first.in_pieces(all * &other.solid)?;
        let faces = copies.iter().enumerate().flat_map(|(copy, shape)| {
            let faces = shape.solid.iter_face();
            faces.map(move |face| (face.id(), copy))
        });
        let copy_with: HashMap<_, _> = faces.collect();
        let names: Vec<_> = copies.iter().map(|copy| &copy.names).collect();
        let pieces = pieces.into_iter().map(|mut piece| {
            let origins = Origins::of(&piece.solid);
            for (id, &number) in &piece.names.faces {
                let mark = origins.mark(id, &names);
                piece.names.marks.extend(mark.map(|mark| (number, mark)));
            }
            let faces: Vec<_> = piece.solid.iter_face().map(Face::id).collect();
            let before = faces.iter().flat_map(|face| origins.before(face));
            let before = faces.iter().chain(before);
            let mut of: Vec<_> = before
                .filter_map(|face| copy_with.get(face).copied())
                .collect();
            of.sort_unstable();
            of.dedup();
            (of, piece)
        });
        let mut pieces: Vec<_> = pieces.collect();
        // What is cut out with them is numbered in the order that they are in.
        pieces.sort_by(|(one, _), (other, _)| one.cmp(other));
        Ok(pieces)
    }

    /// What there is of this without any of these others, in as many pieces as that is.
    pub fn left_after(&self, others: &[Self]) -> Outcome<Vec<Self>> {
        let body = cadrum::Boolean::from(&self.solid);
        let others = others.iter().map(|other| &other.solid);
        let left = self.in_pieces(others.fold(body, |body, other| body - other))?;
        Ok(left.iter().map(|piece| piece.looking_like(self)).collect())
    }

    fn in_pieces(&self, made: cadrum::Boolean<'_, Solid>) -> Outcome<Vec<Self>> {
        let pieces = match made.build_vec() {
            Ok(pieces) => pieces,
            Err(Error::NotOne(0)) => Vec::new(),
            Err(error) => return Err(explain(error)),
        };
        let has_body = |piece: &Solid| {
            let area: f64 = piece.iter_face().map(Face::area).sum();
            piece.volume() > THINNEST * area / 2.0
        };
        let pieces = pieces.into_iter().filter(has_body);
        Ok(pieces.map(|piece| self.becomes(piece)).collect())
    }

    /// The same body with this much more of it on every side.
    pub fn grown(&self, by: f64) -> Outcome<Self> {
        if by == 0.0 {
            return Ok(self.same());
        }
        check_length(by)?;
        let grown = self.solid.offset(by, self.solid.iter_face());
        Ok(self.becomes(grown.map_err(|_| NO_CLEARANCE)?))
    }

    /// The same body, looking all over like another one does.
    pub fn looking_like(&self, other: &Self) -> Self {
        let mut same = self.same();
        if let Some(&color) = other.solid.colormap().get(&other.solid.id()) {
            same.solid = same.solid.color(color);
            paint_faces(&mut same.solid, color);
        }
        let faces = same.names.faces.values();
        let finish = other.finish();
        same.finishes = faces.filter_map(|&face| Some((face, finish?))).collect();
        same.blended = None;
        same.hollowed = None;
        same
    }

    /// The same body turned about the origin and then moved.
    pub fn carried(&self, turn: DMat3, by: DVec3) -> Self {
        if is_reflected(turn) {
            // The rest of it is a turn like any other.
            let image = self.image(Axis::X, 0.0);
            return image.carried(turn * reflection(Axis::X), by);
        }
        let (axis, angle) = DQuat::from_mat3(&turn).to_axis_angle();
        let solid = self.solid.shallow().rotate(DVec3::ZERO, axis, angle);
        let goes = |finish: Finish| finish.turned(turn, DVec3::ZERO).moved(by);
        Self {
            frame: self.frame.tipped(turn),
            ..self.placed(solid.translate(by), goes)
        }
    }

    /// How far a point is from the surface.
    pub fn distance_to(&self, point: DVec3) -> f64 {
        let faces = self.solid.iter_face();
        let distances = faces.map(|face| face.project(point).0.distance(point));
        distances.fold(f64::INFINITY, f64::min)
    }

    /// Whether a point is this near to the surface where that looks nearly the opposite way of `look`,
    /// as the side of a hole does to that of whatever made it.
    pub fn is_met_at(&self, point: DVec3, look: DVec3, near: f64) -> bool {
        self.solid.iter_face().any(|face| {
            let (on_face, normal) = face.project(point);
            on_face.distance(point) <= near && normal.dot(look) < -OPPOSED
        })
    }

    /// Whether joining these would make one body, and what is between them if not.
    pub fn fit(shapes: &[&Self]) -> Outcome<Fit> {
        let solids = shapes.iter().map(|shape| &shape.solid);
        let joined = solids.fold(cadrum::Boolean::default(), |joined, solid| joined + solid);
        let pieces = joined.build_vec().map_err(explain)?;
        let Some(gap) = smallest_gap(&pieces).map_err(explain)? else {
            return Ok(Fit::Touching);
        };
        Ok(if gap < PRECISION {
            Fit::Grazing
        } else {
            Fit::Apart(gap)
        })
    }

    pub(super) fn edge(&self, number: u32) -> Outcome<&Edge> {
        self.solid
            .iter_edge()
            .find(|edge| self.names.edges.get(&edge.id()) == Some(&number))
            .ok_or_else(|| "That edge is no longer there.".into())
    }
}

/// Small lasting numbers for the faces and edges of one body.
///
/// The library's own identities are memory addresses, which are later reused. These never are, so
/// asking for a face that has gone fails instead of finding a different one.
#[derive(Clone, Default)]
pub struct Names {
    /// Faces and edges are counted apart, as a change that leaves the faces alone can still make all
    /// of the edges anew.
    next_face: u32,
    next_edge: u32,
    pub faces: HashMap<u64, u32>,
    pub edges: HashMap<u64, u32>,
    /// What each face came of, unless it has been there from the start. Its number does not tell, as a
    /// change to an earlier step can give that to another one.
    marks: BTreeMap<u32, u64>,
    /// What was drawn out of the body since it was made, by the numbers of faces of it.
    pub raised: Vec<Raised>,
    /// What it was drawn as along its own Z, if that was a polygon.
    pub polygon: Option<Polygon>,
    /// The sides of what it was before it was hollowed out, each with the one inside along it.
    pub walls: Vec<Wall>,
    /// Whether anything was ever joined to it or cut out of it.
    pub is_worked: bool,
}

/// A shape that stands out of a body as part of the same piece.
#[derive(Clone, Copy)]
pub struct Raised {
    /// The face that it stands on, for as long as there is anything of that around it.
    pub on: u32,
    /// The face at its other end.
    pub tip: u32,
}

impl Names {
    /// The names for a copy of a solid, whose faces and edges come in the same order.
    fn handed_over(&self, from: &Solid, to: &Solid) -> Self {
        let faces = from.iter_face().zip(to.iter_face());
        let edges = from.iter_edge().zip(to.iter_edge());
        let faces = faces.map(|(from, to)| (to.id(), self.faces[&from.id()]));
        let edges = edges.map(|(from, to)| (to.id(), self.edges[&from.id()]));
        self.on(faces.collect(), edges.collect())
    }

    /// The same names for other faces and edges, by the identities of those.
    pub fn on(&self, faces: HashMap<u64, u32>, edges: HashMap<u64, u32>) -> Self {
        Self {
            faces,
            edges,
            marks: self.marks.clone(),
            raised: self.raised.clone(),
            walls: self.walls.clone(),
            ..*self
        }
    }

    /// What a face came of, which is the same for each part of one that was cut up.
    pub fn mark(&self, face: u32) -> u64 {
        let mark = self.marks.get(&face).copied();
        mark.unwrap_or_else(|| face.into())
    }

    /// The first number that no face has had yet.
    pub fn next_face(&self) -> u32 {
        self.next_face
    }

    /// The first numbers that no face and no edge has had yet.
    #[cfg(test)]
    pub fn next(&self) -> [u32; 2] {
        [self.next_face, self.next_edge]
    }

    /// Numbers faces that came about inside the body in a row from `first`, whatever the library made of
    /// them. Each comes with the sides that it is along, which is what it is known by.
    pub fn number_inside(&mut self, mut inside: Vec<(Vec<u32>, u64)>, first: u32) {
        inside.sort();
        let new: HashSet<_> = inside.iter().map(|(_, id)| *id).collect();
        for (id, number) in &self.faces {
            if new.contains(id) {
                self.marks.remove(number);
            }
        }
        self.next_face = first;
        for (along, id) in inside {
            let marks: Vec<_> = along.iter().map(|&face| self.mark(face)).collect();
            self.marks
                .insert(self.next_face, mark_of(("inside", marks)));
            self.faces.insert(id, self.next_face);
            self.next_face += 1;
        }
    }

    /// Leaves out the numbers of faces before this one, which are taken.
    pub fn skip_faces(&mut self, to: u32) {
        self.next_face = self.next_face.max(to);
    }

    /// The names for what a solid has become, while the solid named so far still exists, and those that
    /// it was worked together with.
    fn carried_to(&self, solid: &Solid, origins: &Origins, others: &[&Self]) -> Self {
        let mut names = self.on(HashMap::new(), HashMap::new());
        let mut taken = HashSet::new();
        let mut new = Vec::new();
        for id in solid.iter_face().map(Face::id) {
            // Of several faces merged, the oldest gives the number.
            let kept = origins
                .before(&id)
                .iter()
                .filter_map(|origin| self.faces.get(origin));
            // Of a face cut in two, one half keeps it.
            let name = kept.min().copied().filter(|&name| taken.insert(name));
            match name {
                Some(name) => {
                    names.faces.insert(id, name);
                }
                None => new.push(id),
            }
        }
        let all: Vec<_> = [self].into_iter().chain(others.iter().copied()).collect();
        let marks = new.iter();
        let marks = marks.filter_map(|id| Some((*id, origins.mark(id, &all)?)));
        let marks = marks.collect();
        names.name_faces(solid, new, &marks);
        names.raised = names.raised_since(self, origins).collect();
        for id in solid.iter_edge().map(Edge::id) {
            let kept = self.edges.get(&id).copied();
            let name = kept.unwrap_or_else(|| {
                names.next_edge += 1;
                names.next_edge - 1
            });
            names.edges.insert(id, name);
        }
        names
    }

    /// What was drawn out of a body that has become this one, or part of it.
    fn raised_since(&self, before: &Self, origins: &Origins) -> impl Iterator<Item = Raised> {
        // One that was merged into another face goes by the number of that.
        let now = |number: u32| {
            let was = |id: &u64| before.faces.get(id) == Some(&number);
            let faces = self.faces.iter();
            let kept = faces.filter(|(id, _)| origins.before(id).iter().any(was));
            kept.map(|(_, &now)| now).min().unwrap_or(number)
        };
        before.raised.iter().map(move |raised| Raised {
            on: now(raised.on),
            tip: now(raised.tip),
        })
    }

    /// Gives new faces their numbers in the order of those that they are beside, so that the same
    /// change to a body of another size gives the same ones. One without a mark is known by what it is
    /// beside.
    fn name_faces(&mut self, solid: &Solid, mut new: Vec<u64>, marks: &HashMap<u64, u64>) {
        let mut around: HashMap<_, Vec<_>> = HashMap::new();
        if !self.faces.is_empty() {
            for face in solid.iter_face() {
                for edge in face.iter_edge() {
                    around.entry(edge.id()).or_default().push(face.id());
                }
            }
        }
        let mut beside: HashMap<_, Vec<_>> = HashMap::new();
        for faces in around.values() {
            for face in faces {
                beside.entry(*face).or_default().extend(faces);
            }
        }
        while !new.is_empty() {
            let named = |face: &u64| {
                let beside = beside.get(face).into_iter().flatten();
                let mut named: Vec<_> = beside.filter_map(|id| self.faces.get(id)).collect();
                named.sort_unstable();
                named.dedup();
                named.into_iter().copied().collect::<Vec<_>>()
            };
            let mut next: Vec<_> = new.iter().map(|&face| (named(&face), face)).collect();
            if next.iter().any(|(beside, _)| !beside.is_empty()) {
                next.retain(|(beside, _)| !beside.is_empty());
            }
            // Of those beside the same ones, the first stays the first.
            next.sort_by(|(a, _), (b, _)| a.cmp(b));
            for (beside, face) in next {
                let beside_marks = || {
                    let marks = beside.iter().map(|&face| self.mark(face));
                    (!beside.is_empty()).then(|| mark_of(marks.collect::<Vec<_>>()))
                };
                let mark = marks.get(&face).copied().or_else(beside_marks);
                self.marks.extend(mark.map(|mark| (self.next_face, mark)));
                self.faces.insert(face, self.next_face);
                self.next_face += 1;
            }
            new.retain(|face| !self.faces.contains_key(face));
        }
    }
}

/// The faces that each face of a solid came from in the last change to it.
struct Origins(HashMap<u64, Vec<u64>>);

impl Origins {
    fn of(solid: &Solid) -> Self {
        let mut origins: HashMap<_, Vec<_>> = HashMap::new();
        for [new, old] in solid.iter_history() {
            origins.entry(new).or_default().push(old);
        }
        Self(origins)
    }

    /// Those that one came from, which is itself if nothing happened to it.
    fn before<'a>(&'a self, face: &'a u64) -> &'a [u64] {
        self.0
            .get(face)
            .map_or(slice::from_ref(face), Vec::as_slice)
    }

    /// The mark of the first of those that is on any of these bodies.
    fn mark(&self, face: &u64, bodies: &[&Names]) -> Option<u64> {
        self.before(face).iter().find_map(|old| {
            let mut bodies = bodies.iter();
            bodies.find_map(|names| Some(names.mark(*names.faces.get(old)?)))
        })
    }
}

fn mark_of(what: impl Hash) -> u64 {
    let mut hasher = DefaultHasher::new();
    what.hash(&mut hasher);
    hasher.finish()
}

/// Sweeps an outline along a straight line.
fn swept<'a>(outline: impl IntoIterator<Item = &'a Edge>, sweep: DVec3) -> Outcome<Solid> {
    let solid = Solid::extrude(outline, sweep).map_err(explain)?;
    // The library uses one face, in two places, for both ends. A copy gives each its own identity.
    Ok(solid.clone())
}

fn paint_faces(solid: &mut Solid, color: Color) {
    let faces: Vec<_> = solid.iter_face().map(Face::id).collect();
    let paints = faces.into_iter().map(|face| (face, color));
    solid.colormap_mut().extend(paints);
}

fn to_paint(color: Vec3) -> Color {
    let [r, g, b] = color.to_array();
    Color { r, g, b }
}

/// Whether two places or lengths are the same, however far from nothing they are.
pub fn is_same(a: f64, b: f64) -> bool {
    (a - b).abs() < 1e-5_f64.max(1e-9 * b.abs())
}

pub fn is_along(direction: DVec3, other: DVec3) -> bool {
    direction.cross(other).length() < 1e-9
}

/// The library stops the whole program when given an impossible size, so none may reach it.
pub fn check_length(length: f64) -> Outcome<()> {
    if LENGTHS.contains(&length) {
        Ok(())
    } else {
        Err(format!("{length} mm is not a size that can be made."))
    }
}

pub fn check_point(point: DVec3) -> Outcome<()> {
    if point.is_finite() && point.abs().max_element() <= *LENGTHS.end() {
        Ok(())
    } else {
        Err(format!("{point} is too far away to put anything."))
    }
}

/// Puts the library's reasons in plain words, and logs the original.
pub fn explain(error: Error) -> String {
    log::info!(error:%; "Kernel operation failed");
    match error {
        Error::NotOne(0) => "Nothing would be left of the body.",
        Error::NotOne(_) => "The result would be separate pieces, not one body.",
        Error::Offset(_) => "The body cannot be changed that far without folding into itself.",
        Error::Extrude(_) | Error::Edge(_) => "The outline is not a closed flat shape.",
        Error::Io(error) => return format!("The file could not be written: {error}."),
        _ => "The shape could not be worked out.",
    }
    .into()
}

#[cfg(test)]
pub mod test_support {
    use super::super::tessellator::mesh_of;
    use super::*;
    use crate::viewport::floor_contact::FloorContact;

    pub const GREY: Vec3 = Vec3::splat(0.4);

    pub fn cube(size: f64) -> Shape {
        Shape::cuboid(DVec3::ZERO, DVec3::splat(size), GREY).expect("a good cube")
    }

    impl Shape {
        /// The box that just encloses the body.
        pub fn reach(&self) -> [DVec3; 2] {
            let mesh = mesh_of(self).expect("can be drawn");
            FloorContact::of(&mesh).expect("not empty").bounds
        }

        /// The box that just encloses the body and is turned along with it.
        pub fn own_box(&self) -> OwnBox {
            let mesh = mesh_of(self).expect("can be drawn");
            OwnBox::of(&mesh, &FloorContact::of(&mesh).expect("not empty"))
        }

        pub fn face(&self, number: u32) -> Option<&Face> {
            let mut faces = self.solid.iter_face();
            faces.find(|face| self.names.faces[&face.id()] == number)
        }

        pub fn face_towards(&self, direction: DVec3) -> u32 {
            let face = self
                .solid
                .iter_face()
                .filter(|face| (face.project(face.center()).1 - direction).length() < 1e-9)
                .max_by(|a, b| {
                    let height = |face: &Face| face.center().dot(direction);
                    height(a).total_cmp(&height(b))
                })
                .expect("a face looking that way");
            self.names.faces[&face.id()]
        }

        /// The edges whose middle passes a test.
        pub fn edges_where(&self, passes: impl Fn(DVec3) -> bool) -> Vec<u32> {
            self.solid
                .iter_edge()
                .filter(|edge| passes((edge.start_point() + edge.end_point()) / 2.0))
                .map(|edge| self.names.edges[&edge.id()])
                .collect()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use super::test_support::*;
    use super::*;

    /// Nanometres: far finer than anything can be shown or made.
    const EXACT: f64 = 1e-6;

    fn assert_volume(shape: &Shape, expected: f64) {
        let volume = shape.solid.volume();
        assert!(
            (volume - expected).abs() < expected * 1e-9,
            "{volume} instead of {expected}"
        );
    }

    fn assert_reach(shape: &Shape, min: DVec3, max: DVec3) {
        let [low, high] = shape.reach();
        assert!(low.abs_diff_eq(min, EXACT), "starts at {low} not {min}");
        assert!(high.abs_diff_eq(max, EXACT), "ends at {high} not {max}");
    }

    fn rod(radius: f64, height: f64) -> Shape {
        Shape::cylinder(DVec3::ZERO, DVec3::Z * height, radius, GREY).expect("a good rod")
    }

    #[test]
    fn a_box_has_exactly_the_size_and_place_asked_for() {
        let (min, size) = (DVec3::new(60.0, -70.0, 0.02), DVec3::new(30.0, 40.0, 20.0));
        let shape = Shape::cuboid(min, size, GREY).expect("a good box");
        assert_volume(&shape, 24_000.0);
        assert_reach(&shape, min, min + size);
    }

    #[test]
    fn a_cylinder_is_truly_round_and_stands_where_asked() {
        let base = DVec3::new(10.0, 20.0, 5.0);
        let shape = Shape::cylinder(base, DVec3::Z * 40.0, 15.0, GREY).expect("a good cylinder");
        assert_volume(&shape, PI * 225.0 * 40.0);
        let reach = DVec3::new(15.0, 15.0, 0.0);
        assert_reach(&shape, base - reach, base + reach + DVec3::Z * 40.0);
    }

    #[test]
    fn a_slot_has_round_ends_and_is_a_cylinder_once_it_is_no_longer_than_wide() {
        let from = DVec3::new(10.0, -20.0, 5.0);
        for (size, faces, area) in [
            ([120.0, 20.0], 6, 100.0 * 20.0 + PI * 100.0),
            ([20.0, 50.0], 6, 30.0 * 20.0 + PI * 100.0),
            ([20.0, 20.0], 3, PI * 100.0),
            ([20.0, 20.009], 3, PI * 100.0),
        ] {
            let reach = [from, from + DVec3::new(size[0], size[1], 8.0)];
            let shape = Shape::slot(reach, GREY).expect("a good slot");
            assert_volume(&shape, area * 8.0);
            assert_eq!(shape.solid.iter_face().count(), faces, "{size:?}");
            if size[1] != 20.009 {
                assert_reach(&shape, reach[0], reach[1]);
            }
        }
    }

    #[test]
    fn a_prism_fills_its_outline() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let shape = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good prism");
        assert_volume(&shape, 12_000.0);
        assert_eq!(shape.solid.iter_face().count(), 5);
    }

    #[test]
    fn every_face_and_edge_has_an_identity_of_its_own() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let swept = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good prism");
        let wider = resized(&swept, Size::Along(Axis::X, End::Max), 30.0).expect("a good size");
        let joined = cube(20.0)
            .combine(&[&swept], Boolean::Union)
            .expect("they touch");
        for shape in [cube(20.0), rod(5.0, 20.0), swept, wider, joined] {
            let numbers: HashSet<_> = shape.names.faces.values().collect();
            assert_eq!(numbers.len(), shape.solid.iter_face().count());
            assert_eq!(shape.names.edges.len(), shape.solid.iter_edge().count());
        }
    }

    #[test]
    fn impossible_sizes_are_turned_down() {
        for bad in [0.0, -5.0, f64::NAN, f64::INFINITY, 1e-9, 1e12] {
            let size = DVec3::new(10.0, bad, 10.0);
            assert!(Shape::cuboid(DVec3::ZERO, size, GREY).is_err(), "{bad}");
            assert!(Shape::cylinder(DVec3::ZERO, DVec3::Z, bad, GREY).is_err());
            let size = Size::Along(Axis::Y, End::Max);
            assert!(resized(&cube(50.0), size, bad).is_err());
            assert!(resized(&rod(5.0, 20.0), Size::Diameter(Axis::Z), bad).is_err());
            let scaled = cube(50.0).scaled(cube(50.0).reach(), DVec3::ZERO, bad);
            assert!(scaled.is_err(), "{bad}");
            assert!(cube(50.0).fillet(&[], bad).is_err());
        }
        for bad in [0.0, f64::NAN, f64::INFINITY, 1e-9, 1e12] {
            assert!(Shape::cylinder(DVec3::ZERO, DVec3::Z * bad, 5.0, GREY).is_err());
        }
        for bad in [f64::NAN, f64::INFINITY, 1e12] {
            assert!(Shape::cuboid(DVec3::splat(bad), DVec3::ONE, GREY).is_err());
        }
        let line = [DVec3::ZERO, DVec3::X, DVec3::X * 2.0];
        assert!(Shape::prism(&line, DVec3::Z, GREY).is_err());
        assert!(Shape::prism(&line[..2], DVec3::Z, GREY).is_err());
    }

    #[test]
    fn cutting_a_body_away_completely_is_turned_down() {
        assert!(
            cube(20.0)
                .combine(&[&cube(50.0)], Boolean::Subtract)
                .is_err()
        );
    }

    /// A wide block with a longer and higher one across it.
    fn joined() -> Shape {
        let block = |min, size| Shape::cuboid(min, size, GREY).expect("a good box");
        let low = block(DVec3::new(-25.0, -25.0, 0.0), DVec3::new(50.0, 50.0, 30.0));
        let high = block(DVec3::new(-10.0, -40.0, 10.0), DVec3::new(20.0, 80.0, 40.0));
        low.combine(&[&high], Boolean::Union).expect("they overlap")
    }

    const JOINED: f64 = 119_000.0;

    fn resized(shape: &Shape, size: Size, length: f64) -> Outcome<Shape> {
        shape.resize(&shape.own_box(), size, length)
    }

    #[test]
    fn a_box_made_longer_and_shorter_is_still_the_same_plain_box() {
        let cube = cube(50.0);
        let up = Size::Along(Axis::Z, End::Max);
        let longer = resized(&cube, up, 80.0).expect("room to grow");
        assert_reach(&longer, DVec3::ZERO, DVec3::new(50.0, 50.0, 80.0));
        let back = resized(&longer, up, 50.0).expect("room to shrink");
        assert_reach(&back, DVec3::ZERO, DVec3::splat(50.0));
        for (made, volume) in [(longer, 200_000.0), (back, 125_000.0)] {
            assert_volume(&made, volume);
            assert_eq!(made.solid.iter_face().count(), 6);
            assert_eq!(made.solid.iter_edge().count(), 12);
            assert_eq!(made.face_towards(DVec3::Z), cube.face_towards(DVec3::Z));
        }
    }

    #[test]
    fn a_side_with_holes_keeps_them_when_it_is_pulled_out() {
        let at = |x, y| DVec3::new(x, y, -5.0);
        let mut plate = cube(50.0);
        for (place, radius) in [(at(15.0, 15.0), 5.0), (at(35.0, 30.0), 8.0)] {
            let drill = Shape::cylinder(place, DVec3::Z * 60.0, radius, GREY);
            let drill = drill.expect("a good cylinder");
            plate = plate.combine(&[&drill], Boolean::Subtract).expect("holes");
        }
        let thicker = resized(&plate, Size::Along(Axis::Z, End::Max), 60.0);
        let thicker = thicker.expect("room to grow");
        assert_volume(&thicker, (2500.0 - PI * (25.0 + 64.0)) * 60.0);
        // Four sides, two ends and two holes, all without seams.
        assert_eq!(thicker.solid.iter_face().count(), 8);
    }

    #[test]
    fn pulling_a_side_leaves_the_opposite_one_and_every_other_part_in_place() {
        let joined = joined();
        let [min, max] = joined.reach();
        for (axis, area) in [
            (Axis::X, 50.0 * 30.0),
            (Axis::Y, 20.0 * 40.0),
            (Axis::Z, 20.0 * 80.0),
        ] {
            let before = Size::Along(axis, End::Max).within(&joined.own_box());
            // The underside is that of the lower block alone.
            let below = if axis == Axis::Z { 2500.0 } else { area };
            for (end, area) in [(End::Max, area), (End::Min, below)] {
                for by in [20.0, -8.0] {
                    let size = Size::Along(axis, end);
                    let pulled = resized(&joined, size, before + by).expect("a good size");
                    assert_volume(&pulled, JOINED + area * by);
                    let mut expected = [min, max];
                    expected[end as usize] += joined.frame.outwards(axis, end) * by;
                    assert_reach(&pulled, expected[0], expected[1]);
                }
            }
        }
    }

    #[test]
    fn a_side_is_never_pushed_into_another_part() {
        let joined = joined();
        let width = |length| resized(&joined, Size::Along(Axis::X, End::Max), length);
        assert_volume(&width(35.0).expect("level with it"), JOINED - 1500.0 * 15.0);
        // The library makes something quite different of some of these, and says nothing.
        for length in [34.0, 22.0, 20.0, 15.0, 5.0] {
            let reason = width(length).err().expect("in the way");
            assert_eq!(reason, "Another part of the object is in the way.");
        }
        for length in [29.0, 20.0, 5.0] {
            assert!(resized(&joined, Size::Along(Axis::Z, End::Max), length).is_err());
        }
    }

    #[test]
    fn a_ramp_can_be_made_wider_without_changing_its_slope() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        let ramp = Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good ramp");
        let wider = resized(&ramp, Size::Along(Axis::X, End::Min), 50.0).expect("a good size");
        assert_volume(&wider, 600.0 * 50.0);
        assert_reach(
            &wider,
            DVec3::new(-30.0, 0.0, 0.0),
            DVec3::new(20.0, 40.0, 30.0),
        );
        for size in [
            Size::Along(Axis::Y, End::Max),
            Size::Along(Axis::Y, End::Min),
            Size::Along(Axis::Z, End::Max),
            Size::Diameter(Axis::Z),
        ] {
            assert!(resized(&ramp, size, 45.0).is_err(), "{size:?}");
        }
    }

    /// A right-angled triangle, 40 mm deep and 30 mm high, that is 20 mm wide.
    fn ramp() -> Shape {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[y, z]| DVec3::new(0.0, y, z));
        Shape::prism(&outline, DVec3::X * 20.0, GREY).expect("a good ramp")
    }

    #[test]
    fn stretching_a_ramp_works_out_its_long_side_anew() {
        for (axis, end, length, min, max) in [
            (
                Axis::Y,
                End::Min,
                80.0,
                [0.0, -40.0, 0.0],
                [20.0, 40.0, 30.0],
            ),
            (Axis::Y, End::Max, 72.0, [0.0; 3], [20.0, 72.0, 30.0]),
            (Axis::Z, End::Min, 9.0, [0.0, 0.0, 21.0], [20.0, 40.0, 30.0]),
            (Axis::Z, End::Max, 96.0, [0.0; 3], [20.0, 40.0, 96.0]),
        ] {
            let stretched = resized(&ramp(), Size::Stretched(axis, end), length);
            let stretched = stretched.unwrap_or_else(|why| panic!("{axis:?} {end:?}: {why}"));
            assert_reach(&stretched, min.into(), max.into());
            let [depth, height] = [max[1] - min[1], max[2] - min[2]];
            assert_volume(&stretched, depth * height / 2.0 * 20.0);
            let slope = DVec3::new(0.0, -height, depth).normalize();
            let slope = stretched.face_towards(slope);
            let area = stretched.face(slope).expect("the slope").area();
            assert!((area - depth.hypot(height) * 20.0).abs() < EXACT, "{area}");
        }
    }

    #[test]
    fn stretching_keeps_every_number_and_colour() {
        // Two colours, a slope, and a square hole right through.
        let red = Vec3::new(0.8, 0.1, 0.1);
        let cuboid = |min: [f64; 3], size: [f64; 3]| Shape::cuboid(min.into(), size.into(), red);
        let block = cuboid([0.0, 40.0, 0.0], [20.0, 25.0, 30.0]).expect("a good box");
        let hole = cuboid([5.0, 30.0, 5.0], [6.0, 60.0, 8.0]).expect("a good box");
        let body = ramp().combine(&[&block], Boolean::Union).expect("touching");
        let body = body.combine(&[&hole], Boolean::Subtract).expect("a hole");
        let stretched = resized(&body, Size::Stretched(Axis::Z, End::Max), 45.0).expect("flat");
        let to = |point: DVec3| point * DVec3::new(1.0, 1.0, 1.5);
        assert_volume(&stretched, body.solid.volume() * 1.5);
        assert_eq!(stretched.names.next_face, body.names.next_face);
        assert_eq!(stretched.names.next_edge, body.names.next_edge);
        let paint =
            |shape: &Shape, id: u64| shape.solid.colormap().get(&id).map(|c| [c.r, c.g, c.b]);
        assert_eq!(
            paint(&stretched, stretched.solid.id()),
            paint(&body, body.solid.id())
        );
        let faces = body.solid.iter_face();
        assert_eq!(stretched.solid.iter_face().count(), faces.count());
        for face in body.solid.iter_face() {
            let same = stretched.face(body.names.faces[&face.id()]);
            let same = same.expect("it has the same number");
            assert!(same.center().abs_diff_eq(to(face.center()), EXACT));
            assert!(paint(&body, face.id()).is_some());
            assert_eq!(paint(&stretched, same.id()), paint(&body, face.id()));
        }
        for edge in body.solid.iter_edge() {
            let same = stretched.edge(body.names.edges[&edge.id()]);
            let same = same.expect("it has the same number");
            let middle = |edge: &Edge| edge.start_point().midpoint(edge.end_point());
            assert!(middle(same).abs_diff_eq(to(middle(edge)), EXACT));
        }
    }

    #[test]
    fn a_stretched_body_can_be_worked_on_like_any_other() {
        let body = resized(&ramp(), Size::Stretched(Axis::Z, End::Max), 60.0).expect("flat");
        let wider = resized(&body, Size::Along(Axis::X, End::Max), 35.0).expect("straight");
        assert_volume(&wider, 1200.0 * 35.0);
        let again = resized(&wider, Size::Stretched(Axis::Y, End::Min), 20.0).expect("flat");
        assert_volume(&again, 600.0 * 35.0);
        let block = Shape::cuboid(DVec3::Y * 40.0, DVec3::new(35.0, 10.0, 60.0), GREY);
        let joined = again.combine(&[&block.expect("a good box")], Boolean::Union);
        assert_volume(&joined.expect("touching"), 600.0 * 35.0 + 21_000.0);
    }

    #[test]
    fn only_a_body_with_flat_sides_throughout_can_be_stretched() {
        let size = Size::Stretched(Axis::Z, End::Max);
        let reason = resized(&rod(5.0, 20.0), size, 30.0).err();
        assert_eq!(
            reason.as_deref(),
            Some("Only an object without round parts can be changed that way.")
        );
        for bad in [0.0, f64::NAN, 1e12] {
            assert!(resized(&ramp(), size, bad).is_err(), "{bad}");
        }
    }

    #[test]
    fn a_cylinder_grows_about_its_middle_and_stays_on_what_it_lies_on() {
        for axis in Axis::ALL {
            let base = DVec3::new(3.0, 4.0, 5.0);
            let rod = Shape::cylinder(base, axis.direction() * 20.0, 5.0, GREY);
            let rod = rod.expect("a good rod");
            for diameter in [30.0, 6.0] {
                let wider = resized(&rod, Size::Diameter(axis), diameter).expect("a good size");
                let radius: f64 = diameter / 2.0;
                assert_volume(&wider, PI * radius * radius * 20.0);
                let across = DVec3::ONE - axis.direction();
                let rise = DVec3::Z * (radius - 5.0) * across.z;
                let [from, to] = [base + rise, base + rise + axis.direction() * 20.0];
                assert_reach(&wider, from - across * radius, to + across * radius);
            }
            let longer = resized(&rod, Size::Along(axis, End::Max), 45.0).expect("a good size");
            assert_volume(&longer, PI * 25.0 * 45.0);
        }
    }

    #[test]
    fn scaling_keeps_one_point_and_every_number() {
        let joined = joined();
        let about = DVec3::new(-25.0, -40.0, 0.0);
        let to = |point: DVec3| about + (point - about) * 1.5;
        let scaled = joined.scaled(joined.reach(), about, 1.5).expect("not big");
        assert_volume(&scaled, JOINED * 3.375);
        assert_reach(&scaled, about, to(DVec3::new(25.0, 40.0, 50.0)));
        for face in joined.solid.iter_face() {
            let number = joined.names.faces[&face.id()];
            let same = scaled.face(number).expect("it has the same number");
            assert!(same.center().abs_diff_eq(to(face.center()), EXACT));
        }
        for edge in joined.solid.iter_edge() {
            let number = joined.names.edges[&edge.id()];
            let same = scaled.edge(number).expect("it has the same number");
            let ends = |edge: &Edge| [edge.start_point(), edge.end_point()];
            let [from, end] = ends(edge).map(to);
            let found = ends(same);
            assert!(found[0].abs_diff_eq(from, EXACT) && found[1].abs_diff_eq(end, EXACT));
        }
        assert_eq!(scaled.names.next_face, joined.names.next_face);
        assert_eq!(scaled.names.next_edge, joined.names.next_edge);
    }

    /// Checks that each face and edge of an image is that of the one with the same number.
    fn assert_image(image: &Shape, of: &Shape, goes_to: impl Fn(DVec3) -> DVec3, turn: DMat3) {
        assert_volume(image, of.solid.volume());
        assert_eq!(image.names.faces.len(), of.names.faces.len());
        assert_eq!(image.names.edges.len(), of.names.edges.len());
        for face in of.solid.iter_face() {
            let same = image.face(of.names.faces[&face.id()]).expect("there");
            assert!((same.area() - face.area()).abs() < EXACT);
            let (at, look) = face.project(face.center());
            let (image_at, image_look) = same.project(goes_to(at));
            assert!(image_at.abs_diff_eq(goes_to(at), EXACT), "{image_at}");
            assert!(image_look.abs_diff_eq(turn * look, EXACT), "{image_look}");
        }
        for edge in of.solid.iter_edge() {
            let same = image.edge(of.names.edges[&edge.id()]).expect("there");
            let ends = [edge.start_point(), edge.end_point()].map(&goes_to);
            let [from, to] = [same.start_point(), same.end_point()];
            let is_at = |[a, b]: [DVec3; 2]| from.distance(a) + to.distance(b) < EXACT;
            assert!(is_at(ends) || is_at([ends[1], ends[0]]));
        }
    }

    #[test]
    fn an_image_has_every_number_where_the_mirror_puts_it_and_still_looks_outwards() {
        let ways = [(Axis::X, 70.0), (Axis::Y, 0.0), (Axis::Z, -12.5)];
        for shape in [joined(), ramp(), rod(4.0, 30.0)] {
            for (axis, at) in ways {
                let turn = reflection(axis);
                let shift = axis.direction() * 2.0 * at;
                let image = shape.mirrored(axis, at).expect("not far");
                assert_image(&image, &shape, |point| turn * point + shift, turn);
                assert_eq!(image.names.next_face, shape.names.next_face);
                assert_eq!(image.names.next_edge, shape.names.next_edge);
                let back = image.mirrored(axis, at).expect("not far");
                assert_image(&back, &shape, |point| point, DMat3::IDENTITY);
                // Wherever it has gone to since.
                let turned = DMat3::from_rotation_z(0.7) * turn;
                let by = DVec3::new(3.0, 40.0, -9.0);
                let carried = shape.carried(turned, by);
                assert_image(&carried, &shape, |point| turned * point + by, turned);
            }
        }
        assert!(joined().mirrored(Axis::X, 1e9).is_err());
    }

    #[test]
    fn a_body_can_still_be_changed_after_it_was_scaled_a_great_deal() {
        for factor in [200.0, 1500.0, 0.001] {
            for (shape, size) in [
                (joined(), Size::Along(Axis::Z, End::Max)),
                (joined(), Size::Along(Axis::X, End::Min)),
                (rod(12.5, 25.0), Size::Diameter(Axis::Z)),
            ] {
                let scaled = shape.scaled(shape.reach(), DVec3::ZERO, factor);
                let scaled = scaled.expect("within limits");
                let length = 1.2 * size.within(&scaled.own_box());
                let resized = resized(&scaled, size, length);
                let resized = resized.unwrap_or_else(|why| panic!("{factor} {size:?}: {why}"));
                let reached = size.within(&resized.own_box());
                assert!(
                    (reached - length).abs() < 1e-6 * length,
                    "{reached} {length}"
                );
            }
        }
    }

    #[test]
    fn a_rounded_edge_is_a_true_quarter_circle() {
        let cube = cube(20.0);
        let edges = cube.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        assert_eq!(edges.len(), 1);
        let rounded = cube.fillet(&edges, 4.0).expect("a small enough radius");
        assert_volume(&rounded, 8000.0 - (16.0 - PI * 4.0) * 20.0);
        let is_round = |face: &Face| {
            face.surface().is_some_and(
                |surface| matches!(surface.kind, SurfaceKind::Cylinder { radius } if radius == 4.0),
            )
        };
        assert_eq!(
            rounded
                .solid
                .iter_face()
                .filter(|face| is_round(face))
                .count(),
            1
        );
        assert!(cube.fillet(&edges, 40.0).is_err());
        assert!(cube.fillet(&[], 4.0).is_err());
    }

    #[test]
    fn joining_cutting_and_overlapping_are_exact() {
        let block = cube(20.0);
        let drill = Shape::cylinder(DVec3::new(10.0, 10.0, -5.0), DVec3::Z * 30.0, 4.0, GREY);
        let drill = drill.expect("a good cylinder");
        let (within, whole) = (PI * 16.0 * 20.0, PI * 16.0 * 30.0);
        let volume_of = |operation, expected| {
            let made = block.combine(&[&drill], operation).expect("they overlap");
            assert_volume(&made, expected);
        };
        volume_of(Boolean::Subtract, 8000.0 - within);
        volume_of(Boolean::Intersect, within);
        volume_of(Boolean::Union, 8000.0 + whole - within);
    }

    fn board(min: [f64; 3], size: [f64; 3]) -> Shape {
        Shape::cuboid(min.into(), size.into(), GREY).expect("a good box")
    }

    #[test]
    fn two_boards_become_one_bracket() {
        let flat = board([0.0; 3], [100.0, 40.0, 10.0]);
        let upright = board([0.0, 0.0, 10.0], [10.0, 40.0, 60.0]);
        let bracket = flat.combine(&[&upright], Boolean::Union);
        let bracket = bracket.expect("they touch");
        assert_volume(&bracket, 64_000.0);
        assert_reach(&bracket, DVec3::ZERO, DVec3::new(100.0, 40.0, 70.0));
        // Six sides of an L and its two ends, with no line where the boards met.
        assert_eq!(bracket.solid.iter_face().count(), 8);
        assert_eq!(bracket.solid.iter_edge().count(), 18);
    }

    #[test]
    fn several_are_joined_whichever_of_them_touch() {
        let block = |x| board([x, 0.0, 0.0], [20.0; 3]);
        let [first, middle, last] = [0.0, 20.0, 40.0].map(block);
        for tools in [[&middle, &last], [&last, &middle]] {
            let row = first.combine(&tools, Boolean::Union);
            let row = row.expect("the middle one holds them together");
            assert_volume(&row, 24_000.0);
            assert_eq!(row.solid.iter_face().count(), 6);
        }
        assert!(first.combine(&[&last], Boolean::Union).is_err());
    }

    #[test]
    fn how_bodies_fit_agrees_with_whether_they_can_be_joined() {
        let flat = board([0.0; 3], [100.0, 40.0, 10.0]);
        let size = [50.0, 40.0, 10.0];
        for (min, expected) in [
            ([0.0, 0.0, 10.0], Fit::Touching),
            ([90.0, 0.0, 5.0], Fit::Touching),
            ([10.0, 0.0, 0.0], Fit::Touching),
            ([100.0, 0.0, 10.0], Fit::Grazing),
            ([100.0, 40.0, 10.0], Fit::Grazing),
            ([102.0, 0.0, 0.0], Fit::Apart(2.0)),
            ([100.001, 0.0, 0.0], Fit::Apart(0.001)),
        ] {
            let other = board(min, size);
            let fit = Shape::fit(&[&flat, &other]).expect("good shapes");
            match (fit, expected) {
                (Fit::Apart(gap), Fit::Apart(expected)) => assert!((gap - expected).abs() < 1e-6),
                _ => assert_eq!(fit, expected, "{min:?}"),
            }
            let joined = flat.combine(&[&other], Boolean::Union);
            assert_eq!(joined.is_ok(), expected == Fit::Touching, "{min:?}");
        }
        let far = board([200.0, 0.0, 0.0], size);
        let beside = board([100.0, 0.0, 0.0], size);
        assert_eq!(
            Shape::fit(&[&flat, &far, &beside]).ok(),
            Some(Fit::Apart(50.0))
        );
    }

    #[test]
    fn round_bodies_that_only_touch_along_a_line_are_not_apart() {
        let lying = |radius: f64, gap: f64| {
            let base = DVec3::new(30.0, 20.0, 10.0 + radius + gap);
            Shape::cylinder(base, DVec3::X * 40.0, radius, GREY).expect("a good rod")
        };
        let upright = |place: DVec3, radius| {
            Shape::cylinder(place, DVec3::Z * 40.0, radius, GREY).expect("a good rod")
        };
        let flat = || board([0.0; 3], [100.0, 40.0, 10.0]);
        let turned = |degrees: f64, away: f64| {
            let (y, x) = degrees.to_radians().sin_cos();
            DVec3::new(x, y, 0.0) * away
        };
        for gap in [0.0, 0.001, 0.02] {
            let mut pairs = vec![
                (flat(), lying(8.0, gap)),
                (flat(), lying(19.0, gap)),
                (flat(), upright(DVec3::new(108.0 + gap, 20.0, -5.0), 8.0)),
            ];
            pairs.extend([0.0, 53.13, 171.0].map(|degrees| {
                let beside = upright(turned(degrees, 35.0 + gap) + DVec3::Z * 7.0, 15.0);
                (upright(DVec3::ZERO, 20.0), beside)
            }));
            for (index, (one, other)) in pairs.iter().enumerate() {
                let fit = Shape::fit(&[one, other]).expect("good shapes");
                match fit {
                    Fit::Grazing => assert_eq!(gap, 0.0, "{index}"),
                    Fit::Apart(found) if gap > 0.0 => {
                        assert!((found - gap).abs() < 1e-6, "{index}: {found} {gap}");
                    }
                    _ => panic!("{index}: {fit:?} {gap}"),
                }
                assert!(one.combine(&[other], Boolean::Union).is_err());
            }
        }
    }

    #[test]
    fn boxes_joined_flush_become_one_plain_box() {
        let beside = Shape::cuboid(DVec3::X * 20.0, DVec3::splat(20.0), GREY);
        let joined = cube(20.0).combine(&[&beside.expect("a good box")], Boolean::Union);
        let joined = joined.expect("they touch");
        assert_volume(&joined, 16_000.0);
        assert_eq!(joined.solid.iter_edge().count(), 12);
    }

    #[test]
    fn results_that_are_not_one_body_are_turned_down() {
        let block = cube(20.0);
        let apart = Shape::cuboid(DVec3::splat(50.0), DVec3::ONE, GREY).expect("a good box");
        assert!(block.combine(&[&apart], Boolean::Union).is_err());
        assert!(block.combine(&[&apart], Boolean::Intersect).is_err());
        let slab = Shape::cuboid(
            DVec3::new(-5.0, -5.0, 8.0),
            DVec3::new(30.0, 30.0, 4.0),
            GREY,
        );
        let slab = slab.expect("a good box");
        assert!(block.combine(&[&slab], Boolean::Subtract).is_err());
    }

    #[test]
    fn untouched_faces_keep_their_numbers_and_new_ones_are_never_reused() {
        let cube = cube(20.0);
        let [top, right, left] = [DVec3::Z, DVec3::X, -DVec3::X].map(|to| cube.face_towards(to));
        let edges = cube.edges_where(|middle| middle.x == 20.0 && middle.y == 20.0);
        let rounded = cube.fillet(&edges, 4.0).expect("a small enough radius");
        for (number, towards) in [(top, DVec3::Z), (right, DVec3::X), (left, -DVec3::X)] {
            assert_eq!(rounded.face_towards(towards), number);
        }
        let before: HashSet<_> = cube.names.faces.values().collect();
        let round = rounded
            .names
            .faces
            .values()
            .filter(|number| !before.contains(number));
        assert_eq!(round.count(), 1);
        assert_eq!(rounded.names.faces.len(), 7);
        // The edge that was rounded off has gone, and nothing took over its number.
        assert!(rounded.fillet(&edges, 1.0).is_err());
    }
}
