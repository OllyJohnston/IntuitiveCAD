//! Sloping one end of a timber, from asking for that until it is kept or put back.

use glam::DVec3;

use crate::kernel::protocol::BodyId;
use crate::mover::nearest_on_line;
use crate::snap::Snap;
use crate::units::degrees;
use crate::viewport::changes::{Change, End};
use crate::viewport::frame::OwnBox;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::Ray;
use crate::viewport::timber::{Facing, Mitre, Slant, Timber};

/// What joins two pieces in a square corner, in degrees.
const USUAL: f64 = 45.0;
/// The steps, in degrees, that dragging goes in while snapping is on, and while it is off.
const STEP: f64 = 2.5;
const FINE_STEP: f64 = 0.1;
/// Angles closer together than this many degrees are the same.
const SAME: f64 = 1e-6;

/// One end of a body, as it is going to be.
#[derive(Clone, Copy, Debug)]
pub struct Mitring {
    pub body: BodyId,
    mitre: Mitre,
    /// How the end sloped before.
    was: Option<Slant>,
    held: Option<Held>,
}

/// The edge of the end being dragged along the timber.
#[derive(Clone, Copy, Debug)]
struct Held {
    short: Facing,
    /// Where the pointer took hold of it.
    from: DVec3,
    /// How far in it was from the full length by then.
    depth: f64,
    /// What to go back to.
    before: Mitre,
}

impl Mitring {
    /// Starts on the end that a face of a body is, if it is one. An end that is square yet slopes
    /// the same way as the other one, for the side of a frame, or else 45 degrees if there is room,
    /// with the short side towards the `eye`.
    pub fn start(body: BodyId, mesh: &Mesh, own: &OwnBox, face: u32, eye: DVec3) -> Option<Self> {
        let (along, end) = Timber::end_of(mesh, own, face)?;
        let timber = Timber::new(own, along);
        let was = timber.slant(end);
        let (short, degrees) = match (was, timber.slant(end.opposite())) {
            (Some(was), _) => (was.short, tidy(was.degrees())),
            (None, Some(other)) => {
                let wanted = tidy(other.degrees());
                (other.short, most_whole(&timber, end, other.short, wanted))
            }
            (None, None) => usual(&timber, own, end, eye),
        };
        let mitre = Mitre {
            along,
            end,
            short,
            degrees,
        };
        Some(Self {
            body,
            mitre,
            was,
            held: None,
        })
    }

    /// The end being mitred, and which side of it is to be the short one.
    pub fn mitre(&self) -> Mitre {
        self.mitre
    }

    /// Slopes the end by so many degrees, whether that is possible or not.
    pub fn set_cut(&mut self, degrees: f64) {
        self.mitre.degrees = degrees;
    }

    /// What this does to a body in a box of its own, unless it is as it was or cannot be.
    pub fn change(&self, own: &OwnBox) -> Option<Change> {
        let is_same = match self.was {
            Some(was) => {
                was.short == self.mitre.short && (was.degrees() - self.mitre.degrees).abs() < SAME
            }
            None => self.mitre.degrees == 0.0,
        };
        let is_possible = !is_same && self.objection(own).is_none();
        is_possible.then_some(Change::Mitre(self.mitre))
    }

    /// Why the end cannot slope like that, in words for the user.
    pub fn objection(&self, own: &OwnBox) -> Option<String> {
        let Mitre {
            along,
            end,
            short,
            degrees: cut,
        } = self.mitre;
        if !(0.0..90.0).contains(&cut) {
            return Some("A cut can be from 0° to less than 90°.".into());
        }
        let most = Timber::new(own, along).most_degrees(end, short);
        let most_shown = degrees((most * 100.0).floor() / 100.0);
        (cut > most + SAME).then(|| {
            format!("The object is too short for that. The most that fits is {most_shown}°.")
        })
    }

    /// Takes hold of the edge at a side near a point on it.
    pub fn grab(&mut self, short: Facing, own: &OwnBox, near: DVec3, ray: Ray) {
        let Mitre { along, end, .. } = self.mitre;
        let [now, square] = Timber::new(own, along).end_edge(end, short);
        let out = own.frame.outwards(along, end);
        self.held = Some(Held {
            short,
            from: nearest_on_line(near, out, ray).unwrap_or(near),
            depth: now.distance(square),
            before: self.mitre,
        });
    }

    pub fn is_held(&self) -> bool {
        self.held.is_some()
    }

    /// The side that is the short one, or is about to be.
    pub fn lit(&self) -> Facing {
        self.held.map_or(self.mitre.short, |held| held.short)
    }

