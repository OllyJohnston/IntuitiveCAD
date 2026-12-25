//! Triangles with a square corner that are the same all along, and how steep the third side of one is.

use glam::DVec3;
use serde::{Deserialize, Serialize};

use super::axes::{Axis, WorkPlane};
use super::changes::{Change, End, Size};
use super::frame::OwnBox;
use super::mesh::Mesh;
use super::timber::{Facing, corners_of, long_edges};

/// Exact lengths that are closer than this many millimetres are the same.
const SAME: f64 = 1e-5;
/// The most that a saw is set to, in degrees. Past that, it takes less with another side held.
const MOST_CUT: f64 = 45.0;
/// How far past that, in degrees, only comes of rounding.
const ROUNDING: f64 = 1e-6;
const SQUARE: f64 = 90.0;
const NO_SUCH_ANGLE: &str = "The angle has to be between 0° and 90°.";
const NO_SUCH_CUT: &str = "The cut can be up to 45°. For a steeper slope, type the angle instead.";
/// What to say when there is no slope to set the angle of.
pub const NOT_A_WEDGE: &str = "Only a triangle with one square corner has an angle to set.";

/// A body in the shape of a triangle with one square corner, as it stands in a box of its own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Wedge {
    own: OwnBox,
    /// The two sides of the box that meet where the slope leaves it empty: first the one at the end
    /// of the side that is taken to be the bottom, and then the one across from that.
    empty: [Facing; 2],
}

/// How steep to make a slope.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Steepness {
    /// Its angle to the bottom side, inside the body, in degrees.
    Angle(f64),
    /// What a saw that reads nothing for a square cut is set to, in degrees.
    Cut(f64),
}

/// A new angle for the slope of a wedge. It says what is to stay as well, so that it comes to the
/// same angle whatever size that has by then.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
pub struct Slope {
    /// Which of the body's own axes the side that keeps its length goes along.
    pub along: Axis,
    /// The side that moves to make it steeper or flatter.
    pub side: Facing,
    /// Inside the body, from the side that keeps its length.
    pub degrees: f64,
}

impl Wedge {
    /// The one that a body is, if it is one.
    pub fn of(mesh: &Mesh, own: &OwnBox) -> Option<Self> {
        let corners = corners_of(mesh, own.frame, own.reach, [9, 6])?;
        let is_on = |corner: DVec3, (axis, end): Facing| {
            let axis = axis as usize;
            (corner[axis] - own.reach[end as usize][axis]).abs() < SAME
        };
        let in_corner_of_box = |corner: &DVec3| {
            let mut axes = Axis::ALL.into_iter();
            axes.all(|axis| End::ALL.into_iter().any(|end| is_on(*corner, (axis, end))))
        };
        if !corners.iter().all(in_corner_of_box) {
            return None;
        }
        // With six of the eight corners of the box taken, the slope is across from the other two.
        let mut edges = Axis::ALL
            .into_iter()
            .flat_map(|along| long_edges(WorkPlane::across(along).axes()));
        let is_empty = |sides: &[Facing; 2]| {
            let mut corners = corners.iter();
            !corners.any(|corner| sides.iter().all(|side| is_on(*corner, *side)))
        };
        let mut empty = edges.find(is_empty)?;
        // The bottom is the one that does not go up, or else the one that is most nearly along X.
        let called = own.frame.called();
        empty.sort_by_key(|(axis, _)| called[*axis as usize] as usize);
        Some(Self { own: *own, empty })
    }

    /// Which of the body's own axes the bottom side goes along, and which the one across from it.
    pub fn axes(&self) -> [Axis; 2] {
        self.empty.map(|(axis, _)| axis)
    }

    /// How long the bottom side is.
    pub fn bottom(&self) -> f64 {
        self.length(0)
    }

    fn length(&self, side: usize) -> f64 {
        let [min, max] = self.own.reach;
        (max - min)[self.empty[side].0 as usize]
    }

    /// The angle inside the body between the bottom side and the slope.
    pub fn degrees(&self) -> f64 {
        self.length(1).atan2(self.length(0)).to_degrees()
    }

    /// What the saw is set to, with the side held that needs the smaller setting.
    pub fn cut(&self) -> f64 {
        let degrees = self.degrees();
        degrees.min(SQUARE - degrees)
    }

    /// The edge along the body where the bottom side meets the slope.
    pub fn foot(&self) -> [DVec3; 2] {
        let [(bottom, end), (across, far)] = self.empty;
        let mut at = self.own.reach;
        for corner in &mut at {
            corner[bottom as usize] = self.own.reach[end as usize][bottom as usize];
            corner[across as usize] = self.own.reach[far.opposite() as usize][across as usize];
        }
        at.map(|corner| self.own.frame.to_world(corner))
    }

