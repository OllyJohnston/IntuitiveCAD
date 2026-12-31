//! Moving a hole or giving it another size, from asking for that until it is kept or put back.

pub mod row;

use std::iter;

use glam::{DVec2, DVec3};

use self::row::Drilling;
use crate::kernel::protocol::{
    Base, BodyId, Hole, HoleChange, HoleEdit, HoleSpot, KernelCommand, KernelResult, PartId,
    Reshape, Unchangeable,
};
use crate::shape_maker::SIZE_LIMITS;
use crate::sketching::Sketching;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::Axis;
use crate::viewport::changes::{End, Size};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::frame::{Frame, OwnBox};
use crate::viewport::measure::Measure;
use crate::viewport::mesh::{Mesh, bounds_of};
use crate::viewport::picking::{Part, Ray};
use crate::viewport::polygon::{Polygon, within};
use crate::viewport::side::Side;
use crate::viewport::sizes::Sizes;
use crate::viewport::slot::Slot;
use crate::viewport::traced::{Traced, ends_of};

/// Lengths closer together than this many millimetres are the same. Meshes are in single precision.
const CLOSE: f64 = 1e-3;
/// Into about how many straight lines to draw the round ends of a slot.
const ROUND: usize = 72;
/// Less than anybody would type, but more than what is lost by working things out.
const NOTHING: f64 = 1e-7;
/// The cosine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1.0 - 1e-9;

/// Which hole there is where the menu was opened, as far as the kernel has said.
#[derive(Debug, Default)]
pub struct Finder {
    spot: Option<HoleSpot>,
    found: Option<Result<Option<Box<Hole>>, Unchangeable>>,
}

impl Finder {
    /// Has a hole looked for, if there is anywhere to look.
    pub fn look(&mut self, spot: Option<HoleSpot>) -> Option<KernelCommand> {
        *self = Self { spot, found: None };
        spot.map(KernelCommand::FindHole)
    }

    pub fn hear(&mut self, result: &KernelResult) {
        match result {
            KernelResult::HoleFound(spot, found) if self.spot == Some(*spot) => {
                self.found = Some(found.clone());
            }
            KernelResult::KernelError {
                command: "FindHole",
                ..
            } => self.found = Some(Ok(None)),
            _ => {}
        }
    }

    /// Whether the kernel still has to answer.
    pub fn is_unsure(&self) -> bool {
        self.spot.is_some() && self.found.is_none()
    }

    /// The hole, or why there is none to change.
    pub fn found(&self) -> Result<Option<&Hole>, &Unchangeable> {
        match &self.found {
            Some(Ok(hole)) => Ok(hole.as_deref()),
            Some(Err(reason)) => Err(reason),
            None => Ok(None),
        }
    }
}

/// Asks for a change to the cut that a hole came of.
pub fn asked_of(hole: &Hole, edit: HoleEdit) -> KernelCommand {
    let (cut, cutter) = (hole.cut, hole.cutter);
    let change = HoleChange::new(cut, cutter, edit);
    KernelCommand::ChangePart {
        whole: hole.body,
        part: PartId {
            merge: cut,
            body: cutter,
        },
        edit: Box::new(KernelCommand::ChangeHole(change)),
    }
}

/// The side that something stands on, or none for a hole.
fn side_below(shape: &Hole) -> Option<Side> {
    side_of(shape, shape.base.as_ref()?)
}

/// The side that a shape stands on or a hole opens at, by the ways that it goes itself if it is not
/// round.
pub fn side_of(shape: &Hole, base: &Base) -> Option<Side> {
    let own = OwnBox::of(&shape.mesh, &shape.contact);
    let is_round = shape.round_about(&own).is_some();
    let ways = [Axis::X, Axis::Y].map(|axis| own.frame.direction(axis));
    let ways = (!is_round).then_some(ways);
    Side::along(&base.mesh, &base.contact, base.side, ways)
}

/// How a hole ends, one way across it.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// With a side at either end.
    Between,
    /// Open at this end, and as deep as the other one.
    Into(End),
    /// Open at both.
    Through,
}

/// One of the numbers that say where a hole is or how big, along a way that is named after an axis.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Number {
    /// From the nearest edge to the middle of a round hole, or else to its near side.
    Distance(Axis),
    Diameter,
    /// From a flat side of a polygon straight across to what is opposite.
    Across,
    /// How long each side of a polygon is.
    Side,
    Size(Axis),
    Depth(Axis),
    /// How much room there is on each side of what stayed in the hole.
    Clearance,
}

/// Where the hole was taken hold of, as the sides of what it is in lie.
#[derive(Clone, Copy, Debug)]
struct Held {
    /// The way that it does not go, and how far along that it was taken hold of.
    across: (usize, f64),
    from: DVec3,
    /// What to go back to.
    before: [DVec3; 2],
}

/// The edges of holes, by where they are to a viewer.
#[derive(Clone, Debug, Default)]
pub struct Outline {
    /// Round where they open.
    pub opening: Vec<[DVec3; 2]>,
    /// All that is further in, down to the far end.
    pub inside: Vec<[DVec3; 2]>,
    /// Round where something that stands out begins.
    pub foot: Vec<[DVec3; 2]>,
    /// The box with the corners to take hold of, if what is being drawn has none itself.
    pub around: Vec<[DVec3; 2]>,
}

impl Outline {
    /// The same at each of these, which are how far that is from here.
    pub fn at_each(&self, places: impl Iterator<Item = DVec3> + Clone) -> Self {
        let at_each = |lines: &[[DVec3; 2]]| {
            let places = places.clone();
            let lines =
                places.flat_map(|away| lines.iter().map(move |ends| ends.map(|end| end + away)));
            lines.collect()
        };
        Self {
            opening: at_each(&self.opening),
            inside: at_each(&self.inside),
            foot: at_each(&self.foot),
            around: at_each(&self.around),
        }
    }
}

/// A hole, as it is going to be. All ways are as numbers from 0 to 2, and places are as seen in
/// `frame`.
#[derive(Clone, Debug)]
pub struct Digging {
    hole: Box<Hole>,
    /// The sides of what the hole is in, or if it lies at an angle to those, those of the hole.
    frame: Frame,
    /// How far that reaches, unless the hole lies at an angle to it.
    host: Option<[DVec3; 2]>,
    /// The sides of what it is in, and how far those reach, however the hole lies.
    around: (Frame, [DVec3; 2]),
    ways: [Way; 3],
    /// The nearest edges.
    nearest: [End; 3],
    /// Which way it is round about, if it is.
    about: Option<usize>,
    /// The axis of the cutter itself that goes each way, and whether that is the other way round.
    own: [(Axis, bool); 3],
    /// Whether the sides of the cutter at either end of each way can be moved.
    can_move: [[bool; 2]; 3],
    /// What the cutter reached before, and does now.
    was: [DVec3; 2],
    now: [DVec3; 2],
    clearance: f64,
    /// What it is like, if it was drawn as a polygon. What it reaches is then a square about its middle,
    /// as wide as that is across.
    polygon: Option<Polygon>,
    /// What it is like along the ways that it does not go, about its middle, if it was drawn corner by
    /// corner.
    traced: Option<Traced>,
    /// Whether it stands out, rather than being a hole.
    is_raised: bool,
    /// The edges of the cutter, with 0 to 1 for as far as it reaches.
    edges: Vec<[DVec3; 2]>,
    held: Option<Held>,
}

