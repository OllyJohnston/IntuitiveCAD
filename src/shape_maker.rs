//! New boxes, cylinders and copies: their sizes, where they go, and the wait for the kernel to make
//! them.

use glam::{DVec3, Vec3};

use crate::kernel::protocol::{BodyId, KernelCommand, KernelResult};
use crate::units::LengthUnit;
use crate::viewport::axes::WorkPlane;
use crate::viewport::box_edges::edges_of;
use crate::viewport::mesh::Mesh;
use crate::workspace::Workspace;

/// How short and how long a side may be, in millimetres.
pub const SIZE_LIMITS: (f64, f64) = (0.01, 100_000.0);
/// What new bodies are made of, as linear RGB.
pub const PLAIN_COLOR: Vec3 = Vec3::new(0.38, 0.40, 0.44);

/// How much of the sheet's shorter side the first shape takes up.
const FIRST_SHARE: f64 = 0.1;
/// The leading figures that make a tidy length.
const TIDY: [f64; 5] = [1.0, 2.0, 2.5, 5.0, 10.0];

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShapeKind {
    Box,
    Cylinder,
}

/// The sizes to make the next shapes, in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sizes {
    /// Of a box, along X, Y and Z.
    pub sides: DVec3,
    /// Of a cylinder.
    pub diameter: f64,
    pub length: f64,
}

impl Sizes {
    /// Tidy sizes that suit a sheet.
    fn suiting(workspace: &Workspace) -> Self {
        let size = tidy(workspace.size.min_element() * FIRST_SHARE, workspace.unit);
        Self {
            sides: DVec3::splat(size),
            diameter: size,
            length: size,
        }
    }
}

/// The tidiest length close to one in millimetres.
pub fn tidy(length: f64, unit: LengthUnit) -> f64 {
    let in_unit = length / unit.millimetres();
    let magnitude = 10_f64.powf(in_unit.log10().floor());
    let apart = |figure: f64| (figure * magnitude / in_unit).ln().abs();
    let nearest = TIDY
        .into_iter()
        .min_by(|a, b| apart(*a).total_cmp(&apart(*b)));
    nearest.map_or(length, |figure| figure * magnitude * unit.millimetres())
}

/// A shape in its place. All lengths are in millimetres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Placed {
    Box {
        min: DVec3,
        size: DVec3,
    },
    Cylinder {
        /// The middle of the end that stands on the plane.
        base: DVec3,
        height: DVec3,
        radius: f64,
    },
}

impl Placed {
    /// Puts a shape on a plane, with one corner of a box or the middle of a cylinder at `point`. It
    /// stands on the floor, and comes out of an upright plane towards `eye`.
    pub fn new(kind: ShapeKind, sizes: Sizes, plane: WorkPlane, point: DVec3, eye: DVec3) -> Self {
        let normal = plane.normal().direction();
        let is_behind = plane != WorkPlane::XY && (eye - point).dot(normal) < 0.0;
        let outwards = if is_behind { -normal } else { normal };
        match kind {
            ShapeKind::Box => {
                let back = if is_behind {
                    normal * sizes.sides
                } else {
                    DVec3::ZERO
                };
                Self::Box {
                    min: point - back,
                    size: sizes.sides,
                }
            }
            ShapeKind::Cylinder => Self::Cylinder {
                base: point,
                height: outwards * sizes.length,
                radius: sizes.diameter / 2.0,
            },
        }
    }

    fn command(self, body: BodyId) -> KernelCommand {
        let color = PLAIN_COLOR;
        match self {
            Self::Box { min, size } => KernelCommand::CreateBox {
                body,
                min,
                size,
                color,
            },
            Self::Cylinder {
                base,
                height,
                radius,
            } => KernelCommand::CreateCylinder {
                body,
                base,
                height,
                radius,
                color,
            },
        }
    }

    /// Something to show until the real body is made, with a cylinder only roughly round.
    pub fn preview(self) -> Mesh {
        match self {
            Self::Box { min, size } => {
                let [x, y] = [DVec3::X * size.x, DVec3::Y * size.y];
                let outline = [min, min + x, min + x + y, min + y];
                let mut mesh = Mesh::prism(&outline, DVec3::Z * size.z, PLAIN_COLOR);
                mesh.edges = edges_of([min, min + size]).collect();
                mesh
            }
            Self::Cylinder {
                base,
                height,
                radius,
            } => Mesh::rod([base, base + height], radius, PLAIN_COLOR),
        }
    }
}

