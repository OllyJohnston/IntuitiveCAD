//! Hollowing out a body, so that its walls keep their thickness whatever else becomes of it.

use cadrum::{Edge, Face, SurfaceKind};
use glam::DVec3;

use super::shape::{IN_THE_WAY, Outcome, Shape};
use super::tessellator::ROUGH;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{Size, rise};
use crate::viewport::frame::OwnBox;
use crate::viewport::hollowing::{Hollowable, Hollowing, Inside, Limits, Opposite, ROOM, THINNEST};
use crate::viewport::mesh::bounds_of;

const TOO_THICK: &str = "There is not enough room inside for walls that thick.";
const TOO_THIN: &str = "A wall has to be at least 0.5 mm thick.";
const TOO_SMALL: &str = "It is too small to be hollowed out.";
const NOT_FLAT: &str = "It can only be open at a flat side.";
const NOT_PLAIN: &str =
    "Only an object that nothing was joined to or cut out of can be hollowed out.";
const ALL_OPEN: &str = "At least one side has to stay closed.";
const IN_PIECES: &str = "With those sides open it would fall into pieces.";
const CUT_THROUGH: &str = "That would go through the wall around the hollow.";
pub const WALLS_IN_THE_WAY: &str =
    "Its walls would not stay as thick, now that something was cut out of it or joined to it.";

/// How far off a wall may be from as thick as it should be, in millimetres.
const SLACK: f64 = 1e-5;
/// How finely the thickest wall that fits is looked for, in millimetres.
const FINE: f64 = 1e-3;
/// The least that a rounded or bevelled edge has to leave of a wall, in millimetres.
const SKIN: f64 = 0.01;
/// How many points of each edge inside to measure from.
const POINTS: usize = 12;

/// What a body was before it was hollowed out, and how that was done.
pub struct Hollowed {
    pub plain: Box<Shape>,
    hollowing: Hollowing,
    inside: Inside,
    /// The number that the first face inside got.
    first: u32,
}

/// A side of a body and the one inside along it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Wall {
    pub outer: u32,
    pub inner: u32,
}

impl Clone for Hollowed {
    fn clone(&self) -> Self {
        self.on(self.plain.same())
    }
}

impl Hollowed {
    /// The same for a body that is only somewhere else.
    pub fn on(&self, plain: Shape) -> Self {
        Self {
            plain: Box::new(plain),
            hollowing: self.hollowing.clone(),
            ..*self
        }
    }

    /// The same for one that is `factor` times as big, walls and all.
    pub fn scaled(&self, plain: Shape, factor: f64) -> Outcome<Self> {
        let Hollowing {
            open,
            walls,
            bottom,
        } = &self.hollowing;
        let hollowing = Hollowing {
            open: open.clone(),
            walls: walls * factor,
            bottom: bottom * factor,
        };
        let scaled = plain.hollowed_out(&hollowing, self.first)?.hollowed;
        scaled.ok_or_else(|| TOO_THICK.into())
    }
}

impl Shape {
    /// Hollows out a body, which is still as it was made, from the sides that it is to be open at.
    pub fn hollow(&self, hollowing: &Hollowing) -> Outcome<Self> {
        if self.hollowable() != Hollowable::Yes {
            return Err(NOT_PLAIN.into());
        }
        let blends = self.blended.iter().flat_map(|blends| &blends.all);
        let ends = blends.map(|blended| blended.faces.end);
        let first = ends.chain([self.names.next_face()]).max().unwrap_or(0);
        self.on_sharp(|sharp| sharp.hollowed_out(hollowing, first))
    }

    pub fn hollowable(&self) -> Hollowable {
        if self.names.is_worked {
            Hollowable::Worked
        } else if self.names.walls.is_empty() {
            Hollowable::Yes
        } else {
            Hollowable::Hollow
        }
    }

    /// What it was before it was hollowed out and its edges were blended, if either was done.
    pub fn plain(&self) -> Option<&Self> {
        let sharp = self.blended.as_ref().map(|blends| &*blends.sharp);
        let hollowed = sharp.unwrap_or(self).hollowed.as_ref();
        hollowed.map(|hollowed| &*hollowed.plain).or(sharp)
    }

    pub fn inside(&self) -> Option<Inside> {
        let sharp = self.blended.as_ref().map(|blends| &*blends.sharp);
        let hollowed = sharp.unwrap_or(self).hollowed.as_ref()?;
        Some(hollowed.inside)
    }

    pub(super) fn hollowed_on(&self, goes: impl FnOnce(&Self) -> Self) -> Option<Hollowed> {
        let hollowed = self.hollowed.as_ref()?;
        Some(hollowed.on(goes(&hollowed.plain)))
    }

    /// Changes the body as it was solid and with all of its edges sharp, and then does the rest again.
    pub fn on_plain(&self, change: impl FnOnce(&Self) -> Outcome<Self>) -> Outcome<Self> {
        self.on_sharp(|sharp| match &sharp.hollowed {
            Some(hollowed) => {
                change(&hollowed.plain)?.hollowed_out(&hollowed.hollowing, hollowed.first)
            }
            None => change(sharp),
        })
    }