impl Digging {
    /// Starts on a hole in a body.
    pub fn start(hole: Hole, mesh: &Mesh, contact: &FloorContact) -> Self {
        let sizes = Sizes::of(&hole.mesh, &hole.contact);
        let cutter = sizes.own;
        let round = hole.round_about(&cutter);
        let below = side_below(&hole);
        let is_raised = below.is_some();
        let (host_frame, reach) = below.as_ref().map_or_else(
            || box_around(&hole.around, mesh, contact),
            |side| (Frame::along(side.ways()), room_below(side)),
        );
        let aligned = lined_up(host_frame, cutter.frame, round);
        let (frame, host) = match aligned {
            Some(_) => (host_frame, Some(reach)),
            None => (cutter.frame, None),
        };
        let own = aligned.unwrap_or(Axis::ALL.map(|axis| (axis, false)));
        let polygon = hole.polygon();
        let about = round.or(polygon.map(|_| Axis::Z));
        let about = about.and_then(|axis| own.iter().position(|(own, _)| *own == axis));
        let middle = frame.to_own(cutter.middle());
        let reached = cutter.reach[1] - cutter.reach[0];
        let half = DVec3::from_array(own.map(|(axis, _)| reached[axis as usize] / 2.0));
        let now = [middle - half, middle + half];
        let can_move = own.map(|(axis, is_reversed)| {
            End::ALL.map(|end| {
                let size = Size::Along(axis, turned_if(end, is_reversed));
                // A slot is made anew for any other size, even if it is a circle by now.
                hole.is_slot() || sizes.sides.iter().any(|side| side.size == size)
            })
        });
        let clearance = hole.clearance.unwrap_or_default();
        let room = [now[0] - clearance, now[1] + clearance];
        let into = own.iter().position(|(own, _)| *own == Axis::Z);
        let is_drawn = hole.is_slot() || hole.is_traced() || polygon.is_some();
        let ways = [0, 1, 2].map(|way| {
            if is_raised {
                // Out of the side, and wherever it goes on that.
                return if way == 2 {
                    Way::Into(End::Max)
                } else {
                    Way::Between
                };
            }
            if hole.is_traced() && host.is_some() && Some(way) != into {
                // Where it goes over an edge, it is still measured from there.
                return Way::Between;
            }
            let is_open = End::ALL.map(|end| match host {
                Some(host) => outside(room, end, way) + CLOSE >= outside(host, end, way),
                // It goes in one way and comes out that way only.
                None if is_drawn && own[way].0 != Axis::Z => false,
                None => !has_wall(mesh, frame, room, (way, end)),
            });
            match is_open {
                [true, true] => Way::Through,
                [true, false] => Way::Into(End::Min),
                [false, true] => Way::Into(End::Max),
                [false, false] => Way::Between,
            }
        });
        let now = match polygon {
            Some(polygon) => {
                let middle = cutter.middle_of(polygon).extend(0.0);
                let middle = frame.to_own(cutter.frame.to_world(middle));
                let half = polygon.across / 2.0;
                let mut now = now;
                for way in (0..3).filter(|way| own[*way].0 != Axis::Z) {
                    (now[0][way], now[1][way]) = (middle[way] - half, middle[way] + half);
                }
                now
            }
            None => now,
        };
        let nearest = [0, 1, 2].map(|way| {
            // A polygon goes by its middle, however much further it reaches one way.
            let room = polygon.map_or(room, |_| now);
            let gap = |end| {
                host.map_or(0.0, |host| {
                    outside(host, end, way) - outside(room, end, way)
                })
            };
            if gap(End::Min) <= gap(End::Max) + CLOSE {
                End::Min
            } else {
                End::Max
            }
        });
        let size = now[1] - now[0];
        let share = |point| (frame.to_own(point) - now[0]) / size;
        let edges = hole.mesh.pieces_of(Part::Whole);
        let edges: Vec<_> = edges.map(|ends| ends.map(share)).collect();
        let traced = into.filter(|_| hole.is_traced()).and_then(|into| {
            let end = edges.iter();
            let end = end.filter(|ends| ends.iter().all(|share: &DVec3| share[into] < 0.5));
            let at = |share: DVec3| {
                let off = (share - 0.5) * size;
                DVec2::from(ways_across(into).map(|way| off[way]))
            };
            Traced::round(end.map(|ends| ends.map(at)))
        });
        Self {
            hole: Box::new(hole),
            frame,
            host,
            around: (host_frame, reach),
            ways,
            nearest,
            about,
            own,
            can_move,
            was: now,
            now,
            clearance,
            polygon,
            traced,
            is_raised,
            edges,
            held: None,
        }
    }

    /// Whether it stands out, rather than being a hole.
    pub fn is_raised(&self) -> bool {
        self.is_raised
    }

    pub fn body(&self) -> BodyId {
        self.hole.body
    }

    pub fn hole(&self) -> &Hole {
        &self.hole
    }

    /// Whether whatever made the hole is still in it.
    pub fn is_filled_by(&self, body: Option<BodyId>) -> bool {
        self.hole.clearance.is_some() && body == Some(self.hole.cutter)
    }

    /// Whether what made the hole gets another size, along with the hole.
    pub fn is_resized(&self) -> bool {
        self.reshape()
            .is_some_and(|reshape| !reshape.sizes.is_empty() || reshape.polygon.is_some())
    }

    pub fn is_round(&self) -> bool {
        self.about.is_some()
    }

    /// The polygon that it is, if it is one.
    pub fn polygon(&self) -> Option<Polygon> {
        let across = self.length(Number::Across);
        self.polygon.map(|polygon| Polygon { across, ..polygon })
    }

    /// Has a polygon lie another way or have more or fewer sides.
    pub fn set_polygon(&mut self, polygon: Polygon) {
        self.polygon = Some(polygon);
        self.set(Number::Across, polygon.across);
    }

    /// Which way what was drawn goes in or out.
    fn way_in(&self) -> Option<usize> {
        self.own.iter().position(|(own, _)| *own == Axis::Z)
    }

    /// The slot that it is, if it is one.
    pub fn slot(&self) -> Option<Slot> {
        self.slot_across().map(|(_, slot)| slot)
    }

    /// The same, after the two ways that it lies across.
    fn slot_across(&self) -> Option<([usize; 2], Slot)> {
        let across = ways_across(self.way_in().filter(|_| self.hole.is_slot())?);
        let size = self.now[1] - self.now[0];
        Some((across, Slot::of(across.map(|way| size[way]).into())))
    }

    /// Whether it goes in at one side and out at the opposite one.
    pub fn is_through(&self) -> bool {
        let open = self.ways.iter().filter(|way| **way != Way::Between);
        matches!(open.collect::<Vec<_>>()[..], [Way::Through])
    }

    /// Whether it lies at an angle to the sides of what it is in, so that there are no edges to
    /// measure from.
    pub fn is_slanted(&self) -> bool {
        self.host.is_none()
    }

    /// What there is to say of it, in the order to say it.
    pub fn numbers(&self) -> Vec<Number> {
        let called = self.frame.called();
        let named = |number: fn(Axis) -> Number, is_wanted: &dyn Fn(usize) -> bool| {
            let mut ways: Vec<_> = (0..3).filter(|way| is_wanted(*way)).collect();
            ways.sort_by_key(|way| called[*way] as usize);
            let numbers = ways.into_iter().map(|way| number(called[way]));
            numbers.collect::<Vec<_>>()
        };
        let is_between = |way: usize| self.ways[way] == Way::Between;
        let is_across = |way: usize| self.about.is_some_and(|about| about != way);
        let mut numbers = named(Number::Distance, &|way| {
            self.host.is_some() && is_between(way)
        });
        if self.polygon.is_some() {
            numbers.extend([Number::Across, Number::Side]);
        } else if self.about.is_some() {
            numbers.push(Number::Diameter);
        }
        numbers.extend(named(Number::Size, &|way| {
            let far = self.nearest[way].opposite();
            // The sides of an outline are what they were drawn as.
            self.traced.is_none()
                && is_between(way)
                && !is_across(way)
                && self.can_move[way][far as usize]
        }));
        numbers.extend(named(Number::Depth, &|way| match self.ways[way] {
            Way::Into(open) => {
                let can_move = self.can_move[way][open.opposite() as usize];
                self.host.is_some() && !is_across(way) && can_move
            }
            _ => false,
        }));
        numbers.extend(self.hole.clearance.map(|_| Number::Clearance));
        numbers
    }

    fn way(&self, called: Axis) -> usize {
        let names = self.frame.called();
        let mut ways = names.iter();
        ways.position(|name| *name == called)
            .expect("each name is used once")
    }

    /// As far as the hole reaches, with the room round whatever stayed in it.
    fn room(&self) -> [DVec3; 2] {
        [self.now[0] - self.clearance, self.now[1] + self.clearance]
    }

    /// As far as it goes each way, which for a polygon is not what that is measured by.
    fn extent(&self) -> [DVec3; 2] {
        let [mut min, mut max] = self.room();
        if let Some((across, corners)) = self.polygon_across() {
            let middle = min.midpoint(max);
            for (index, way) in across.into_iter().enumerate() {
                let places = corners.iter().map(|at| middle[way] + at[index]);
                min[way] = places.clone().fold(f64::INFINITY, f64::min);
                max[way] = places.fold(f64::NEG_INFINITY, f64::max);
            }
        }
        [min, max]
    }

