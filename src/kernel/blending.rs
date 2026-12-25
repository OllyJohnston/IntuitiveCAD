//! Rounding and bevelling edges, so that they keep their size whatever else becomes of the body.

use std::collections::HashSet;
use std::rc::Rc;

use cadrum::Error;

use super::shape::{Outcome, Shape, check_length, explain};
use super::tessellator::{DETAIL, borders_of};
use crate::viewport::blends::{self, Blend, Blending};
use crate::viewport::mesh::Mesh;

const NO_EDGE: &str = "That edge is no longer there.";
const TOO_LARGE: &str = "That is too large for these edges.";
const NO_ROOM: &str = "There would be no room left for its rounded or bevelled edges.";
/// How much further than before, in millimetres, a body may seem to reach.
const SLACK: f64 = 1e-3;

/// What a body was before any of its edges were rounded or bevelled, and what was done to those.
#[derive(Clone)]
pub struct Blended {
    pub sharp: Rc<Shape>,
    blends: Vec<Blending>,
}

impl Blended {
    /// The same edges on a body that is only somewhere else, or `factor` times as big.
    pub fn on(&self, sharp: Shape, factor: f64) -> Self {
        let blends = self.blends.iter().map(|blending| Blending {
            size: blending.size * factor,
            ..blending.clone()
        });
        Self {
            sharp: Rc::new(sharp),
            blends: blends.collect(),
        }
    }
}

impl Shape {
    /// Rounds edges by the numbers that they have now.
    pub fn fillet(&self, edges: &[u32], radius: f64) -> Outcome<Self> {
        let borders = borders_of(self);
        let edges = edges.iter();
        let edges = edges.map(|&edge| blends::ref_to(&borders, edge).ok_or(NO_EDGE));
        self.blend(&Blending {
            edges: edges.collect::<Result<_, _>>()?,
            blend: Blend::Round,
            size: radius,
        })
    }

    pub fn blend(&self, blending: &Blending) -> Outcome<Self> {
        let shape = self.with_blend(blending)?;
        let mut blended = self.blended.clone().unwrap_or_else(|| Blended {
            sharp: Rc::new(self.same()),
            blends: Vec::new(),
        });
        blended.blends.push(blending.clone());
        Ok(Self {
            blended: Some(blended),
            ..shape
        })
    }

    /// Changes the body as it was with all of its edges sharp, and then rounds and bevels those again.
    pub fn on_sharp(&self, change: impl FnOnce(&Self) -> Outcome<Self>) -> Outcome<Self> {
        let Some(blended) = &self.blended else {
            return change(self);
        };
        let changed = change(&blended.sharp)?;
        let mut blends = blended.blends.iter();
        blends.try_fold(changed, |shape, blending| {
            shape.blend(blending).map_err(|reason| {
                log::debug!(reason; "Edges could not be blended again");
                NO_ROOM.into()
            })
        })
    }

    fn with_blend(&self, blending: &Blending) -> Outcome<Self> {
        let &Blending { blend, size, .. } = blending;
        check_length(size)?;
        if blending.edges.is_empty() {
            return Err("No edges were chosen.".into());
        }
        let borders = borders_of(self);
        let edges = blending.edges.iter();
        let edges = edges.map(|&at| blends::edge_at(&borders, at).ok_or(NO_EDGE));
        let edges = edges.collect::<Result<Vec<_>, _>>()?;
        if size > blends::most(&borders, &edges, blend) {
            return Err(TOO_LARGE.into());
        }
        let edges = edges.iter().map(|edge| self.edge(edge.number));
        let edges = edges.collect::<Outcome<Vec<_>>>()?;
        let solid = match blend {
            Blend::Round => self.solid.fillet_edges(size, edges),
            Blend::Bevel => self.solid.chamfer_edges(size, edges),
        };
        let solid = solid.map_err(|error| match error {
            Error::Fillet(_) | Error::Chamfer(_) => TOO_LARGE.into(),
            error => explain(error),
        })?;
        let shape = self.becomes(solid);
        let kept: HashSet<_> = shape.names.faces.values().collect();
        // It may have taken all of a face away and still come out as something.
        if !self.names.faces.values().all(|face| kept.contains(face)) {
            return Err(TOO_LARGE.into());
        }
        Ok(shape)
    }

