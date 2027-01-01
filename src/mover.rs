//! Changing bodies by dragging or typing, and the wait for the kernel to follow.

use std::mem;

use glam::DVec3;

use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
use crate::shape_maker::SIZE_LIMITS;
use crate::snap::Snap;
use crate::units::LengthUnit;
use crate::viewport::axes::{Axis, WorkPlane};
use crate::viewport::changes::{Change, Kept, Size, slope};
use crate::viewport::finish::Coat;
use crate::viewport::frame::OwnBox;
use crate::viewport::landmarks::{Kind, Landmark};
use crate::viewport::picking::{MIN_SLOPE, Ray, plane_under};
use crate::viewport::rotation::{FULL_TURN, Rotation};
use crate::viewport::sizes::{Pull, Side, Sizes};
use crate::viewport::surroundings::{Share, Surroundings};
use crate::viewport::timber::{Mitres, TOO_SHORT, Timber};

/// How far from the origin, in millimetres, a body can be moved.
pub const REACH: f64 = 100_000.0;
/// How finely dragging scales a body while snapping is on.
const SCALE_STEP: f64 = 0.01;
/// The steps, in degrees, that dragging turns a body in while snapping is on.
pub const TURN_STEP: f64 = 15.0;
/// Lengths closer together than this many millimetres are the same.
const SAME: f64 = 1e-9;
/// The least cosine of the angle between two directions that are the same.
const ALONG: f64 = 1.0 - 1e-9;
/// How many steps to a degree there are while it is off.
const FINE_STEPS: f64 = 10.0;

/// The line that a body turns about.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hinge {
    pub axis: Axis,
    /// A point on it.
    pub at: DVec3,
    /// That point as a [`Rotation`] has it.
    pub pivot: Option<DVec3>,
}

/// What the pointer has hold of, which decides how a body can change.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Grip {
    /// An arrow.
    Arrow(Axis),
    /// The body itself, which slides level with a work plane.
    Body(WorkPlane),
    /// Something on the body that changes its size.
    Size(Pull),
    /// The ring around a hinge.
    Ring(Hinge),
}

impl Grip {
    /// The directions that it can move a body in.
    pub fn ways(self) -> Vec<DVec3> {
        match self {
            Self::Arrow(axis) => vec![axis.direction()],
            Self::Body(plane) => plane.axes().map(Axis::direction).to_vec(),
            Self::Size(_) | Self::Ring(_) => Vec::new(),
        }
    }
}

/// The point that a body is moved by, which goes along with it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub kind: Kind,
    /// Where it is as seen from the position of the body.
    offset: DVec3,
}

impl Anchor {
    pub fn new(mark: Landmark, position: DVec3) -> Self {
        Self {
            kind: mark.kind,
            offset: mark.at - position,
        }
    }

    /// Where it is on a body at this position.
    pub fn at(&self, position: DVec3) -> DVec3 {
        position + self.offset
    }
}

/// A point on another body for an anchor to go to.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Goal {
    pub body: BodyId,
    pub mark: Landmark,
}

/// The point on a line that a ray passes nearest to. There is none when it is aimed too nearly
/// along the line, or when that point is behind it.
pub fn nearest_on_line(from: DVec3, along: DVec3, ray: Ray) -> Option<DVec3> {
    let origin = ray.origin - from;
    let slant = along.dot(ray.direction);
    let spread = 1.0 - slant * slant;
    let ahead = -origin.dot(ray.direction);
    let distance = (slant * ahead + origin.dot(along)) / spread;
    let is_ahead = ahead + distance * slant > 0.0;
    (spread >= MIN_SLOPE * MIN_SLOPE && is_ahead).then(|| from + along * distance)
}

/// What a body in hand comes to rest at of its own accord.
#[derive(Clone, Copy)]
pub struct Aids<'a> {
    pub snap: Snap,
    pub unit: LengthUnit,
    /// What there is to touch and line up with, which goes before the steps, and how near that is. It
    /// is only for moving, and there while snapping is on.
    pub around: Option<(&'a Surroundings<'a>, Share<'a>)>,
    /// What the point that the body is held by is near enough to, which goes before all else.
    pub onto: Option<Goal>,
}

impl Aids<'_> {
    /// Nothing but whole steps.
    pub fn steps(snap: Snap, unit: LengthUnit) -> Self {
        Self {
            snap,
            unit,
            around: None,
            onto: None,
        }
    }
}

/// A body in hand.
#[derive(Clone, Copy, Debug)]
pub struct Carried {
    pub body: BodyId,
    pub grip: Grip,
    /// The box of its own around the body, and where it was, when it was taken hold of.
    pub own: OwnBox,
    pub from: DVec3,
    /// The point that stays under the pointer.
    held: DVec3,
    /// How far it has been turned in all, in degrees, which can be more than once round.
    wound: f64,
    /// The point it is moved by, if one was chosen.
    pub anchor: Option<Anchor>,
    /// What that has come to.
    pub landed: Option<Goal>,
    /// What has come of it so far.
    pub change: Option<Change>,
}

impl Carried {
    /// Which point the ray is aimed at, out of all those that `from` could be brought to.
    fn aimed_at(&self, from: DVec3, ray: Ray) -> Option<DVec3> {
        let along = match self.grip {
            Grip::Body(plane) => {
                let origin = ray.origin - from;
                return plane_under(Ray { origin, ..ray }, plane).map(|by| from + by);
            }
            Grip::Ring(Hinge { axis, at, .. }) => {
                let origin = ray.origin - at;
                let across = WorkPlane::across(axis);
                return plane_under(Ray { origin, ..ray }, across).map(|by| at + by);
            }
            Grip::Arrow(axis) => axis.direction(),
            Grip::Size(Pull::Side(side)) => side.outwards,
            Grip::Size(Pull::Corner(ends)) => {
                (self.own.corner(ends) - self.from).try_normalize()?
            }
        };
        nearest_on_line(from, along, ray)
    }

    /// What to do to the body so that the point held comes to `aimed_at`.
    fn change_for(&self, aimed_at: DVec3, aids: Aids<'_>) -> Option<Change> {
        let Aids { snap, unit, .. } = aids;
        let by = aimed_at - self.held;
        match self.grip {
            Grip::Arrow(_) | Grip::Body(_) => {
                let landing = self.landed.and_then(|goal| self.landing_on(goal));
                let by = landing.unwrap_or_else(|| self.goes_to(by, aids) - self.from);
                (by.length() > SAME).then_some(Change::Move(by))
            }
            Grip::Size(Pull::Side(side)) => {
                let length = self.length_for(side, by, snap, unit);
                let size = side.size;
                let is_new = (length - size.within(&self.own)).abs() > SAME;
                is_new.then_some(Change::Resize {
                    size,
                    called: side.axis,
                    length,
                })
            }
            Grip::Size(Pull::Corner(ends)) => {
                let reach = self.own.corner(ends) - self.from;
                let factor = 1.0 + by.dot(reach) / reach.length_squared();
                let factor = if snap.is_on {
                    (factor / SCALE_STEP).round() * SCALE_STEP
                } else {
                    factor
                };
                let [least, most] = scale_limits(&self.own);
                let factor = factor.clamp(least, most);
                (factor != 1.0).then_some(Change::Scale(factor))
            }
            Grip::Ring(Hinge { axis, pivot, .. }) => {
                let wound = if snap.is_on {
                    (self.wound / TURN_STEP).round() * TURN_STEP
                } else {
                    (self.wound * FINE_STEPS).round() / FINE_STEPS
                };
                Rotation::new(axis, wound, pivot).map(Change::Rotate)
            }
        }
    }

    /// The directions that it has gone in, or could have.
    pub fn ways(&self) -> Vec<DVec3> {
        if self.landed.is_some() {
            return Axis::ALL.map(Axis::direction).to_vec();
        }
        self.grip.ways()
    }