    /// In millimetres.
    pub fn length(&self, number: Number) -> f64 {
        let room = self.room();
        match number {
            Number::Distance(axis) => {
                let way = self.way(axis);
                let Some(host) = self.host else {
                    return 0.0;
                };
                (self.target(way) - host[self.nearest[way] as usize][way]).abs()
                    * self.side_of_edge(way)
            }
            Number::Side => self.polygon().map_or(0.0, Polygon::side),
            Number::Diameter | Number::Across => {
                let across = self.about.map_or(0, |about| (about + 1) % 3);
                (room[1] - room[0])[across]
            }
            Number::Size(axis) => (room[1] - room[0])[self.way(axis)],
            Number::Depth(axis) => {
                let way = self.way(axis);
                match (self.ways[way], self.host) {
                    (Way::Into(open), Some(host)) => {
                        outside(host, open, way) + outside(room, open.opposite(), way)
                    }
                    _ => 0.0,
                }
            }
            Number::Clearance => self.clearance,
        }
    }

    /// What the distance from an edge is measured to.
    fn target(&self, way: usize) -> f64 {
        let room = self.room();
        if self.about.is_some_and(|about| about != way) {
            self.now[0].midpoint(self.now[1])[way]
        } else {
            room[self.nearest[way] as usize][way]
        }
    }

    /// Less than nothing for a hole that starts outside of the edge.
    fn side_of_edge(&self, way: usize) -> f64 {
        let edge = self
            .host
            .map_or(0.0, |host| host[self.nearest[way] as usize][way]);
        let inwards = match self.nearest[way] {
            End::Min => 1.0,
            End::Max => -1.0,
        };
        if (self.target(way) - edge) * inwards < 0.0 {
            -1.0
        } else {
            1.0
        }
    }

    /// The least and the most that a number can be.
    pub fn limits(&self, number: Number) -> (f64, f64) {
        let host = |axis| {
            let way = self.way(axis);
            self.host
                .map_or(SIZE_LIMITS.1, |host| (host[1] - host[0])[way])
        };
        let least = 2.0 * self.clearance + SIZE_LIMITS.0;
        match number {
            Number::Distance(axis) => (0.0, host(axis)),
            Number::Across | Number::Side => self.polygon.map_or(SIZE_LIMITS, |polygon| {
                let limits = polygon.limits(SIZE_LIMITS);
                if number == Number::Side {
                    limits.side
                } else {
                    limits.across
                }
            }),
            Number::Diameter | Number::Size(_) => (least, SIZE_LIMITS.1),
            Number::Depth(axis) => (SIZE_LIMITS.0, host(axis)),
            Number::Clearance => (0.0, SIZE_LIMITS.1),
        }
    }

    /// Gives a number another value, and leaves the distances from the edges alone unless it is one.
    pub fn set(&mut self, number: Number, length: f64) {
        let by = length - self.length(number);
        match number {
            Number::Distance(axis) => {
                let way = self.way(axis);
                let by = match self.nearest[way] {
                    End::Min => by,
                    End::Max => -by,
                };
                self.now.iter_mut().for_each(|end| end[way] += by);
            }
            Number::Side => {
                if let Some(polygon) = self.polygon {
                    self.set(Number::Across, polygon.with_side(length).across);
                }
            }
            Number::Diameter | Number::Across => {
                for way in (0..3).filter(|way| Some(*way) != self.about) {
                    self.now[0][way] -= by / 2.0;
                    self.now[1][way] += by / 2.0;
                }
            }
            Number::Size(axis) => {
                let way = self.way(axis);
                push(&mut self.now, self.nearest[way].opposite(), way, by);
            }
            Number::Depth(axis) => {
                let way = self.way(axis);
                if let Way::Into(open) = self.ways[way] {
                    push(&mut self.now, open.opposite(), way, by);
                }
            }
            Number::Clearance => self.clearance = length,
        }
    }

    /// What this does to whatever made the hole, unless that is nothing.
    fn reshape(&self) -> Option<Reshape> {
        let (mut sizes, mut polygon) = (Vec::new(), None);
        let mut by = DVec3::ZERO;
        let before = self.was[1] - self.was[0];
        let after = self.now[1] - self.now[0];
        for way in 0..3 {
            let is_across = self.about.is_some_and(|about| about != way);
            let is_new = (after - before)[way].abs() > NOTHING;
            let (axis, is_reversed) = self.own[way];
            by[way] = if is_across {
                (self.now[0] + self.now[1] - self.was[0] - self.was[1])[way] / 2.0
            } else {
                // The side that stays where it is when the other one moves.
                let stays = match self.ways[way] {
                    Way::Into(open) => open,
                    _ => self.nearest[way],
                };
                if is_new {
                    let moves = turned_if(stays.opposite(), is_reversed);
                    sizes.push((Size::Along(axis, moves), after[way]));
                }
                (self.now[stays as usize] - self.was[stays as usize])[way]
            };
        }
        if let Some(about) = self.about {
            let across = (about + 1) % 3;
            let is_wider = (after - before)[across].abs() > NOTHING;
            if self.polygon.is_none() && is_wider {
                sizes.push((Size::Diameter(self.own[about].0), after[across]));
            }
            polygon = self.polygon.map(|polygon| match is_wider {
                true => Polygon {
                    across: after[across],
                    ..polygon
                },
                false => polygon,
            });
        }
        let polygon = polygon.filter(|_| polygon != self.hole.polygon());
        let by = if by.abs().max_element() > NOTHING {
            by
        } else {
            DVec3::ZERO
        };
        let is_same_room = |room: &f64| (room - self.clearance).abs() <= NOTHING;
        let is_new_room = !self.hole.clearance.as_ref().is_none_or(is_same_room);
        let clearance = is_new_room.then_some(self.clearance);
        let is_same = sizes.is_empty() && clearance.is_none() && polygon.is_none();
        if by == DVec3::ZERO && is_same {
            return None;
        }
        let [x, y, z] = self.frame.directions();
        let by = x * by.x + y * by.y + z * by.z;
        Some(Reshape {
            // It was cut before it was turned.
            by: self.hole.turn.transpose() * by,
            sizes,
            clearance,
            polygon,
            traced: None,
        })
    }

    /// What to ask of the kernel to have it like this, unless it already is.
    pub fn command(&self) -> Option<KernelCommand> {
        let reshape = self.reshape()?;
        Some(asked_of(&self.hole, HoleEdit::Reshape(reshape)))
    }

    /// The side of what it is in that it opens at towards a viewer, by the way and the end.
    fn opening(&self, eye: DVec3) -> Option<(usize, End)> {
        let (around, _) = self.around;
        let room = self.room();
        let middle = around.to_own(self.frame.to_world(room[0].midpoint(room[1])));
        let sight = around.to_own(eye) - middle;
        if self.is_slanted() {
            // Whichever it goes into the least slantwise.
            let along = self.frame.direction(Axis::ALL[self.open_way()?]);
            let steepness = |way: &usize| along.dot(around.direction(Axis::ALL[*way])).abs();
            let mut ways = [0, 1, 2];
            ways.sort_by(|a, b| steepness(b).total_cmp(&steepness(a)));
            let end = if sight[ways[0]] < 0.0 {
                End::Min
            } else {
                End::Max
            };
            return Some((ways[0], end));
        }
        let open = (0..3).flat_map(|way| {
            End::ALL.into_iter().filter_map(move |end| {
                let is_open = match self.ways[way] {
                    Way::Between => false,
                    Way::Into(open) => open == end,
                    Way::Through => true,
                };
                is_open.then_some((way, end))
            })
        });
        let towards = |&(way, end): &(usize, End)| match end {
            End::Min => -sight[way],
            End::Max => sight[way],
        };
        // Down a slot that goes right across, the side that it is cut into says more than its ends.
        let is_side = |&(way, _): &(usize, End)| matches!(self.ways[way], Way::Into(_));
        let has_side = open.clone().any(|at| is_side(&at));
        let open = open.filter(|at| !has_side || is_side(at));
        open.max_by(|a, b| towards(a).total_cmp(&towards(b)))
    }

    /// The way that something round goes, or else the first that it is open.
    fn open_way(&self) -> Option<usize> {
        let mut open = self.ways.iter();
        self.about
            .or_else(|| open.position(|way| *way != Way::Between))
    }

    /// Where the ray meets whatever is square to one of the ways, and this far along that.
    fn met(&self, ray: Ray, (way, level): (usize, f64)) -> Option<DVec3> {
        let (around, _) = self.around;
        let from = around.to_own(ray.origin);
        let to = around.to_own(ray.origin + ray.direction) - from;
        let share = (level - from[way]) / to[way];
        (share.is_finite() && share > 0.0).then(|| from + to * share)
    }