    /// How far the body can be hollowed out, if it is to be open at these sides.
    pub fn hollow_limits(&self, open: &[u32]) -> Outcome<Limits> {
        if self.hollowable() != Hollowable::Yes {
            return Err(NOT_PLAIN.into());
        }
        let plain = self.plain().unwrap_or(self);
        let opposite = plain.opposite(open)?;
        let fits = |walls: f64| {
            let hollowing = Hollowing {
                open: open.to_vec(),
                walls,
                bottom: THINNEST,
            };
            plain.hollowed_out(&hollowing, plain.names.next_face())
        };
        let [low, high] = plain.own_reach();
        let extent = high - low;
        fits(THINNEST).map_err(|reason| match reason.as_str() {
            TOO_THICK => TOO_SMALL.into(),
            _ => reason,
        })?;
        let usual = (extent.min_element() - ROOM) / 2.0;
        let is_usual = usual > THINNEST && fits(usual).is_ok() && fits(usual + FINE).is_err();
        let walls = if is_usual {
            usual
        } else {
            let (mut most, mut too_much) = (THINNEST, extent.max_element());
            while too_much - most > FINE {
                let middle = f64::midpoint(most, too_much);
                if fits(middle).is_ok() {
                    most = middle;
                } else {
                    too_much = middle;
                }
            }
            // It is more likely to be a round number than just less than one.
            let round = (too_much / FINE).round() * FINE;
            if fits(round).is_ok() { round } else { most }
        };
        let opposite = opposite.map(|(face, depth)| Opposite {
            face,
            most: depth - ROOM,
        });
        Ok(Limits {
            walls,
            opposite: opposite.filter(|opposite| opposite.most >= THINNEST),
        })
    }

    fn own_reach(&self) -> [DVec3; 2] {
        self.reach_of(self.solid.iter_face().collect())
    }

    /// How far some of its faces go along the body's own axes.
    fn reach_of(&self, faces: Vec<&Face>) -> [DVec3; 2] {
        let edges = faces.iter().flat_map(|face| face.iter_edge());
        let points: Vec<_> = edges.flat_map(points_of).collect();
        let points = points.into_iter().map(|point| self.frame.to_own(point));
        let [mut low, mut high] = bounds_of(points).expect("faces have edges");
        for surface in faces.iter().filter_map(|face| face.surface()) {
            let SurfaceKind::Cylinder { radius } = surface.kind else {
                continue;
            };
            let middle = self.frame.to_own(surface.origin);
            for axis in Axis::ALL {
                // Along the others it goes as far as its edges do.
                if self.frame.direction(axis).dot(surface.axis_z).abs() < 1e-9 {
                    let axis = axis as usize;
                    low[axis] = low[axis].min(middle[axis] - radius);
                    high[axis] = high[axis].max(middle[axis] + radius);
                }
            }
        }
        [low, high]
    }

    fn numbered(&self, number: u32) -> Option<&Face> {
        let mut faces = self.solid.iter_face();
        faces.find(|face| self.names.faces.get(&face.id()) == Some(&number))
    }

    /// The only flat side that looks just the other way than the first one that is open, and how far it
    /// is from that.
    fn opposite(&self, open: &[u32]) -> Outcome<Option<(u32, f64)>> {
        let first = open.first().ok_or(NOT_FLAT)?;
        let first = self.numbered(*first).ok_or(NOT_FLAT)?;
        let (at, look) = on(first);
        let is_opposite = |face: &&Face| is_flat(face) && on(face).1.dot(look) < -1.0 + 1e-12;
        let mut all = self.solid.iter_face().filter(is_opposite);
        let only = all.next().filter(|_| all.next().is_none());
        Ok(only.map(|face| {
            let depth = (at - on(face).0).dot(look);
            (self.names.faces[&face.id()], depth)
        }))
    }

    /// Checks that the sides that are not open are one piece.
    fn check_closed(&self, open: &[u32]) -> Outcome<()> {
        let is_closed = |face: &&Face| !open.contains(&self.names.faces[&face.id()]);
        let mut left: Vec<_> = self.solid.iter_face().filter(is_closed).collect();
        let edges_of = |face: &Face| face.iter_edge().map(Edge::id).collect::<Vec<_>>();
        let mut reached = edges_of(left.pop().ok_or(ALL_OPEN)?);
        while let Some(next) = left
            .iter()
            .position(|face| edges_of(face).iter().any(|edge| reached.contains(edge)))
        {
            reached.extend(edges_of(left.swap_remove(next)));
        }
        if left.is_empty() {
            Ok(())
        } else {
            Err(IN_PIECES.into())
        }
    }

    fn hollowed_out(&self, hollowing: &Hollowing, first: u32) -> Outcome<Self> {
        let &Hollowing {
            ref open,
            walls,
            bottom,
        } = hollowing;
        self.check_closed(open)?;
        let opposite = self.opposite(open)?;
        let opposite = opposite.filter(|(face, _)| !open.contains(face));
        let is_thick_enough = |thickness: f64| thickness >= THINNEST - SLACK;
        if !is_thick_enough(walls) || opposite.is_some() && !is_thick_enough(bottom) {
            return Err(TOO_THIN.into());
        }
        if opposite.is_some_and(|(_, depth)| bottom > depth - ROOM + SLACK) {
            return Err(TOO_THICK.into());
        }
        let bottom = opposite.map(|(face, _)| (face, bottom));
        // Half of the room at the least is left on either side of the middle.
        self.with_walls(open, walls + ROOM / 2.0 - SLACK, bottom, first)?;
        let mut hollow = self.with_walls(open, walls, bottom, first)?;
        let inner = hollow
            .solid
            .iter_face()
            .filter(|face| hollow.is_inner(face));
        let [low, high] = hollow.reach_of(inner.collect());
        let inside = high - low;
        hollow.hollowed = Some(Hollowed {
            plain: Box::new(self.same()),
            hollowing: hollowing.clone(),
            inside,
            first,
        });
        Ok(hollow)
    }

    /// Whether a face is the inner side of a wall.
    fn is_inner(&self, face: &Face) -> bool {
        let number = self.names.faces[&face.id()];
        self.names.walls.iter().any(|wall| wall.inner == number)
    }