    /// The point that it is held by, if that can go to one on another body, before it has moved.
    fn free_point(&self) -> Option<DVec3> {
        let is_free = matches!(self.grip, Grip::Body(_));
        let anchor = self.anchor.filter(|_| is_free)?;
        Some(anchor.at(self.from))
    }

    /// How far it has to go to put the point that it is held by on another one.
    fn landing_on(&self, goal: Goal) -> Option<DVec3> {
        let by = goal.mark.at - self.free_point()?;
        ((self.from + by).abs().max_element() <= REACH).then_some(by)
    }

    /// Where to put a body that is moved by about this much.
    fn goes_to(&self, by: DVec3, aids: Aids<'_>) -> DVec3 {
        let Aids {
            snap, unit, around, ..
        } = aids;
        let ways = self.grip.ways();
        let wanted = self.from + ways.iter().map(|way| way * by.dot(*way)).sum::<DVec3>();
        let pulled = around.and_then(|(around, share)| around.pull(wanted, &ways, share));
        let pulled = pulled.filter(|pulled| pulled.to.abs().max_element() <= REACH);
        let (mut to, free) = pulled.map_or((wanted, ways), |pulled| (pulled.to, pulled.free));
        // Whole steps are for the point that it is held by.
        let beside = self.anchor.map_or(DVec3::ZERO, |anchor| anchor.offset);
        for axis in Axis::ALL {
            // Going on at an angle never meets the steps of more than one axis at once.
            if free
                .iter()
                .any(|way| way.dot(axis.direction()).abs() > ALONG)
            {
                let axis = axis as usize;
                let beside = beside[axis];
                let rounded = snap.round(to[axis] + beside, unit) - beside;
                to[axis] = rounded.clamp(-REACH, REACH);
            }
        }
        to
    }

    /// The point on the body that is under the pointer, or that would be if nothing held it back.
    pub fn held_point(&self) -> DVec3 {
        match self.change {
            Some(Change::Move(by)) => self.held + by,
            _ => self.held,
        }
    }

    /// Follows the pointer round a hinge to `aimed_at`, the shorter way from where it was.
    fn wind(&mut self, Hinge { axis, at, .. }: Hinge, aimed_at: DVec3) {
        let [from, to] = [self.held - at, aimed_at - at];
        let sideways = from.cross(to).dot(axis.direction());
        let angle = sideways.atan2(from.dot(to)).to_degrees();
        let half = FULL_TURN / 2.0;
        self.wound += (angle - self.wound + half).rem_euclid(FULL_TURN) - half;
    }

    /// Which way the point held is from the hinge, now that it has been turned.
    pub fn arm(&self, Hinge { axis, at, .. }: Hinge) -> [DVec3; 2] {
        let from = (self.held - at).normalize_or(axis.direction().any_orthonormal_vector());
        let to = match self.change {
            Some(Change::Rotate(rotation)) => rotation.matrix() * from,
            _ => from,
        };
        [from, to]
    }

    /// How long to make a size by pulling a side this far. Flat sides that look along an axis come to
    /// rest on whole steps from the origin. Those at an angle never line up with anything, so they
    /// make whole steps of the size itself, and so do diameters.
    fn length_for(&self, side: Side, by: DVec3, snap: Snap, unit: LengthUnit) -> f64 {
        let outwards = side.outwards;
        let before = side.size.within(&self.own);
        let length = match side.size {
            Size::Along(_, end) | Size::Stretched(_, end)
                if outwards[side.axis as usize].abs() == 1.0 =>
            {
                let axis = side.axis as usize;
                let [side, opposite] =
                    [end, end.opposite()].map(|end| self.own.corner([end; 3])[axis]);
                (snap.round(side + by[axis], unit) - opposite) * outwards[axis]
            }
            Size::Along(..) | Size::Stretched(..) => snap.round(before + by.dot(outwards), unit),
            Size::Diameter(about) => {
                // The middle of one that lies on something goes up as well.
                let rise = slope(self.own.frame.direction(about)) * outwards.z;
                snap.round(before + by.dot(outwards) * 2.0 / (1.0 + rise), unit)
            }
            Size::Across(_) => {
                // How far that side goes for each millimetre that the size grows.
                let shift = side.size.goes_out(&self.own, outwards);
                snap.round(before + by.dot(outwards) / shift, unit)
            }
        };
        let least = side.size.kept(&self.own).taken() + SIZE_LIMITS.0;
        let least = side.least.max(least);
        length.clamp(least, self.most_for(side.size).max(least))
    }

    /// The most that a size can be made, which mitres can leave no length for.
    fn most_for(&self, size: Size) -> f64 {
        let most = match (size, self.own.mitres) {
            (Size::Along(axis, _), Some(mitres)) => {
                Timber::new(&self.own, mitres.along).limits(axis)[1]
            }
            _ => f64::INFINITY,
        };
        let below = size.kept(&self.own).below;
        let most = below.map_or(most, |below| most.min(below - SIZE_LIMITS.0));
        most.min(SIZE_LIMITS.1)
    }
}

/// The least and the most times as big that a body can be made.
fn scale_limits(own: &OwnBox) -> [f64; 2] {
    let [min, max] = own.reach;
    let size = max - min;
    let least = SIZE_LIMITS.0 / size.min_element();
    let most = SIZE_LIMITS.1 / size.max_element();
    // A body already past a limit can stay as it is.
    [least.min(1.0), most.max(1.0)]
}

/// Why a body cannot be changed that way, in words for the user.
fn objection(change: Change, sizes: &Sizes, unit: LengthUnit) -> Option<String> {
    let least = SIZE_LIMITS.0;
    let after = change.own_box(sizes.own, sizes.position);
    let is_too_short = |mitres: Mitres| Timber::new(&after, mitres.along).shortest() < least;
    if after.mitres.is_some_and(is_too_short) {
        return Some(TOO_SHORT.into());
    }
    let is_within = match change {
        // What they come to is put right as they are asked for.
        Change::Move(_) | Change::Rotate(_) | Change::Mitre(_) | Change::Coat(_) => true,
        Change::Resize { size, length, .. } => {
            let objection = length_objection(length, size.kept(&sizes.own), unit);
            let side = sizes.sides.iter().find(|side| side.size == size);
            if objection.is_none() && side.is_some_and(|side| length < side.least) {
                return Some("Another part of the object is in the way.".into());
            }
            return objection;
        }
        Change::Slope(slope) => return objection(slope.as_resize(&sizes.own), sizes, unit),
        Change::Scale(factor) => {
            let [least, most] = scale_limits(&sizes.own);
            (least..=most).contains(&factor)
        }
    };
    (!is_within).then(|| limits_in_words(unit))
}

fn limits_in_words(unit: LengthUnit) -> String {
    let (least, most) = SIZE_LIMITS;
    let [least, most] = [least, most].map(|limit| unit.describe(limit));
    format!("Sizes can be from {least} to {most}.")
}

/// Why nothing can be made this long that has to keep to this, unless it can.
pub fn length_objection(length: f64, kept: Kept, unit: LengthUnit) -> Option<String> {
    let (least, most) = SIZE_LIMITS;
    if !(least..=most).contains(&length) {
        return Some(limits_in_words(unit));
    }
    kept.objection(length, least, unit)
}

#[derive(Debug, Default)]
pub struct Mover {
    carried: Option<Carried>,
    /// The changes that the kernel has yet to answer, in the order they were asked for. One that
    /// cannot be told here is there as well, as it is answered in its turn.
    asked: Vec<(BodyId, Option<Change>)>,
    /// A change that is shown, but only asked for once it is to be kept.
    tried: Option<(BodyId, Change)>,
    /// What bodies are only shown to be made of, for as long as that is pointed at.
    tried_on: Vec<(BodyId, Coat)>,
    /// The body that the last change was not possible for, and why, in words for the user.
    failure: Option<(BodyId, String)>,
}

