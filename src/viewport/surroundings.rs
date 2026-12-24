//! What is around a body that is being moved, which it goes to touch or line up with of its own
//! accord once it is near enough.

use glam::{DVec2, DVec3};

use super::camera::Camera;
use super::faces::{Body, Flat, FlatFace, Region, SAME, is_same_way};
use super::floor_contact::FloorContact;
use super::mesh::Mesh;

/// How much of a direction must be along the way a body can go for it to be pulled along by that.
const LEAST_SLOPE: f64 = 0.01;

/// How far a body would have to go, as a share of the furthest that it goes of its own accord.
pub type Share<'a> = &'a dyn Fn(DVec3) -> f64;

/// Measures that on screen, for a body held at this point that goes up to `reach` pixels. Going
/// into the screen looks shorter than it is, for the pointer as well.
pub fn share_on_screen(
    camera: &Camera,
    viewport: DVec2,
    held: DVec3,
    reach: f64,
) -> Option<impl Fn(DVec3) -> f64> {
    let pixels = camera.pixels_per_millimetre(held, viewport)?;
    Some(move |by: DVec3| {
        let along = |axis: usize| pixels[axis] * by[axis];
        (along(0) + along(1) + along(2)).length() / reach
    })
}

struct Neighbour<'a> {
    index: usize,
    body: Body<'a>,
    faces: Vec<FlatFace>,
}

pub struct Surroundings<'a> {
    moving: Body<'a>,
    faces: Vec<FlatFace>,
    /// Where the moving body is as it is shown.
    position: DVec3,
    others: Vec<Neighbour<'a>>,
}

/// Where a body was pulled to.
#[derive(Clone, Debug, PartialEq)]
pub struct Pulled {
    pub to: DVec3,
    /// The ways that it can still go without leaving what pulled it there.
    pub free: Vec<DVec3>,
}

/// A side of a body that is on the same plane as one of another body.
#[derive(Clone, Debug)]
pub struct InLine {
    /// The place of the other one in the list of bodies.
    pub other: usize,
    /// Which way both sides look.
    pub side: DVec3,
    /// The lines around them, on both bodies.
    pub outlines: Vec<[DVec3; 2]>,
}