    /// Checks that a body with blended edges is a proper one, by how it is drawn. The library can go
    /// wrong without saying so.
    pub fn check_blends(&self, mesh: &Mesh) -> Outcome<()> {
        let (Some(sharp), Some(reach)) = (&mesh.sharp, mesh.reach) else {
            return Ok(());
        };
        let [low, high] = sharp.contact.bounds;
        let is_inside = reach[0].cmpge(low - SLACK).all() && reach[1].cmple(high + SLACK).all();
        // As seen from close by, or little would be left of the difference.
        let from = low.midpoint(high);
        let volume: f64 = mesh
            .triangles()
            .map(|corners| corners.map(|corner| corner - from))
            .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
            .sum();
        let is_closed = (volume - self.solid.volume()).abs()
            <= self.solid.area() * (DETAIL.deflection_linear + SLACK);
        if is_inside && is_closed {
            return Ok(());
        }
        log::warn!(is_inside, is_closed; "Blended body came out wrong");
        Err(TOO_LARGE.into())
    }
}

#[cfg(test)]
mod tests {
    use std::f64::consts::PI;

    use cadrum::SurfaceKind;
    use glam::DVec3;

    use super::super::protocol::Boolean;
    use super::super::shape::test_support::*;
    use super::super::tessellator::mesh_of;
    use super::*;
    use crate::viewport::axes::Axis;
    use crate::viewport::blends::{Border, EdgeRef, flat_edges};
    use crate::viewport::changes::{End, Size};
    use crate::viewport::finish::{Coat, Material};
    use crate::viewport::rotation::Rotation;

    const SIZE: DVec3 = DVec3::new(100.0, 40.0, 20.0);

    fn board() -> Shape {
        Shape::cuboid(DVec3::ZERO, SIZE, GREY).expect("a good box")
    }

    /// The edges whose middle passes a test, by name.
    fn edges(shape: &Shape, passes: impl Fn(DVec3) -> bool) -> Vec<EdgeRef> {
        let borders = borders_of(shape);
        let chosen = flat_edges(&borders).filter(|edge| passes(edge.middle()));
        let names = chosen.map(|edge| blends::ref_to(&borders, edge.number));
        names.collect::<Option<_>>().expect("all have names")
    }

    fn front(middle: DVec3) -> bool {
        middle.y == 0.0 && middle.z == SIZE.z
    }

    fn blending(edges: Vec<EdgeRef>, blend: Blend, size: f64) -> Blending {
        Blending { edges, blend, size }
    }

    fn blended(shape: &Shape, blend: Blend, size: f64, on: impl Fn(DVec3) -> bool) -> Shape {
        let blended = shape.blend(&blending(edges(shape, on), blend, size));
        let blended = blended.unwrap_or_else(|why| panic!("{blend:?} {size}: {why}"));
        let mesh = mesh_of(&blended).expect("can be drawn");
        assert_eq!(blended.check_blends(&mesh), Ok(()), "{blend:?} {size}");
        blended
    }

    fn assert_volume(shape: &Shape, expected: f64) {
        let volume = shape.solid.volume();
        let is_same = (volume - expected).abs() < expected * 1e-9;
        assert!(is_same, "{volume} instead of {expected}");
    }

    fn radii(shape: &Shape) -> Vec<f64> {
        let surfaces = shape.solid.iter_face().filter_map(|face| face.surface());
        let mut radii: Vec<_> = surfaces
            .filter_map(|surface| match surface.kind {
                SurfaceKind::Cylinder { radius } => Some((radius * 1e6).round() / 1e6),
                _ => None,
            })
            .collect();
        radii.sort_by(f64::total_cmp);
        radii
    }

    /// What a square edge loses for each millimetre of its length.
    fn lost(blend: Blend, size: f64) -> f64 {
        match blend {
            Blend::Round => size * size * (1.0 - PI / 4.0),
            Blend::Bevel => size * size / 2.0,
        }
    }

    #[test]
    fn one_edge_can_go_until_nothing_is_left_of_a_face_beside_it() {
        for blend in Blend::ALL {
            for size in [0.01, 5.0, 19.99] {
                let shape = blended(&board(), blend, size, front);
                assert_volume(&shape, 80_000.0 - 100.0 * lost(blend, size));
                assert_eq!(shape.names.faces.len(), 7, "{blend:?} {size}");
            }
            for size in [0.0, 20.0, 25.0, f64::NAN] {
                let refused = board().blend(&blending(edges(&board(), front), blend, size));
                assert!(refused.is_err(), "{blend:?} {size}");
            }
        }
    }