    /// Where the ray goes into the hole, if it does.
    fn under(&self, ray: Ray) -> Option<((usize, f64), DVec3)> {
        let opening = self.opening(ray.origin)?;
        let across = (opening.0, self.around.1[opening.1 as usize][opening.0]);
        let at = self.met(ray, across)?;
        let inside = self.frame.to_own(self.around.0.to_world(at));
        let open = if self.is_slanted() {
            self.open_way()?
        } else {
            opening.0
        };
        let room = self.extent();
        let is_in = (0..3).filter(|way| *way != open).all(|way| {
            let [min, max] = match (self.ways[way], self.host) {
                (Way::Between, _) | (_, None) => room,
                (_, Some(host)) => host,
            };
            (min[way]..=max[way]).contains(&inside[way])
        });
        let is_in = is_in
            && self.about.is_none_or(|about| {
                let off = inside - self.now[0].midpoint(self.now[1]);
                if let Some(polygon) = self.polygon() {
                    return about != open || polygon.upright().off(self.across_own(off)) <= 0.0;
                }
                let radius = self.length(Number::Diameter) / 2.0;
                about != open || off.reject_from_normalized(DVec3::AXES[about]).length() <= radius
            })
            && self.traced_across().is_none_or(|(across, traced)| {
                let off = inside - self.now[0].midpoint(self.now[1]);
                across.contains(&open) || traced.has(across.map(|way| off[way]).into())
            });
        is_in.then_some((across, at))
    }

    /// A direction as what cuts has it, along its own X and Y.
    fn across_own(&self, off: DVec3) -> DVec2 {
        let along = |axis| {
            let ways = self.own.iter().zip(off.to_array());
            let own = ways.filter(|((own, _), _)| *own == axis);
            own.map(|((_, is_reversed), off)| if *is_reversed { -off } else { off })
                .sum()
        };
        DVec2::new(along(Axis::X), along(Axis::Y))
    }

    /// How far along the ray it can be taken hold of, if it can be there.
    pub fn grip_under(&self, ray: Ray) -> Option<f64> {
        if self.is_raised {
            return self.meets(ray);
        }
        let (_, at) = self.under(ray)?;
        Some((self.around.0.to_world(at) - ray.origin).dot(ray.direction))
    }

    /// How far along the ray the box around it begins, if that is met.
    fn meets(&self, ray: Ray) -> Option<f64> {
        let from = self.frame.to_own(ray.origin);
        let along = self.frame.to_own(ray.at(1.0)) - from;
        let [one, other] = self.extent().map(|end| (end - from) / along);
        let enters = one.min(other).max_element();
        let leaves = one.max(other).min_element();
        (enters <= leaves && enters > 0.0).then_some(enters)
    }

    /// Takes hold of it where the ray meets the side that it opens at, or else at a point `on` what
    /// stayed in it.
    pub fn grab(&mut self, ray: Ray, on: Option<DVec3>) {
        let met = self.under(ray).or_else(|| {
            // That sticks out of the side, which may only be seen edge-on.
            let (around, _) = self.around;
            let at = around.to_own(on?);
            let slant = |way: &usize| ray.direction.dot(around.direction(Axis::ALL[*way])).abs();
            let can_move = |way: usize| self.is_slanted() || self.ways[way] == Way::Between;
            // Square to the only way that it can move, it would stay where it is.
            let ways = (0..3).filter(|way| (0..3).any(|other| other != *way && can_move(other)));
            let way = ways.max_by(|a, b| slant(a).total_cmp(&slant(b)))?;
            Some(((way, at[way]), at))
        });
        self.held = met.map(|(across, from)| Held {
            across,
            from,
            before: self.now,
        });
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// Follows the pointer across the side that it opens at. The distances from the edges come out as
    /// whole steps.
    pub fn drag(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        let Some(held) = self.held else {
            return;
        };
        let Some(at) = self.met(ray, held.across) else {
            return;
        };
        let by = at - held.from;
        self.now = held.before;
        let Some([min, max]) = self.host else {
            // Across the side that it is seen on, for the hole there to stay under the pointer.
            let by = DVec3::from_array(by.to_array().map(|by| snap.round(by, unit)));
            let by = self.around.0.to_world(by) - self.around.0.to_world(DVec3::ZERO);
            let by = Axis::ALL.map(|axis| by.dot(self.frame.direction(axis)));
            self.now
                .iter_mut()
                .for_each(|end| *end += DVec3::from_array(by));
            return;
        };
        let called = self.frame.called();
        for way in (0..3).filter(|way| *way != held.across.0) {
            if self.ways[way] != Way::Between {
                continue;
            }
            let distance = Number::Distance(called[way]);
            let before = self.length(distance);
            let by = match self.nearest[way] {
                End::Min => by[way],
                End::Max => -by[way],
            };
            // Any further and there would be nothing left of it to take hold of.
            let half = self.target(way) - self.now[0].midpoint(self.now[1])[way];
            let half = half.abs();
            let to = snap.round(before + by, unit);
            self.set(distance, to.clamp(-half, (max - min)[way] - half));
        }
    }

    /// Lets go of it, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(held) = self.held.take().filter(|_| put_back) {
            self.now = held.before;
        }
    }

    /// The edges of the hole as it is going to be and of all that change with it, but no further than
    /// the object goes.
    pub fn outline(&self, eye: DVec3) -> Outline {
        let row = self.hole.row.iter().copied();
        self.shape_outline(eye)
            .at_each(iter::once(DVec3::ZERO).chain(row))
    }

    /// The edges of only the one that was chosen.
    fn shape_outline(&self, eye: DVec3) -> Outline {
        let near = self.near_end(eye);
        let is_near = |share: &DVec3| {
            near.is_none_or(|(way, end)| match end {
                End::Min => share[way] < 0.5,
                End::Max => share[way] > 0.5,
            })
        };
        if self.is_raised {
            let is_foot = |ends: &[DVec3; 2]| ends.iter().all(|share| share.z < 0.5);
            let edges = self.shape_edges();
            let (foot, inside): (Vec<_>, Vec<_>) = edges.partition(|(ends, _)| is_foot(ends));
            let [foot, inside] =
                [foot, inside].map(|edges| edges.into_iter().map(|(_, ends)| ends).collect());
            return Outline {
                foot,
                inside,
                ..Outline::default()
            };
        }
        let edges = self.shape_edges();
        let (opening, inside): (Vec<_>, Vec<_>) =
            edges.partition(|(shares, _)| shares.iter().all(is_near));
        let [opening, inside] =
            [opening, inside].map(|edges| edges.into_iter().map(|(_, ends)| ends).collect());
        Outline {
            opening,
            inside,
            ..Outline::default()
        }
    }

    /// The edges as shares of how far it reaches, and by where they are.
    fn shape_edges(&self) -> impl Iterator<Item = ([DVec3; 2], [DVec3; 2])> {
        let [min, max] = self.room();
        let host = self.host.filter(|_| !self.is_raised);
        let place = move |share: DVec3| {
            let at = min + share * (max - min);
            let at = host.map_or(at, |[low, high]| at.max(low).min(high));
            self.frame.to_world(at)
        };
        let made_anew = self.slot_edges().or_else(|| self.polygon_edges());
        let made_anew = made_anew.or_else(|| self.traced_edges());
        let edges = made_anew.unwrap_or_else(|| self.edges.clone());
        edges.into_iter().map(move |ends| (ends, ends.map(place)))
    }

    /// Those of a slot, which stays round at its ends whatever its size.
    fn slot_edges(&self) -> Option<Vec<[DVec3; 2]>> {
        let (across, slot) = self.slot_across()?;
        Some(self.edges_of(across, &closed(&slot.ring(ROUND)), &slot.corners()))
    }

    /// Those of a polygon, which can have more sides by now. Its sides end where the object does.
    fn polygon_edges(&self) -> Option<Vec<[DVec3; 2]>> {
        let (across, corners) = self.polygon_across()?;
        let corners = match self.host_across(across) {
            Some(room) => within(room, corners),
            None => corners,
        };
        Some(self.edges_of(across, &closed(&corners), &corners))
    }

    /// Those of an outline, whose sides end where the object does as well.
    fn traced_edges(&self) -> Option<Vec<[DVec3; 2]>> {
        let (across, traced) = self.traced_across()?;
        let lines = match self.host_across(across) {
            Some(room) => traced.round_within(room),
            None => traced.sides().collect(),
        };
        Some(self.edges_of(across, &lines, &ends_of(&lines)))
    }

    /// The ways that an outline lies across, and what it is like there.
    fn traced_across(&self) -> Option<([usize; 2], &Traced)> {
        Some((ways_across(self.way_in()?), self.traced.as_ref()?))
    }

    /// How far what a hole is in reaches from the middle of that, these ways.
    fn host_across(&self, across: [usize; 2]) -> Option<[DVec2; 2]> {
        let host = self.host.filter(|_| !self.is_raised)?;
        let middle = self.now[0].midpoint(self.now[1]);
        Some(host.map(|end| DVec2::from(across.map(|way| (end - middle)[way]))))
    }

    /// The ways that a polygon lies across, and where its corners are from its middle.
    fn polygon_across(&self) -> Option<([usize; 2], Vec<DVec2>)> {
        let polygon = self.polygon()?.upright();
        let way = |axis| self.own.iter().position(|(own, _)| *own == axis);
        let across = [way(Axis::X)?, way(Axis::Y)?];
        let turned = across.map(|way| if self.own[way].1 { -1.0 } else { 1.0 });
        let corners = polygon.corners().map(|at| at * DVec2::from(turned));
        Some((across, corners.collect()))
    }

    /// Those round both of its ends and between them, given the ways that it lies across, and the lines
    /// and the places about its middle where they are.
    fn edges_of(
        &self,
        across: [usize; 2],
        round: &[[DVec2; 2]],
        corners: &[DVec2],
    ) -> Vec<[DVec3; 2]> {
        let size = DVec2::from(across.map(|way| (self.now[1] - self.now[0])[way]));
        let place = |at: DVec2, end: f64| {
            let mut share = DVec3::splat(end);
            for (way, along) in across.into_iter().zip((at / size + 0.5).to_array()) {
                share[way] = along;
            }
            share
        };
        let rims = [0.0, 1.0].into_iter().flat_map(|end| {
            let lines = round.iter();
            lines.map(move |ends| ends.map(|at| place(at, end)))
        });
        let down = corners.iter();
        let down = down.map(|at| [0.0, 1.0].map(|end| place(*at, end)));
        rims.chain(down).collect()
    }

    /// Which end of the hole itself is the one that a viewer looks into, by the way that it goes.
    fn near_end(&self, eye: DVec3) -> Option<(usize, End)> {
        if !self.is_slanted() {
            return self.opening(eye);
        }
        let way = self.open_way()?;
        let is_beyond = self.frame.to_own(eye)[way] > self.now[0].midpoint(self.now[1])[way];
        Some((way, if is_beyond { End::Max } else { End::Min }))
    }

    /// The distances from the edges, on the side that it opens at towards a viewer.
    pub fn measures(&self, eye: DVec3) -> Vec<Measure> {
        let Some((host, opening)) = self.host.zip(self.opening(eye)) else {
            return Vec::new();
        };
        let seen_from = self.frame.to_own(eye);
        let called = self.frame.called();
        let mut on = self.now[0].midpoint(self.now[1]);
        for way in 0..3 {
            on[way] = match self.ways[way] {
                _ if way == opening.0 => host[opening.1 as usize][way],
                Way::Between => on[way],
                // At the end where the shape of a slot shows.
                _ if seen_from[way] < on[way] => host[0][way],
                _ => host[1][way],
            };
        }
        let between = (0..3).filter(|way| self.ways[*way] == Way::Between);
        let measures = between.map(|way| {
            let place = |along: f64| {
                let mut at = on;
                at[way] = along;
                self.frame.to_world(at)
            };
            Measure {
                along: called[way],
                ends: [host[self.nearest[way] as usize][way], self.target(way)].map(place),
                length: self.length(Number::Distance(called[way])),
                out: None,
                name: None,
            }
        });
        measures.collect()
    }
}