    /// How to make it this steep by moving the given end of the side across from the bottom, or else
    /// why that cannot be done, in words for the user.
    pub fn sloped(&self, to: Steepness, end: End) -> Result<Slope, &'static str> {
        let degrees = match to {
            Steepness::Angle(degrees) if degrees > 0.0 && degrees < SQUARE => degrees,
            Steepness::Angle(_) => return Err(NO_SUCH_ANGLE),
            Steepness::Cut(cut) if cut > 0.0 && cut <= MOST_CUT => {
                // The same side stays against the fence.
                if self.degrees() > MOST_CUT + ROUNDING {
                    SQUARE - cut
                } else {
                    cut
                }
            }
            Steepness::Cut(_) => return Err(NO_SUCH_CUT),
        };
        let [along, across] = self.axes();
        Ok(Slope {
            along,
            side: (across, end),
            degrees,
        })
    }
}

impl Slope {
    /// The new size that this comes to for a body in a box of its own.
    fn size(self, own: &OwnBox) -> (Size, f64) {
        let (axis, end) = self.side;
        let [min, max] = own.reach;
        let bottom = (max - min)[self.along as usize];
        let length = bottom * self.degrees.to_radians().tan();
        (Size::Stretched(axis, end), length)
    }

    /// The same as a change of size.
    pub fn as_resize(self, own: &OwnBox) -> Change {
        let (size, length) = self.size(own);
        let (called, _) = self.side;
        Change::Resize {
            size,
            called,
            length,
        }
    }