    fn with_walls(
        &self,
        open: &[u32],
        walls: f64,
        bottom: Option<(u32, f64)>,
        first: u32,
    ) -> Outcome<Self> {
        let open_faces = open.iter().map(|&number| self.numbered(number));
        let open_faces = open_faces.map(|face| face.filter(|face| is_flat(face)).ok_or(NOT_FLAT));
        let open_faces = open_faces.collect::<Result<Vec<_>, _>>()?;
        // All of it at once can only be equally thick, and the rest of it comes after that.
        let least = bottom.map_or(walls, |(_, bottom)| bottom.min(walls));
        let shell = self.solid.shell(-least, open_faces.iter().copied());
        let shell = self.becomes(shell.map_err(|error| {
            log::debug!(error:%; "Body could not be hollowed out");
            TOO_THICK
        })?);
        let mut shell = self.with_inside(shell, open, least, first)?;
        if let Some((face, bottom)) = bottom
            && (bottom - walls).abs() > SLACK / 10.0
        {
            let wall = shell.names.walls.iter().find(|wall| wall.outer == face);
            let floor = wall.ok_or(TOO_THICK)?.inner;
            let is_moved = |face: &&Face| {
                let number = shell.names.faces[&face.id()];
                number >= first && (number == floor) == (bottom > walls)
            };
            let moved: Vec<_> = shell.solid.iter_face().filter(is_moved).collect();
            // With nothing but the bottom closed, there are no walls.
            if !moved.is_empty() {
                let by = (bottom - walls).abs();
                let thicker = shell.solid.offset(by, moved).map_err(|_| TOO_THICK)?;
                shell = shell.becomes(thicker);
            }
        }
        self.check_hollow(&shell, open, |face| match bottom {
            Some((own, bottom)) if own == face => bottom,
            _ => walls,
        })?;
        Ok(shell)
    }

    /// Takes note of which new face is along which side, and numbers them by that.
    fn with_inside(&self, mut shell: Self, open: &[u32], walls: f64, first: u32) -> Outcome<Self> {
        let is_new = |face: &&Face| shell.names.faces[&face.id()] >= self.names.next_face();
        let new: Vec<_> = shell.solid.iter_face().filter(is_new).collect();
        let closed = self.solid.iter_face().filter_map(|face| {
            let number = self.names.faces[&face.id()];
            (!open.contains(&number)).then_some((number, face))
        });
        let closed: Vec<_> = closed.collect();
        let along = |face: &Face| {
            let (at, look) = on(face);
            let is_along = |(number, outer): &(u32, &Face)| {
                let (near, outwards) = outer.project(at);
                let is_opposed = outwards.dot(look) < -1.0 + 1e-9;
                let is_there = (near.distance(at) - walls).abs() < SLACK;
                let is_alike = is_flat(face) == is_flat(outer);
                (is_opposed && is_there && is_alike).then_some(*number)
            };
            closed.iter().find_map(is_along)
        };
        let partners: Vec<_> = new.iter().map(|face| along(face)).collect();
        let has_partner = |(number, _): &(u32, &Face)| partners.contains(&Some(*number));
        if !closed.iter().all(has_partner) {
            // One of the walls has grown over it.
            return Err(TOO_THICK.into());
        }
        let edges_of = |face: &Face| face.iter_edge().map(Edge::id).collect::<Vec<_>>();
        let keys = new.iter().zip(&partners).map(|(face, partner)| {
            let key = match partner {
                Some(partner) => vec![*partner],
                None => {
                    // Where the walls go round a corner it is between two of them.
                    let own = edges_of(face);
                    let others = new.iter().zip(&partners);
                    let beside = others.filter_map(|(other, partner)| {
                        let other = edges_of(other);
                        partner.filter(|_| other.iter().any(|edge| own.contains(edge)))
                    });
                    let mut beside: Vec<_> = [u32::MAX].into_iter().chain(beside).collect();
                    beside.sort_unstable_by(|a, b| b.cmp(a));
                    beside
                }
            };
            (key, face.id())
        });
        let keys: Vec<_> = keys.collect();
        let partners = new.iter().map(|face| face.id()).zip(partners);
        let partners: Vec<_> = partners.collect();
        shell.names.number_inside(keys, first);
        // What they are made of is kept by number as well.
        let faces = shell.names.faces.values();
        let finish = |face: &u32| {
            let own = self.finishes.get(face).copied();
            Some((*face, own.or_else(|| self.finish())?))
        };
        shell.finishes = faces.filter_map(finish).collect();
        let walls = partners.into_iter().filter_map(|(id, outer)| {
            let inner = shell.names.faces[&id];
            Some(Wall {
                outer: outer?,
                inner,
            })
        });
        let mut walls: Vec<_> = walls.collect();
        walls.sort_by_key(|wall| wall.inner);
        shell.names.walls = walls;
        Ok(shell)
    }

    /// Checks that a hollowed body has all of its walls. The library can go wrong without saying so.
    fn check_hollow(
        &self,
        hollow: &Self,
        open: &[u32],
        thickness: impl Fn(u32) -> f64,
    ) -> Outcome<()> {
        let [low, high] = self.own_reach();
        let inner = hollow
            .solid
            .iter_face()
            .filter(|face| hollow.is_inner(face));
        let edges = inner.flat_map(|face| face.iter_edge());
        let points: Vec<_> = edges.flat_map(points_of).collect();
        let is_within = |point: &DVec3| {
            let own = self.frame.to_own(*point);
            own.cmpge(low - SLACK).all() && own.cmple(high + SLACK).all()
        };
        let mut closed = self.solid.iter_face().filter_map(|face| {
            let number = self.names.faces[&face.id()];
            (!open.contains(&number)).then(|| (face, thickness(number)))
        });
        let has_walls = closed.all(|(face, thickness)| {
            points
                .iter()
                .all(|&point| face.project(point).0.distance(point) >= thickness - SLACK)
        });
        let has_room = hollow.solid.volume() < self.solid.volume() && hollow.solid.volume() > 0.0;
        if !points.is_empty() && has_room && has_walls && points.iter().all(is_within) {
            return Ok(());
        }
        log::debug!(has_room, has_walls; "Hollowed body came out wrong");
        Err(TOO_THICK.into())
    }