/// The two ways other than this, in the order in which turning from one to the next goes round it.
fn ways_across(into: usize) -> [usize; 2] {
    [(into + 1) % 3, (into + 2) % 3]
}

/// Lines from each of these places to the next, and back to the first.
fn closed(ring: &[DVec2]) -> Vec<[DVec2; 2]> {
    let next = ring.iter().cycle().skip(1);
    ring.iter()
        .zip(next)
        .map(|(from, to)| [*from, *to])
        .collect()
}

/// What is being done to a hole.
pub enum HoleWork {
    Changing(Box<Digging>),
    Repeating(Box<Drilling>),
    /// One that is not there yet, as a shape on a side.
    Drawing(Box<Sketching>),
}

/// Where the pointer takes hold of a hole.
#[derive(Clone, Copy, Debug, Default)]
pub struct Grasp {
    /// The point on what is there that it is on, which may be what stayed in the hole.
    pub on: Option<DVec3>,
    pub is_on_arrow: bool,
}

impl HoleWork {
    pub fn body(&self) -> BodyId {
        match self {
            Self::Changing(digging) => digging.body(),
            Self::Repeating(drilling) => drilling.digging().body(),
            Self::Drawing(drawn) => drawn.body(),
        }
    }

    /// Whether whatever made the hole is still in it, and goes wherever that does.
    pub fn is_filled_by(&self, body: Option<BodyId>) -> bool {
        matches!(self, Self::Changing(digging) if digging.is_filled_by(body))
    }

    /// Whether it is a shape that stands out, rather than a hole.
    pub fn is_pulled_out(&self) -> bool {
        match self {
            Self::Changing(_) => false,
            Self::Repeating(drilling) => drilling.digging().is_raised(),
            Self::Drawing(drawn) => drawn.is_out(),
        }
    }

    /// What to ask of the kernel to have it like this, unless it already is.
    pub fn command(&self) -> Option<KernelCommand> {
        match self {
            Self::Changing(digging) => digging.command(),
            Self::Repeating(drilling) => Some(drilling.command()),
            Self::Drawing(drawn) => drawn.command(),
        }
    }

    /// The edges of what there is to be, as they are to a viewer.
    pub fn outline(&self, eye: DVec3) -> Outline {
        match self {
            Self::Changing(digging) => digging.outline(eye),
            Self::Repeating(drilling) => drilling.outline(eye),
            Self::Drawing(drawn) => drawn.outline(eye),
        }
    }

    /// The distances to show to a viewer. Any that would be in the way of others are this far beside
    /// them.
    pub fn measures(&self, eye: DVec3, beside: f64) -> Vec<Measure> {
        match self {
            Self::Changing(digging) => digging.measures(eye),
            Self::Repeating(drilling) => drilling.measures(eye, beside),
            Self::Drawing(drawn) => drawn.measures(),
        }
    }

    /// How far along the ray it can be taken hold of, if it can be there.
    pub fn grip_under(&self, ray: Ray) -> Option<f64> {
        match self {
            Self::Changing(digging) => digging.grip_under(ray),
            Self::Repeating(drilling) => drilling.grip_under(ray),
            Self::Drawing(drawn) => drawn.grip_under(ray),
        }
    }

    /// Where to have an arrow to drag it by, and which way that points.
    pub fn tip(&self, eye: DVec3) -> Option<(DVec3, DVec3, Axis)> {
        match self {
            Self::Changing(_) => None,
            Self::Repeating(drilling) => {
                let (tip, towards) = drilling.tip(eye)?;
                Some((tip, towards, drilling.along()))
            }
            Self::Drawing(drawn) => drawn.tip(),
        }
    }

    /// Takes hold of it, or starts a new shape there.
    pub fn grab(&mut self, ray: Ray, grasp: Grasp, snap: Snap, unit: LengthUnit) {
        match self {
            Self::Changing(digging) => digging.grab(ray, grasp.on),
            Self::Repeating(drilling) => drilling.grab(ray),
            Self::Drawing(drawn) => drawn.grab(ray, grasp.is_on_arrow, snap, unit),
        }
    }

    pub fn is_held(&self) -> bool {
        match self {
            Self::Changing(digging) => digging.is_held(),
            Self::Repeating(drilling) => drilling.row().is_held(),
            Self::Drawing(drawn) => drawn.is_held(),
        }
    }

    pub fn drag(&mut self, ray: Ray, snap: Snap, unit: LengthUnit) {
        match self {
            Self::Changing(digging) => digging.drag(ray, snap, unit),
            Self::Repeating(drilling) => drilling.drag(ray, snap, unit),
            Self::Drawing(drawn) => drawn.drag(ray, snap, unit),
        }
    }