    /// Follows the pointer along the timber, as far as there is room.
    pub fn drag(&mut self, ray: Ray, own: &OwnBox, snap: Snap) {
        let Mitre { along, end, .. } = self.mitre;
        let out = own.frame.outwards(along, end);
        let Some(held) = self.held else {
            return;
        };
        let Some(aimed_at) = nearest_on_line(held.from, out, ray) else {
            return;
        };
        let timber = Timber::new(own, along);
        let depth = held.depth - (aimed_at - held.from).dot(out);
        let cut = depth.atan2(timber.width(held.short.0)).to_degrees();
        let step = if snap.is_on { STEP } else { FINE_STEP };
        let most = timber.most_degrees(end, held.short);
        let steps = (cut / step).round().clamp(0.0, (most / step).floor());
        self.mitre.short = held.short;
        self.mitre.degrees = steps * step;
    }

    /// Makes the side that was clicked the short one, with the same angle.
    pub fn choose_held(&mut self) {
        if let Some(held) = self.held.take() {
            self.mitre.short = held.short;
        }
    }

    /// Lets go of the edge, where it is or where it was before.
    pub fn let_go(&mut self, put_back: bool) {
        if let Some(held) = self.held.take().filter(|_| put_back) {
            self.mitre = held.before;
        }
    }
}

/// Without what rounding left behind.
fn tidy(degrees: f64) -> f64 {
    (degrees * 1e9).round() / 1e9
}

/// As many degrees as wanted, or as many whole ones as fit.
fn most_whole(timber: &Timber, end: End, short: Facing, wanted: f64) -> f64 {
    let most = timber.most_degrees(end, short);
    if wanted <= most { wanted } else { most.floor() }
}