    /// Checks that the blended edges of a hollow body leave some of the wall at every corner of the
    /// hollow. The library lets the two run through each other without saying so.
    pub(super) fn check_walls(&self) -> Outcome<()> {
        let Some(blends) = self
            .blended
            .as_ref()
            .filter(|_| !self.names.walls.is_empty())
        else {
            return Ok(());
        };
        let size_of = |face: &Face| {
            let number = self.names.faces[&face.id()];
            let mut all = blends.all.iter();
            let made = all.find(|blended| blended.faces.contains(&number))?;
            Some(made.blending.size)
        };
        let beside = self.faces_beside_edges();
        let is_at_inner = |face: &Face| {
            let mut faces = face.iter_edge().flat_map(|edge| &beside[&edge.id()]);
            faces.any(|face| self.is_inner(face))
        };
        let is_inside =
            |face: &Face| self.is_inner(face) || size_of(face).is_some() && is_at_inner(face);
        let (corners, others): (Vec<_>, Vec<_>) = self
            .solid
            .iter_edge()
            .partition(|edge| beside[&edge.id()].iter().all(|face| is_inside(face)));
        // It is supposed to come out at the open sides.
        let mouth: Vec<_> = others.into_iter().flat_map(points_of).collect();
        let points = corners.into_iter().flat_map(|edge| {
            let points = points_of(edge);
            let between = points
                .array_windows()
                .flat_map(|&[a, b]| [0.25, 0.5, 0.75].map(|part| a.lerp(b, part)));
            between.chain(points.iter().copied()).collect::<Vec<_>>()
        });
        let is_closed_in = |point: &DVec3| mouth.iter().all(|at| at.distance(*point) > SLACK);
        let points: Vec<_> = points.filter(is_closed_in).collect();
        let outside = self.solid.iter_face().filter(|face| !is_inside(face));
        let mut blended = outside.filter_map(|face| Some((face, size_of(face)?)));
        let is_through = blended.any(|(face, size)| {
            points.iter().any(|&point| {
                let (near, outwards) = face.project(point);
                let out = (point - near).dot(outwards);
                // Anything further away is in front of another part of the body.
                let is_straight = point.distance(near) - out.abs() < SLACK;
                is_straight && out > -SKIN && out < size
            })
        });
        if is_through {
            return Err(CUT_THROUGH.into());
        }
        Ok(())
    }

    /// Whether it was hollowed out, but is not known as it was before that any more.
    pub(super) fn has_only_walls(&self) -> bool {
        let sharp = self.blended.as_ref().map(|blends| &*blends.sharp);
        !self.names.walls.is_empty() && sharp.unwrap_or(self).hollowed.is_none()
    }

    /// Gives such a body a new size, by moving what is inside along with the side that moves.
    pub(super) fn resized_with_walls(
        &self,
        own: &OwnBox,
        size: Size,
        length: f64,
    ) -> Outcome<Self> {
        let by = length - size.within(own);
        self.on_sharp(|sharp| match size {
            Size::Along(axis, end)
                if own.mitres.is_none()
                    && own.polygon.is_none()
                    && own.round_ends.is_none()
                    && own.kept_at(axis, end) == 0.0 =>
            {
                let outwards = own.frame.outwards(axis, end);
                let outer = |shape: &Self| shape.with_side_moved(own, axis, end, length);
                let inner = |shape: &Self| shape.with_inner_moved(outwards, by);
                in_turn(sharp, outer, inner, by > 0.0)
            }
            Size::Diameter(axis) => {
                let by = by / 2.0;
                let outer = |shape: &Self| shape.with_round_walls(|wall| wall.outer, by);
                let inner = |shape: &Self| shape.with_round_walls(|wall| wall.inner, -by);
                let moved = in_turn(sharp, outer, inner, by > 0.0)?;
                // It stays on whatever is under it.
                moved.moved_by(rise(own.frame.direction(axis), by))
            }
            _ => Err(WALLS_IN_THE_WAY.into()),
        })
    }

    /// Whether a face is this one, or a part of it that something cut off.
    fn is_part_of(&self, face: &Face, number: u32) -> bool {
        let names = &self.names;
        names.mark(names.faces[&face.id()]) == names.mark(number)
    }

    /// The body with the inner sides of its outermost walls that way moved along with those.
    fn with_inner_moved(&self, outwards: DVec3, by: f64) -> Outcome<Self> {
        let looks_out = |face: &&Face| is_flat(face) && on(face).1.dot(outwards) > 1.0 - 1e-12;
        let how_far = |face: &Face| on(face).0.dot(outwards);
        let out = self.solid.iter_face().filter(looks_out);
        let furthest = out.map(how_far).fold(f64::NEG_INFINITY, f64::max);
        let out = self.solid.iter_face().filter(looks_out);
        let out: Vec<_> = out
            .filter(|face| furthest - how_far(face) < SLACK)
            .collect();
        let walls = self.names.walls.iter();
        let walls = walls.filter(|wall| out.iter().any(|face| self.is_part_of(face, wall.outer)));
        let inner: Vec<_> = walls.map(|wall| wall.inner).collect();
        let faces = self.solid.iter_face();
        let faces = faces.filter(|face| inner.iter().any(|&wall| self.is_part_of(face, wall)));
        let faces: Vec<_> = faces.collect();
        if faces.is_empty() {
            // It is open on that side.
            return Ok(self.same());
        }
        let area: f64 = faces.iter().map(|face| face.area()).sum();
        let moved = self.with_faces_offset(&faces, -by, -area * by);
        Ok(self.becomes(moved.ok_or(IN_THE_WAY)?))
    }