    /// The new size that this comes to for a body, if that has such a slope.
    pub fn applied(self, mesh: &Mesh, own: &OwnBox) -> Option<(Size, f64)> {
        let axes = Wedge::of(mesh.before_blends(), own)?.axes();
        let (across, _) = self.side;
        let is_there = axes.contains(&self.along) && axes.contains(&across) && across != self.along;
        is_there.then(|| self.size(own))
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::super::corners::Corner;
    use super::super::cuts::Cut;
    use super::super::floor_contact::FloorContact;
    use super::super::rotation::Rotation;
    use super::super::sizes::Sizes;
    use super::super::test_scene::{self, profiled};
    use super::super::timber::Mitre;
    use super::*;

    /// 40 mm deep along Y, 30 mm high, and upright at the far end.
    fn ramp() -> Mesh {
        test_scene::bodies().remove(4)
    }

    fn changed(mesh: &Mesh, change: Change) -> Mesh {
        let contact = FloorContact::of(mesh).expect("not empty");
        change.apply(mesh, &contact).expect("something is left").0
    }

    fn sizes_of(mesh: &Mesh) -> Sizes {
        Sizes::of(mesh, &FloorContact::of(mesh).expect("not empty"))
    }

    fn wedge_of(mesh: &Mesh) -> Wedge {
        sizes_of(mesh).wedge.expect("a wedge")
    }

    fn sloped(mesh: &Mesh, to: Steepness) -> Mesh {
        let change = sizes_of(mesh).sloped(to).expect("possible");
        changed(mesh, change)
    }

    fn lengths(mesh: &Mesh) -> [f64; 3] {
        let [min, max] = sizes_of(mesh).own.reach;
        (max - min).to_array()
    }

    fn turn(axis: Axis, degrees: f64) -> Change {
        Change::Rotate(Rotation::new(axis, degrees, None).expect("a turn"))
    }

    #[track_caller]
    fn assert_close(found: f64, expected: f64) {
        assert!((found - expected).abs() < 1e-9, "{found} not {expected}");
    }

    #[test]
    fn a_typed_angle_keeps_the_bottom_and_works_out_the_rest() {
        for (degrees, height, longest) in [
            (45.0, 40.0, 40.0 * 2.0_f64.sqrt()),
            (60.0, 40.0 * 3.0_f64.sqrt(), 80.0),
            (30.0, 40.0 / 3.0_f64.sqrt(), 80.0 / 3.0_f64.sqrt()),
        ] {
            let after = sloped(&ramp(), Steepness::Angle(degrees));
            for (found, expected) in lengths(&after).into_iter().zip([20.0, 40.0, height]) {
                assert_close(found, expected);
            }
            let edges = after.edges.iter().map(|edge| edge.length());
            assert_close(edges.fold(0.0, f64::max), longest);
            assert_close(wedge_of(&after).degrees(), degrees);
            let bounds = FloorContact::of(&after).expect("not empty").bounds;
            assert_eq!(bounds[0], DVec3::new(-90.0, 20.0, 0.0), "it stays put");
        }
    }

    #[test]
    fn a_typed_cut_keeps_the_same_side_on_the_fence() {
        for (before, cut, expected) in [
            (36.87, 30.0, 30.0),
            (53.13, 30.0, 60.0),
            // Either side will do, so the flatter one it is, however that was rounded.
            (45.0, 30.0, 30.0),
            (36.87, 45.0, 45.0),
            (53.13, 45.0, 45.0),
        ] {
            let ramp = sloped(&ramp(), Steepness::Angle(before));
            let after = wedge_of(&sloped(&ramp, Steepness::Cut(cut)));
            assert_close(after.degrees(), expected);
            assert_close(after.cut(), cut);
        }
    }

    #[test]
    fn the_cut_is_the_one_on_the_label_of_the_slope() {
        for degrees in [12.5, 36.87, 45.0, 53.13, 80.0] {
            let ramp = sloped(&ramp(), Steepness::Angle(degrees));
            let cuts = Cut::of(&ramp);
            assert!(!cuts.is_empty());
            for cut in cuts {
                assert!((wedge_of(&ramp).cut() - cut.setting).abs() < 1e-6);
            }
        }
    }

    #[test]
    fn an_angle_that_leaves_no_triangle_is_turned_down_with_a_reason() {
        let sizes = sizes_of(&ramp());
        for degrees in [0.0, 90.0, -5.0, 95.0, f64::NAN] {
            let reason = sizes.sloped(Steepness::Angle(degrees)).err();
            let expected = "The angle has to be between 0° and 90°.";
            assert_eq!(reason, Some(expected), "{degrees}");
        }
        for degrees in [0.0, -5.0, 45.1, 50.0] {
            let reason = sizes.sloped(Steepness::Cut(degrees)).err();
            let expected = "The cut can be up to 45°. For a steeper slope, type the angle instead.";
            assert_eq!(reason, Some(expected), "{degrees}");
        }
    }

    #[test]
    fn however_it_stands_the_side_that_is_most_nearly_level_is_the_bottom() {
        for (turns, bottom) in [
            (vec![], 40.0),
            (vec![turn(Axis::X, 20.0)], 40.0),
            (vec![turn(Axis::X, 90.0)], 30.0),
            // Upside down.
            (vec![turn(Axis::X, 180.0)], 40.0),
            (vec![turn(Axis::Z, 70.0)], 40.0),
            // Lying on its side, where the one that goes most nearly along X is.
            (vec![turn(Axis::Y, 90.0)], 30.0),
            (vec![turn(Axis::Y, 90.0), turn(Axis::Z, 90.0)], 40.0),
        ] {
            let ramp = turns
                .iter()
                .fold(ramp(), |mesh, turn| changed(&mesh, *turn));
            let wedge = wedge_of(&ramp);
            // Meshes are in single precision.
            assert!((wedge.bottom() - bottom).abs() < 1e-4, "{turns:?}");
            let expected = if bottom == 40.0 { 36.8699 } else { 53.1301 };
            assert!((wedge.degrees() - expected).abs() < 1e-3, "{turns:?}");
            // Its foot is one edge of the body, with that angle on the sides at either end.
            let corners = Corner::of(&ramp);
            for at in wedge.foot() {
                let is_there = |corner: &&Corner| corner.at.abs_diff_eq(at, 1e-4);
                let corner = corners.iter().find(is_there).expect("a corner there");
                assert!((corner.degrees() - expected).abs() < 1e-3, "{turns:?}");
            }
            let [from, to] = wedge.foot();
            assert!((from.distance(to) - 20.0).abs() < 1e-4);
            let after = wedge_of(&sloped(&ramp, Steepness::Angle(25.0)));
            assert!((after.bottom() - bottom).abs() < 1e-4, "{turns:?}");
            assert!((after.degrees() - 25.0).abs() < 1e-3, "{turns:?}");
        }
    }

    #[test]
    fn nothing_else_is_a_wedge() {
        let block = test_scene::block([[5.0, 6.0, 7.0], [10.0, 20.0, 30.0]]);
        let mitred = changed(
            &block,
            Change::Mitre(Mitre {
                along: Axis::Z,
                end: End::Max,
                short: (Axis::Y, End::Min),
                degrees: 45.0,
            }),
        );
        let rod = Mesh::rod([DVec3::ZERO, DVec3::Z * 25.0], 4.0, Vec3::ONE);
        let long = [0.0, 20.0];
        let no_square_corner = profiled([[0.0, 0.0], [40.0, 0.0], [20.0, 30.0]], long);
        // Two square corners, and two that are not.
        let blunt = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0], [30.0, 30.0]];
        let blunt = profiled(blunt, long);
        for mesh in [block, mitred, rod, no_square_corner, blunt] {
            assert_eq!(sizes_of(&mesh).wedge, None, "{:?}", mesh.edges);
            let slope = Slope {
                along: Axis::Y,
                side: (Axis::Z, End::Max),
                degrees: 45.0,
            };
            let contact = FloorContact::of(&mesh).expect("not empty");
            assert!(Change::Slope(slope).apply(&mesh, &contact).is_none());
        }
    }
}