/// A body that has been asked for but is not there yet.
#[derive(Clone, Copy, Debug)]
struct Awaited {
    body: BodyId,
    /// What is being made, unless it is a copy.
    shape: Option<(ShapeKind, Placed)>,
}

/// What came of a shape that was asked for.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Outcome {
    Made(BodyId),
    Failed(ShapeKind),
}

#[derive(Debug)]
pub struct ShapeMaker {
    /// The last ones chosen, if any were.
    sizes: Option<Sizes>,
    next: BodyId,
    awaited: Option<Awaited>,
    /// Why the last shape could not be made, in words for the user.
    failure: Option<String>,
}

impl ShapeMaker {
    /// `next` is the first number that no body has yet.
    pub fn new(next: BodyId) -> Self {
        Self {
            sizes: None,
            next,
            awaited: None,
            failure: None,
        }
    }

    pub fn sizes(&self, workspace: &Workspace) -> Sizes {
        self.sizes.unwrap_or_else(|| Sizes::suiting(workspace))
    }

    pub fn resize(&mut self, sizes: Sizes) {
        self.sizes = Some(sizes);
        self.failure = None;
    }

    pub fn failure(&self) -> Option<&str> {
        self.failure.as_deref()
    }

    pub fn forget_failure(&mut self) {
        self.failure = None;
    }

    /// The shape being made, to show until it is there.
    pub fn awaited(&self) -> Option<Placed> {
        let (_, placed) = self.awaited?.shape?;
        Some(placed)
    }

    /// Works out what to ask of the kernel to make a shape, whose sizes are kept for the next.
    pub fn make(&mut self, kind: ShapeKind, sizes: Sizes, placed: Placed) -> KernelCommand {
        self.resize(sizes);
        placed.command(self.expect_body(Some((kind, placed))))
    }

    /// Numbers a body that is about to be asked for.
    fn expect_body(&mut self, shape: Option<(ShapeKind, Placed)>) -> BodyId {
        let body = self.next;
        self.next = BodyId(body.0 + 1);
        self.awaited = Some(Awaited { body, shape });
        body
    }

    /// Works out what to ask of the kernel to make another body like one that is there, unless
    /// there is one on its way.
    pub fn copy(&mut self, of: BodyId, by: DVec3) -> Option<KernelCommand> {
        if self.awaited.is_some() {
            return None;
        }
        let body = self.expect_body(None);
        Some(KernelCommand::DuplicateBody { body, of, by })
    }

    /// Numbers so many bodies that are about to be asked for all at once.
    pub fn number(&mut self, count: u32) -> Vec<BodyId> {
        let first = self.next.0;
        self.next = BodyId(first + count);
        (first..first + count).map(BodyId).collect()
    }