    /// The body with one side of its round wall moved this far out of the material.
    fn with_round_walls(&self, side: impl Fn(&Wall) -> u32, by: f64) -> Outcome<Self> {
        let sides: Vec<_> = self.names.walls.iter().map(side).collect();
        let is_it =
            |face: &&Face| !is_flat(face) && sides.iter().any(|&side| self.is_part_of(face, side));
        let faces: Vec<_> = self.solid.iter_face().filter(is_it).collect();
        let surface = faces.first().and_then(|face| face.surface());
        let Some(SurfaceKind::Cylinder { radius }) = surface.map(|surface| surface.kind) else {
            return Err(WALLS_IN_THE_WAY.into());
        };
        let area: f64 = faces.iter().map(|face| face.area()).sum();
        let inwards =
            faces[0].project(points_of(faces[0].iter_edge().next().ok_or(IN_THE_WAY)?)[0]);
        let middle = self.solid.center();
        let looks_in = inwards.1.dot(inwards.0 - middle) < 0.0;
        let bend = if looks_in { -by } else { by } / (2.0 * radius);
        let moved = self.with_faces_offset(&faces, by, area * by * (1.0 + bend));
        Ok(self.becomes(moved.ok_or(IN_THE_WAY)?))
    }
}

/// Moves the outer side of a wall and then the inner one, or the other way round.
fn in_turn(
    shape: &Shape,
    outer: impl Fn(&Shape) -> Outcome<Shape>,
    inner: impl Fn(&Shape) -> Outcome<Shape>,
    is_outer_first: bool,
) -> Outcome<Shape> {
    // Whichever goes first must not run into the other.
    if is_outer_first {
        inner(&outer(shape)?)
    } else {
        outer(&inner(shape)?)
    }
}

fn is_flat(face: &Face) -> bool {
    let surface = face.surface();
    surface.is_some_and(|surface| surface.kind == SurfaceKind::Plane)
}

/// A point on a face, and which way that looks there.
fn on(face: &Face) -> (DVec3, DVec3) {
    face.project(face.center())
}

