//! Bodies with several equal sides all round, which they stay when they get another size.

use std::collections::HashSet;

use cadrum::{Face, SurfaceKind};
use glam::{DVec2, DVec3};

use super::shape::{IN_THE_WAY, Outcome, Shape, is_same};
use crate::viewport::axes::Axis;
use crate::viewport::changes::Size;
use crate::viewport::frame::OwnBox;
use crate::viewport::polygon::Polygon;

/// The cosine of the widest angle between two directions that still count as one.
const SAME_WAY: f64 = 1.0 - 1e-9;

impl Shape {
    /// What a body in this box of its own looks like along its own Z, if it was drawn as a polygon and
    /// still is one.
    pub fn even_sides(&self, own: &OwnBox) -> Option<Polygon> {
        let drawn = self.names.polygon?;
        let [min, max] = drawn.upright().bounds();
        let polygon = Polygon {
            across: drawn.across * own.size(Axis::Y) / (max.y - min.y),
            ..drawn
        };
        let own = OwnBox {
            polygon: Some(polygon),
            ..*own
        };
        let middle = own.middle_of(polygon);
        let [min, max] = polygon.upright().bounds();
        let is_all = is_same(max.x - min.x, own.size(Axis::X))
            && polygon.upright().looks().all(|look| {
                let mut faces = self.solid.iter_face();
                faces.any(|face| is_side(face, &own, polygon, look))
            })
            && [DVec3::NEG_Z, DVec3::Z].into_iter().all(|look| {
                let look = own.frame.to_world(look) - own.frame.to_world(DVec3::ZERO);
                let mut faces = self.solid.iter_face();
                faces.any(|face| looks_out(face).is_some_and(|out| out.dot(look) > SAME_WAY))
            })
            && self.solid.iter_edge().all(|edge| {
                [edge.start_point(), edge.end_point()].iter().all(|at| {
                    let at = own.frame.to_own(*at).truncate() - middle;
                    polygon.upright().off(at) < own.rounding()
                })
            });
        is_all.then_some(polygon)
    }

    /// Moves all of the equal sides equally far, which leaves the middle and any holes where they are, and
    /// the lowest point as high up as it was.
    pub(super) fn with_even_sides_moved(
        &self,
        own: &OwnBox,
        size: Size,
        length: f64,
    ) -> Outcome<Self> {
        let after = size.fitted(own, length);
        let (Some(before), Some(polygon)) = (own.polygon, after.polygon) else {
            return Err("Only an object with equal sides can be changed that way.".into());
        };
        let by = polygon.to_flat() - before.to_flat();
        let faces = self.solid.iter_face().filter(|face| {
            let mut looks = before.upright().looks();
            looks.any(|look| is_side(face, own, before, look))
        });
        let faces: Vec<_> = faces.collect();
        let numbers: HashSet<_> = faces.iter().map(|face| face.id()).collect();
        // What there is more of in front of each side, and between those along the edges.
        let flat: f64 = faces.iter().map(|face| face.area()).sum();
        let beside = self.faces_beside_edges();
        let edges = self.solid.iter_edge().filter(|edge| {
            let mut beside = beside[&edge.id()].iter();
            beside.all(|face| numbers.contains(&face.id()))
        });
        let edges: f64 = edges
            .map(|edge| edge.start_point().distance(edge.end_point()))
            .sum();
        let corner = polygon.side() / (2.0 * polygon.to_flat());
        let gain = flat * by + edges * by * by * corner;
        let moved = self.with_faces_offset(&faces, by, gain);
        let moved = self.becomes(moved.ok_or(IN_THE_WAY)?);
        moved.moved_by(size.lift(own, length))
    }
}

/// Which way a flat face looks.
fn looks_out(face: &Face) -> Option<DVec3> {
    let is_flat = face.surface()?.kind == SurfaceKind::Plane;
    is_flat.then(|| face.project(face.center()).1)
}

/// Whether a face is the side of a polygon that looks this way, as seen in the box that it is in.
fn is_side(face: &Face, own: &OwnBox, polygon: Polygon, look: DVec2) -> bool {
    let [x, y, _] = own.frame.directions();
    let out = x * look.x + y * look.y;
    looks_out(face).is_some_and(|looks| looks.dot(out) > SAME_WAY) && {
        let at = own.frame.to_own(face.center()).truncate() - own.middle_of(polygon);
        is_same(at.dot(look), polygon.to_flat())
    }
}