    /// Lets go of it, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        match self {
            Self::Changing(digging) => digging.let_go(put_back),
            Self::Repeating(drilling) => drilling.row_mut().let_go(put_back),
            Self::Drawing(drawn) => drawn.let_go(put_back),
        }
    }
}

fn turned_if(end: End, is_reversed: bool) -> End {
    if is_reversed { end.opposite() } else { end }
}

/// How far something reaches towards one end, more being further out.
fn outside(reach: [DVec3; 2], end: End, way: usize) -> f64 {
    match end {
        End::Min => -reach[0][way],
        End::Max => reach[1][way],
    }
}

/// Moves one end this far out.
fn push(reach: &mut [DVec3; 2], end: End, way: usize, by: f64) {
    match end {
        End::Min => reach[0][way] -= by,
        End::Max => reach[1][way] += by,
    }
}

/// The box around a board, or if there is none, around the body, along with which ways its sides go.
fn box_around(board: &[Mesh], mesh: &Mesh, contact: &FloorContact) -> (Frame, [DVec3; 2]) {
    let boxes: Vec<_> = board
        .iter()
        .filter_map(|mesh| Some(OwnBox::of(mesh, &FloorContact::of(mesh)?)))
        .collect();
    match &*boxes {
        [] => {
            let own = OwnBox::of(mesh, contact);
            (own.frame, own.reach)
        }
        [own] => (own.frame, own.reach),
        [first, ..] => {
            let corners = boxes.iter().flat_map(|own| {
                own.reach
                    .map(|corner| first.frame.to_own(own.frame.to_world(corner)))
            });
            (first.frame, bounds_of(corners).unwrap_or(first.reach))
        }
    }
}

/// What there is just behind a side, by its ways.
fn room_below(side: &Side) -> [DVec3; 2] {
    let level = side.place(side.middle(), 0.0).dot(side.out());
    let [min, max] = side.reach;
    [min.extend(level - 1.0), max.extend(level)]
}

/// Which axis of a cutter goes each way of what it cut, and whether it is the other way round, if they
/// lie square to each other. Turning a round one about itself does not show.
fn lined_up(host: Frame, cutter: Frame, round: Option<Axis>) -> Option<[(Axis, bool); 3]> {
    let along = |own: Axis, way: Axis| cutter.direction(own).dot(host.direction(way));
    if let Some(about) = round {
        let way = Axis::ALL
            .into_iter()
            .find(|way| along(about, *way).abs() > SAME_WAY)?;
        let mut others = Axis::ALL.into_iter().filter(|axis| *axis != about);
        return Some(Axis::ALL.map(|own| {
            if own == way {
                (about, along(about, way) < 0.0)
            } else {
                (others.next().expect("two others"), false)
            }
        }));
    }
    let own = Axis::ALL.map(|way| {
        let mut own = Axis::ALL.into_iter();
        let own = own.find(|own| along(*own, way).abs() > SAME_WAY)?;
        Some((own, along(own, way) < 0.0))
    });
    let [Some(x), Some(y), Some(z)] = own else {
        return None;
    };
    Some([x, y, z])
}

/// Whether a body goes on past one end of a hole, by any corner of the hole that is there.
fn has_wall(mesh: &Mesh, frame: Frame, room: [DVec3; 2], (way, end): (usize, End)) -> bool {
    let points = mesh.vertices.iter();
    let mut points = points.map(|vertex| frame.to_own(vertex.position.as_dvec3()));
    points.any(|point| {
        let is_beside = (0..3).filter(|other| *other != way).all(|other| {
            let reach = room[0][other] - CLOSE..=room[1][other] + CLOSE;
            reach.contains(&point[other])
        });
        is_beside && (point[way] - room[end as usize][way]).abs() < CLOSE
    })
}

#[cfg(test)]
mod tests {
    use glam::{DMat3, Vec3};

    use super::*;
    use crate::kernel::protocol::StepId;
    use crate::repeating::Fit;
    use crate::snap::Step;
    use crate::viewport::drawing::Figure;

    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const BOARD: DVec3 = DVec3::new(120.0, 80.0, 18.0);
    /// From above and a little to one side.
    const EYE: DVec3 = DVec3::new(70.0, -30.0, 400.0);

    fn cuboid(min: DVec3, size: DVec3) -> (Mesh, FloorContact) {
        let mut mesh = Mesh::default();
        mesh.push_box(min.as_vec3(), (min + size).as_vec3(), Vec3::ONE);
        known(mesh.outlined())
    }

    fn known(mesh: Mesh) -> (Mesh, FloorContact) {
        let contact = FloorContact::of(&mesh).expect("a body");
        (mesh, contact)
    }

    fn hole((mesh, contact): (Mesh, FloorContact), clearance: Option<f64>) -> Hole {
        Hole {
            body: BodyId(1),
            cut: StepId(3),
            cutter: BodyId(2),
            sites: Vec::new(),
            others: Vec::new(),
            row: Vec::new(),
            place: DVec3::ZERO,
            clearance,
            turn: DMat3::IDENTITY,
            mesh,
            contact,
            around: Vec::new(),
            board: None,
            beside: Vec::new(),
            base: None,
            opens: None,
            is_piece: false,
            figure: None,
        }
    }

    fn in_board(hole: Hole) -> Digging {
        let (mesh, contact) = cuboid(DVec3::ZERO, BOARD);
        Digging::start(hole, &mesh, &contact)
    }

    /// 20 across, and 30 from two edges.
    fn drilled(from: f64) -> Digging {
        let ends = [from, 40.0].map(|up| DVec3::new(90.0, 25.0, up));
        in_board(hole(known(Mesh::rod(ends, 10.0, Vec3::ONE)), None))
    }

    fn reshape(digging: &Digging) -> Reshape {
        digging.reshape().expect("changed")
    }

    fn said(digging: &Digging) -> Vec<(Number, f64)> {
        let numbers = digging.numbers().into_iter();
        let rounded = |number| (digging.length(number) * 1e4).round() / 1e4;
        numbers.map(|number| (number, rounded(number))).collect()
    }

    fn ray_at(x: f64, y: f64) -> Ray {
        Ray {
            origin: EYE,
            direction: (DVec3::new(x, y, 18.0) - EYE).normalize(),
        }
    }

    const SNAP: Snap = Snap {
        is_on: true,
        step: Step::Own(5.0),
    };

    #[test]
    fn a_drilled_hole_is_measured_from_the_nearest_edges_to_its_middle() {
        let mut through = drilled(-5.0);
        let distances = [
            (Number::Distance(Axis::X), 30.0),
            (Number::Distance(Axis::Y), 25.0),
        ];
        let wide = (Number::Diameter, 20.0);
        assert_eq!(said(&through), [distances[0], distances[1], wide]);
        assert!(through.is_through() && through.command().is_none());
        // Making it wider leaves its middle where it is.
        through.set(Number::Diameter, 26.0);
        through.set(Number::Distance(Axis::X), 50.0);
        let Reshape { by, sizes, .. } = reshape(&through);
        assert!(by.abs_diff_eq(DVec3::X * -20.0, 1e-5), "{by}");
        assert_eq!(sizes, [(Size::Diameter(Axis::Z), 26.0)]);

        let mut blind = drilled(6.0);
        let deep = (Number::Depth(Axis::Z), 12.0);
        assert_eq!(said(&blind), [distances[0], distances[1], wide, deep]);
        assert!(!blind.is_through());
        blind.set(deep.0, 15.0);
        let Reshape { by, sizes, .. } = reshape(&blind);
        assert_eq!(by, DVec3::ZERO);
        let [(Size::Along(Axis::Z, End::Min), length)] = *sizes else {
            panic!("{sizes:?}");
        };
        assert!((length - 37.0).abs() < 1e-5, "{length}");
    }

    #[test]
    fn a_slot_is_measured_to_its_near_side_with_the_room_in_it() {
        // Right across the board, 12 wide with the room, and 6.5 deep.
        let min = DVec3::new(50.0, -5.0, 12.0);
        let size = DVec3::new(11.0, 90.0, 60.0);
        let mut slot = in_board(hole(cuboid(min, size), Some(0.5)));
        let (near, wide) = (Number::Distance(Axis::X), Number::Size(Axis::X));
        let deep = Number::Depth(Axis::Z);
        let room = (Number::Clearance, 0.5);
        assert_eq!(said(&slot), [(near, 49.5), (wide, 12.0), (deep, 6.5), room]);
        slot.set(wide, 15.0);
        assert_eq!(slot.length(near), 49.5);
        assert!(slot.is_resized());
        slot.set(near, 20.0);
        let Reshape { by, sizes, .. } = reshape(&slot);
        assert!(by.abs_diff_eq(DVec3::X * -29.5, 1e-9), "{by}");
        assert_eq!(sizes, [(Size::Along(Axis::X, End::Max), 14.0)]);
        slot.set(Number::Clearance, 1.0);
        assert_eq!(reshape(&slot).clearance, Some(1.0));
        assert_eq!(slot.length(wide), 16.0);
        // Where one ends on the side of the slot, seen from there.
        let [measure] = slot.measures(EYE)[..] else {
            panic!("one distance");
        };
        assert_eq!(measure.ends[0], DVec3::new(0.0, 0.0, 18.0));
        assert!((measure.ends[1].x - measure.length).abs() < 1e-9);
    }

