//! What to set a saw to for each slope of a body, and which side of it to hold against the fence.

use egui::{Color32, Painter, Pos2, Rect, Vec2};
use glam::{DVec2, DVec3};

use super::angle_marks::OUTSIDE_COLOR;
use super::size_handles::dashed;
use super::size_labels::{Line, PLACES, line_along};
use crate::units::{LengthUnit, corner_angle};
use crate::viewport::box_edges::Edge;
use crate::viewport::camera::Camera;
use crate::viewport::cuts::{Cut, Fence};
use crate::viewport::mesh::Mesh;

pub(super) const FENCE_COLOR: Color32 = OUTSIDE_COLOR;
/// How far a fence is from the side held against it, in points, so that it hides none of it.
const OFFSET: f32 = 12.0;
/// How far a fence goes on past either end of that side.
const PAST_END: f32 = 10.0;
/// Between a fence and its label.
const GAP: f32 = 5.0;
/// How wide the space along a fence is.
const ROOM: f32 = 6.0;
/// Sides that look this nearly the same way are one.
const SAME_WAY: f64 = 1e-6;

/// How to cut one slope.
#[derive(Clone)]
pub(super) struct CutMark {
    /// Which way the slope looks.
    outwards: DVec3,
    in_full: String,
    in_short: String,
    /// Whether it makes no difference which side is held.
    is_either: bool,
    /// Where the side to hold ends in the view, in pixels.
    held: Option<Line>,
}

/// A fence as it is drawn, in points.
#[derive(Clone, Copy)]
pub(super) struct FenceMark {
    ends: [Pos2; 2],
    /// From the body, and of unit length.
    away: Vec2,
}

impl CutMark {
    /// `cut` is of the body at index `measured`.
    pub fn new(
        camera: &Camera,
        viewport: DVec2,
        bodies: &[Mesh],
        measured: usize,
        cut: &Cut,
        unit: LengthUnit,
    ) -> Self {
        let in_short = format!("cut {}", corner_angle(cut.setting));
        let side = cut.fence.map_or("either side".to_owned(), |fence| {
            format!("{} side", unit.describe(fence.edge.length()))
        });
        let held = cut.fence.and_then(|fence| {
            let edges = edges_held(bodies[measured].before_blends(), &fence);
            let lines = edges.filter_map(|edge| line_along(camera, viewport, edge, bodies));
            // With the body on both sides of it, a fence beside it would hide some of that.
            let lines = lines.filter(|line| line.away != Vec2::ZERO);
            lines.min_by(Line::compare)
        });
        Self {
            outwards: cut.outwards,
            in_full: format!("{in_short}, {side} on fence"),
            in_short,
            is_either: cut.fence.is_none(),
            held,
        }
    }

    /// What to say of it, in full first unless it is to be brief. It is only ever put shortly if the
    /// fence shows which side to hold, or if that makes no difference.
    pub fn texts(&self, is_brief: bool) -> impl Iterator<Item = &str> {
        let is_clear = self.is_either || self.held.is_some();
        let in_short = is_clear.then_some(self.in_short.as_str());
        let mut texts = [Some(self.in_full.as_str()), in_short];
        if is_brief {
            texts.reverse();
        }
        texts.into_iter().flatten()
    }

    pub fn is_short(&self, text: &str) -> bool {
        text == self.in_short
    }

    /// Whether the other one is of the same slope, perhaps seen at its other edge.
    pub fn is_of_same_slope(&self, other: &Self) -> bool {
        self.outwards.abs_diff_eq(other.outwards, SAME_WAY) && self.in_full == other.in_full
    }

    /// The fence for a view with this many pixels to a point.
    pub fn fence(&self, scale: f32) -> Option<FenceMark> {
        self.held.map(|held| {
            let Line { ends, away, .. } = held.scaled(1.0 / scale);
            let [from, to] = ends;
            let past = (to - from).normalized() * PAST_END;
            let off = away * OFFSET;
            FenceMark {
                ends: [from - past + off, to + past + off],
                away,
            }
        })
    }
}

/// Every edge of the side to hold that the fence could be shown along.
fn edges_held<'a>(body: &'a Mesh, fence: &Fence) -> impl Iterator<Item = &'a Edge> {
    let (along, outwards) = (fence.edge.direction(), fence.outwards);
    body.edges.iter().filter(move |edge| {
        let mut faces = edge.faces.iter();
        edge.is_along(along) && faces.any(|face| face.abs_diff_eq(outwards, SAME_WAY))
    })
}

impl FenceMark {
    /// Where a label of the given size could go, best first: on the side away from the body.
    pub fn places(&self, size: Vec2) -> impl Iterator<Item = Rect> {
        let [from, to] = self.ends;
        let off = self.away * (GAP + self.away.abs().dot(size) / 2.0);
        PLACES
            .map(|share| Rect::from_center_size(from.lerp(to, share) + off, size))
            .into_iter()
    }

    /// Small squares all along it.
    pub fn space(&self) -> impl Iterator<Item = Rect> {
        let [from, to] = self.ends;
        let count = (from.distance(to) / ROOM).ceil().max(1.0);
        (0..=count as usize).map(move |step| {
            Rect::from_center_size(from.lerp(to, step as f32 / count), Vec2::splat(ROOM))
        })
    }

    pub fn draw(&self, painter: &Painter) {
        dashed(painter, self.ends, FENCE_COLOR);
    }

    #[cfg(test)]
    pub fn ends(&self) -> [Pos2; 2] {
        self.ends
    }
}