/// Somewhere near that a body could go to.
struct Catch<'a> {
    /// Which way that is, of unit length, and how far.
    way: DVec3,
    distance: f64,
    /// The faces that would touch there, if that is what it is. It takes some area in common.
    touching: Option<[(&'a Body<'a>, &'a FlatFace); 2]>,
}

impl<'a> Catch<'a> {
    /// How to go `distance` along `normal`, when only these `ways` are possible.
    fn new(
        distance: f64,
        normal: DVec3,
        ways: &[DVec3],
        touching: Option<[(&'a Body<'a>, &'a FlatFace); 2]>,
    ) -> Option<Self> {
        let possible: DVec3 = ways.iter().map(|way| way * way.dot(normal)).sum();
        let slope = possible.length();
        (slope >= LEAST_SLOPE).then(|| Self {
            way: possible / slope,
            distance: distance / slope,
            touching,
        })
    }

    fn shift(&self) -> DVec3 {
        self.way * self.distance
    }
}

impl<'a> Surroundings<'a> {
    /// `others` come with their places in the list of bodies.
    pub fn new(
        (mesh, contact): (&'a Mesh, &FloorContact),
        position: DVec3,
        others: impl IntoIterator<Item = (usize, (&'a Mesh, &'a FloorContact))>,
    ) -> Self {
        // What is not known exactly cannot be met exactly either.
        let exact = |body: &Body<'_>| {
            let mut faces = body.flat_faces();
            faces.retain(|face| face.is_exact);
            faces
        };
        let moving = Body::new(mesh, contact.bounds);
        let others = others.into_iter().map(|(index, (mesh, contact))| {
            let body = Body::new(mesh, contact.bounds);
            Neighbour {
                index,
                faces: exact(&body),
                body,
            }
        });
        Self {
            faces: exact(&moving),
            moving,
            position,
            others: others.collect(),
        }
    }

    /// Finds what a body that was going to `wanted` is near enough to for it to go there instead.
    /// `ways` are the directions that it can go in, at right angles to each other.
    pub fn pull(&self, wanted: DVec3, ways: &[DVec3], share: Share<'_>) -> Option<Pulled> {
        let first = self.nearest_catch(wanted, ways, share)?;
        let to = wanted + first.shift();
        let free = match ways {
            // The other way to go on the same plane does not take it away again.
            [one, other] => vec![other * first.way.dot(*one) - one * first.way.dot(*other)],
            _ => Vec::new(),
        };
        Some(match self.nearest_catch(to, &free, share) {
            Some(second) => Pulled {
                to: to + second.shift(),
                free: Vec::new(),
            },
            None => Pulled { to, free },
        })
    }

    fn nearest_catch(&self, wanted: DVec3, ways: &[DVec3], share: Share<'_>) -> Option<Catch<'_>> {
        let by = wanted - self.position;
        let catches = self.catches(wanted, ways);
        let catches = catches.map(|catch| (share(catch.shift()), catch));
        let mut near: Vec<_> = catches.filter(|(share, _)| *share <= 1.0).collect();
        near.sort_by(|(a, _), (b, _)| a.total_cmp(b));
        near.into_iter().map(|(_, catch)| catch).find(|catch| {
            let faces = catch.touching;
            faces.is_none_or(|faces| share_area(faces, by + catch.shift()))
        })
    }

    /// All there is to go to from `wanted`, however far away.
    fn catches(&self, wanted: DVec3, ways: &[DVec3]) -> impl Iterator<Item = Catch<'_>> {
        let by = wanted - self.position;
        let floor = Catch::new(-wanted.z, DVec3::Z, ways, None);
        let others = self.others.iter();
        let faces = others.flat_map(|other| other.faces.iter().map(move |face| (other, face)));
        let pairs = faces.flat_map(|facing| self.faces.iter().map(move |face| (face, facing)));
        let bodies = pairs.filter_map(move |(face, (other, facing))| {
            let normal = face.normal;
            let height = face.height + by.dot(normal);
            if is_same_way(normal, facing.normal) {
                Catch::new(facing.height - height, normal, ways, None)
            } else if is_same_way(normal, -facing.normal) {
                let touching = [(&self.moving, face), (&other.body, facing)];
                Catch::new(-facing.height - height, normal, ways, Some(touching))
            } else {
                None
            }
        });
        floor.into_iter().chain(bodies)
    }

    /// The sides that are in line with another body, out of those that going one of these `ways`
    /// would have put there. Each is told of the nearest such body only.
    pub fn in_line(&self, ways: &[DVec3]) -> Vec<InLine> {
        let is_that_way = |face: &&FlatFace| {
            let mut slopes = ways.iter().map(|way| way.dot(face.normal).abs());
            slopes.any(|slope| slope >= LEAST_SLOPE)
        };
        let faces = self.faces.iter().filter(is_that_way);
        let in_line = faces.filter_map(|face| {
            let beside = |other: &&FlatFace| {
                is_same_way(face.normal, other.normal) && (face.height - other.height).abs() <= SAME
            };
            let lined_up = self.others.iter().filter_map(|other| {
                let beside = other.faces.iter().find(beside)?;
                Some((other, beside))
            });
            let gap = |other: &Neighbour<'_>| {
                let gap = self.moving.gap_to(&other.body);
                gap.max(DVec3::ZERO).length()
            };
            let nearest = lined_up.min_by(|(a, _), (b, _)| gap(a).total_cmp(&gap(b)));
            let (other, beside) = nearest?;
            let outlines = outline(&self.moving, face).chain(outline(&other.body, beside));
            Some(InLine {
                other: other.index,
                side: face.normal,
                outlines: outlines.collect(),
            })
        });
        in_line.collect()
    }
}

/// Whether two faces that look at each other will have some area in common once the first has gone
/// `by` this much, which puts them on the same plane.
fn share_area([(body, face), (other, facing)]: [(&Body<'_>, &FlatFace); 2], by: DVec3) -> bool {
    let flat = Flat::new(facing.normal, facing.height);
    let triangles = body.triangles_of(face);
    let moved = triangles.map(|corners| corners.map(|corner| corner + by));
    let ours = Region::new(moved, &flat);
    let theirs = Region::new(other.triangles_of(facing), &flat);
    let inset = body.inset_with(other);
    let is_over = |one: &Region, other: &Region| one.boundary_within(other, inset).next().is_some();
    is_over(&ours, &theirs) || is_over(&theirs, &ours)
}

fn outline(body: &Body<'_>, face: &FlatFace) -> impl Iterator<Item = [DVec3; 2]> {
    let flat = Flat::new(face.normal, face.height);
    let region = Region::new(body.triangles_of(face), &flat);
    let lines: Vec<_> = region.boundary().collect();
    lines
        .into_iter()
        .map(move |ends| ends.map(|end| flat.lift(end)))
}

#[cfg(test)]
mod tests {
    use glam::DMat3;

    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::changes::Change;
    use crate::viewport::joins::{self, Alignment};
    use crate::viewport::rotation::Rotation;
    use crate::viewport::sizes::position_of;
    use crate::viewport::test_scene::{Block, block};

    const X: DVec3 = DVec3::X;
    const Y: DVec3 = DVec3::Y;
    const Z: DVec3 = DVec3::Z;
    const REACH: f64 = 2.0;
    const FIRST: Block = [[0.0; 3], [30.0, 30.0, 20.0]];

    fn share(by: DVec3) -> f64 {
        by.length() / REACH
    }

    type Solid = (Mesh, FloorContact);

    fn solid(mesh: Mesh) -> Solid {
        let contact = FloorContact::of(&mesh).expect("not empty");
        (mesh, contact)
    }

    fn after(change: Change, (mesh, contact): &Solid) -> Solid {
        change.apply(mesh, contact).expect("possible")
    }

    fn around<'a>(moving: &'a Solid, others: &'a [Solid]) -> Surroundings<'a> {
        let place = position_of(&moving.0, &moving.1);
        let others = others
            .iter()
            .map(|(mesh, contact)| (mesh, contact))
            .enumerate();
        Surroundings::new((&moving.0, &moving.1), place, others)
    }

    /// Where a block goes that is first at `from`, and dragged to `to`.
    fn pulled(
        [from, size]: Block,
        others: &[Block],
        to: [f64; 3],
        ways: &[DVec3],
    ) -> Option<Pulled> {
        let others: Vec<_> = others.iter().map(|&other| solid(block(other))).collect();
        let moving = solid(block([from, size]));
        around(&moving, &others).pull(DVec3::from_array(to), ways, &share)
    }

    fn assert_at(pulled: Option<Pulled>, to: [f64; 3], free: &[DVec3]) {
        let pulled = pulled.expect("near enough");
        assert!(
            pulled.to.abs_diff_eq(DVec3::from_array(to), 1e-9),
            "{pulled:?}"
        );
        assert_eq!(pulled.free.len(), free.len(), "{pulled:?}");
        for (way, expected) in pulled.free.iter().zip(free) {
            assert!(way.dot(*expected).abs() > 1.0 - 1e-9, "{pulled:?}");
        }
    }

    #[test]
    fn near_is_as_far_as_it_looks_whichever_way_the_body_goes() {
        let viewport = DVec2::new(1280.0, 800.0);
        let held = DVec3::new(12.0, -8.0, 20.0);
        for eye in [
            [70.0, -80.0, 70.0],
            [15.0, -120.0, 40.0],
            [-90.0, 20.0, 30.0],
        ] {
            let camera = Camera::looking_at(DVec3::ZERO, DVec3::from_array(eye));
            let share = share_on_screen(&camera, viewport, held, 10.0).expect("in front");
            let at = |point| camera.pixel_of(point, viewport).expect("in front");
            for way in [X, Y, Z, (X + Y).normalize()] {
                let pixels = at(held + way).distance(at(held));
                let [near, far] = [8.0, 12.0].map(|wanted| share(way * wanted / pixels));
                assert!((0.7..0.9).contains(&near), "{eye:?} {way}: {near}");
                assert!((1.1..1.3).contains(&far), "{eye:?} {way}: {far}");
            }
        }
    }

    #[test]
    fn a_small_gap_or_overlap_closes_along_an_arrow() {
        let other = [[70.0, 5.0, 0.0], [20.0, 20.0, 20.0]];
        for x in [31.0, 30.4, 28.1, 31.99] {
            assert_at(
                pulled(other, &[FIRST], [x, 5.0, 0.0], &[X]),
                [30.0, 5.0, 0.0],
                &[],
            );
        }
        for x in [32.1, 27.9, 45.0] {
            assert_eq!(pulled(other, &[FIRST], [x, 5.0, 0.0], &[X]), None, "{x}");
        }
        // Nor do two bodies pull each other any other way than the one it goes.
        assert_eq!(pulled(other, &[FIRST], [50.0, 5.0, 0.0], &[X]), None);
    }

    #[test]
    fn a_body_that_would_pass_by_is_not_pulled_into_touching() {
        let beyond = [[70.0, 40.0, 0.0], [20.0, 20.0, 20.0]];
        assert_eq!(pulled(beyond, &[FIRST], [31.0, 40.0, 0.0], &[X]), None);
        // Meeting along an edge is not touching either.
        let beside = [[70.0, 30.0, 0.0], [20.0, 20.0, 20.0]];
        assert_eq!(pulled(beside, &[FIRST], [31.0, 30.0, 0.0], &[X]), None);
    }

    #[test]
    fn sides_line_up_however_far_away_the_other_body_is() {
        let far = [[200.0, 50.0, 0.0], [20.0, 20.0, 12.0]];
        assert_at(
            pulled(far, &[FIRST], [200.0, 1.3, 0.0], &[Y]),
            [200.0, 0.0, 0.0],
            &[],
        );
        assert_at(
            pulled(far, &[FIRST], [200.0, 9.2, 0.0], &[Y]),
            [200.0, 10.0, 0.0],
            &[],
        );
        assert_at(
            pulled(far, &[FIRST], [200.0, 50.0, 9.0], &[Z]),
            [200.0, 50.0, 8.0],
            &[],
        );
    }

    #[test]
    fn sliding_a_body_can_make_it_touch_and_line_up_at_once() {
        let other = [[70.0, 50.0, 0.0], [20.0, 20.0, 20.0]];
        let slide = |to| pulled(other, &[FIRST], to, &[X, Y]);
        assert_at(slide([31.0, 1.4, 0.0]), [30.0, 0.0, 0.0], &[]);
        assert_at(slide([30.3, 9.1, 0.0]), [30.0, 10.0, 0.0], &[]);
        assert_at(slide([31.0, 5.0, 0.0]), [30.0, 5.0, 0.0], &[Y]);
        assert_at(slide([50.0, 1.0, 0.0]), [50.0, 0.0, 0.0], &[X]);
        assert_eq!(slide([50.0, 5.0, 0.0]), None);
        let there = slide([31.0, 1.4, 0.0]).expect("near enough").to;
        let moving = solid(block([there.to_array(), other[1]]));
        let first = solid(block(FIRST));
        let joins = joins::between((&moving.0, &moving.1), (&first.0, &first.1));
        assert!(joins.iter().any(|join| join.is_touching()));
        assert!(matches!(joins::alignment(&joins), Some(Alignment::Partial)));
    }

    #[test]
    fn the_nearest_of_several_wins() {
        let others = [FIRST, [[31.5, 100.0, 0.0], [10.0, 10.0, 10.0]]];
        let moving = [[70.0, 5.0, 0.0], [20.0, 20.0, 20.0]];
        let to = |x: f64| pulled(moving, &others, [x, 5.0, 0.0], &[X]);
        assert_at(to(30.6), [30.0, 5.0, 0.0], &[]);
        assert_at(to(30.9), [31.5, 5.0, 0.0], &[]);
    }

    #[test]
    fn the_floor_pulls_like_any_other_surface() {
        let sunken = [[100.0, 0.0, -0.5], [20.0, 20.0, 12.0]];
        let moving = [[0.0, 0.0, 30.0], [20.0, 20.0, 20.0]];
        let to = |z: f64| pulled(moving, &[sunken], [0.0, 0.0, z], &[Z]);
        assert_at(to(0.2), [0.0; 3], &[]);
        assert_at(to(-0.1), [0.0; 3], &[]);
        assert_at(to(-0.4), [0.0, 0.0, -0.5], &[]);
        assert_eq!(to(5.0), None);
        // It makes no difference to a body that stays level.
        assert_eq!(pulled(moving, &[], [5.0, 5.0, 0.3], &[X, Y]), None);
    }

    #[test]
    fn a_pair_at_the_same_angle_comes_together_exactly() {
        let turn = Rotation::new(Axis::Z, 35.0, None).expect("a turn");
        let first = after(Change::Rotate(turn), &solid(block(FIRST)));
        let looks: DMat3 = turn.matrix();
        let moving = after(
            Change::Rotate(turn),
            &solid(block([[30.0, 0.0, 0.0], FIRST[1]])),
        );
        // Where it has to be to touch, which is not where turning it about its own middle left it.
        let faces = |solid: &Solid| {
            let body = Body::new(&solid.0, solid.1.bounds);
            let height = |way: DVec3| {
                let found = body
                    .flat_faces()
                    .into_iter()
                    .find(|face| is_same_way(face.normal, way));
                found.expect("a side").height
            };
            [height(looks * X), height(looks * -X)]
        };
        let gap = -faces(&moving)[1] - faces(&first)[0];
        let start = position_of(&moving.0, &moving.1);
        let to = start + looks * X * (1.2 - gap);
        for ways in [&[X][..], &[X, Y]] {
            let others = [first.clone()];
            let pulled = around(&moving, &others)
                .pull(to, ways, &share)
                .expect("near enough");
            let there = after(Change::Move(pulled.to - start), &moving);
            let joins = joins::between((&there.0, &there.1), (&first.0, &first.1));
            assert!(
                joins.iter().any(|join| join.is_touching()),
                "{ways:?} {pulled:?}"
            );
            assert!(
                pulled
                    .free
                    .iter()
                    .all(|way| way.dot(looks * X).abs() < 1e-9)
            );
        }
    }

    #[test]
    fn having_been_pulled_there_already_changes_nothing() {
        let first = solid(block(FIRST));
        let start = solid(block([[70.25, 50.75, 0.0], [20.0, 20.0, 20.0]]));
        let to = DVec3::new(31.1, 1.4, 0.0);
        let others = [first];
        let pulled = around(&start, &others).pull(to, &[X, Y], &share);
        let by = pulled.as_ref().expect("near enough").to - position_of(&start.0, &start.1);
        let shown = after(Change::Move(by), &start);
        let again = around(&shown, &others).pull(to, &[X, Y], &share);
        assert_at(again, pulled.expect("near enough").to.to_array(), &[]);
    }

    #[test]
    fn what_is_in_line_is_told_of_the_nearest_body_and_only_the_way_it_went() {
        let near = [[40.0, 60.0, 0.0], [10.0, 40.0, 10.0]];
        let far = [[300.0, 0.0, 0.0], [10.0, 10.0, 20.0]];
        let others = [far, FIRST, near].map(|other| solid(block(other)));
        let moving = solid(block([[60.0, 0.0, 0.0], [20.0, 20.0, 20.0]]));
        let surroundings = around(&moving, &others);
        let told = |ways: &[DVec3]| -> Vec<_> {
            let lines = surroundings.in_line(ways).into_iter();
            lines
                .map(|line| (line.other, line.side, line.outlines.len()))
                .collect()
        };
        assert_eq!(told(&[Y]), [(1, -Y, 8)]);
        assert_eq!(told(&[X]), []);
        assert_eq!(told(&[Z]).len(), 2, "top and bottom");
        assert!(told(&[Z]).iter().all(|line| line.0 == 1));
    }
}