/// Across the wider way if that leaves enough, as for the side of a frame, or else the other.
fn usual(timber: &Timber, own: &OwnBox, end: End, eye: DVec3) -> (Facing, f64) {
    let mut across = timber.across();
    let upright = |axis| own.frame.direction(axis).z.abs();
    across.sort_by(|&a, &b| {
        let by_width = timber.width(b).total_cmp(&timber.width(a));
        by_width.then(upright(a).total_cmp(&upright(b)))
    });
    let ways = across.map(|axis| {
        let is_towards = own.frame.direction(axis).dot(eye - own.middle()) > 0.0;
        let side = if is_towards { End::Max } else { End::Min };
        let short = (axis, side);
        (short, most_whole(timber, end, short, USUAL))
    });
    let [wider, other] = ways;
    if other.1 > wider.1 { other } else { wider }
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::camera::Camera;
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::test_scene::block;

    const BODY: BodyId = BodyId(4);
    const EYE: DVec3 = DVec3::new(300.0, -400.0, 250.0);
    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    const NEAR: Facing = (Axis::Y, End::Min);
    const FAR: Facing = (Axis::Y, End::Max);
    const FREE: Snap = Snap {
        is_on: false,
        step: crate::snap::Step::Preset(1),
    };

    fn solid(size: [f64; 3]) -> (Mesh, OwnBox) {
        let mesh = block([[0.0; 3], size]);
        let own = OwnBox::of(&mesh, &FloorContact::of(&mesh).expect("not empty"));
        (mesh, own)
    }

    fn timber() -> (Mesh, OwnBox) {
        solid([200.0, 40.0, 20.0])
    }

    fn after(mesh: &Mesh, change: Change) -> (Mesh, OwnBox) {
        let contact = FloorContact::of(mesh).expect("not empty");
        let (mesh, contact) = change.apply(mesh, &contact).expect("possible");
        let own = OwnBox::of(&mesh, &contact);
        (mesh, own)
    }

    /// Starts on the end of a timber that looks along X.
    fn started((mesh, own): &(Mesh, OwnBox), end: End) -> Mitring {
        let is_it = |face: &u32| Timber::end_of(mesh, own, *face) == Some((Axis::X, end));
        let face = (0..6).find(is_it).expect("an end");
        Mitring::start(BODY, mesh, own, face, EYE).expect("can be mitred")
    }

    #[test]
    fn it_starts_with_the_usual_mitre_across_the_wider_way() {
        let timber = timber();
        let mitring = started(&timber, End::Max);
        let expected = Mitre {
            along: Axis::X,
            end: End::Max,
            // The eye is in front.
            short: NEAR,
            degrees: 45.0,
        };
        assert_eq!(mitring.mitre(), expected);
        assert_eq!(mitring.change(&timber.1), Some(Change::Mitre(expected)));
        assert_eq!(mitring.objection(&timber.1), None);
    }

    #[test]
    fn a_short_block_starts_with_whatever_fits() {
        // Just as long as it is wide, but not as high.
        let mitre = started(&solid([30.0, 30.0, 20.0]), End::Max).mitre();
        assert_eq!((mitre.short.0, mitre.degrees), (Axis::Z, 45.0));
        // Neither way leaves anything.
        let cube = solid([30.0; 3]);
        let mitring = started(&cube, End::Max);
        assert_eq!(
            (mitring.mitre().short, mitring.mitre().degrees),
            (NEAR, 44.0)
        );
        assert!(mitring.change(&cube.1).is_some());
    }

    #[test]
    fn the_second_end_starts_like_the_first() {
        let mut first = started(&timber(), End::Max);
        first.set_cut(30.0);
        let (mesh, own) = timber();
        let one_end = after(&mesh, first.change(&own).expect("new"));
        let second = started(&one_end, End::Min).mitre();
        assert_eq!((second.short, second.degrees), (NEAR, 30.0));
    }

    #[test]
    fn a_mitred_end_starts_as_it_is_and_only_a_difference_is_a_change() {
        let (mesh, own) = timber();
        let mitred = after(
            &mesh,
            started(&(mesh.clone(), own), End::Max)
                .change(&own)
                .expect("new"),
        );
        let mut again = started(&mitred, End::Max);
        assert_eq!((again.mitre().short, again.mitre().degrees), (NEAR, 45.0));
        assert_eq!(again.change(&mitred.1), None);
        again.set_cut(0.0);
        let square = again.change(&mitred.1).expect("a change");
        assert_eq!(after(&mitred.0, square).1, own);
        // A square end that stays square is none either.
        let mut plain = started(&timber(), End::Max);
        plain.set_cut(0.0);
        assert_eq!(plain.change(&own), None);
    }

    #[test]
    fn what_cannot_be_cut_says_why_and_changes_nothing() {
        let (mesh, own) = solid([60.0, 40.0, 20.0]);
        let mut mitring = started(&(mesh, own), End::Max);
        for (cut, reason) in [
            (
                60.0,
                "The object is too short for that. The most that fits is 56.3°.",
            ),
            (90.0, "A cut can be from 0° to less than 90°."),
            (-5.0, "A cut can be from 0° to less than 90°."),
        ] {
            mitring.set_cut(cut);
            assert_eq!(mitring.objection(&own).as_deref(), Some(reason));
            assert_eq!(mitring.change(&own), None);
        }
        mitring.set_cut(56.3);
        assert!(mitring.change(&own).is_some());
    }

    /// Drags the edge at a side so far out along the timber, to where the pointer is then.
    fn dragged(mitring: &mut Mitring, own: &OwnBox, side: Facing, by: f64, snap: Snap) {
        let camera = Camera::looking_at(
            DVec3::new(180.0, 20.0, 10.0),
            DVec3::new(20.0, -90.0, 260.0),
        );
        let place = Timber::new(own, Axis::X).end_edge(End::Max, side)[0];
        let towards = |point| {
            let pixel = camera.pixel_of(point, VIEWPORT).expect("in front");
            camera.ray(pixel, VIEWPORT)
        };
        mitring.grab(side, own, place, towards(place));
        mitring.drag(towards(place + DVec3::X * by), own, snap);
    }

    #[test]
    fn dragging_an_edge_back_slopes_the_end_that_way() {
        let (_, own) = timber();
        let mut mitring = started(&timber(), End::Max);
        mitring.set_cut(0.0);
        // As far as the timber is wide.
        dragged(&mut mitring, &own, FAR, -39.7, Snap::default());
        assert_eq!(
            (mitring.mitre().short, mitring.mitre().degrees),
            (FAR, 45.0)
        );
        dragged(&mut mitring, &own, FAR, -30.0, FREE);
        let exact = (30.0_f64 / 40.0).atan().to_degrees();
        assert!(
            (mitring.mitre().degrees - exact).abs() <= 0.05,
            "{mitring:?}"
        );
    }

    #[test]
    fn dragging_stops_where_the_end_is_square_and_where_there_is_no_room_left() {
        let (_, own) = solid([60.0, 40.0, 20.0]);
        let mut mitring = started(&solid([60.0, 40.0, 20.0]), End::Max);
        mitring.set_cut(0.0);
        dragged(&mut mitring, &own, NEAR, 25.0, Snap::default());
        assert_eq!(mitring.mitre().degrees, 0.0);
        dragged(&mut mitring, &own, NEAR, -300.0, Snap::default());
        assert_eq!(mitring.mitre().degrees, 55.0);
        assert_eq!(mitring.objection(&own), None);
    }

    #[test]
    fn a_click_on_another_edge_only_makes_that_side_the_short_one() {
        let (_, own) = timber();
        let mut mitring = started(&timber(), End::Max);
        dragged(&mut mitring, &own, FAR, 0.0, Snap::default());
        mitring.let_go(true);
        mitring.grab(
            FAR,
            &own,
            DVec3::X * 200.0,
            Ray {
                origin: EYE,
                direction: -DVec3::Z,
            },
        );
        assert_eq!(mitring.lit(), FAR);
        mitring.choose_held();
        assert_eq!(
            (mitring.mitre().short, mitring.mitre().degrees),
            (FAR, 45.0)
        );
        assert!(!mitring.is_held());
    }

    #[test]
    fn a_drag_that_is_put_back_leaves_everything_as_it_was() {
        let (_, own) = timber();
        let mut mitring = started(&timber(), End::Max);
        let before = mitring.mitre();
        dragged(&mut mitring, &own, FAR, -10.0, Snap::default());
        assert_ne!(mitring.mitre(), before);
        mitring.let_go(true);
        assert_eq!(mitring.mitre(), before);
    }
}