    #[test]
    fn it_is_dragged_in_whole_steps_from_the_edges() {
        let mut digging = drilled(-5.0);
        assert!(digging.grip_under(ray_at(70.0, 25.0)).is_none());
        assert!(digging.grip_under(ray_at(95.0, 25.0)).is_some());
        digging.grab(ray_at(95.0, 25.0), None);
        digging.drag(ray_at(73.0, 37.0), SNAP, UNIT);
        let to = |digging: &Digging| {
            [Axis::X, Axis::Y].map(|axis| digging.length(Number::Distance(axis)).round())
        };
        assert_eq!(to(&digging), [50.0, 35.0]);
        // No further than the edge.
        digging.drag(ray_at(900.0, 37.0), SNAP, UNIT);
        assert_eq!(to(&digging), [0.0, 35.0]);
        digging.let_go(true);
        assert_eq!(to(&digging), [30.0, 25.0]);
        assert!(digging.command().is_none());
    }

    #[test]
    fn a_hole_in_a_turned_object_is_measured_along_that() {
        let turn = DMat3::from_rotation_z(0.5);
        let (mut mesh, _) = cuboid(DVec3::ZERO, BOARD);
        mesh.put_in(OwnBox::upright([DVec3::ZERO, BOARD]));
        let (mesh, contact) = known(mesh.turned(turn, DVec3::ZERO));
        let ends = [-5.0, 40.0].map(|up| DVec3::new(90.0, 25.0, up));
        let rod = Mesh::rod(ends, 10.0, Vec3::ONE).turned(turn, DVec3::ZERO);
        let mut own = hole(known(rod), None);
        own.turn = turn;
        let mut digging = Digging::start(own, &mesh, &contact);
        assert_eq!(digging.numbers().len(), 3);
        let x = digging.numbers()[0];
        assert!((digging.length(x) - 30.0).abs() < 1e-4);
        digging.set(x, 70.0);
        // As it was before that was turned.
        let by = reshape(&digging).by;
        assert!(by.abs_diff_eq(DVec3::X * -40.0, 1e-4), "{by}");
    }

    #[test]
    fn a_slanted_hole_has_no_edges_but_can_still_be_moved_and_made_wider() {
        let middle = DVec3::new(60.0, 40.0, 9.0);
        let ends = [-40.0, 40.0].map(|up| middle + DVec3::Z * up);
        let leaning = DMat3::from_rotation_y(0.7);
        let rod = Mesh::rod(ends, 5.0, Vec3::ONE).turned(leaning, middle);
        // As the kernel does, which knows better than the triangles how far it reaches.
        let settled = rod.settled(rod.exact_bounds().expect("a body"), 0.0);
        let mut slanted = in_board(hole(known(settled), None));
        assert!(slanted.is_slanted());
        assert!(slanted.measures(EYE).is_empty());
        assert_eq!(slanted.numbers(), [Number::Diameter]);
        let Outline {
            opening, inside, ..
        } = slanted.outline(EYE);
        assert!(heights(&opening)[0] > 18.0 && heights(&inside)[1] < 0.0);
        slanted.set(Number::Diameter, 12.0);
        assert!((reshape(&slanted).sizes[0].1 - 12.0).abs() < 1e-9);
        // Across the board, it goes as far as the pointer does.
        slanted.grab(ray_at(67.0, 40.0), None);
        slanted.drag(ray_at(77.0, 40.0), SNAP, UNIT);
        let by = reshape(&slanted).by;
        assert!(by.abs_diff_eq(DVec3::X * 10.0, 1e-6), "{by}");
    }

    #[test]
    fn a_slot_is_dragged_by_what_stayed_in_it_from_wherever_that_is_seen() {
        let min = DVec3::new(50.0, -5.0, 12.0);
        let size = DVec3::new(11.0, 90.0, 60.0);
        // Most of all on the side that faces the way the slot goes, up to seeing it from above.
        for from in [DVec3::new(-3.0, -1.0, 1.0), DVec3::new(-1.0, -1.0, 3.0)] {
            let mut slot = in_board(hole(cuboid(min, size), Some(0.5)));
            let on = DVec3::new(50.0, 40.0, 50.0);
            let eye = on + from * 100.0;
            let towards = |at: DVec3| Ray {
                origin: eye,
                direction: (at - eye).normalize(),
            };
            slot.grab(towards(on), Some(on));
            slot.drag(towards(on - DVec3::X * 10.0), SNAP, UNIT);
            assert_eq!(slot.length(Number::Distance(Axis::X)), 40.0, "{from}");
            assert!(!slot.is_resized());
        }
    }

    /// How many edges there are round the openings, and further in.
    fn count(outline: &Outline) -> [usize; 2] {
        [&outline.opening, &outline.inside].map(Vec::len)
    }

    /// The lowest and highest that any of the edges are.
    fn heights(lines: &[[DVec3; 2]]) -> [f64; 2] {
        let [min, max] = bounds_of(lines.iter().flatten().copied()).expect("some");
        [min.z, max.z].map(|up| (up * 1e3).round() / 1e3)
    }

    #[test]
    fn the_opening_is_told_from_the_far_end_on_whichever_side_the_viewer_is() {
        let below = DVec3::new(70.0, -30.0, -400.0);
        // Only what goes right through can be looked into from below.
        for (hole, eye, opening, far) in [
            (drilled(-5.0), EYE, 18.0, 0.0),
            (drilled(-5.0), below, 0.0, 18.0),
            (drilled(6.0), EYE, 18.0, 6.0),
            (drilled(6.0), below, 18.0, 6.0),
        ] {
            let outline = hole.outline(eye);
            assert_eq!(heights(&outline.opening), [opening; 2]);
            assert_eq!(heights(&outline.inside), [far; 2]);
        }
        // The edges that go down into a slot are not round its opening.
        let min = DVec3::new(50.0, 20.0, 12.0);
        let slot = in_board(hole(cuboid(min, DVec3::new(11.0, 20.0, 60.0)), None));
        let outline = slot.outline(EYE);
        assert_eq!(count(&outline), [4, 8]);
        assert_eq!(heights(&outline.opening), [18.0; 2]);
        assert_eq!(heights(&outline.inside), [12.0, 18.0]);
    }

    #[test]
    fn a_slot_is_shown_round_at_its_ends_at_every_size_and_only_where_there_is_wood() {
        let min = DVec3::new(20.0, 20.0, 10.0);
        let mut slot = hole(cuboid(min, DVec3::new(50.0, 20.0, 40.0)), None);
        slot.figure = Some(Figure::Slot([0.0; 2]));
        let mut slot = in_board(slot);
        for [x, y] in [[50.0, 20.0], [20.0, 20.0], [20.0, 45.0]] {
            slot.set(Number::Size(Axis::X), x);
            slot.set(Number::Size(Axis::Y), y);
            let shape = slot.slot().expect("still one");
            assert_eq!(shape, Slot::of(DVec2::new(x, y)));
            assert!(!slot.numbers().contains(&Number::Diameter));
            let Outline {
                opening, inside, ..
            } = slot.outline(EYE);
            assert_eq!(inside.len(), opening.len() + 4, "with four lines down");
            assert_eq!(heights(&opening), [18.0, 18.0]);
            let middle = DVec2::new(20.0 + x / 2.0, 20.0 + y / 2.0);
            let ends = opening.iter().chain(&inside).flatten();
            for end in ends {
                let off = shape.off(end.truncate() - middle);
                assert!(off.abs() < 1e-4, "{x} × {y}: {end}");
            }
        }
        // Half of it over the edge.
        slot.set(Number::Size(Axis::Y), 20.0);
        slot.set(Number::Distance(Axis::X), -10.0);
        let opening = slot.outline(EYE).opening;
        let ends = opening.iter().flatten();
        let [left, right] = ends.fold([f64::MAX, f64::MIN], |[left, right], end| {
            [left.min(end.x), right.max(end.x)]
        });
        assert!(
            (left, (right - 10.0).abs() < 1e-4) == (0.0, true),
            "{right}"
        );
        let is_on_edge = |ends: &&[DVec3; 2]| ends.iter().all(|end| end.x == 0.0);
        let along = opening.iter().filter(is_on_edge);
        let along: f64 = along.map(|[from, to]| from.distance(*to)).sum();
        assert!(
            (along - 20.0).abs() < 1e-4,
            "all of it is open there: {along}"
        );
    }