impl Mover {
    /// Takes hold of a body with these sizes, near a point on it or on what it is dragged by.
    pub fn grab(&mut self, body: BodyId, grip: Grip, sizes: &Sizes, near: DVec3, ray: Ray) {
        let mut carried = Carried {
            body,
            grip,
            own: sizes.own,
            from: sizes.position,
            held: near,
            wound: 0.0,
            anchor: None,
            landed: None,
            change: None,
        };
        carried.held = carried.aimed_at(near, ray).unwrap_or(near);
        self.carried = Some(carried);
    }

    /// Goes on with the body in hand by one point on it.
    pub fn hold_by(&mut self, anchor: Option<Anchor>) {
        if let Some(carried) = &mut self.carried {
            carried.anchor = anchor;
        }
    }

    /// Where the pointer would take the point that the body in hand is held by if there were nothing
    /// for it to go to. There is none while the body can only go one way.
    pub fn anchor_under(&self, ray: Ray) -> Option<DVec3> {
        let carried = self.carried.as_ref()?;
        let by = carried.aimed_at(carried.held, ray)? - carried.held;
        Some(carried.free_point()? + by)
    }

    /// Follows the pointer in whole steps from the origin, so that a body comes to rest exactly on
    /// the floor. Where the pointer aims at nothing, the body stays as it was.
    pub fn carry(&mut self, ray: Ray, aids: Aids<'_>) {
        if let Some(carried) = &mut self.carried
            && let Some(aimed_at) = carried.aimed_at(carried.held, ray)
        {
            if let Grip::Ring(hinge) = carried.grip {
                carried.wind(hinge, aimed_at);
            }
            let goal = aids.onto;
            carried.landed = goal.filter(|goal| carried.landing_on(*goal).is_some());
            carried.change = carried.change_for(aimed_at, aids);
        }
    }

    /// Lets go of a body as it is, and works out what to ask of the kernel.
    pub fn release(&mut self) -> Option<KernelCommand> {
        let carried = self.carried.take()?;
        Some(self.expect(carried.body, carried.change?))
    }

    /// Shows a change without asking for it, in place of any other. Returns the bodies that then look
    /// different.
    pub fn try_out(&mut self, tried: Option<(BodyId, Change)>) -> Vec<BodyId> {
        if self.tried == tried {
            return Vec::new();
        }
        let bodies = [mem::replace(&mut self.tried, tried), tried];
        bodies.into_iter().flatten().map(|(body, _)| body).collect()
    }

    /// Works out what to ask of the kernel to keep the change that is being tried out.
    pub fn keep_tried(&mut self) -> Option<KernelCommand> {
        let (body, change) = self.tried.take()?;
        Some(self.expect(body, change))
    }

    /// Shows bodies made of something else without asking for it, in place of any that were before.
    /// Returns those that then look different.
    pub fn try_on(&mut self, coats: Vec<(BodyId, Coat)>) -> Vec<BodyId> {
        if self.tried_on == coats {
            return Vec::new();
        }
        let before = mem::replace(&mut self.tried_on, coats);
        let bodies = before.iter().chain(&self.tried_on);
        let mut bodies: Vec<_> = bodies.map(|(body, _)| *body).collect();
        bodies.sort_unstable();
        bodies.dedup();
        bodies
    }

    /// Works out what to ask of the kernel to make a body of something else.
    pub fn coat(&mut self, body: BodyId, coat: Coat) -> KernelCommand {
        self.expect(body, Change::Coat(coat))
    }

    /// Puts back what was being carried.
    pub fn cancel(&mut self) {
        self.carried = None;
    }

    /// Works out what to ask of the kernel to change a body with these sizes, if it is possible.
    pub fn ask(
        &mut self,
        body: BodyId,
        change: Change,
        sizes: &Sizes,
        unit: LengthUnit,
    ) -> Option<KernelCommand> {
        self.failure = objection(change, sizes, unit).map(|reason| (body, reason));
        self.failure.is_none().then(|| self.expect(body, change))
    }

    /// Takes note of why what was asked for a body is not possible.
    pub fn refuse(&mut self, body: BodyId, reason: &str) {
        self.failure = Some((body, reason.to_owned()));
    }

    /// Works out what to ask of the kernel to put a body on the floor, which is this far away.
    pub fn snap_to_floor(&mut self, body: BodyId, to_floor: DVec3) -> KernelCommand {
        self.expect(body, Change::Move(to_floor));
        KernelCommand::SnapToFloor { body }
    }

    /// Takes note of a change that the kernel is about to be asked for.
    fn expect(&mut self, body: BodyId, change: Change) -> KernelCommand {
        self.failure = None;
        let is_turned = matches!(change, Change::Rotate(_));
        let carried = self.carried.as_mut().filter(|carried| carried.body == body);
        if let Some(carried) = carried.filter(|_| !is_turned) {
            carried.own = change.own_box(carried.own, carried.from);
            if let Change::Move(by) = change {
                carried.from += by;
            }
        }
        self.asked.push((body, Some(change)));
        change.command(body)
    }

    /// Takes note that the kernel is about to be asked for something else to be done to a body.
    pub fn expect_other(&mut self, body: BodyId) {
        self.failure = None;
        self.asked.push((body, None));
    }

    /// The one change to a body that has not been asked for yet, once the rest is answered.
    pub fn unsettled(&self) -> Option<(BodyId, Change)> {
        let carried = self.carried.and_then(|it| Some((it.body, it.change?)));
        let (body, change) = carried.or(self.tried)?;
        let is_answered = !self.asked.iter().any(|(asked, _)| *asked == body);
        is_answered.then_some((body, change))
    }

    /// Takes the body in hand to be changed like this, whatever the pointer says.
    pub fn settle_for(&mut self, change: Option<Change>) {
        if let Some(carried) = &mut self.carried {
            carried.change = change;
        }
    }

    /// Goes on turning the body in hand about a point somewhere else, as it has moved.
    pub fn move_hinge(&mut self, to: DVec3, pivot: Option<DVec3>) {
        if let Some(carried) = &mut self.carried
            && let Grip::Ring(hinge) = &mut carried.grip
        {
            carried.held += to - hinge.at;
            hinge.at = to;
            hinge.pivot = pivot;
        }
    }

    pub fn carried(&self) -> Option<&Carried> {
        self.carried.as_ref()
    }

    /// How a body differs from what the kernel last said of it, in the order that it came about.
    pub fn pending(&self, body: BodyId) -> Vec<Change> {
        let asked = self.asked.iter();
        let asked = asked.filter_map(|(body, change)| Some((*body, (*change)?)));
        let carried = self.carried.and_then(|it| Some((it.body, it.change?)));
        let coats = self.tried_on.iter();
        let coats = coats.map(|(body, coat)| (*body, Change::Coat(*coat)));
        let own = asked
            .chain(carried)
            .chain(self.tried)
            .chain(coats)
            .filter(|(changed, _)| *changed == body);
        own.map(|(_, change)| change).collect()
    }

    /// Why the last change to a body was not possible.
    pub fn failure(&self, body: BodyId) -> Option<&str> {
        let (failed, reason) = self.failure.as_ref()?;
        (*failed == body).then_some(reason)
    }

    pub fn forget_failure(&mut self) {
        self.failure = None;
    }

    /// Takes note of what the kernel has done, which it does in the order it was asked.
    pub fn hear(&mut self, result: &KernelResult) {
        match result {
            KernelResult::MeshUpdate { body, .. } => {
                self.answer(*body);
            }
            KernelResult::KernelError {
                body: Some(body),
                message,
                ..
            } => {
                if self.answer(*body) {
                    self.failure = Some((*body, message.clone()));
                }
            }
            KernelResult::PartRefused { body, reason } => self.refuse(*body, reason),
            KernelResult::BodyDeleted { body } => self.forget(*body),
            KernelResult::Rebuilt { updated, removed } => {
                removed.iter().for_each(|&body| self.forget(body));
                // It may not be where it was taken hold of.
                self.carried
                    .take_if(|carried| updated.iter().any(|updated| updated.body == carried.body));
            }
            KernelResult::KernelError { body: None, .. }
            | KernelResult::Tried(_)
            | KernelResult::FitChecked { .. }
            | KernelResult::CutChecked(_)
            | KernelResult::BoardsFound(..)
            | KernelResult::HoleFound(..)
            | KernelResult::HollowChecked { .. }
            | KernelResult::ExportComplete { .. }
            | KernelResult::ProjectOpened { .. }
            | KernelResult::ProjectGone { .. }
            | KernelResult::ProjectSaved { .. }
            | KernelResult::Spare(_) => {}
        }
    }