/// A few points all along an edge, its ends among them.
fn points_of(edge: &Edge) -> Vec<DVec3> {
    let mut points = edge.approximation_segments(ROUGH);
    let Some(last) = points.pop() else {
        return points;
    };
    let step = points.len().div_ceil(POINTS).max(1);
    points.into_iter().step_by(step).chain([last]).collect()
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::f64::consts::PI;

    use super::super::modeler::Modeler;
    use super::super::protocol::{BodyId, Boolean, KernelCommand, KernelResult};
    use super::super::shape::test_support::*;
    use super::super::steps::Body;
    use super::super::tessellator::borders_of;
    use super::*;
    use crate::viewport::blends::{self, Blend, Blending, sharp_edges};
    use crate::viewport::changes::End;
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::rotation::Rotation;
    use crate::viewport::sizes::Sizes;

    const SIZE: DVec3 = DVec3::new(400.0, 300.0, 150.0);
    const UP: DVec3 = DVec3::Z;

    fn block() -> Shape {
        Shape::cuboid(DVec3::ZERO, SIZE, GREY).expect("a good box")
    }

    fn rod() -> Shape {
        Shape::cylinder(DVec3::ZERO, UP * 100.0, 50.0, GREY).expect("a good cylinder")
    }

    fn prism(outline: &[[f64; 2]]) -> Shape {
        let outline: Vec<_> = outline
            .iter()
            .map(|&[x, y]| DVec3::new(x, y, 0.0))
            .collect();
        Shape::prism(&outline, UP * 150.0, GREY).expect("a good prism")
    }

    fn bracket() -> Shape {
        prism(&[
            [0.0, 0.0],
            [400.0, 0.0],
            [400.0, 100.0],
            [100.0, 100.0],
            [100.0, 300.0],
            [0.0, 300.0],
        ])
    }

    fn open_at(shape: &Shape, ways: &[DVec3], walls: f64, bottom: f64) -> Hollowing {
        Hollowing {
            open: ways.iter().map(|&way| shape.face_towards(way)).collect(),
            walls,
            bottom,
        }
    }

    fn hollow(shape: &Shape, ways: &[DVec3], walls: f64, bottom: f64) -> Shape {
        let hollow = shape.hollow(&open_at(shape, ways, walls, bottom));
        hollow.unwrap_or_else(|why| panic!("{walls} {bottom}: {why}"))
    }

    fn tray() -> Shape {
        hollow(&block(), &[UP], 12.0, 6.0)
    }

    fn assert_volume(shape: &Shape, expected: f64) {
        let volume = shape.solid.volume();
        let is_same = (volume - expected).abs() < expected * 1e-9;
        assert!(is_same, "{volume} instead of {expected}");
        assert!(Body::new(shape.same()).is_ok(), "it can be drawn");
    }

    fn numbers(shape: &Shape) -> Vec<u32> {
        let mut numbers: Vec<_> = shape.names.faces.values().copied().collect();
        numbers.sort_unstable();
        numbers
    }

    /// How much there is of a box of some size that has such walls and such a bottom, open at the top.
    fn left_of([x, y, z]: [f64; 3], walls: f64, bottom: f64) -> f64 {
        x * y * z - (x - 2.0 * walls) * (y - 2.0 * walls) * (z - bottom)
    }

    #[test]
    fn what_is_left_is_just_the_walls_and_the_bottom() {
        let size = SIZE.to_array();
        for (walls, bottom) in [
            (12.0, 12.0),
            (12.0, 6.0),
            (6.0, 30.0),
            (0.5, 0.5),
            (149.5, 149.0),
            (100.0, 1.0),
        ] {
            let tray = hollow(&block(), &[UP], walls, bottom);
            assert_volume(&tray, left_of(size, walls, bottom));
            let inside = tray.inside().expect("hollow");
            let expected = SIZE - DVec3::new(2.0 * walls, 2.0 * walls, bottom);
            assert!(inside.abs_diff_eq(expected, 1e-6), "{inside}");
        }
        let all = 400.0 * 300.0 * 150.0;
        let sleeve = hollow(&block(), &[UP, -UP], 12.0, 50.0);
        assert_volume(&sleeve, all - 376.0 * 276.0 * 150.0);
        // The bottom is still just opposite the first of them.
        let corner = hollow(&block(), &[UP, DVec3::X], 12.0, 6.0);
        assert_volume(&corner, all - 388.0 * 276.0 * 144.0);
        let cup = hollow(&rod(), &[UP], 5.0, 20.0);
        assert_volume(&cup, PI * (250_000.0 - 45.0 * 45.0 * 80.0));
        let inside = cup.inside().expect("hollow");
        assert!(
            inside.abs_diff_eq(DVec3::new(90.0, 90.0, 80.0), 1e-6),
            "{inside}"
        );
        let wedge = prism(&[[0.0, 0.0], [400.0, 0.0], [0.0, 300.0]]);
        // What touches all three sides of that is 100 from each.
        let trough = hollow(&wedge, &[UP], 10.0, 10.0);
        assert_volume(&trough, 60_000.0 * (150.0 - 0.9 * 0.9 * 140.0));
    }

    #[test]
    fn walls_go_round_an_inside_corner_in_an_arc() {
        for bottom in [6.0, 12.0, 30.0] {
            let tray = hollow(&bracket(), &[UP], 12.0, bottom);
            let arc = (1.0 - PI / 4.0) * 144.0;
            let inside = 376.0 * 76.0 + 76.0 * 200.0 + arc;
            assert_volume(&tray, 60_000.0 * 150.0 - inside * (150.0 - bottom));
        }
    }

    #[test]
    fn nothing_too_thick_or_too_thin_comes_out_wrong_without_a_word() {
        // The library makes something of most of these, and even as large as it should be.
        let cases = [
            (block(), vec![150.0, 149.6, 151.0, 200.0, 1e4]),
            (rod(), vec![49.6, 50.0, 55.0, 90.0]),
            (bracket(), vec![49.6, 50.0, 51.0, 60.0]),
        ];
        for (shape, walls) in cases {
            for walls in walls {
                let refused = shape.hollow(&open_at(&shape, &[UP], walls, 5.0));
                assert_eq!(refused.err().as_deref(), Some(TOO_THICK), "{walls}");
            }
        }
        for (walls, bottom) in [
            (0.0, 5.0),
            (0.49, 5.0),
            (5.0, 0.0),
            (-3.0, 5.0),
            (f64::NAN, 5.0),
        ] {
            let refused = block().hollow(&open_at(&block(), &[UP], walls, bottom));
            assert_eq!(refused.err().as_deref(), Some(TOO_THIN), "{walls} {bottom}");
        }
        for bottom in [149.1, 150.0, 200.0] {
            let refused = block().hollow(&open_at(&block(), &[UP], 5.0, bottom));
            assert_eq!(refused.err().as_deref(), Some(TOO_THICK), "{bottom}");
        }
        let side = Hollowing {
            open: vec![
                rod()
                    .names
                    .faces
                    .values()
                    .copied()
                    .find(|&face| !is_flat(rod().numbered(face).expect("there")))
                    .expect("round"),
            ],
            walls: 5.0,
            bottom: 5.0,
        };
        assert!(rod().hollow(&side).is_err());
    }

    #[test]
    fn every_side_is_made_of_what_the_body_is() {
        let oak = Coat {
            material: Material::Oak,
            along: Axis::X,
            called: Axis::X,
        };
        let coated = |shape: &Shape| shape.coated(&shape.own_box(), oak).expect("coated");
        let rounded = |shape: &Shape| {
            let blending = blending(shape, Blend::Round, 5.0, upright);
            shape.blend(&blending).expect("rounded")
        };
        for shape in [
            hollow(&coated(&block()), &[UP], 12.0, 6.0),
            hollow(&rounded(&coated(&block())), &[UP], 12.0, 6.0),
            rounded(&hollow(&coated(&block()), &[UP], 12.0, 6.0)),
            coated(&hollow(&rounded(&block()), &[UP], 12.0, 6.0)),
        ] {
            let faces: BTreeSet<_> = shape.names.faces.values().copied().collect();
            let made: BTreeSet<_> = shape.finishes.keys().copied().collect();
            assert_eq!(made, faces);
            assert!(shape.is_of_a_piece());
        }
    }

    #[test]
    fn what_stays_closed_has_to_be_one_piece() {
        let (x, y) = (DVec3::X, DVec3::Y);
        let limits = |ways: &[DVec3]| {
            let shape = block();
            shape.hollow_limits(&open_at(&shape, ways, 1.0, 1.0).open)
        };
        let refused = |ways: &[DVec3]| limits(ways).err();
        assert_eq!(refused(&[UP, -UP, x, -x]).as_deref(), Some(IN_PIECES));
        assert_eq!(refused(&[UP, -UP, x, -x, y, -y]).as_deref(), Some(ALL_OPEN));
        for ways in [&[UP, x, -x, y, -y][..], &[UP, -UP, x], &[UP, x, y]] {
            let limits = limits(ways).expect("one piece");
            let plate = hollow(&block(), ways, 12.0, 12.0);
            assert!(limits.walls > 12.0 && plate.solid.volume() > 0.0);
        }
    }

    #[test]
    fn the_limits_are_just_what_still_fits() {
        let ramp = prism(&[[0.0, 0.0], [400.0, 0.0], [0.0, 300.0]]);
        let slope = DVec3::new(3.0, 4.0, 0.0).normalize();
        type Case = (Shape, Vec<DVec3>, f64, Option<f64>);
        let cases: [Case; 7] = [
            (block(), vec![UP], 149.5, Some(149.0)),
            (block(), vec![DVec3::X], 74.5, Some(399.0)),
            (block(), vec![UP, -UP], 149.5, Some(149.0)),
            (rod(), vec![UP], 49.5, Some(99.0)),
            (bracket(), vec![UP], 49.5, Some(149.0)),
            (ramp.same(), vec![UP], 99.5, Some(149.0)),
            (ramp, vec![slope], 74.5, None),
        ];
        for (index, (shape, ways, walls, bottom)) in cases.into_iter().enumerate() {
            let open = open_at(&shape, &ways, 1.0, 1.0).open;
            let limits = shape.hollow_limits(&open).expect("it can be done");
            assert!(
                (limits.walls - walls).abs() < 2.0 * FINE,
                "{index}: {limits:?}"
            );
            let most = limits.opposite.map(|opposite| opposite.most);
            assert!(most.is_none() == bottom.is_none(), "{index}: {limits:?}");
            if let (Some(most), Some(bottom)) = (most, bottom) {
                assert!((most - bottom).abs() < 1e-9, "{index}: {limits:?}");
            }
            hollow(&shape, &ways, limits.walls, 0.5);
        }
        let sheet = Shape::cuboid(DVec3::ZERO, DVec3::new(50.0, 50.0, 1.2), GREY).expect("a box");
        let limits = sheet.hollow_limits(&[sheet.face_towards(UP)]);
        assert_eq!(limits.err().as_deref(), Some(TOO_SMALL));
    }

    fn resized(shape: &Shape, size: Size, length: f64) -> Shape {
        let body = Body::new(shape.same()).expect("can be drawn");
        let own = OwnBox::of(&body.mesh, &body.contact);
        let resized = shape.resize(&own, size, length);
        resized.unwrap_or_else(|why| panic!("{size:?} {length}: {why}"))
    }

    #[test]
    fn walls_stay_as_thick_whatever_size_the_body_gets() {
        let tray = tray();
        for (axis, end) in Axis::ALL
            .into_iter()
            .flat_map(|axis| End::ALL.map(|end| (axis, end)))
        {
            for length in [60.0, 777.0] {
                let mut size = SIZE;
                size[axis as usize] = length;
                let after = resized(&tray, Size::Along(axis, end), length);
                assert_volume(&after, left_of(size.to_array(), 12.0, 6.0));
                assert_eq!(numbers(&after), numbers(&tray), "{axis:?} {end:?}");
                assert_eq!(after.names.walls, tray.names.walls);
            }
        }
        let cup = hollow(&rod(), &[UP], 5.0, 5.0);
        let wider = resized(&cup, Size::Diameter(Axis::Z), 200.0);
        assert_volume(&wider, PI * (10_000.0 * 100.0 - 95.0 * 95.0 * 95.0));
        let body = Body::new(tray.same()).expect("can be drawn");
        let own = OwnBox::of(&body.mesh, &body.contact);
        let refused = tray.resize(&own, Size::Along(Axis::X, End::Max), 24.5);
        assert_eq!(refused.err().as_deref(), Some(TOO_THICK));
        let scaled = tray.scaled([DVec3::ZERO, SIZE], DVec3::ZERO, 2.0);
        assert_volume(
            &scaled.expect("scaled"),
            8.0 * left_of(SIZE.to_array(), 12.0, 6.0),
        );
        let refused = tray.scaled([DVec3::ZERO, SIZE], DVec3::ZERO, 0.05);
        assert_eq!(refused.err().as_deref(), Some(TOO_THIN));
    }

    #[test]
    fn it_can_go_anywhere_and_still_change_size() {
        let turn = Rotation {
            axis: Axis::X,
            degrees: 30.0,
            pivot: None,
            held: None,
            lifted: None,
        };
        let tray = tray();
        let turned = tray.rotated(turn, DVec3::ZERO).expect("turned");
        let away = DVec3::new(10.0, -700.0, 3.0);
        let all = [
            turned.same(),
            tray.moved_by(away).expect("moved"),
            tray.duplicate(away).expect("another"),
            turned.mirrored(Axis::X, 3.0).expect("an image"),
        ];
        for shape in all {
            let longer = resized(&shape, Size::Along(Axis::X, End::Max), 500.0);
            assert_volume(&longer, left_of([500.0, 300.0, 150.0], 12.0, 6.0));
            assert_eq!(shape.hollowable(), Hollowable::Hollow);
            assert!(shape.hollow(&open_at(&tray, &[UP], 1.0, 1.0)).is_err());
        }
    }

    #[test]
    fn its_sizes_are_those_of_the_solid_body() {
        let wedge = prism(&[[0.0, 0.0], [400.0, 0.0], [0.0, 300.0]]);
        for shape in [block(), rod(), wedge, bracket()] {
            let sizes = |shape: &Shape| {
                let body = Body::new(shape.same()).expect("can be drawn");
                let sizes = Sizes::of(&body.mesh, &body.contact);
                format!("{:?} {:?} {:?}", sizes.listed(), sizes.sides, sizes.wedge)
            };
            assert_eq!(sizes(&hollow(&shape, &[UP], 5.0, 5.0)), sizes(&shape));
        }
    }

    fn upright(at: DVec3) -> bool {
        at.z == 75.0 && at.x.min(400.0 - at.x).abs() < 1e-9 && at.y.min(300.0 - at.y).abs() < 1e-9
    }

    fn blending(shape: &Shape, blend: Blend, size: f64, on: impl Fn(DVec3) -> bool) -> Blending {
        let borders = borders_of(shape);
        let edges = sharp_edges(&borders).filter(|edge| on(edge.middle().at));
        let edges = edges.filter_map(|edge| blends::ref_to(&borders, edge.number));
        Blending {
            edges: edges.collect(),
            blend,
            size,
        }
    }

    fn rounded(shape: &Shape, size: f64) -> Outcome<Shape> {
        shape.blend(&blending(shape, Blend::Round, size, upright))
    }

    #[test]
    fn edges_can_be_rounded_before_or_after_as_far_as_the_walls_go() {
        let (open, lost) = (open_at(&block(), &[UP], 12.0, 6.0), |size: f64| {
            (4.0 - PI) * size * size * 150.0
        });
        for size in [5.0, 12.0, 30.0] {
            let first = rounded(&block(), size).expect("there is room");
            let first = first.hollow(&open).expect("the walls are thick enough");
            let last = rounded(&tray(), size).expect("the walls are thick enough");
            for shape in [&first, &last] {
                assert_volume(shape, left_of(SIZE.to_array(), 12.0, 6.0) - lost(size));
                let longer = resized(shape, Size::Along(Axis::X, End::Max), 500.0);
                assert_volume(
                    &longer,
                    left_of([500.0, 300.0, 150.0], 12.0, 6.0) - lost(size),
                );
                assert_eq!(numbers(&longer), numbers(shape));
            }
        }
        // The corner of the hollow is 17 from that of the body, which a rounding of 50 takes 20.7 off.
        let refused = rounded(&tray(), 50.0);
        assert_eq!(refused.err().as_deref(), Some(CUT_THROUGH));
        let refused = rounded(&block(), 50.0)
            .expect("there is room")
            .hollow(&open);
        assert_eq!(refused.err().as_deref(), Some(CUT_THROUGH));
        // Down there the corner of the body is further off, but more is taken off it as well.
        let low = |at: DVec3| upright(at) || at.z == 0.0;
        let tray = hollow(&block(), &[UP], 12.0, 12.0);
        let all_round = |size| tray.blend(&blending(&tray, Blend::Round, size, low));
        assert!(all_round(25.0).is_ok());
        assert_eq!(all_round(35.0).err().as_deref(), Some(CUT_THROUGH));
        // Filling in the corners inside takes nothing off the walls, and there is room for more then.
        let inner = |at: DVec3| at.z == 81.0;
        let filled = tray.blend(&blending(&tray, Blend::Round, 38.0, inner));
        let filled = filled.expect("there is room");
        let fill = (4.0 - PI) * 38.0 * 38.0 * 138.0;
        let left = left_of(SIZE.to_array(), 12.0, 12.0) + fill;
        assert_volume(&filled, left);
        assert_volume(&rounded(&filled, 50.0).expect("room"), left - lost(50.0));
    }

    fn with_hole(shape: &Shape, size: f64) -> Shape {
        let drill = Shape::cylinder(DVec3::new(-5.0, 100.0, 70.0), DVec3::X * 50.0, size, GREY);
        let drilled = shape.combine(&[&drill.expect("a drill")], Boolean::Subtract);
        drilled.expect("drilled")
    }

    #[test]
    fn walls_stay_as_thick_even_with_a_hole_in_them() {
        let drilled = with_hole(&tray(), 10.0);
        let hole = PI * 100.0 * 12.0;
        assert_eq!(drilled.hollowable(), Hollowable::Worked);
        for (axis, end) in Axis::ALL
            .into_iter()
            .flat_map(|axis| End::ALL.map(|end| (axis, end)))
        {
            for more in [-40.0, 400.0] {
                let mut size = SIZE;
                let length = size[axis as usize] + more;
                size[axis as usize] = length;
                let after = resized(&drilled, Size::Along(axis, end), length);
                assert_volume(&after, left_of(size.to_array(), 12.0, 6.0) - hole);
            }
        }
        // Even one that leaves several parts of a wall. It goes on through what is added to that.
        let slot = Shape::cuboid(
            DVec3::new(-5.0, 100.0, -5.0),
            DVec3::new(50.0, 20.0, 200.0),
            GREY,
        );
        let slotted = tray().combine(&[&slot.expect("a box")], Boolean::Subtract);
        let slotted = slotted.expect("still one");
        let before = slotted.solid.volume();
        let longer = resized(&slotted, Size::Along(Axis::X, End::Min), 500.0);
        let more = 100.0 * (280.0 * 6.0 + 2.0 * 12.0 * 144.0);
        assert!(
            (longer.solid.volume() - before - more).abs() < 1.0,
            "{}",
            longer.solid.volume() - before
        );
    }

    #[test]
    fn a_cup_with_a_hole_in_it_gets_wider_with_its_wall_as_thick() {
        let drill = Shape::cylinder(DVec3::new(0.0, 0.0, -1.0), UP * 10.0, 10.0, GREY);
        let cup = hollow(&rod(), &[UP], 5.0, 5.0);
        let drilled = cup.combine(&[&drill.expect("a drill")], Boolean::Subtract);
        let wider = resized(&drilled.expect("drilled"), Size::Diameter(Axis::Z), 200.0);
        let expected = PI * (1_000_000.0 - 95.0 * 95.0 * 95.0 - 500.0);
        assert_volume(&wider, expected);
    }

    #[test]
    fn it_is_one_edit_that_can_be_tried_undone_and_switched_off() {
        const BODY: BodyId = BodyId(1);
        let mut modeler = Modeler::default();
        let block = KernelCommand::CreateBox {
            body: BODY,
            min: DVec3::ZERO,
            size: SIZE,
            color: GREY,
        };
        modeler.execute(block);
        let hollowing = open_at(&self::block(), &[UP], 12.0, 6.0);
        let open = hollowing.open.clone();
        let hollow = KernelCommand::HollowBody {
            body: BODY,
            hollowing,
        };
        let tried = modeler.execute(KernelCommand::Try(hollow.clone().into()));
        let KernelResult::Tried(Ok(tried)) = tried else {
            panic!("{tried:?}");
        };
        let inside = tried.mesh.inside.expect("hollow");
        assert!(inside.abs_diff_eq(DVec3::new(376.0, 276.0, 144.0), 1e-6));
        let check = |modeler: &mut Modeler| {
            let open = open.clone();
            match modeler.execute(KernelCommand::CheckHollow { body: BODY, open }) {
                KernelResult::HollowChecked { limits, .. } => limits,
                other => panic!("{other:?}"),
            }
        };
        assert!(check(&mut modeler).is_ok(), "trying it changes nothing");
        let made = modeler.execute(hollow);
        let KernelResult::MeshUpdate { mesh, .. } = made else {
            panic!("{made:?}");
        };
        assert_eq!(mesh.hollowable, Hollowable::Hollow);
        assert!(check(&mut modeler).is_err());
        modeler.execute(KernelCommand::Undo);
        assert!(check(&mut modeler).is_ok());
    }
}