    #[test]
    fn all_the_edges_of_a_box_can_go_half_way_and_no_further() {
        let all = |_| true;
        for blend in Blend::ALL {
            let shape = blended(&board(), blend, 9.9, all);
            // Six sides, twelve edges and eight corners.
            assert_eq!(shape.names.faces.len(), 26, "{blend:?}");
            // This once came out larger than the box, without a word from the library.
            let refused = board().blend(&blending(edges(&board(), all), blend, 19.9));
            assert_eq!(refused.err().as_deref(), Some(TOO_LARGE), "{blend:?}");
        }
    }

    #[test]
    fn a_wedge_can_be_blended_as_far_as_its_angle_leaves_room_for() {
        let outline = [[0.0, 0.0], [40.0, 0.0], [40.0, 30.0]].map(|[x, z]| DVec3::new(x, 0.0, z));
        let wedge = Shape::prism(&outline, DVec3::Y * 20.0, GREY).expect("a good wedge");
        let tip = |middle: DVec3| middle.x == 0.0;
        let borders = borders_of(&wedge);
        let edge: Vec<_> = flat_edges(&borders)
            .filter(|edge| tip(edge.middle()))
            .collect();
        // Half of the tip has a tangent of a third.
        for (blend, expected) in [(Blend::Round, 40.0 / 3.0), (Blend::Bevel, 40.0)] {
            let most = blends::most(&borders, &edge, blend);
            assert!((most - expected).abs() < 0.01, "{blend:?} {most}");
            blended(&wedge, blend, most - 0.01, tip);
        }
        assert_volume(&blended(&wedge, Blend::Bevel, 10.0, tip), 12_000.0 - 600.0);
    }

    #[test]
    fn the_inside_corner_of_a_bracket_is_filled_in() {
        let upright = DVec3::new(10.0, 40.0, 50.0);
        let upright = Shape::cuboid(DVec3::Z * 20.0, upright, GREY).expect("a good box");
        let bracket = board().combine(&[&upright], Boolean::Union);
        let bracket = bracket.expect("they touch");
        let inside = |middle: DVec3| middle.x == 10.0 && middle.z == 20.0;
        for blend in Blend::ALL {
            let filled = blended(&bracket, blend, 8.0, inside);
            assert_volume(&filled, 100_000.0 + 40.0 * lost(blend, 8.0));
        }
    }

    fn resized(shape: &Shape, axis: Axis, end: End, length: f64) -> Shape {
        let resized = shape.resize(&shape.own_box(), Size::Along(axis, end), length);
        resized.unwrap_or_else(|why| panic!("{axis:?} {end:?}: {why}"))
    }

    #[test]
    fn every_side_can_still_be_moved_and_the_edge_stays_its_size() {
        for blend in Blend::ALL {
            let shape = blended(&board(), blend, 5.0, front);
            for (index, axis) in Axis::ALL.into_iter().enumerate() {
                for end in End::ALL {
                    let resized = resized(&shape, axis, end, 60.0);
                    let mut size = SIZE;
                    size[index] = 60.0;
                    let [min, max] = resized.reach();
                    assert!((max - min).abs_diff_eq(size, 1e-6), "{axis:?} {end:?}");
                    let lost = size.x * lost(blend, 5.0);
                    assert_volume(&resized, size.element_product() - lost);
                    // Nothing has a new number.
                    let numbers = |shape: &Shape| {
                        let mut numbers: Vec<_> = shape.names.faces.values().copied().collect();
                        numbers.sort_unstable();
                        numbers
                    };
                    assert_eq!(numbers(&resized), numbers(&shape));
                }
            }
            let refused = shape.resize(&shape.own_box(), Size::Along(Axis::Z, End::Max), 4.0);
            assert_eq!(refused.err().as_deref(), Some(NO_ROOM));
        }
    }