    /// Lets go of a body that is no longer there.
    fn forget(&mut self, body: BodyId) {
        self.asked.retain(|(changed, _)| *changed != body);
        self.carried.take_if(|carried| carried.body == body);
        self.tried.take_if(|(tried, _)| *tried == body);
        self.tried_on.retain(|(tried, _)| *tried != body);
    }

    /// Crosses off the first change to a body, and reports whether there was one.
    fn answer(&mut self, body: BodyId) -> bool {
        let first = self.asked.iter().position(|(changed, _)| *changed == body);
        first.map(|index| self.asked.remove(index)).is_some()
    }
}

#[cfg(test)]
mod tests {
    use glam::{DQuat, DVec2, Vec3};

    use super::*;
    use crate::kernel::protocol::Updated;
    use crate::snap::Step;
    use crate::viewport::camera::Camera;
    use crate::viewport::changes::End;
    use crate::viewport::finish::Material;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::mesh::Mesh;
    use crate::viewport::test_scene;
    use crate::viewport::timber::Mitre;
    use crate::viewport::wedge::Slope;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const BODY: BodyId = BodyId(4);
    const OTHER: BodyId = BodyId(5);
    const UNIT: LengthUnit = LengthUnit::Millimetre;
    const FREE: Snap = Snap {
        is_on: false,
        step: Step::Preset(1),
    };
    const HELD: DVec3 = DVec3::new(12.0, -8.0, 20.0);

    fn whole() -> Snap {
        Snap::default()
    }