    /// Takes note of what the kernel has done, if it is about the body last asked for.
    pub fn hear(&mut self, result: &KernelResult) -> Option<Outcome> {
        let awaited = self.awaited?;
        match result {
            KernelResult::MeshUpdate { body, .. } if *body == awaited.body => {
                self.awaited = None;
                Some(Outcome::Made(awaited.body))
            }
            KernelResult::KernelError {
                body: Some(body),
                message,
                ..
            } if *body == awaited.body => {
                self.awaited = None;
                let (kind, _) = awaited.shape?;
                self.failure = Some(message.clone());
                Some(Outcome::Failed(kind))
            }
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::*;
    use crate::bodies::Bodies;
    use crate::kernel::modeler::Modeler;
    use crate::viewport::floor_contact::{FloorContact, Standing};

    const SIZES: Sizes = Sizes {
        sides: DVec3::new(40.0, 50.0, 30.0),
        diameter: 24.0,
        length: 60.0,
    };
    /// Well in front and to the right, as the opening view is.
    const EYE: DVec3 = DVec3::new(300.0, -400.0, 250.0);

    /// The box around the exact solid, and around what is shown until it is there.
    fn bounds(placed: Placed) -> [[DVec3; 2]; 2] {
        let mut bodies = Bodies::default();
        bodies.apply(
            Modeler::default().execute(placed.command(BodyId(1))),
            |_| (),
        );
        let preview = FloorContact::of(&placed.preview()).expect("not empty");
        [bodies.contacts()[0].bounds, preview.bounds]
    }

    #[track_caller]
    fn assert_spans(placed: Placed, min: [f64; 3], max: [f64; 3]) {
        for [low, high] in bounds(placed) {
            assert!(low.abs_diff_eq(min.into(), 1e-9), "{low} not {min:?}");
            assert!(high.abs_diff_eq(max.into(), 1e-9), "{high} not {max:?}");
        }
    }

    #[test]
    fn a_box_has_one_corner_at_the_pointer_and_comes_out_of_the_plane() {
        let place = |plane, point: [f64; 3], eye| {
            Placed::new(ShapeKind::Box, SIZES, plane, point.into(), eye)
        };
        let at = [10.0, -20.0, 0.0];
        for eye in [EYE, -EYE] {
            let placed = place(WorkPlane::XY, at, eye);
            assert_spans(placed, at, [50.0, 30.0, 30.0]);
        }
        let at = [10.0, 0.0, 5.0];
        let front = place(WorkPlane::XZ, at, EYE);
        assert_spans(front, [10.0, -50.0, 5.0], [50.0, 0.0, 35.0]);
        let back = place(WorkPlane::XZ, at, -EYE);
        assert_spans(back, at, [50.0, 50.0, 35.0]);
        let at = [0.0, 10.0, 5.0];
        let right = place(WorkPlane::YZ, at, EYE);
        assert_spans(right, at, [40.0, 60.0, 35.0]);
        let left = place(WorkPlane::YZ, at, -EYE);
        assert_spans(left, [-40.0, 10.0, 5.0], [0.0, 60.0, 35.0]);
    }

    #[test]
    fn a_cylinder_has_its_middle_at_the_pointer_and_comes_out_of_the_plane() {
        let place = |plane, point: [f64; 3], eye| {
            Placed::new(ShapeKind::Cylinder, SIZES, plane, point.into(), eye)
        };
        for eye in [EYE, -EYE] {
            let placed = place(WorkPlane::XY, [10.0, -20.0, 0.0], eye);
            assert_spans(placed, [-2.0, -32.0, 0.0], [22.0, -8.0, 60.0]);
        }
        let front = place(WorkPlane::XZ, [10.0, 0.0, 20.0], EYE);
        assert_spans(front, [-2.0, -60.0, 8.0], [22.0, 0.0, 32.0]);
        let right = place(WorkPlane::YZ, [0.0, 10.0, 20.0], EYE);
        assert_spans(right, [0.0, -2.0, 8.0], [60.0, 22.0, 32.0]);
    }

    #[test]
    fn a_new_shape_stands_exactly_on_the_floor() {
        for kind in [ShapeKind::Box, ShapeKind::Cylinder] {
            let point = DVec3::new(12.3, -4.5, 0.0);
            let placed = Placed::new(kind, SIZES, WorkPlane::XY, point, EYE);
            let mut bodies = Bodies::default();
            bodies.apply(
                Modeler::default().execute(placed.command(BodyId(1))),
                |_| (),
            );
            assert_eq!(bodies.contacts()[0].standing, Standing::Touching);
        }
    }

    #[test]
    fn a_cylinder_resting_on_the_floor_on_its_side_touches_it() {
        let point = DVec3::new(20.0, 0.0, 12.0);
        let placed = Placed::new(ShapeKind::Cylinder, SIZES, WorkPlane::XZ, point, EYE);
        let mut bodies = Bodies::default();
        bodies.apply(
            Modeler::default().execute(placed.command(BodyId(1))),
            |_| (),
        );
        let real = &bodies.contacts()[0];
        assert_eq!(real.standing, Standing::Touching);
        assert!(!real.outline.is_empty() && !real.corners.is_empty());
    }

    #[test]
    fn the_smallest_and_largest_sizes_can_be_made() {
        for length in [SIZE_LIMITS.0, SIZE_LIMITS.1] {
            let sizes = Sizes {
                sides: DVec3::splat(length),
                diameter: length,
                length,
            };
            for kind in [ShapeKind::Box, ShapeKind::Cylinder] {
                let placed = Placed::new(kind, sizes, WorkPlane::XY, DVec3::ZERO, EYE);
                let result = Modeler::default().execute(placed.command(BodyId(1)));
                let is_made = matches!(result, KernelResult::MeshUpdate { .. });
                assert!(is_made, "{kind:?} of {length}: {result:?}");
            }
        }
    }

    #[test]
    fn the_first_sizes_are_tidy_and_suit_the_sheet() {
        for (unit, side, expected) in [
            (LengthUnit::Millimetre, 250.0, 25.0),
            (LengthUnit::Centimetre, 250.0, 25.0),
            (LengthUnit::Millimetre, 300.0, 25.0),
            (LengthUnit::Metre, 4000.0, 500.0),
            (LengthUnit::Inch, 250.0, 25.4),
            (LengthUnit::Millimetre, 1.0, 0.1),
        ] {
            let workspace = Workspace {
                size: DVec2::new(side, side * 3.0),
                unit,
                ..Default::default()
            };
            let sizes = ShapeMaker::new(BodyId(0)).sizes(&workspace);
            let is_close = |length: f64| (length / expected - 1.0).abs() < 1e-9;
            assert!(is_close(sizes.sides.x), "{side} in {unit:?}: {sizes:?}");
            assert!(is_close(sizes.diameter) && is_close(sizes.length));
        }
    }

    #[test]
    fn sizes_are_kept_for_the_next_shape_and_every_body_gets_its_own_number() {
        let mut maker = ShapeMaker::new(BodyId(6));
        let placed = Placed::new(ShapeKind::Box, SIZES, WorkPlane::XY, DVec3::ZERO, EYE);
        let first = maker.make(ShapeKind::Box, SIZES, placed);
        let second = maker.make(ShapeKind::Box, SIZES, placed);
        assert_eq!(first.body(), Some(BodyId(6)));
        assert_eq!(second.body(), Some(BodyId(7)));
        assert_eq!(maker.sizes(&Workspace::default()), SIZES);
    }

    #[test]
    fn a_shape_is_awaited_until_the_kernel_has_made_that_very_one() {
        let mut maker = ShapeMaker::new(BodyId(6));
        let placed = Placed::new(ShapeKind::Box, SIZES, WorkPlane::XY, DVec3::ZERO, EYE);
        let command = maker.make(ShapeKind::Box, SIZES, placed);
        let mut modeler = Modeler::default();
        let other = modeler.execute(placed.command(BodyId(2)));
        assert_eq!(maker.hear(&other), None);
        assert_eq!(maker.awaited(), Some(placed));
        let made = maker.hear(&modeler.execute(command));
        assert_eq!(made, Some(Outcome::Made(BodyId(6))));
        assert_eq!(maker.awaited(), None);
    }

    #[test]
    fn a_copy_is_waited_for_before_there_can_be_another() {
        let mut maker = ShapeMaker::new(BodyId(6));
        let mut modeler = Modeler::default();
        let placed = Placed::new(ShapeKind::Box, SIZES, WorkPlane::XY, DVec3::ZERO, EYE);
        let made = modeler.execute(maker.make(ShapeKind::Box, SIZES, placed));
        maker.hear(&made);
        for expected in [BodyId(7), BodyId(8)] {
            let command = maker.copy(BodyId(6), DVec3::X * 50.0).expect("a copy");
            assert_eq!(command.body(), Some(expected));
            // It would go to the very same place, as this one is not there to be seen yet.
            assert_eq!(maker.copy(BodyId(6), DVec3::X * 50.0), None);
            assert_eq!(maker.awaited(), None, "there is nothing to show");
            let made = maker.hear(&modeler.execute(command));
            assert_eq!(made, Some(Outcome::Made(expected)));
        }
        let gone = maker.copy(BodyId(77), DVec3::X).expect("a copy");
        assert_eq!(
            maker.hear(&modeler.execute(gone)),
            None,
            "no tool to bring back"
        );
        assert!(maker.copy(BodyId(6), DVec3::X).is_some());
        // A whole row does not have to wait for that.
        assert_eq!(maker.number(2), [BodyId(11), BodyId(12)]);
        assert_eq!(maker.number(1), [BodyId(13)]);
    }

    #[test]
    fn a_shape_that_cannot_be_made_says_why_until_its_sizes_change() {
        let mut maker = ShapeMaker::new(BodyId(6));
        let flat = Sizes {
            sides: DVec3::new(10.0, 10.0, 0.0),
            ..SIZES
        };
        let placed = Placed::new(ShapeKind::Box, flat, WorkPlane::XY, DVec3::ZERO, EYE);
        let command = maker.make(ShapeKind::Box, flat, placed);
        let failed = maker.hear(&Modeler::default().execute(command));
        assert_eq!(failed, Some(Outcome::Failed(ShapeKind::Box)));
        assert_eq!(maker.awaited(), None);
        assert!(maker.failure().is_some_and(|reason| !reason.is_empty()));
        maker.resize(SIZES);
        assert_eq!(maker.failure(), None);
    }
}