    #[test]
    fn it_stays_so_after_moving_turning_scaling_and_copying() {
        let shape = blended(&board(), Blend::Round, 5.0, front);
        let turn = Rotation {
            axis: Axis::X,
            degrees: 30.0,
            pivot: None,
        };
        let by = DVec3::new(7.0, -90.0, 3.0);
        let turned = shape.rotated(turn).expect("turned");
        let moved = turned.moved_by(by).expect("moved");
        let copy = moved.duplicate(by).expect("copied");
        let bounds = copy.reach();
        let scaled = copy.scaled(bounds, bounds[0], 2.0).expect("scaled");
        for (shape, factor) in [
            (shape, 1.0),
            (turned, 1.0),
            (moved, 1.0),
            (copy, 1.0),
            (scaled, 2.0),
        ] {
            assert_eq!(radii(&shape), [5.0 * factor]);
            let own = shape.own_box();
            let [min, max] = own.reach;
            assert!((max - min).abs_diff_eq(SIZE * factor, 1e-6));
            let after = resized(&shape, Axis::Y, End::Min, 70.0);
            assert_eq!(radii(&after), [5.0 * factor]);
            let volume = 100.0 * factor * (70.0 * 20.0 * factor - lost(Blend::Round, 5.0 * factor));
            assert_volume(&after, volume);
            // The far side has not moved.
            let far = |own: &crate::viewport::frame::OwnBox| own.corner([End::Max; 3]);
            assert!(far(&after.own_box()).abs_diff_eq(far(&own), 1e-6));
        }
    }

    #[test]
    fn edges_blended_one_after_the_other_all_come_back() {
        let first = blended(&board(), Blend::Bevel, 5.0, front);
        // An edge of the bevel itself, and one that ends at it.
        let second = blended(&first, Blend::Round, 1.0, |at| at.y == 0.0 && at.z == 15.0);
        let third = blended(&second, Blend::Round, 3.0, |at| {
            at.y == 40.0 && at.z == 20.0
        });
        let faces = third.names.faces.len();
        assert_eq!(faces, 9);
        assert_eq!(radii(&third), [1.0, 3.0]);
        let longer = resized(&third, Axis::X, End::Max, 150.0);
        let higher = resized(&longer, Axis::Z, End::Max, 30.0);
        assert_eq!(radii(&higher), [1.0, 3.0]);
        assert_eq!(higher.names.faces.len(), faces);
    }

    #[test]
    fn edges_that_meet_can_be_blended_in_turn() {
        for blend in Blend::ALL {
            let top = blended(&board(), blend, 4.0, front);
            // What is left of the edge starts where the bevel ends.
            for size in [2.0, 3.9] {
                let both = blended(&top, blend, size, |at| at.x == 100.0 && at.y == 0.0);
                assert!(both.solid.volume() < top.solid.volume(), "{blend:?} {size}");
            }
        }
    }

    #[test]
    fn only_the_new_surface_is_outlined() {
        let board = board();
        let size = 5.0;
        for (blend, end) in [(Blend::Round, PI / 2.0), (Blend::Bevel, 2.0_f64.sqrt())] {
            let now = borders_of(&blended(&board, blend, size, front));
            let before = borders_of(&board);
            let lines = blends::around_new(&before, &now).flat_map(Border::pieces);
            let length: f64 = lines.map(|[from, to]| from.distance(to)).sum();
            let expected = 2.0 * (SIZE.x + end * size);
            assert!((length - expected).abs() < 0.1, "{blend:?}: {length}");
        }
    }

    #[test]
    fn a_surface_from_before_is_not_outlined_again() {
        let rounded = blended(&board(), Blend::Round, 5.0, front);
        let end = |middle: DVec3| middle.x == SIZE.x && middle.z == SIZE.z;
        let now = borders_of(&blended(&rounded, Blend::Bevel, 3.0, end));
        let before = borders_of(&rounded);
        let mut lines = blends::around_new(&before, &now).flat_map(Border::pieces);
        // The rounding goes on along X, only not quite as far.
        assert!(lines.all(|[from, to]| (from.x - to.x).abs() < SIZE.x / 2.0));
    }

    #[test]
    fn a_new_side_is_made_of_what_the_body_is() {
        let oak = Coat {
            material: Material::Oak,
            along: Axis::X,
            called: Axis::X,
        };
        let coated = |shape: &Shape| shape.coated(&shape.own_box(), oak).expect("coated");
        for blend in Blend::ALL {
            let before = blended(&coated(&board()), blend, 5.0, front);
            let after = coated(&blended(&board(), blend, 5.0, front));
            for shape in [before, after] {
                assert_eq!(shape.finishes.len(), 7, "{blend:?}");
                assert!(shape.is_of_a_piece());
                let resized = resized(&shape, Axis::X, End::Max, 60.0);
                assert_eq!(resized.finishes.len(), 7);
            }
        }
    }
}