    fn plain(snap: Snap) -> Aids<'static> {
        Aids::steps(snap, UNIT)
    }

    fn towards(camera: &Camera, point: DVec3) -> Ray {
        let pixel = camera.pixel_of(point, VIEWPORT).expect("in front");
        camera.ray(pixel, VIEWPORT)
    }

    #[test]
    fn a_material_shows_while_it_is_tried_on_and_stays_only_if_it_is_asked_for() {
        let oak = Coat::lengthways(Material::Oak, &block(DVec3::ZERO).own);
        let mut mover = Mover::default();
        assert_eq!(mover.try_on(vec![(BODY, oak), (OTHER, oak)]), [BODY, OTHER]);
        assert_eq!(mover.pending(OTHER), [Change::Coat(oak)]);
        // The same again is nothing new, for it is asked on every frame.
        assert_eq!(mover.try_on(vec![(BODY, oak), (OTHER, oak)]), []);
        // Neither the end of a mitre nor saving has anything to do with it.
        mover.try_out(None);
        assert!(mover.keep_tried().is_none());
        assert_eq!(mover.pending(BODY), [Change::Coat(oak)]);
        assert_eq!(mover.try_on(vec![]), [BODY, OTHER]);
        assert_eq!(mover.pending(BODY), []);

        mover.try_on(vec![(BODY, oak)]);
        let asked = mover.coat(BODY, oak);
        assert_eq!(
            asked,
            KernelCommand::SetMaterial {
                body: BODY,
                coat: oak
            }
        );
        mover.try_on(vec![]);
        assert_eq!(mover.pending(BODY), [Change::Coat(oak)], "until it is done");
    }

    /// Takes hold of a body at `from`, and carries it until the point held is under `to`.
    fn carried(grip: Grip, from: DVec3, to: DVec3, snap: Snap) -> Mover {
        let camera = Camera::close_up();
        let mut mover = Mover::default();
        mover.grab(BODY, grip, &block(from), HELD, towards(&camera, HELD));
        mover.carry(towards(&camera, to), plain(snap));
        mover
    }

    /// The sizes of a box of 30 by 20 by 10 mm.
    fn block(at: DVec3) -> Sizes {
        Sizes::of_box([at, at + DVec3::new(30.0, 20.0, 10.0)])
    }

    fn by(mover: &Mover) -> DVec3 {
        match mover.carried().expect("held").change {
            Some(Change::Move(by)) => by,
            None => DVec3::ZERO,
            change => panic!("{change:?}"),
        }
    }

    #[test]
    fn a_change_that_is_tried_out_shows_but_is_only_asked_for_to_keep_it() {
        let mut mover = Mover::default();
        let [one, other] = [Change::Scale(2.0), Change::Scale(3.0)];
        assert_eq!(mover.try_out(Some((BODY, one))), [BODY]);
        assert_eq!(mover.try_out(Some((BODY, one))), []);
        assert_eq!(mover.pending(BODY), [one]);
        mover.try_out(Some((BODY, other)));
        assert_eq!(mover.pending(BODY), [other]);
        assert_eq!(mover.try_out(None), [BODY]);
        assert_eq!((mover.pending(BODY), mover.keep_tried()), (vec![], None));
        mover.try_out(Some((BODY, one)));
        assert_eq!(mover.keep_tried(), Some(one.command(BODY)));
        assert_eq!(mover.pending(BODY), [one], "until the kernel answers");
        assert_eq!(mover.keep_tried(), None);
    }

    #[test]
    fn pulling_a_mitred_timber_wider_stops_before_its_short_side_is_gone() {
        let own = OwnBox::upright([DVec3::ZERO, DVec3::new(30.0, 20.0, 10.0)]);
        let own = own.mitred(Mitre {
            along: Axis::X,
            end: End::Max,
            short: (Axis::Y, End::Min),
            degrees: 45.0,
        });
        let mut sizes = block(DVec3::ZERO);
        sizes.own = own.expect("a timber");
        let mut sides = sizes.sides.iter();
        let side = sides.find(|side| side.size == Size::Along(Axis::Y, End::Max));
        let side = *side.expect("there");
        let camera = Camera::close_up();
        let mut mover = Mover::default();
        let grip = Grip::Size(Pull::Side(side));
        mover.grab(BODY, grip, &sizes, HELD, towards(&camera, HELD));
        mover.carry(towards(&camera, HELD + DVec3::Y * 40.0), plain(whole()));
        let Some(Change::Resize { length, .. }) = mover.carried().expect("held").change else {
            panic!("{mover:?}");
        };
        assert!((length - (30.0 - SIZE_LIMITS.0)).abs() < 1e-9, "{length}");
        let typed = |length| Change::Resize {
            size: side.size,
            called: Axis::Y,
            length,
        };
        assert!(mover.ask(BODY, typed(29.0), &sizes, UNIT).is_some());
        assert_eq!(mover.ask(BODY, typed(31.0), &sizes, UNIT), None);
        assert_eq!(mover.failure(BODY), Some(TOO_SHORT));
    }

    fn shove(mover: &mut Mover, body: BodyId, by: DVec3) {
        let command = mover.ask(body, Change::Move(by), &block(DVec3::ZERO), UNIT);
        assert_eq!(command, Some(KernelCommand::MoveBody { body, by }));
    }

    /// How far a body is from where the kernel last said it was.
    fn offset(mover: &Mover, body: BodyId) -> DVec3 {
        let by = |change| match change {
            Change::Move(by) => by,
            _ => panic!("{change:?}"),
        };
        mover.pending(body).into_iter().map(by).sum()
    }

    fn answer(body: BodyId) -> KernelResult {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::ONE, Vec3::ONE);
        KernelResult::MeshUpdate {
            body,
            contact: FloorContact::of(&mesh).expect("not empty"),
            mesh: mesh.into(),
            consumed: Vec::new(),
        }
    }

    fn refusal(body: BodyId) -> KernelResult {
        KernelResult::KernelError {
            body: Some(body),
            command: "MoveBody",
            message: "Too far.".into(),
        }
    }

    #[test]
    fn an_arrow_moves_a_body_one_way_only_and_keeps_up_with_the_pointer() {
        for axis in Axis::ALL {
            for distance in [-9.25, 0.5, 14.75] {
                let to = HELD + axis.direction() * distance;
                let mover = carried(Grip::Arrow(axis), DVec3::ZERO, to, FREE);
                let expected = axis.direction() * distance;
                assert!(by(&mover).abs_diff_eq(expected, 1e-9), "{}", by(&mover));
                // Aiming to one side makes no difference to the others.
                let aside = to + axis.direction().any_orthonormal_vector() * 5.0;
                let mover = carried(Grip::Arrow(axis), DVec3::ZERO, aside, FREE);
                assert!(by(&mover).reject_from_normalized(axis.direction()) == DVec3::ZERO);
            }
        }
    }

    #[test]
    fn a_body_slides_level_with_the_plane_it_is_moved_on() {
        for plane in WorkPlane::ALL {
            let [u, v] = plane.axes().map(Axis::direction);
            let expected = u * 6.5 - v * 3.25;
            let mover = carried(Grip::Body(plane), DVec3::ZERO, HELD + expected, FREE);
            assert!(by(&mover).abs_diff_eq(expected, 1e-9), "{plane:?}");
        }
        let hovering = DVec3::new(0.0, 0.0, 0.02);
        let on_floor = Grip::Body(WorkPlane::XY);
        let mover = carried(on_floor, hovering, HELD + DVec3::X * 7.0, whole());
        assert_eq!(by(&mover), DVec3::X * 7.0);
    }

    /// Carries the block, which starts at `from`, near another one from 40 to 70 mm along X and from 1
    /// to 31 mm along Y. Returns where it goes.
    fn near_another(grip: Grip, from: DVec3, by: DVec3, snap: Snap) -> DVec3 {
        let [own, other] = [
            [from.to_array(), [30.0, 20.0, 10.0]],
            [[40.0, 1.0, 0.0], [30.0; 3]],
        ]
        .map(|block| {
            let mesh = test_scene::block(block);
            let contact = FloorContact::of(&mesh).expect("not empty");
            (mesh, contact)
        });
        let around = Surroundings::new((&own.0, &own.1), from, [(0, (&other.0, &other.1))]);
        let camera = Camera::close_up();
        let mut mover = Mover::default();
        mover.grab(BODY, grip, &block(from), HELD, towards(&camera, HELD));
        let aids = Aids {
            around: snap.is_on.then_some((&around, &|by| by.length() / 1.5)),
            ..plain(snap)
        };
        mover.carry(towards(&camera, HELD + by), aids);
        from + super::tests::by(&mover)
    }

    #[test]
    fn a_body_goes_to_another_one_before_it_goes_to_a_step() {
        let along = Grip::Arrow(Axis::X);
        let slide = Grip::Body(WorkPlane::XY);
        // The step it is on is not a whole one, so that no other could close the gap.
        let from = DVec3::new(0.0, 5.0, 0.0);
        for (grip, by, snap, expected) in [
            (along, [8.9, 0.0], whole(), [10.0, 5.0]),
            (along, [11.2, 0.0], whole(), [10.0, 5.0]),
            (along, [7.3, 0.0], whole(), [7.0, 5.0]),
            (along, [8.9, 0.0], FREE, [8.9, 5.0]),
            // What is left free keeps to the steps.
            (slide, [8.9, 2.3], whole(), [10.0, 7.0]),
            (slide, [3.2, -3.2], whole(), [3.0, 1.0]),
            (slide, [8.9, -4.4], whole(), [10.0, 1.0]),
            (slide, [-6.2, 1.2], whole(), [-6.0, 6.0]),
        ] {
            let to = near_another(grip, from, DVec3::new(by[0], by[1], 0.0), snap);
            let expected = DVec3::new(expected[0], expected[1], 0.0);
            assert!(to.abs_diff_eq(expected, 1e-6), "{by:?}: {to}");
        }
    }

    const CORNER: DVec3 = DVec3::new(30.0, 0.0, 10.0);

    fn goal(at: DVec3) -> Goal {
        let kind = Kind::Corner;
        Goal {
            body: OTHER,
            mark: Landmark { kind, at },
        }
    }

    /// Takes hold of the block a little beside its corner, moves it by typing, and drags it on.
    fn by_its_corner(grip: Grip, typed: DVec3, to: DVec3, onto: Option<Goal>, snap: Snap) -> Mover {
        let camera = Camera::close_up();
        let beside = CORNER + DVec3::new(-0.7, 0.4, 0.0);
        let mut mover = Mover::default();
        let at = DVec3::new(0.0, 5.0, 0.3);
        let sizes = block(at);
        mover.grab(
            BODY,
            grip,
            &sizes,
            at + CORNER,
            towards(&camera, at + beside),
        );
        let mark = goal(at + CORNER).mark;
        mover.hold_by(Some(Anchor::new(mark, at)));
        if typed != DVec3::ZERO {
            shove(&mut mover, BODY, typed);
        }
        let aids = Aids {
            onto,
            ..plain(snap)
        };
        mover.carry(towards(&camera, at + beside + to), aids);
        mover
    }

    #[test]
    fn a_body_held_by_a_corner_puts_that_exactly_on_the_other_one() {
        let slide = Grip::Body(WorkPlane::XY);
        let corner = DVec3::new(61.234_567, 12.0 / 7.0, 33.3);
        let to = DVec3::new(31.0, -3.0, 0.0);
        let starts_at = DVec3::new(0.0, 5.0, 0.3) + CORNER;
        for typed in [DVec3::ZERO, DVec3::new(0.0, 2.0, 1.0)] {
            let mover = by_its_corner(slide, typed, to, Some(goal(corner)), whole());
            let landed = starts_at + offset(&mover, BODY);
            assert!(landed.abs_diff_eq(corner, 1e-12), "{landed}");
            let carried = mover.carried().expect("held");
            assert_eq!(carried.landed, Some(goal(corner)));
            assert_eq!(carried.ways().len(), 3, "all of which it may have gone");
        }
        // Going on past it lets go of it again, back on the plane.
        let mut mover = by_its_corner(slide, DVec3::ZERO, to, Some(goal(corner)), whole());
        let camera = Camera::close_up();
        let further = starts_at + DVec3::new(39.3, 0.4, 0.0);
        mover.carry(towards(&camera, further), plain(whole()));
        assert_eq!(mover.carried().expect("held").landed, None);
        assert_eq!((by(&mover).x, by(&mover).z), (40.0, 0.0));
        // Past the end of the world there is nothing to land on.
        let beyond = goal(DVec3::X * 2.0 * REACH);
        let mover = by_its_corner(slide, DVec3::ZERO, to, Some(beyond), whole());
        assert_eq!(mover.carried().expect("held").landed, None);
        // An arrow only ever goes its own way.
        let arrow = Grip::Arrow(Axis::X);
        let mover = by_its_corner(arrow, DVec3::ZERO, to, Some(goal(corner)), whole());
        assert_eq!(mover.carried().expect("held").landed, None);
        assert_eq!((by(&mover).y, by(&mover).z), (0.0, 0.0));
    }

    #[test]
    fn a_body_held_by_a_corner_and_near_no_other_puts_that_on_whole_steps() {
        let at = DVec3::new(0.25, 5.5, 0.3);
        let slide = Grip::Body(WorkPlane::XY);
        let camera = Camera::close_up();
        let mark = Landmark {
            kind: Kind::Corner,
            at: DVec3::new(30.6, 5.9, 10.3),
        };
        for (grip, to, expected) in [
            (
                slide,
                DVec3::new(7.2, -3.4, 0.0),
                DVec3::new(38.0, 3.0, 10.3),
            ),
            (
                Grip::Arrow(Axis::X),
                DVec3::X * 7.2,
                DVec3::new(38.0, 5.9, 10.3),
            ),
        ] {
            let mut mover = Mover::default();
            mover.grab(BODY, grip, &block(at), mark.at, towards(&camera, mark.at));
            mover.hold_by(Some(Anchor::new(mark, at)));
            mover.carry(towards(&camera, mark.at + to), plain(whole()));
            let ends_at = mark.at + by(&mover);
            assert!(ends_at.abs_diff_eq(expected, 1e-9), "{ends_at}");
        }
    }

    #[test]
    fn what_a_corner_is_near_goes_by_where_it_would_be_and_not_by_where_it_was_pulled() {
        let slide = Grip::Body(WorkPlane::XY);
        let to = DVec3::new(31.25, -3.5, 0.0);
        let camera = Camera::close_up();
        let starts_at = DVec3::new(0.0, 5.0, 0.3) + CORNER;
        let ray = towards(&camera, starts_at + DVec3::new(-0.7, 0.4, 0.0) + to);
        for onto in [None, Some(goal(DVec3::new(61.0, 1.0, 33.0)))] {
            let mover = by_its_corner(slide, DVec3::ZERO, to, onto, whole());
            let wanted = mover.anchor_under(ray).expect("on the plane");
            assert!(wanted.abs_diff_eq(starts_at + to, 1e-9), "{wanted}");
        }
        let mover = by_its_corner(Grip::Arrow(Axis::X), DVec3::ZERO, to, None, whole());
        assert_eq!(mover.anchor_under(ray), None);
        let plain = carried(slide, DVec3::ZERO, HELD, whole());
        assert_eq!(plain.anchor_under(ray), None);
    }

    #[test]
    fn a_body_that_starts_out_touching_does_not_count_as_moved_until_it_is() {
        let from = DVec3::new(10.0, 1.0, 0.0);
        let slide = |by: DVec3| near_another(Grip::Body(WorkPlane::XY), from, by, whole());
        assert_eq!(slide(DVec3::new(-0.8, 0.9, 0.0)), from);
        assert_eq!(slide(DVec3::new(-3.1, 0.2, 0.0)), DVec3::new(7.0, 1.0, 0.0));
    }

    const PIVOT: DVec3 = DVec3::new(15.0, 10.0, 5.0);

    /// Drags a ring round through these angles, and returns how far that turns the body.
    fn turned(axis: Axis, through: &[f64], snap: Snap) -> Option<Rotation> {
        let camera = Camera::close_up();
        let hinge = Hinge {
            axis,
            at: PIVOT,
            pivot: Some(DVec3::X),
        };
        let start = axis.direction().any_orthonormal_vector() * 25.0;
        let on_ring = |degrees: f64| {
            let turn = DQuat::from_axis_angle(axis.direction(), degrees.to_radians());
            towards(&camera, PIVOT + turn * start)
        };
        let mut mover = Mover::default();
        let grip = Grip::Ring(hinge);
        mover.grab(BODY, grip, &block(DVec3::ZERO), PIVOT + start, on_ring(0.0));
        for &degrees in through {
            mover.carry(on_ring(degrees), plain(snap));
        }
        match mover.carried().expect("held").change {
            Some(Change::Rotate(rotation)) => Some(rotation),
            None => None,
            change => panic!("{change:?}"),
        }
    }

    #[test]
    fn a_ring_turns_a_body_as_far_as_the_pointer_goes_round() {
        for axis in Axis::ALL {
            for (through, snap, expected) in [
                (&[33.4][..], FREE, 33.4),
                (&[-71.26], FREE, -71.3),
                (&[33.4], whole(), 30.0),
                (&[-38.0], whole(), -45.0),
                (&[90.0, 170.0, 195.0], whole(), 195.0),
                (&[-90.0, -170.0, -260.0], whole(), -255.0),
                (&[120.0, 240.0, 359.0, 400.0], FREE, 40.0),
            ] {
                let rotation = turned(axis, through, snap).expect("a turn");
                assert_eq!((rotation.axis, rotation.pivot), (axis, Some(DVec3::X)));
                let by = rotation.degrees;
                assert!((by - expected).abs() < 1e-9, "{axis:?} {through:?}: {by}");
            }
            for through in [&[5.0][..], &[60.0, 2.0], &[120.0, 240.0, 358.0]] {
                assert_eq!(turned(axis, through, whole()), None, "{through:?}");
            }
        }
    }

    #[test]
    fn a_turn_that_was_typed_before_taking_hold_does_not_make_it_jump() {
        let camera = Camera::close_up();
        let hinge = |at| Hinge {
            axis: Axis::X,
            at,
            pivot: None,
        };
        let held = PIVOT + DVec3::Z * 25.0;
        let mut mover = Mover::default();
        let grip = Grip::Ring(hinge(PIVOT));
        mover.grab(
            BODY,
            grip,
            &block(DVec3::ZERO),
            held,
            towards(&camera, held),
        );
        // Put back on the floor, its middle is higher up.
        mover.move_hinge(PIVOT + DVec3::Z * 6.0, None);
        let aimed = held + DVec3::Z * 6.0;
        mover.carry(towards(&camera, aimed), plain(FREE));
        let carried = mover.carried().expect("held");
        assert_eq!(carried.change, None);
        assert_eq!(carried.grip, Grip::Ring(hinge(PIVOT + DVec3::Z * 6.0)));
    }

    #[test]
    fn a_body_comes_to_rest_on_whole_steps_and_exactly_on_the_floor() {
        let up = Grip::Arrow(Axis::Z);
        let hovering = DVec3::new(0.3, 0.4, 0.02);
        let mover = carried(up, hovering, HELD + DVec3::Z * 0.3, whole());
        assert_eq!(hovering + by(&mover), hovering.with_z(0.0));
        let mover = carried(up, hovering, HELD + DVec3::Z * 14.9, whole());
        assert_eq!((hovering + by(&mover)).z, 15.0);
        // Only the ways that it is moved.
        let mover = carried(
            Grip::Body(WorkPlane::XZ),
            hovering,
            HELD + DVec3::X * 5.4,
            whole(),
        );
        assert_eq!(hovering + by(&mover), DVec3::new(6.0, 0.4, 0.0));
    }

    #[test]
    fn a_body_stays_under_the_pointer_when_the_view_changes_on_the_way() {
        let mut camera = Camera::close_up();
        let mut mover = Mover::default();
        let grip = Grip::Body(WorkPlane::XY);
        mover.grab(
            BODY,
            grip,
            &block(DVec3::ZERO),
            HELD,
            towards(&camera, HELD),
        );
        let pointer = DVec2::new(700.0, 300.0);
        for _ in 0..5 {
            camera.zoom(DVec3::new(30.0, 10.0, 0.0), 0.9);
            mover.carry(camera.ray(pointer, VIEWPORT), plain(FREE));
            let shown = camera.pixel_of(HELD + by(&mover), VIEWPORT);
            assert!(shown.expect("in front").distance(pointer) < 1e-6);
        }
    }

    #[test]
    fn a_body_stays_put_while_the_pointer_aims_at_nothing() {
        for grip in [Grip::Body(WorkPlane::XY), Grip::Arrow(Axis::Y)] {
            let mut mover = carried(grip, DVec3::ZERO, HELD + DVec3::Y * 4.0, FREE);
            let before = by(&mover);
            for direction in [DVec3::Y, DVec3::new(0.0, 0.999, 0.01).normalize()] {
                let origin = DVec3::new(12.0, -200.0, 60.0);
                mover.carry(Ray { origin, direction }, plain(FREE));
                assert_eq!(by(&mover), before, "{grip:?} {direction}");
            }
            let away = Ray {
                origin: HELD + DVec3::Z * 50.0 - DVec3::Y * 50.0,
                direction: DVec3::new(0.0, -0.7, 0.7).normalize(),
            };
            mover.carry(away, plain(FREE));
            assert_eq!(by(&mover), before, "{grip:?} behind the eye");
        }
    }

    #[test]
    fn letting_go_asks_once_and_putting_back_asks_nothing() {
        let to = HELD + DVec3::X * 8.0;
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        let command = mover.release();
        assert!(matches!(
            command,
            Some(KernelCommand::MoveBody { body: BODY, by }) if by == DVec3::X * 8.0
        ));
        assert!(mover.release().is_none());
        assert_eq!(
            offset(&mover, BODY),
            DVec3::X * 8.0,
            "it must not jump back"
        );

        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        mover.cancel();
        assert_eq!(offset(&mover, BODY), DVec3::ZERO);
        assert!(mover.release().is_none());

        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        assert!(mover.release().is_none(), "it went nowhere");
    }

    #[test]
    fn moves_add_up_until_each_is_answered() {
        let mut mover = Mover::default();
        shove(&mut mover, BODY, DVec3::X);
        shove(&mut mover, BODY, DVec3::Y * 2.0);
        shove(&mut mover, OTHER, DVec3::Z);
        assert_eq!(offset(&mover, BODY), DVec3::new(1.0, 2.0, 0.0));
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::Y * 2.0);
        assert_eq!(offset(&mover, OTHER), DVec3::Z);
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::ZERO);
        // Something else about the body changed.
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, OTHER), DVec3::Z);
    }

    #[test]
    fn a_move_typed_just_before_a_drag_counts_towards_where_the_drag_ends() {
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        shove(&mut mover, BODY, DVec3::X * 0.25);
        let camera = Camera::close_up();
        mover.carry(towards(&camera, HELD + DVec3::X * 3.0), plain(whole()));
        assert_eq!(offset(&mover, BODY), DVec3::X * 3.0);
    }

    #[test]
    fn a_refused_move_goes_back_and_says_why() {
        let mut mover = Mover::default();
        mover.hear(&refusal(BODY));
        assert_eq!(mover.failure(BODY), None, "that was about something else");
        shove(&mut mover, BODY, DVec3::X);
        mover.hear(&refusal(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::ZERO);
        assert_eq!(mover.failure(BODY), Some("Too far."));
        assert_eq!(mover.failure(OTHER), None, "it has nothing to do with that");
        shove(&mut mover, BODY, DVec3::Y);
        assert_eq!(mover.failure(BODY), None);
    }

    fn rebuilt(updated: &[BodyId], removed: &[BodyId]) -> KernelResult {
        let updated = updated.iter().map(|&body| {
            let KernelResult::MeshUpdate { mesh, contact, .. } = answer(body) else {
                unreachable!("a mesh");
            };
            Updated {
                body,
                mesh: *mesh,
                contact,
            }
        });
        KernelResult::Rebuilt {
            updated: updated.collect(),
            removed: removed.into(),
        }
    }

    #[test]
    fn undoing_something_does_not_answer_a_move_made_since() {
        let mut mover = Mover::default();
        shove(&mut mover, BODY, DVec3::X);
        mover.hear(&rebuilt(&[BODY], &[]));
        assert_eq!(offset(&mover, BODY), DVec3::X);
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::ZERO);
        shove(&mut mover, BODY, DVec3::X);
        mover.hear(&rebuilt(&[], &[BODY]));
        assert_eq!(offset(&mover, BODY), DVec3::ZERO, "it is not there to move");
    }

    #[test]
    fn a_body_that_changes_while_it_is_carried_is_let_go_of() {
        let to = HELD + DVec3::X * 8.0;
        let carried = || carried(Grip::Arrow(Axis::X), DVec3::ZERO, to, whole());
        for result in [rebuilt(&[BODY], &[]), rebuilt(&[], &[BODY])] {
            let mut mover = carried();
            mover.hear(&result);
            assert!(mover.carried().is_none());
        }
        let mut mover = carried();
        mover.hear(&rebuilt(&[OTHER], &[]));
        assert!(mover.carried().is_some());
    }

    #[test]
    fn a_body_is_shown_on_the_floor_before_the_kernel_has_put_it_there() {
        let mut mover = Mover::default();
        shove(&mut mover, BODY, DVec3::X);
        let command = mover.snap_to_floor(BODY, DVec3::Z * -7.5);
        assert_eq!(command, KernelCommand::SnapToFloor { body: BODY });
        shove(&mut mover, BODY, DVec3::Y);
        assert_eq!(offset(&mover, BODY), DVec3::new(1.0, 1.0, -7.5));
        // Each answer is for one of them, in turn.
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::new(0.0, 1.0, -7.5));
        mover.hear(&answer(BODY));
        assert_eq!(offset(&mover, BODY), DVec3::Y);
    }

    #[test]
    fn a_deleted_body_is_let_go_of() {
        let mut mover = carried(Grip::Arrow(Axis::X), DVec3::ZERO, HELD, whole());
        shove(&mut mover, BODY, DVec3::X);
        mover.hear(&KernelResult::BodyDeleted { body: BODY });
        assert_eq!(offset(&mover, BODY), DVec3::ZERO);
        assert!(mover.carried().is_none());
    }

    fn side(axis: Axis, end: End) -> Grip {
        let sizes = block(DVec3::ZERO);
        let side = sizes.sides.into_iter();
        let mut side = side.filter(|side| side.axis == axis && side.end == end);
        Grip::Size(Pull::Side(side.next().expect("a flat side")))
    }

    fn change(mover: &Mover) -> Option<Change> {
        mover.carried().expect("held").change
    }

    fn resize(axis: Axis, end: End, length: f64) -> Option<Change> {
        let size = Size::Along(axis, end);
        Some(Change::Resize {
            size,
            called: axis,
            length,
        })
    }

    #[test]
    fn a_side_follows_the_pointer_and_stops_on_whole_steps() {
        for axis in Axis::ALL {
            for end in End::ALL {
                let sizes = block(DVec3::ZERO);
                let before = Size::Along(axis, end).within(&sizes.own);
                let to = HELD + sizes.own.frame.outwards(axis, end) * 4.3;
                let pulled = carried(side(axis, end), DVec3::ZERO, to, whole());
                assert_eq!(change(&pulled), resize(axis, end, before + 4.0));
                let pulled = carried(side(axis, end), DVec3::ZERO, to, FREE);
                let Some(Change::Resize { length, .. }) = change(&pulled) else {
                    panic!("{:?}", change(&pulled));
                };
                assert!((length - before - 4.3).abs() < 1e-9);
            }
        }
        // The side itself comes to rest on a step, wherever the opposite one is.
        let hovering = DVec3::Z * 0.25;
        let to = HELD + DVec3::Z * 5.0;
        let pulled = carried(side(Axis::Z, End::Max), hovering, to, whole());
        assert_eq!(change(&pulled), resize(Axis::Z, End::Max, 14.75));
        let to = HELD - DVec3::Z * 0.2;
        let pulled = carried(side(Axis::Z, End::Min), hovering, to, whole());
        assert_eq!(change(&pulled), resize(Axis::Z, End::Min, 10.25));
        let back = carried(side(Axis::X, End::Max), DVec3::ZERO, HELD, whole());
        assert_eq!(change(&back), None, "it is as it was");
    }

    #[test]
    fn a_side_is_not_pushed_through_the_opposite_one_or_into_another_part() {
        let to = HELD - DVec3::X * 200.0;
        let pushed = carried(side(Axis::X, End::Max), DVec3::ZERO, to, whole());
        assert_eq!(change(&pushed), resize(Axis::X, End::Max, SIZE_LIMITS.0));
        let Grip::Size(Pull::Side(mut part)) = side(Axis::X, End::Max) else {
            unreachable!();
        };
        part.least = 17.5;
        let pushed = carried(Grip::Size(Pull::Side(part)), DVec3::ZERO, to, whole());
        assert_eq!(change(&pushed), resize(Axis::X, End::Max, 17.5));
    }

    #[test]
    fn a_side_is_not_pushed_further_than_what_stands_out_at_either_end() {
        let camera = Camera::close_up();
        for (ends, standing) in [
            ([0.0, 12.0], 12.0),
            ([12.0, 0.0], 12.0),
            ([5.0, 12.0], 17.0),
        ] {
            let mut sizes = block(DVec3::ZERO);
            for (own, standing) in sizes.own.standing_out.iter_mut().zip(ends) {
                own.x = standing;
            }
            let mut mover = Mover::default();
            let side = side(Axis::X, End::Max);
            mover.grab(BODY, side, &sizes, HELD, towards(&camera, HELD));
            let far = HELD - DVec3::X * 200.0;
            mover.carry(towards(&camera, far), plain(whole()));
            let least = standing + SIZE_LIMITS.0;
            assert_eq!(change(&mover), resize(Axis::X, End::Max, least));
        }
    }

    #[test]
    fn the_side_of_a_cylinder_changes_all_of_its_diameter() {
        // Upright it grows both ways, but lying down only up from what it lies on.
        for (about, axis, share) in [
            (Axis::Z, Axis::X, 2.0),
            (Axis::X, Axis::Y, 2.0),
            (Axis::X, Axis::Z, 1.0),
        ] {
            let Grip::Size(Pull::Side(mut part)) = side(axis, End::Max) else {
                unreachable!();
            };
            part.size = Size::Diameter(about);
            let before = part.size.within(&block(DVec3::ZERO).own);
            let to = HELD + axis.direction() * 3.1;
            let pulled = carried(Grip::Size(Pull::Side(part)), DVec3::ZERO, to, whole());
            let expected = Change::Resize {
                size: part.size,
                called: axis,
                length: before + f64::round(3.1 * share),
            };
            assert_eq!(change(&pulled), Some(expected));
        }
    }

    /// Pulls that side of a box at an angle this far straight out.
    fn pulled_at_an_angle(axis: Axis, end: End, by: f64, snap: Snap) -> Option<Change> {
        let turn = Rotation::new(Axis::Z, 30.0, None).expect("a turn");
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::new(30.0, 20.0, 10.25), Vec3::ONE);
        let contact = FloorContact::of(&mesh).expect("not empty");
        // As exact as from the kernel.
        mesh.own_reach = Some(contact.bounds);
        let (mesh, contact) = turn.apply(&mesh, &contact).expect("something is left");
        let sizes = Sizes::of(&mesh, &contact);
        let mut sides = sizes.sides.iter();
        let side = sides.find(|side| side.size == Size::Along(axis, end));
        let side = *side.expect("a flat side");
        let camera = Camera::close_up();
        let mut mover = Mover::default();
        let ray = towards(&camera, side.middle);
        let grip = Grip::Size(Pull::Side(side));
        mover.grab(BODY, grip, &sizes, side.middle, ray);
        let to = side.middle + side.outwards * by;
        mover.carry(towards(&camera, to), plain(snap));
        change(&mover)
    }

    #[test]
    fn a_side_at_an_angle_is_pulled_straight_out_in_whole_steps_of_its_size() {
        for (axis, before) in [(Axis::X, 30.0), (Axis::Y, 20.0)] {
            for end in End::ALL {
                for (snap, by) in [(whole(), 4.0), (FREE, 4.3)] {
                    let pulled = pulled_at_an_angle(axis, end, 4.3, snap);
                    let Some(Change::Resize { size, length, .. }) = pulled else {
                        panic!("{pulled:?}");
                    };
                    assert_eq!(size, Size::Along(axis, end));
                    assert!((length - before - by).abs() < 1e-4, "{length}");
                }
                assert_eq!(pulled_at_an_angle(axis, end, 0.0, whole()), None);
            }
        }
        // Its top still looks straight up, and so stops level with everything else.
        let pulled = pulled_at_an_angle(Axis::Z, End::Max, 4.3, whole());
        let Some(Change::Resize { length, .. }) = pulled else {
            panic!("{pulled:?}");
        };
        assert!((length - 15.0).abs() < 1e-4, "{length}");
    }

    #[test]
    fn a_corner_scales_the_whole_body_by_whole_percentages() {
        let camera = Camera::close_up();
        let sizes = block(DVec3::ZERO);
        let ends = [End::Max, End::Min, End::Max];
        let corner = sizes.own.corner(ends);
        assert_eq!(corner, DVec3::new(30.0, 0.0, 10.0));
        let pull = |factor: f64, snap: Snap| {
            let mut mover = Mover::default();
            let ray = towards(&camera, corner);
            mover.grab(BODY, Grip::Size(Pull::Corner(ends)), &sizes, corner, ray);
            mover.carry(towards(&camera, corner * factor), plain(snap));
            change(&mover)
        };
        for (factor, expected) in [(1.504, 1.5), (0.497, 0.5)] {
            let Some(Change::Scale(scaled)) = pull(factor, whole()) else {
                panic!("not scaled");
            };
            assert!((scaled - expected).abs() < 1e-12, "{scaled}");
            let Some(Change::Scale(scaled)) = pull(factor, FREE) else {
                panic!("not scaled");
            };
            assert!((scaled - factor).abs() < 1e-9, "{scaled}");
        }
        assert_eq!(pull(1.0, whole()), None);
        // Past the point that stays in place.
        assert_eq!(
            pull(-0.5, whole()),
            Some(Change::Scale(SIZE_LIMITS.0 / 10.0))
        );
    }

    #[test]
    fn a_size_typed_just_before_a_drag_counts_towards_where_the_drag_ends() {
        let camera = Camera::close_up();
        let mut mover = carried(side(Axis::X, End::Max), DVec3::ZERO, HELD, whole());
        let typed = resize(Axis::X, End::Max, 45.0).expect("a change");
        mover.ask(BODY, typed, &block(DVec3::ZERO), UNIT);
        assert_eq!(mover.pending(BODY), [typed]);
        mover.carry(towards(&camera, HELD + DVec3::X * 3.0), plain(whole()));
        let dragged = resize(Axis::X, End::Max, 48.0).expect("a change");
        assert_eq!(mover.pending(BODY), [typed, dragged]);
        assert!(mover.release().is_some());
        mover.hear(&answer(BODY));
        assert_eq!(mover.pending(BODY), [dragged]);
    }

    #[test]
    fn sizes_that_cannot_be_are_turned_down_in_the_unit_in_use() {
        let mut sizes = block(DVec3::ZERO);
        let refused = |change: Change, sizes: &Sizes| {
            let mut mover = Mover::default();
            let command = mover.ask(BODY, change, sizes, LengthUnit::Centimetre);
            assert_eq!(command, None, "{change:?}");
            assert_eq!(mover.pending(BODY), [], "it never shows");
            mover.failure(BODY).expect("a reason").to_owned()
        };
        let size = Size::Along(Axis::Y, End::Max);
        let resize = |length| Change::Resize {
            size,
            called: Axis::Y,
            length,
        };
        for length in [0.0, -5.0, 1e9] {
            let reason = refused(resize(length), &sizes);
            assert_eq!(reason, "Sizes can be from 0.001 cm to 10000 cm.");
        }
        for factor in [0.0, -1.0, 1e-4, 1e6] {
            assert!(refused(Change::Scale(factor), &sizes).starts_with("Sizes can be"));
        }
        // So steep that it would be higher than anything can be.
        let slope = Change::Slope(Slope {
            along: Axis::X,
            side: (Axis::Z, End::Max),
            degrees: 89.999_99,
        });
        assert!(refused(slope, &sizes).starts_with("Sizes can be"));
        for side in &mut sizes.sides {
            side.least = 15.0;
        }
        let reason = refused(resize(14.0), &sizes);
        assert_eq!(reason, "Another part of the object is in the way.");
        sizes.own.standing_out[1].y = 12.0;
        let reason = refused(resize(12.0), &sizes);
        assert_eq!(reason, "The part standing out takes 1.2 cm of that.");
        sizes.own.standing_out[0].y = 5.0;
        let reason = refused(resize(14.0), &sizes);
        assert_eq!(reason, "The parts standing out take 1.7 cm of that.");
    }
}