    fn repeated(digging: Digging) -> Drilling {
        let (mesh, contact) = cuboid(DVec3::ZERO, BOARD);
        Drilling::start(*digging.hole, &mesh, &contact, UNIT)
    }

    fn asked(drilling: &Drilling) -> (u32, DVec3) {
        let row = command_row(drilling);
        (row.more, row.by)
    }

    fn command_row(drilling: &Drilling) -> crate::kernel::protocol::HoleRow {
        let KernelCommand::ChangePart { edit, .. } = drilling.command() else {
            panic!("{:?}", drilling.command());
        };
        match *edit {
            KernelCommand::ChangeHole(HoleChange {
                edit: HoleEdit::Repeat(row),
                ..
            }) => row,
            other => panic!("{other:?}"),
        }
    }

    #[test]
    fn a_row_of_holes_starts_towards_the_most_room_and_never_along_the_hole() {
        let mut row = repeated(drilled(-5.0));
        // There are 90 to the left of its middle.
        assert_eq!((row.along(), row.ways()), (Axis::X, vec![Axis::X, Axis::Y]));
        let (more, by) = asked(&row);
        assert_eq!(more, 2);
        assert!(by.x < -20.0 && -2.0 * by.x <= 80.0, "{by}");
        assert_eq!((by.y, by.z), (0.0, 0.0));
        row.set_along(Axis::Z);
        assert_eq!(row.along(), Axis::X);
        row.set_along(Axis::Y);
        row.row_mut().set_number(2);
        row.row_mut().set_overall(35.0);
        assert_eq!(row.fit(), Fit::Apart);
        let (more, by) = asked(&row);
        assert_eq!((more, by), (1, DVec3::Y * -35.0));
        row.row_mut().turn_round();
        assert_eq!(asked(&row).1, DVec3::Y * 35.0);
        row.row_mut().set_gap(19.0);
        assert_eq!(row.fit(), Fit::Overlapping);
    }

    #[test]
    fn the_last_hole_is_dragged_and_they_are_measured_between_their_middles() {
        let mut row = repeated(drilled(-5.0));
        row.row_mut().set_gap(30.0);
        // Over the last one, which is at 30, but not over the first.
        assert!(row.grip_under(ray_at(33.0, 25.0)).is_some());
        assert!(row.grip_under(ray_at(90.0, 25.0)).is_none());
        row.grab(ray_at(33.0, 25.0));
        row.drag(ray_at(24.2, 60.0), SNAP, UNIT);
        assert_eq!(row.row().overall(), 70.0);
        let (tip, towards) = row.tip(EYE).expect("a way out");
        assert!(tip.abs_diff_eq(DVec3::new(10.0, 25.0, 18.0), 1e-4), "{tip}");
        assert_eq!(towards, -DVec3::X);
        let [step, overall] = row.measures(EYE, 6.0)[..] else {
            panic!("two of them");
        };
        assert_eq!((step.length, overall.length), (35.0, 70.0));
        for (measure, y) in [(step, 41.0), (overall, 47.0)] {
            let ends = [90.0, 90.0 - measure.length].map(|x| DVec3::new(x, y, 18.0));
            let is_there = |(at, there): (DVec3, DVec3)| at.abs_diff_eq(there, 1e-4);
            assert!(
                measure.ends.into_iter().zip(ends).all(is_there),
                "{measure:?}"
            );
            let [hole, line] = measure.out.expect("the labels leave the holes in view");
            assert!((hole.y - 25.0).abs() < 1e-4 && (line.y - 47.0).abs() < 1e-4);
        }
        let one = count(&row.digging().shape_outline(EYE));
        assert_eq!(count(&row.outline(EYE)), one.map(|lines| 2 * lines));
        row.row_mut().let_go(true);
        assert_eq!(row.row().gap(), 30.0);
    }

    #[test]
    fn holes_that_belong_together_change_together_and_can_be_repeated_together() {
        let mut digging = drilled(-5.0);
        digging.hole.row = vec![DVec3::X * -30.0, DVec3::X * -60.0];
        let one = count(&digging.shape_outline(EYE));
        assert_eq!(count(&digging.outline(EYE)), one.map(|lines| 3 * lines));
        let mut row = repeated(digging);
        assert!(!row.takes_all(), "only if that is chosen");
        row.set_takes_all(true, UNIT);
        assert_eq!((row.takes_all(), row.all()), (true, Some(3)));
        assert_eq!((row.row().most(), command_row(&row).only), (33, None));
        assert_eq!(count(&row.outline(EYE)), one.map(|lines| 2 * 3 * lines));
        // Side by side with 80 across from the outside of one to the outside of the other.
        row.set_along(Axis::X);
        row.row_mut().set_gap(80.0);
        assert_eq!(row.fit(), Fit::Closed);
        row.set_along(Axis::Y);
        assert_eq!(row.fit(), Fit::Apart);
    }

    #[test]
    fn only_the_hole_that_was_pointed_at_is_repeated_and_not_onto_the_others() {
        let mut digging = drilled(-5.0);
        let one = count(&digging.shape_outline(EYE));
        digging.hole.row = vec![DVec3::X * -30.0, DVec3::X * -60.0];
        digging.hole.place = DVec3::X * 60.0;
        let mut row = repeated(digging);
        assert_eq!(command_row(&row).only, Some(DVec3::X * 60.0));
        // There is more room to the left, but that is where the others are.
        assert_eq!(asked(&row).1.x, 0.0);
        assert!(asked(&row).1.y > 0.0);
        assert_eq!((row.all(), row.row().most()), (Some(3), 98));
        row.row_mut().set_number(2);
        assert_eq!(count(&row.outline(EYE)), one);
        assert_eq!(row.fit(), Fit::Apart);
        row.set_along(Axis::X);
        for (is_back, gap, fit) in [
            (false, 25.0, Fit::Apart),
            (true, 25.0, Fit::Overlapping),
            (true, 90.0, Fit::Apart),
        ] {
            row.row_mut().set_gap(gap);
            if is_back != (asked(&row).1.x < 0.0) {
                row.row_mut().turn_round();
            }
            assert_eq!(row.fit(), fit, "{gap} {is_back}");
        }
    }

    #[test]
    fn a_row_in_a_turned_object_goes_along_that() {
        let turn = DMat3::from_rotation_z(0.5);
        let (mut mesh, _) = cuboid(DVec3::ZERO, BOARD);
        mesh.put_in(OwnBox::upright([DVec3::ZERO, BOARD]));
        let (mesh, contact) = known(mesh.turned(turn, DVec3::ZERO));
        let ends = [-5.0, 40.0].map(|up| DVec3::new(90.0, 25.0, up));
        let rod = Mesh::rod(ends, 10.0, Vec3::ONE).turned(turn, DVec3::ZERO);
        let mut own = hole(known(rod), None);
        own.turn = turn;
        let mut row = Drilling::start(own, &mesh, &contact, UNIT);
        row.row_mut().set_gap(30.0);
        // As it was before that was turned.
        let (_, by) = asked(&row);
        assert!(by.abs_diff_eq(DVec3::X * -30.0, 1e-9), "{by}");
        let (tip, towards) = row.tip(EYE).expect("a way out");
        assert!(
            tip.abs_diff_eq(turn * DVec3::new(20.0, 25.0, 18.0), 1e-3),
            "{tip}"
        );
        assert!(towards.abs_diff_eq(turn * -DVec3::X, 1e-9));
    }

    #[test]
    fn a_slot_right_across_only_goes_sideways() {
        let min = DVec3::new(50.0, -5.0, 12.0);
        let size = DVec3::new(11.0, 90.0, 60.0);
        let slot = repeated(in_board(hole(cuboid(min, size), Some(0.5))));
        assert_eq!(slot.ways(), [Axis::X]);
        // With the room for what is in it.
        assert_eq!(slot.size.x, 12.0);
    }
}
