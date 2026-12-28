//! The sizes of one body, each drawn along an edge that has it, and the angles beside its slopes and
//! how to cut them.

use std::cmp::{Ordering, Reverse};
use std::ptr;
use std::sync::Arc;

use egui::text::{LayoutJob, TextFormat};
use egui::{Color32, FontId, Galley, LayerId, Painter, Pos2, Rect, Stroke, StrokeKind, Vec2};
use glam::{DVec2, DVec3};

use super::angle_marks::{AngleMark, Arc as AngleArc, angle_marks};
use super::cut_marks::{CutMark, FENCE_COLOR, FenceMark};
use super::floor_tags::Space;
use super::floor_tags::description;
use super::{BACKDROP, is_under_panel, to_color};
use crate::units::LengthUnit;
use crate::viewport::box_edges::Edge;
use crate::viewport::camera::Camera;
use crate::viewport::cuts::Cut;
use crate::viewport::floor_contact::{Standing, drops};
use crate::viewport::measured;
use crate::viewport::mesh::Mesh;
use crate::viewport::picking::is_in_sight;

const TEXT_SIZE: f32 = 14.0;
/// How many holes of one size are enough to only give that once.
const FEWEST_TOGETHER: usize = 3;
/// Of how to cut a slope.
const CUT_TEXT_SIZE: f32 = 12.0;
const TEXT_COLOR: Color32 = Color32::from_gray(245);
/// For edges that run along no axis.
pub(super) const SLOPE_COLOR: Color32 = Color32::from_gray(225);
const PADDING: Vec2 = Vec2::new(6.0, 3.0);
/// Just enough to leave the marks of where a body meets the floor showing beside the line.
const OFFSET: f32 = 3.0;
pub(super) const LINE_WIDTH: f32 = 2.0;
/// How far apart, in points, two lines must be for both to give the same size.
const REPEAT_GAP: f32 = 40.0;
/// The cosine of the widest angle, 25 degrees, at which a face still counts as seen straight on.
const STRAIGHT_ON: f64 = 0.906;
/// Edges nearer in height than this many millimetres are level with each other.
const LEVEL_TOLERANCE: f64 = 1e-5;
/// Keeps a line apart from a surface of much the same colour.
pub(super) const OUTLINE_WIDTH: f32 = 4.0;
const TICK_HALF_LENGTH: f32 = 5.0;
/// The least line to leave showing on either side of a label that is on it.
const LINE_SHOWING: f32 = 8.0;
/// Between a line too short to hold its label and the label.
const GAP: f32 = 5.0;
/// The same where something else is on the middle of the line, such as a square to drag.
const WIDE_GAP: f32 = 14.0;
/// Where along a line its label may go, best first.
pub(super) const PLACES: [f32; 7] = [0.5, 0.35, 0.65, 0.2, 0.8, 0.1, 0.9];
/// How much an edge must run across the view, rather than along it, to be worth measuring.
const LEAST_SLANT: f64 = 0.1;
/// How strongly edges lower in the view are preferred to ones further left.
const LEFT_BIAS: f64 = 0.25;
/// In how many places along an edge to check that nothing is in front of it.
const SAMPLES: usize = 16;
/// The least share of an edge, or of what the window shows of it, that must be in sight.
const LEAST_IN_SIGHT: f64 = 0.25;
/// The finest difference in distance that matters, as a share of how far away things are.
const FINENESS: f64 = 1e-3;

/// Where everything goes, worked out before other labels are placed so that they can keep clear,
/// but labelled after them so that nothing of theirs crosses a size.
#[derive(Default)]
pub struct SizeLabels {
    sizes: Vec<Size>,
    angles: Vec<Angle>,
    fences: Vec<PlacedFence>,
    /// The space taken up, in points.
    pub taken: Vec<Rect>,
    /// Whether to say less of how to cut a slope, to leave more room.
    is_brief: bool,
}

struct Size {
    line: Line,
    label: Rect,
    text: Arc<Galley>,
    color: Color32,
    /// The size alone, without what is said below it.
    says: String,
    cut: Option<SaidCut>,
}

/// What the label of a slope says of how to cut that.
struct SaidCut {
    mark: CutMark,
    is_short: bool,
}

struct PlacedFence {
    mark: FenceMark,
    /// What to call it, if there is room.
    label: Option<(Rect, Arc<Galley>)>,
}

struct Angle {
    arc: AngleArc,
    label: Rect,
    text: Arc<Galley>,
}

/// One edge around a face seen straight on, where every side has its own size. Elsewhere, edges
/// that run the same way, are equally long and start at the same height, so that one size does for
/// all of them; the top and the bottom of a body still each have their own.
struct Measure {
    direction: DVec3,
    color: Color32,
    height: f64,
    length: f64,
    text: String,
    lines: Vec<Line>,
    /// Whether this is the empty space beneath a part, whose label is best at the foot of the line,
    /// leaving what is behind in view.
    is_gap: bool,
    cut: Option<CutMark>,
    /// Whether it is about several holes at once, so that it is enough to have it once.
    is_for_all: bool,
}

/// A body to measure, by its index, and what to say of it.
#[derive(Clone, Copy, Debug)]
pub struct Measured {
    pub body: usize,
    pub has_sizes: bool,
    /// Whether to say how far above the floor its raised parts are.
    pub has_heights: bool,
}

#[cfg(test)]
impl Measured {
    pub fn all_of(body: usize) -> Self {
        Self {
            body,
            has_sizes: true,
            has_heights: true,
        }
    }
}

impl SizeLabels {
    /// Finds room in the space that is left for the sizes of the edges in sight of one body. `viewport`
    /// is in pixels.
    pub fn place(
        ctx: &egui::Context,
        camera: &Camera,
        viewport: DVec2,
        bodies: &[Mesh],
        measured: Measured,
        unit: LengthUnit,
        space: &Space,
    ) -> Self {
        let Measured {
            body,
            has_sizes,
            has_heights,
        } = measured;
        let gaps = if has_heights {
            gaps(camera, viewport, bodies, body, unit)
        } else {
            Vec::new()
        };
        let ([sizes, repeats], [outside, inside]) = if has_sizes {
            let scale = ctx.pixels_per_point();
            (
                measures(camera, viewport, bodies, body, unit),
                angle_marks(camera, viewport, bodies, body, scale),
            )
        } else {
            Default::default()
        };
        let fit = |first: &[&Measure], is_brief: bool| {
            let is_first = |measure: &&Measure| first.iter().any(|other| ptr::eq(*other, *measure));
            let later = |measures| <[Measure]>::iter(measures).filter(|one| !is_first(one));
            let mut placed = Self {
                is_brief,
                ..Self::default()
            };
            placed.add_sizes(ctx, first.iter().copied(), space);
            // A size can go anywhere along its edge, but a corner is only in one place.
            placed.add_angles(ctx, &outside, space);
            placed.add_sizes(ctx, later(&sizes), space);
            placed.add_angles(ctx, &inside, space);
            placed.add_sizes(ctx, later(&repeats).chain(later(&gaps)), space);
            // Last, as which ones there are changes with the pointer, and nothing else should.
            placed.add_fences(ctx, space);
            placed
        };
        let missing_from = |placed: &Self| -> Vec<_> {
            let measures = gaps.iter().chain(&sizes);
            measures.filter(|measure| !placed.gives(measure)).collect()
        };
        let mut placed = fit(&[], false);
        let mut missing = missing_from(&placed);
        let is_crowded = !missing.is_empty() || placed.angles.len() < outside.len() + inside.len();
        if is_crowded && placed.cuts().next().is_some() {
            let brief = fit(&[], true);
            let missing_then = missing_from(&brief);
            let left_out =
                |placed: &Self, missing: &[_]| (missing.len(), Reverse(placed.angles.len()));
            if left_out(&brief, &missing_then) < left_out(&placed, &missing) {
                (placed, missing) = (brief, missing_then);
            }
        }
        if missing.is_empty() {
            return placed;
        }
        fit(&missing, placed.is_brief)
    }

    /// Whether the labels say everything that this one would.
    fn gives(&self, measure: &Measure) -> bool {
        let mut texts = self.sizes.iter().map(|size| &size.says);
        texts.any(|text| *text == measure.text)
            && measure.cut.as_ref().is_none_or(|cut| self.says_cut(cut))
    }

    fn says_cut(&self, cut: &CutMark) -> bool {
        self.cuts().any(|(_, said)| said.mark.is_of_same_slope(cut))
    }

    /// How to cut each slope for which that is said, and where the size of the slope is.
    fn cuts(&self) -> impl Iterator<Item = (&Line, &SaidCut)> {
        let sizes = self.sizes.iter();
        sizes.filter_map(|size| Some((&size.line, size.cut.as_ref()?)))
    }

    /// Shows what to hold against the fence for the slope nearest the pointer, and for any whose
    /// label had no room to say so.
    fn add_fences(&mut self, ctx: &egui::Context, space: &Space) {
        let pointer = ctx.pointer_latest_pos();
        let gap_to = |line: &Line| pointer.map_or(0.0, |pointer| line.gap_to(pointer));
        let nearest = self.cuts().map(|(line, _)| gap_to(line)).enumerate();
        let nearest = nearest.min_by(|(_, a), (_, b)| a.total_cmp(b));
        let nearest = nearest.map(|(index, _)| index);
        let cuts = self.cuts().enumerate();
        let marks = cuts.filter(|(index, (_, cut))| cut.is_short || Some(*index) == nearest);
        let marks: Vec<_> = marks
            .filter_map(|(_, (_, cut))| cut.mark.fence(ctx.pixels_per_point()))
            .collect();
        for mark in marks {
            let text = laid_out(ctx, &[("fence", CUT_TEXT_SIZE)]);
            let mut places = mark.places(text.size() + 2.0 * PADDING);
            let label = places.find(|label| self.is_free(ctx, *label, space));
            self.taken.extend(mark.space().chain(label));
            let label = label.map(|label| (label, text));
            self.fences.push(PlacedFence { mark, label });
        }
    }

    fn is_free(&self, ctx: &egui::Context, label: Rect, space: &Space) -> bool {
        let mut taken = self.taken.iter().chain(&space.taken);
        space.room.contains_rect(label)
            && !taken.any(|other| other.intersects(label))
            && !is_under_panel(ctx, label)
    }

    fn add_angles(&mut self, ctx: &egui::Context, angles: &[AngleMark], space: &Space) {
        for angle in angles {
            let text = laid_out(ctx, &[(&angle.text, TEXT_SIZE)]);
            let size = text.size() + 2.0 * PADDING;
            // It starts and ends on edges, so it may cross lines but not what is written on them.
            let covering: Vec<_> = self.labels().chain(space.taken.iter().copied()).collect();
            let is_clear = |arc: &&AngleArc| {
                arc.space().all(|part| {
                    let is_over = |label: &Rect| label.intersects(part);
                    space.room.contains_rect(part) && !covering.iter().any(is_over)
                })
            };
            let found = angle.arcs.iter().filter(is_clear).find_map(|arc| {
                let space_of = || arc.space().chain(arc.line_space());
                let is_beside = |label: &Rect| !space_of().any(|part| part.intersects(*label));
                arc.places(size)
                    .find(|label| is_beside(label) && self.is_free(ctx, *label, space))
                    .map(|label| (arc.clone(), label))
            });
            if let Some((arc, label)) = found {
                self.taken.push(label);
                self.taken.extend(arc.space().chain(arc.line_space()));
                self.angles.push(Angle { arc, label, text });
            }
        }
    }

    fn add_sizes<'a>(
        &mut self,
        ctx: &egui::Context,
        measures: impl Iterator<Item = &'a Measure>,
        space: &Space,
    ) {
        for measure in measures {
            let color = measure.color;
            let is_repeat = |line: &Line| {
                self.sizes.iter().any(|size| {
                    size.color == color
                        && size.says == measure.text
                        && size.line.gap_to(line.middle()) < REPEAT_GAP
                })
            };
            let is_covered = |line: &Line| {
                let mut labels = self.labels();
                labels.any(|label| line.space().any(|part| part.intersects(label)))
            };
            let lines = measure.lines.iter();
            let lines = lines.map(|line| line.scaled(1.0 / ctx.pixels_per_point()));
            let lines: Vec<_> = lines
                .filter(|line| !is_repeat(line) && !(measure.is_gap && is_covered(line)))
                .collect();
            let cut = measure.cut.as_ref().filter(|cut| !self.says_cut(cut));
            // The size alone, rather than nothing, if there is no room for how to cut it.
            let cuts = cut
                .into_iter()
                .flat_map(|cut| cut.texts(self.is_brief))
                .map(Some);
            let found = cuts.chain([None]).find_map(|below| {
                let below = below.map(|below| (below, CUT_TEXT_SIZE));
                let words: Vec<_> = [(measure.text.as_str(), TEXT_SIZE)]
                    .into_iter()
                    .chain(below)
                    .collect();
                let text = laid_out(ctx, &words);
                let size = text.size() + 2.0 * PADDING;
                let (line, label) = lines.iter().find_map(|line| {
                    let around_end = measure.is_gap.then(|| line.around_end(size));
                    let mut places = around_end.into_iter().flatten().chain(line.places(size));
                    places
                        .find(|label| self.is_free(ctx, *label, space))
                        .map(|label| (*line, label))
                })?;
                let cut = cut.zip(below).map(|(mark, (below, _))| SaidCut {
                    mark: mark.clone(),
                    is_short: mark.is_short(below),
                });
                Some(Size {
                    line,
                    label,
                    text,
                    color,
                    says: measure.text.clone(),
                    cut,
                })
            });
            if let Some(size) = found {
                self.taken.push(size.label);
                self.taken.extend(size.line.space());
                self.sizes.push(size);
            }
        }
    }

    fn labels(&self) -> impl Iterator<Item = Rect> {
        let sizes = self.sizes.iter().map(|size| size.label);
        sizes.chain(self.angles.iter().map(|angle| angle.label))
    }

    /// The arc that each angle shown is of.
    pub fn arcs(&self) -> impl Iterator<Item = &AngleArc> {
        self.angles.iter().map(|angle| &angle.arc)
    }

    /// Draws the line or arc that each label belongs to, beneath whatever a body is resized by.
    pub fn draw_lines(&self, ctx: &egui::Context) {
        // Beneath the panels, and out of the way of the pointer.
        let painter = ctx.layer_painter(LayerId::background());
        for size in &self.sizes {
            size.line.draw(&painter, size.color);
        }
        for angle in &self.angles {
            angle.arc.draw(&painter);
        }
        for fence in &self.fences {
            fence.mark.draw(&painter);
        }
    }

    /// Draws every label over whatever has been drawn on the viewport so far, so that no line
    /// crosses one.
    pub fn draw_labels(self, ctx: &egui::Context) {
        let painter = ctx.layer_painter(LayerId::background());
        let sizes = self.sizes.into_iter();
        let sizes = sizes.map(|size| (size.label, size.text, size.color));
        let angles = self.angles.into_iter();
        let angles = angles.map(|angle| (angle.label, angle.text, angle.arc.color()));
        let fences = self.fences.into_iter().filter_map(|fence| fence.label);
        let fences = fences.map(|(label, text)| (label, text, FENCE_COLOR));
        for (label, text, color) in sizes.chain(angles).chain(fences) {
            let border = Stroke::new(1.0, color);
            painter.rect(label, 4, BACKDROP, border, StrokeKind::Inside);
            painter.galley(label.min + PADDING, text, TEXT_COLOR);
        }
    }
}

/// Lines of text one below another, each of its own size.
fn laid_out(ctx: &egui::Context, lines: &[(&str, f32)]) -> Arc<Galley> {
    let mut job = LayoutJob::default();
    for (index, (text, size)) in lines.iter().enumerate() {
        let start = if index == 0 { "" } else { "\n" };
        let format = TextFormat::simple(FontId::proportional(*size), TEXT_COLOR);
        job.append(&format!("{start}{text}"), 0.0, format);
    }
    ctx.layer_painter(LayerId::background()).layout_job(job)
}

/// How far above the floor each raised part of a body is.
fn gaps(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    measured: usize,
    unit: LengthUnit,
) -> Vec<Measure> {
    let mut gaps: Vec<Measure> = Vec::new();
    for ends in drops(&bodies[measured]) {
        // Seen from every side, as there is nothing beside it.
        let towards_eye = -camera.sight_to((ends[0] + ends[1]) / 2.0).normalize();
        let edge = Edge {
            ends,
            faces: [towards_eye; 2],
        };
        // One that comes out from behind something would seem to say how high that is.
        let line = line_along(camera, viewport, &edge, bodies);
        let Some(line) = line.filter(|line| line.starts_in_sight) else {
            continue;
        };
        let height = ends[0].z;
        let same = |gap: &&mut Measure| (gap.height - height).abs() < LEVEL_TOLERANCE;
        match gaps.iter_mut().find(same) {
            Some(gap) => gap.lines.push(line),
            None => {
                let standing = Standing::Above(height);
                gaps.push(Measure {
                    direction: edge.direction(),
                    color: to_color(standing.color()),
                    height,
                    length: edge.length(),
                    text: description(standing, unit),
                    lines: vec![line],
                    is_gap: true,
                    cut: None,
                    is_for_all: false,
                });
            }
        }
    }
    for gap in &mut gaps {
        gap.lines.sort_by(Line::compare);
    }
    gaps
}

/// Every size to show, and apart from those the ones that only repeat a size. The longest come
/// first, each with the best edge to show it on first.
fn measures(
    camera: &Camera,
    viewport: DVec2,
    bodies: &[Mesh],
    measured: usize,
    unit: LengthUnit,
) -> [Vec<Measure>; 2] {
    let mut measures: Vec<Measure> = Vec::new();
    let sides = sides_of(camera, bodies[measured].before_blends(), unit);
    let sight = camera.sight_to(middle_of(&sides)).normalize();
    let is_straight_on = |Side { edge, .. }: &Side| {
        let mut faces = edge.faces.iter();
        faces.any(|face| -sight.dot(*face) >= STRAIGHT_ON)
    };
    let (straight_on, others): (Vec<_>, Vec<_>) = sides.into_iter().partition(is_straight_on);
    let straight_on_count = straight_on.len();
    // The sides of a face seen straight on come first, so that no other edge stands in for them.
    for (index, side) in straight_on.into_iter().chain(others).enumerate() {
        let Side {
            edge,
            text,
            color,
            cut,
            is_for_all,
        } = side;
        let Some(line) = line_along(camera, viewport, &edge, bodies) else {
            continue;
        };
        let cut = cut.map(|cut| CutMark::new(camera, viewport, bodies, measured, &cut, unit));
        let height = edge.ends[0].z.min(edge.ends[1].z);
        let same = |measure: &&mut Measure| {
            edge.is_along(measure.direction)
                && measure.text == text
                && (measure.height - height).abs() < LEVEL_TOLERANCE
                && match (&measure.cut, &cut) {
                    (Some(one), Some(other)) => one.is_of_same_slope(other),
                    (one, other) => one.is_none() && other.is_none(),
                }
        };
        match measures
            .iter_mut()
            .find(same)
            .filter(|_| index >= straight_on_count)
        {
            Some(measure) => measure.lines.push(line),
            None => measures.push(Measure {
                direction: edge.direction(),
                color,
                height,
                length: edge.length(),
                text,
                lines: vec![line],
                is_gap: false,
                cut,
                is_for_all,
            }),
        }
    }
    for measure in &mut measures {
        measure.lines.sort_by(Line::compare);
    }
    measures.sort_by(|a, b| {
        let nearest_first = || a.lines[0].compare(&b.lines[0]);
        b.length.total_cmp(&a.length).then_with(nearest_first)
    });
    without_repeats(measures)
}

/// Something to measure along, and what to say there.
struct Side {
    edge: Edge,
    text: String,
    color: Color32,
    /// How to saw along it, if it is where a slope is.
    cut: Option<Cut>,
    /// Whether it says how many holes are just as wide, so that it is enough to say that once.
    is_for_all: bool,
}

/// The straight edges of a body, and how wide and how long its round parts are.
fn sides_of(camera: &Camera, body: &Mesh, unit: LengthUnit) -> Vec<Side> {
    let cuts = Cut::of(body);
    let straight = |edge: Edge, cut: Option<Cut>| Side {
        text: unit.describe(edge.length()),
        color: edge
            .axis()
            .map_or(SLOPE_COLOR, |axis| to_color(axis.color())),
        edge,
        cut,
        is_for_all: false,
    };
    let across = |edge: Edge, count: usize| Side {
        text: if count < FEWEST_TOGETHER {
            format!("Ø {}", unit.describe(edge.length()))
        } else {
            format!("{count} × Ø {}", unit.describe(edge.length()))
        },
        // It turns with the view, so it belongs to no axis.
        color: SLOPE_COLOR,
        edge,
        cut: None,
        is_for_all: count >= FEWEST_TOGETHER,
    };
    let rounds = || body.rounds.iter();
    let lengths = rounds().flat_map(|round| round.lengths(camera));
    let widths = rounds().flat_map(|round| {
        let same = rounds().filter(|other| round.is_hole && round.is_like(other));
        let count = same.count();
        let widths = round.widths(camera).into_iter();
        widths.map(move |edge| across(edge, count))
    });
    let edges = measured::edges(body, camera).into_iter().enumerate();
    let edges = edges.map(|(index, edge)| {
        let cut = cuts.iter().find(|cut| cut.slope == index);
        straight(edge, cut.copied())
    });
    let lengths = lengths.map(|edge| straight(edge, None));
    edges.chain(lengths).chain(widths).collect()
}

/// The middle of the box that encloses everything to measure.
fn middle_of(sides: &[Side]) -> DVec3 {
    let ends = || sides.iter().flat_map(|side| side.edge.ends);
    let min = ends().fold(DVec3::INFINITY, DVec3::min);
    let max = ends().fold(DVec3::NEG_INFINITY, DVec3::max);
    (min + max) / 2.0
}

/// Sets sizes already given elsewhere apart, so that they never crowd out new ones.
fn without_repeats(measures: Vec<Measure>) -> [Vec<Measure>; 2] {
    let mut different: Vec<Measure> = Vec::new();
    let mut repeats = Vec::new();
    for measure in measures {
        let is_same = |other: &Measure| {
            let is_same_cut = |cut: &CutMark| {
                let mut other = other.cut.iter();
                other.any(|other| other.is_of_same_slope(cut))
            };
            other.color == measure.color
                && other.text == measure.text
                && measure.cut.as_ref().is_none_or(is_same_cut)
        };
        if !different.iter().any(is_same) {
            different.push(measure);
        } else if !measure.is_for_all {
            repeats.push(measure);
        }
    }
    [different, repeats]
}

/// The part of an edge that is in sight, and which way to stand off from the body.
#[derive(Clone, Copy, Debug)]
pub(super) struct Line {
    pub ends: [Pos2; 2],
    /// Whether each end is really where the edge ends, and not just where the rest is hidden.
    is_whole: [bool; 2],
    /// Whether nothing hides where it starts, even if that is outside the window.
    starts_in_sight: bool,
    /// Square to the edge and of unit length, or zero for an edge with the body on both sides.
    pub away: Vec2,
    /// How far away the edge is, in steps of the finest difference that matters.
    distance: f64,
}

/// Where an edge can be seen, if enough of it can.
pub(super) fn line_along(
    camera: &Camera,
    viewport: DVec2,
    edge: &Edge,
    bodies: &[Mesh],
) -> Option<Line> {
    let in_window = camera.visible_span(edge.ends, viewport)?;
    let at = |share: f64| edge.ends[0].lerp(edge.ends[1], share);
    let middle = at((in_window[0] + in_window[1]) / 2.0);
    let sight = camera.sight_to(middle).normalize();
    if sight.cross(edge.direction()).length() < LEAST_SLANT {
        return None;
    }
    let hidden: Vec<_> = edge
        .faces
        .into_iter()
        .filter(|face| sight.dot(*face) > -1e-9)
        .collect();
    let distance = (middle - camera.eye()).dot(sight);
    let fineness = distance * FINENESS;
    // Clear of the faces beside the edge, which may be seen exactly edge-on. One that looks away is
    // not in front of it, but may be against another body, which that way would lead into.
    let faces = edge.faces.into_iter();
    let clear = faces.filter(|face| sight.dot(*face) <= 1e-9).sum::<DVec3>() * fineness;
    let is_visible = |share: f64| {
        let point = at(share) + clear;
        camera.pixel_of(point, viewport).is_some_and(|pixel| {
            let ray = camera.ray(pixel, viewport);
            is_in_sight(ray, point, bodies, fineness)
        })
    };
    let span = longest_visible(in_window, is_visible)?;
    if span[1] - span[0] < LEAST_IN_SIGHT * (in_window[1] - in_window[0]) {
        return None;
    }
    let [from, to] = [
        camera.pixel_of(at(span[0]), viewport)?,
        camera.pixel_of(at(span[1]), viewport)?,
    ];
    let away = match hidden[..] {
        [] => DVec2::ZERO,
        [face] => {
            let outwards = camera.pixel_of(middle + face * fineness, viewport)?
                - camera.pixel_of(middle, viewport)?;
            let square = (to - from).perp().normalize_or_zero();
            square * square.dot(outwards).signum()
        }
        _ => return None,
    };
    let to_pos = |at: DVec2| Pos2::new(at.x as f32, at.y as f32);
    Some(Line {
        ends: [to_pos(from), to_pos(to)],
        is_whole: [span[0] == 0.0, span[1] == 1.0],
        starts_in_sight: span[0] == in_window[0],
        away: Vec2::new(away.x as f32, away.y as f32),
        distance: (distance / (camera.distance() * FINENESS)).round(),
    })
}

/// The longest unbroken stretch of a span that is visible wherever it is checked.
fn longest_visible(span: [f64; 2], is_visible: impl Fn(f64) -> bool) -> Option<[f64; 2]> {
    let share = |step: f64| span[0] + (span[1] - span[0]) * step / SAMPLES as f64;
    let mut longest = 0..0;
    let mut start = 0;
    for step in 0..SAMPLES {
        if !is_visible(share(step as f64 + 0.5)) {
            start = step + 1;
        } else if step + 1 - start > longest.len() {
            longest = start..step + 1;
        }
    }
    let ends = [longest.start, longest.end];
    (!longest.is_empty()).then(|| {
        ends.map(|step| match step {
            // Exactly, so that a whole edge can be told from one that is cut short.
            SAMPLES => span[1],
            step => share(step as f64),
        })
    })
}

impl Line {
    /// Puts edges in sight from end to end first, then the nearest, then the lowest in the view.
    pub fn compare(&self, other: &Self) -> Ordering {
        let is_cut_short = |line: &Self| line.is_whole != [true; 2];
        let height = |line: &Self| {
            let middle = line.middle();
            f64::from(middle.y) - LEFT_BIAS * f64::from(middle.x)
        };
        is_cut_short(self)
            .cmp(&is_cut_short(other))
            .then(self.distance.total_cmp(&other.distance))
            .then(height(other).total_cmp(&height(self)))
    }

    pub fn scaled(self, scale: f32) -> Self {
        Self {
            ends: self.ends.map(|end| end * scale),
            ..self
        }
    }

    fn middle(&self) -> Pos2 {
        self.ends[0].lerp(self.ends[1], 0.5)
    }

    /// How far a point is from the nearest one of this line.
    fn gap_to(&self, point: Pos2) -> f32 {
        let [from, to] = self.ends;
        let along = to - from;
        let share = (point - from).dot(along) / along.length_sq().max(f32::EPSILON);
        point.distance(from + along * share.clamp(0.0, 1.0))
    }

    /// The ends of the line drawn, which is only just clear of the edge.
    fn measure(&self) -> [Pos2; 2] {
        self.ends.map(|end| end + self.away * OFFSET)
    }

    /// Where a label of the given size could go, best first: on the line, or beside one that is short or
    /// has no room left.
    fn places(&self, size: Vec2) -> impl Iterator<Item = Rect> + use<> {
        let [from, to] = self.measure();
        let length = from.distance(to);
        let along = (to - from).normalized();
        let reach = |direction: Vec2| direction.abs().dot(size) / 2.0;
        let margin = reach(along) + LINE_SHOWING;
        let fits = length >= 2.0 * margin;
        let on_line = PLACES
            .into_iter()
            .filter(move |_| fits)
            .map(move |place| from + along * (place * length).clamp(margin, length - margin));
        let sides = if self.away == Vec2::ZERO {
            [along.rot90(), -along.rot90()]
        } else {
            [self.away; 2]
        };
        let beside =
            move |gap: f32| sides.map(|side| from.lerp(to, 0.5) + side * (gap + reach(side)));
        on_line
            .chain(beside(GAP).into_iter().filter(move |_| !fits))
            .chain(beside(WIDE_GAP))
            .map(move |center| Rect::from_center_size(center, size))
    }

    /// Where a label of the given size could go around the second end, best first: past it, or to
    /// either side.
    fn around_end(&self, size: Vec2) -> impl Iterator<Item = Rect> + use<> {
        let [from, to] = self.measure();
        let along = (to - from).normalized();
        let sides = [along, along.rot90(), -along.rot90()];
        sides.into_iter().map(move |side| {
            let reach = side.abs().dot(size) / 2.0;
            Rect::from_center_size(to + side * (GAP + TICK_HALF_LENGTH + reach), size)
        })
    }

    fn draw(&self, painter: &Painter, color: Color32) {
        let [from, to] = self.measure();
        let tick = (to - from).normalized().rot90() * TICK_HALF_LENGTH;
        let ticks = [from, to]
            .into_iter()
            .zip(self.is_whole)
            .filter(|(_, is_whole)| *is_whole)
            .map(|(end, _)| [end - tick, end + tick]);
        let segments: Vec<_> = ticks.chain([[from, to]]).collect();
        for (width, color) in [(OUTLINE_WIDTH, BACKDROP), (LINE_WIDTH, color)] {
            for segment in &segments {
                painter.line_segment(*segment, Stroke::new(width, color));
            }
        }
    }

    /// Small squares all along the line.
    fn space(&self) -> impl Iterator<Item = Rect> + use<> {
        let [from, to] = self.measure();
        let side = 2.0 * TICK_HALF_LENGTH;
        let count = (from.distance(to) / side).ceil().max(1.0);
        (0..=count as usize).map(move |step| {
            Rect::from_center_size(from.lerp(to, step as f32 / count), Vec2::splat(side))
        })
    }
}

#[cfg(test)]
mod tests {
    use crate::viewport::round::Round;
    use std::collections::BTreeSet;
    use std::slice;
    use std::time::Duration;

    use egui::{Pos2, RawInput, Shape, vec2};
    use glam::{DVec3, Vec3};

    use super::*;
    use crate::kernel::protocol::BodyId;
    use crate::mover::{Grip, Mover};
    use crate::ui::to_point;
    use crate::ui::{owns_pointer, size_handles};
    use crate::viewport::axes::Axis;
    use crate::viewport::camera::StandardView;
    use crate::viewport::changes::{self, Change, End};
    use crate::viewport::floor_contact::FloorContact;
    use crate::viewport::handles::size_handles;
    use crate::viewport::sizes::Sizes;
    use crate::viewport::test_scene;

    const VIEWPORT: DVec2 = DVec2::new(1280.0, 800.0);
    /// 50 × 80 × 20 mm, and well away from the origin.
    const BLOCK: [Vec3; 2] = [Vec3::new(100.0, 40.0, 5.0), Vec3::new(150.0, 120.0, 25.0)];
    const MIDDLE: DVec3 = DVec3::new(125.0, 80.0, 15.0);
    /// Of the first body in the scene, which is made of two parts.
    const JOINED_MIDDLE: DVec3 = DVec3::new(0.0, 0.0, 25.0);

    /// What is said of the part of that body that is held up by the other.
    const GAP_BENEATH: &str = "10 mm above floor";

    #[derive(Default)]
    struct Shown {
        /// The words of every label and the space each takes, in points.
        labels: Vec<(String, Rect)>,
        /// The words of every label and the ends of the line it measures, in points.
        lines: Vec<(String, [Pos2; 2])>,
        /// The words of every angle and the arc it is of, in points.
        arcs: Vec<(String, Vec<Pos2>)>,
        /// What is said of how to cut each slope, below its size.
        cuts: Vec<String>,
        /// The ends of every fence, in points.
        fences: Vec<[Pos2; 2]>,
        taken: Vec<Rect>,
    }

    impl Shown {
        fn words(&self) -> Vec<&str> {
            let mut words: Vec<_> = self.labels.iter().map(|(text, _)| text.as_str()).collect();
            words.sort_unstable();
            words
        }

        fn angles(&self) -> Vec<&str> {
            let mut angles: Vec<_> = self.arcs.iter().map(|(text, _)| text.as_str()).collect();
            angles.sort_unstable();
            angles
        }
    }

    fn room(ctx: &egui::Context) -> Rect {
        let screen = ctx.content_rect();
        screen.with_max_y(screen.bottom() - 40.0)
    }

    fn body([min, max]: [Vec3; 2]) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(min, max, Vec3::ONE);
        mesh
    }

    /// The sizes of the first of the bodies.
    fn sizes(
        ctx: &egui::Context,
        camera: &Camera,
        bodies: &[Mesh],
        unit: LengthUnit,
        scale: f32,
    ) -> Shown {
        what_is_said(ctx, camera, (bodies, Measured::all_of(0)), unit, scale)
    }

    fn what_is_said(
        ctx: &egui::Context,
        camera: &Camera,
        (bodies, measured): (&[Mesh], Measured),
        unit: LengthUnit,
        scale: f32,
    ) -> Shown {
        ctx.set_pixels_per_point(scale);
        let size = VIEWPORT.as_vec2() / scale;
        let mut shown = Shown::default();
        for _ in 0..2 {
            shown.cuts.clear();
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(size.x, size.y))),
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                let labels = SizeLabels::place(
                    ctx,
                    camera,
                    VIEWPORT,
                    bodies,
                    measured,
                    unit,
                    &Space::all_of(room(ctx)),
                );
                shown.taken.clone_from(&labels.taken);
                let line = |size: &Size| (first_line(size.text.text()), size.line.measure());
                shown.lines = labels.sizes.iter().map(line).collect();
                let arc = |angle: &Angle| (angle.text.text().to_owned(), angle.arc.points.clone());
                shown.arcs = labels.angles.iter().map(arc).collect();
                shown.fences = labels
                    .fences
                    .iter()
                    .map(|fence| fence.mark.ends())
                    .collect();
                labels.draw_lines(ctx);
                labels.draw_labels(ctx);
            });
            output.textures_delta.clear();
            shown.labels = output
                .shapes
                .into_iter()
                .filter_map(|clipped| match clipped.shape {
                    Shape::Text(text) => {
                        let words = text.galley.text();
                        let below = words.split_once('\n').map(|(_, below)| below.to_owned());
                        shown.cuts.extend(below);
                        Some((first_line(words), text.visual_bounding_rect()))
                    }
                    _ => None,
                })
                .collect();
        }
        shown
    }

    fn first_line(text: &str) -> String {
        text.lines().next().unwrap_or_default().to_owned()
    }

    /// Of the corners of the ramp, all those inside it being narrower than a square one.
    fn is_outside(angle: &str) -> bool {
        let figure = angle.trim_end_matches('°').parse::<f64>();
        figure.expect("an angle") > 90.0
    }

    fn in_mm(camera: &Camera, bodies: &[Mesh]) -> Shown {
        let ctx = egui::Context::default();
        sizes(&ctx, camera, bodies, LengthUnit::Millimetre, 1.0)
    }

    /// Looks at a point from a compass bearing and height, both in degrees.
    fn around(middle: DVec3, bearing: f64, height: f64, distance: f64) -> Camera {
        let (turn, tilt) = (bearing.to_radians(), height.to_radians());
        let towards = DVec3::new(turn.cos() * tilt.cos(), turn.sin() * tilt.cos(), tilt.sin());
        Camera::looking_at(middle, middle + towards * distance)
    }

    fn from(bearing: f64, height: f64, distance: f64) -> Camera {
        around(MIDDLE, bearing, height, distance)
    }

    fn flat(view: StandardView) -> Camera {
        let mut camera = from(-60.0, 30.0, 200.0);
        camera.show(view);
        camera.advance(Duration::from_secs(1));
        camera
    }

    /// Whether a measured line runs along an edge of the length its label gives, and no other.
    fn is_true_of(camera: &Camera, body: &Mesh, text: &str, line: [Pos2; 2]) -> bool {
        body.edges.iter().any(|edge| {
            let Some([from, to]) = camera
                .visible_span(edge.ends, VIEWPORT)
                .map(|span| span.map(|share| edge.ends[0].lerp(edge.ends[1], share)))
                .map(|ends| ends.map(|end| camera.pixel_of(end, VIEWPORT).unwrap()))
            else {
                return false;
            };
            let along = to - from;
            let is_on_edge = |at: Pos2| {
                let at = DVec2::new(at.x.into(), at.y.into());
                let share = ((at - from).dot(along) / along.length_squared()).clamp(0.0, 1.0);
                at.distance(from + along * share) < 5.0
            };
            LengthUnit::Millimetre.describe(edge.length()) == text
                && line.into_iter().all(is_on_edge)
        })
    }

    #[test]
    fn a_body_of_two_parts_shows_the_edges_of_each_and_not_the_space_it_takes() {
        let camera = around(JOINED_MIDDLE, -35.0, 25.0, 130.0);
        let bodies = test_scene::bodies();
        let shown = in_mm(&camera, &bodies);
        let words = shown.words();
        for length in ["20 mm", "30 mm", "40 mm", "80 mm"] {
            assert!(words.contains(&length), "{length} is not among {words:?}");
        }
        // The wide part's top and both sides of its base, then the upright part's top and base.
        assert_eq!(words.iter().filter(|text| **text == "50 mm").count(), 3);
        assert_eq!(words.iter().filter(|text| **text == "20 mm").count(), 2);
    }

    #[test]
    fn every_size_is_the_true_length_of_the_edge_it_lies_on() {
        let bodies = test_scene::bodies();
        for height in [-40, -15, 15, 30, 55] {
            for bearing in (5..360).step_by(15) {
                let camera = around(JOINED_MIDDLE, bearing.into(), height.into(), 130.0);
                let shown = in_mm(&camera, &bodies);
                assert!(shown.lines.len() >= 4, "from {bearing}°, {height}° up");
                for (text, line) in shown.lines {
                    if text == GAP_BENEATH {
                        continue;
                    }
                    assert!(
                        is_true_of(&camera, &bodies[0], &text, line),
                        "{text} from {bearing}°, {height}° up"
                    );
                }
            }
        }
    }

    /// 24 mm across and 40 mm long.
    fn rod(along: DVec3) -> Mesh {
        let ends = [MIDDLE - along * 20.0, MIDDLE + along * 20.0];
        let mut rod = Mesh::rod(ends, 12.0, Vec3::ONE);
        rod.sort_triangles();
        rod
    }

    #[test]
    fn a_round_body_shows_how_wide_and_how_long_it_is_from_every_side() {
        for along in [DVec3::Z, DVec3::Y] {
            let bodies = [rod(along)];
            for height in [-50, -20, 0, 20, 50] {
                for bearing in (5..360).step_by(15) {
                    let camera = from(bearing.into(), height.into(), 110.0);
                    let sight = camera.sight_to(MIDDLE).normalize();
                    let shown = in_mm(&camera, &bodies);
                    let words = shown.words();
                    let place = format!("from {bearing}°, {height}° up along {along}: {words:?}");
                    assert!(words.contains(&"Ø 24 mm"), "{place}");
                    // Seen nearly end-on, how long it is cannot be made out.
                    if sight.dot(along).abs() < 0.8 {
                        assert!(words.contains(&"40 mm"), "{place}");
                    }
                    let is_known = |text: &&str| ["Ø 24 mm", "40 mm"].contains(text);
                    assert!(words.iter().all(is_known), "{place}");
                }
            }
        }
    }

    #[test]
    fn many_holes_of_one_size_have_one_label_that_counts_them() {
        let holes = |count: u8| {
            let mut block = Mesh::default();
            let half = DVec3::new(40.0, 20.0, 5.0);
            block.push_box(
                (MIDDLE - half).as_vec3(),
                (MIDDLE + half).as_vec3(),
                Vec3::ONE,
            );
            let mut block = block.outlined();
            block.rounds = (0..count)
                .map(|nth| {
                    let middle = MIDDLE + DVec3::X * (f64::from(nth) * 12.0 - 30.0);
                    Round {
                        ends: [-5.0, 5.0].map(|up| middle + DVec3::Z * up),
                        radius: 4.0,
                        is_hole: true,
                    }
                })
                .collect();
            block
        };
        let camera = from(30.0, 50.0, 160.0);
        for (count, label, expected) in [(2, "Ø 8 mm", 2), (5, "5 × Ø 8 mm", 1)] {
            let shown = in_mm(&camera, &[holes(count)]);
            let words = shown.words();
            let across: Vec<_> = words.iter().filter(|text| text.contains('Ø')).collect();
            assert_eq!(across, vec![&label; expected], "{words:?}");
        }
    }

    #[test]
    fn sizes_leave_what_the_body_is_resized_by_in_sight() {
        let rod = rod(DVec3::Z);
        let contact = FloorContact::of(&rod).expect("not empty");
        let sizes = Sizes::of(&rod, &contact);
        let middle = sizes.bounds[0].midpoint(sizes.bounds[1]);
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let input = || RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for bearing in 0..12 {
            let camera = around(middle, f64::from(bearing) * 30.0, 30.0, 150.0);
            let handles = size_handles(&camera, VIEWPORT, &sizes, 1.0);
            let spaces = size_handles::spaces(&handles, 1.0);
            assert!(spaces.len() > 3);
            let space = Space {
                room: screen,
                taken: spaces.clone(),
            };
            let mut output = ctx.run_pass(input(), |ctx| {
                let bodies = slice::from_ref(&rod);
                let unit = LengthUnit::Millimetre;
                let labels = SizeLabels::place(
                    ctx,
                    &camera,
                    VIEWPORT,
                    bodies,
                    Measured::all_of(0),
                    unit,
                    &space,
                );
                assert_eq!(labels.sizes.len(), 2, "how wide and how long");
                for label in labels.sizes.iter().map(|size| size.label) {
                    let is_over = |space: &Rect| space.intersects(label);
                    assert!(!spaces.iter().any(is_over), "{label} from {bearing}");
                }
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn sizes_keep_clear_of_the_label_that_says_how_far_a_drag_has_come() {
        let mut block = body([Vec3::ZERO, Vec3::new(12.0, 12.0, 34.0)]);
        block.sort_triangles();
        let sizes = Sizes::of(&block, &FloorContact::of(&block).expect("not empty"));
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let input = || RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        let mut would_be_covered = 0;
        for bearing in 0..12 {
            let middle = sizes.own.middle();
            let camera = around(middle, f64::from(bearing) * 30.0, 30.0, 150.0);
            for handle in size_handles(&camera, VIEWPORT, &sizes, 1.0) {
                let ray = camera.ray(handle.at, VIEWPORT);
                let mut mover = Mover::default();
                mover.grab(
                    BodyId(1),
                    Grip::Size(handle.pull),
                    &sizes,
                    handle.place,
                    ray,
                );
                let carried = mover.carried().expect("in hand");
                let mut output = ctx.run_pass(input(), |ctx| {
                    let unit = LengthUnit::Millimetre;
                    let label =
                        size_handles::change_label(ctx, &handle, carried, &[], unit, screen);
                    let label = label.expect("a label").space;
                    let covered = |taken: Vec<Rect>| {
                        let space = Space {
                            room: screen,
                            taken,
                        };
                        let bodies = slice::from_ref(&block);
                        let labels = SizeLabels::place(
                            ctx,
                            &camera,
                            VIEWPORT,
                            bodies,
                            Measured::all_of(0),
                            unit,
                            &space,
                        );
                        assert!(!labels.sizes.is_empty());
                        let mut sizes = labels.sizes.iter();
                        sizes.any(|size| size.label.intersects(label))
                    };
                    would_be_covered += u32::from(covered(Vec::new()));
                    assert!(!covered(vec![label]), "from {bearing}");
                });
                output.textures_delta.clear();
            }
        }
        assert!(would_be_covered > 0, "they had something to avoid");
    }

    #[test]
    fn a_round_body_seen_exactly_from_above_or_the_side_is_measured_across() {
        let bodies = [rod(DVec3::Z)];
        for (view, expected) in [
            (StandardView::Top, &["Ø 24 mm"][..]),
            (StandardView::Front, &["40 mm", "Ø 24 mm"]),
        ] {
            let shown = in_mm(&flat(view), &bodies);
            for text in expected {
                assert!(
                    shown.words().contains(text),
                    "{view:?}: {:?}",
                    shown.words()
                );
            }
        }
    }

    #[test]
    fn a_part_that_sticks_out_above_the_floor_says_how_far_up_it_is() {
        // Alone, as the blocks around it stand in front from some sides.
        let bodies = &test_scene::bodies()[..1];
        for height in [10, 25, 40] {
            // Round either end that sticks out, as far as they can be seen past the wide part.
            for bearing in (-150..=-30).step_by(10).chain((30..=150).step_by(10)) {
                let camera = around(JOINED_MIDDLE, bearing.into(), height.into(), 130.0);
                let shown = in_mm(&camera, bodies);
                let gaps: Vec<_> = shown
                    .lines
                    .iter()
                    .filter(|(text, _)| text.contains("floor"))
                    .collect();
                let place = format!("{bearing}°, {height}° up");
                assert_eq!(gaps.len(), 1, "from {place}: {:?}", shown.words());
                let (text, line) = gaps[0];
                assert_eq!(text, GAP_BENEATH);
                let is_a_drop = drops(&bodies[0]).into_iter().any(|ends| {
                    ends.into_iter().zip(line).all(|(end, shown)| {
                        let at = camera.pixel_of(end, VIEWPORT).unwrap().as_vec2();
                        shown.distance(Pos2::new(at.x, at.y)) < 1.0
                    })
                });
                assert!(is_a_drop, "from {place}: {line:?}");
            }
        }
    }

    #[test]
    fn the_line_of_a_height_never_seems_to_start_from_something_lower_down() {
        // The side of a cupboard with two pegs, above a batten that hides the wall beneath them.
        let pegs = [-80.0, 80.0].map(|y| [DVec3::new(0.0, y, 700.0), DVec3::new(60.0, y, 700.0)]);
        let [mut side, other] = pegs.map(|ends| Mesh::rod(ends, 12.0, Vec3::ONE));
        side.rounds.extend(other.rounds);
        let (min, max) = (Vec3::new(-18.0, -150.0, 0.0), Vec3::new(0.0, 150.0, 900.0));
        side.push_box(min, max, Vec3::ONE);
        let batten = body([Vec3::new(0.0, -120.0, 400.0), Vec3::new(25.0, 120.0, 430.0)]);
        let bodies = [side, batten];
        let mut count = 0;
        for bearing in (-70..=70).step_by(10) {
            for height in [15.0, 30.0] {
                let camera = around(DVec3::Z * 450.0, bearing.into(), height, 2200.0);
                let shown = in_mm(&camera, &bodies);
                for (_, line) in shown
                    .lines
                    .iter()
                    .filter(|(text, _)| text.contains("floor"))
                {
                    let is_top = |[top, _]: [DVec3; 2]| {
                        let at = camera.pixel_of(top, VIEWPORT).expect("in view").as_vec2();
                        line[0].distance(Pos2::new(at.x, at.y)) < 1.0
                    };
                    let is_whole = drops(&bodies[0]).into_iter().any(is_top);
                    assert!(is_whole, "from {bearing}°, {height}° up: {line:?}");
                    count += 1;
                }
            }
        }
        assert!(count > 20, "only {count} of 30");
    }

    #[test]
    fn sizes_and_heights_are_said_each_without_the_other() {
        let bodies = &test_scene::bodies()[..1];
        let camera = around(JOINED_MIDDLE, -60.0, 25.0, 130.0);
        let said = |has_sizes, has_heights| {
            let measured = Measured {
                body: 0,
                has_sizes,
                has_heights,
            };
            let ctx = egui::Context::default();
            let unit = LengthUnit::Millimetre;
            let shown = what_is_said(&ctx, &camera, (bodies, measured), unit, 1.0);
            let words = shown.words().into_iter().map(str::to_owned);
            words.partition::<Vec<_>, _>(|text| text == GAP_BENEATH)
        };
        let (heights, sizes) = said(true, true);
        assert!(heights.len() == 1 && !sizes.is_empty());
        assert_eq!(said(false, true), (heights, Vec::new()));
        let (heights, sizes) = said(true, false);
        assert!(heights.is_empty() && !sizes.is_empty());
        assert_eq!(said(false, false), Default::default());
    }

    #[test]
    fn saying_how_far_up_a_part_is_costs_at_most_a_repeat_of_a_size_and_only_close_to() {
        let bodies = &test_scene::bodies()[..1];
        let plain = |camera: &Camera| {
            let ctx = egui::Context::default();
            let mut words = Vec::new();
            for _ in 0..2 {
                let input = RawInput {
                    screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                    ..Default::default()
                };
                let mut output = ctx.run_pass(input, |ctx| {
                    let unit = LengthUnit::Millimetre;
                    let [sizes, repeats] = measures(camera, VIEWPORT, bodies, 0, unit);
                    let space = Space::all_of(room(ctx));
                    let mut labels = SizeLabels::default();
                    labels.add_sizes(ctx, sizes.iter().chain(&repeats), &space);
                    words = labels
                        .sizes
                        .iter()
                        .map(|size| size.text.text().to_owned())
                        .collect();
                });
                output.textures_delta.clear();
            }
            words.sort_unstable();
            words
        };
        for (distance, is_close) in [(110.0, true), (130.0, false), (150.0, false)] {
            for height in [10, 20, 30] {
                for bearing in (-150..=150).step_by(20) {
                    let camera = around(JOINED_MIDDLE, bearing.into(), height.into(), distance);
                    let shown = in_mm(&camera, bodies);
                    let mut words = shown.words();
                    words.retain(|text| *text != GAP_BENEATH);
                    let mut expected = plain(&camera);
                    if is_close {
                        words.dedup();
                        expected.dedup();
                    }
                    assert_eq!(words, expected, "{bearing}°, {height}° up, {distance} mm");
                }
            }
        }
    }

    #[test]
    fn a_body_wholly_above_the_floor_leaves_its_gap_to_its_tag() {
        let camera = around(JOINED_MIDDLE, -60.0, 15.0, 130.0);
        let upright = body([Vec3::new(-10.0, -40.0, 10.0), Vec3::new(10.0, 40.0, 50.0)]);
        let shown = in_mm(&camera, &[upright]);
        assert!(!shown.words().contains(&GAP_BENEATH));
    }

    #[test]
    fn the_top_and_the_bottom_each_have_their_sizes_once() {
        for bearing in [-60.0, 40.0, 130.0, 220.0] {
            for height in [-30.0, 30.0] {
                let camera = from(bearing, height, 200.0);
                let shown = in_mm(&camera, &[body(BLOCK)]);
                let words = shown.words();
                assert_eq!(words, ["20 mm", "50 mm", "50 mm", "80 mm", "80 mm"]);
                for length in ["50 mm", "80 mm"] {
                    let is_at = |level: f32| {
                        let mut at_level = body(BLOCK);
                        at_level
                            .edges
                            .retain(|edge| edge.ends.iter().all(|end| end.z == f64::from(level)));
                        let mut lines = shown.lines.iter().filter(|(text, _)| text == length);
                        lines.any(|(text, line)| is_true_of(&camera, &at_level, text, *line))
                    };
                    let [bottom, top] = BLOCK.map(|corner| is_at(corner.z));
                    assert!(bottom && top, "{length} from {bearing}°, {height}° up");
                }
            }
        }
    }

    #[test]
    fn edges_behind_something_else_are_not_measured() {
        let camera = from(-90.0, 20.0, 200.0);
        // In front of the whole block, and then only of its left half.
        let wall = |right: f32| body([Vec3::new(50.0, 20.0, -50.0), Vec3::new(right, 22.0, 90.0)]);
        let hidden = in_mm(&camera, &[body(BLOCK), wall(200.0)]);
        assert!(hidden.labels.is_empty(), "{:?}", hidden.labels);

        let half = in_mm(&camera, &[body(BLOCK), wall(125.0)]);
        for length in ["20 mm", "50 mm", "80 mm"] {
            assert!(half.words().contains(&length), "{length}");
        }
        let edge_of_wall = camera
            .pixel_of(DVec3::new(125.0, 20.0, 15.0), VIEWPORT)
            .unwrap();
        for (text, line) in half.lines {
            for end in line {
                let past = f64::from(end.x) - edge_of_wall.x;
                assert!(past > -30.0, "{text} runs behind the wall to {end}");
            }
        }
    }

    #[test]
    fn a_shelf_shows_all_of_its_sizes_between_the_sides_that_it_touches() {
        let board = |min: [f32; 3], max: [f32; 3]| body([min.into(), max.into()]);
        let bodies = [
            board([-382.0, -140.0, 918.0], [382.0, 140.0, 936.0]),
            board([-400.0, -150.0, 18.0], [-382.0, 150.0, 1818.0]),
            board([382.0, -150.0, 18.0], [400.0, 150.0, 1818.0]),
        ];
        for bearing in [-110.0, -90.0, -70.0] {
            let camera = around(DVec3::new(0.0, 0.0, 927.0), bearing, 30.0, 1500.0);
            let shown = in_mm(&camera, &bodies);
            let mut words = shown.words();
            words.dedup();
            assert_eq!(words, ["18 mm", "280 mm", "764 mm"], "from {bearing}°");
        }
    }

    #[test]
    fn sizes_can_be_read_from_all_round() {
        for distance in [170.0, 230.0] {
            for height in [-60, -35, -15, 15, 35, 60] {
                for bearing in (10..360).step_by(20) {
                    let camera = from(bearing.into(), height.into(), distance);
                    for scale in [1.0, 1.5] {
                        let ctx = egui::Context::default();
                        let unit = LengthUnit::Millimetre;
                        let shown = sizes(&ctx, &camera, &[body(BLOCK)], unit, scale);
                        let place = format!("{bearing}°, {height}° up, {distance} mm, x{scale}");
                        let mut words = shown.words();
                        words.dedup();
                        assert_eq!(words, ["20 mm", "50 mm", "80 mm"], "{place}");
                        assert_labels_are_clear(&ctx, &shown, &place);
                    }
                }
            }
        }
    }

    #[test]
    fn sizes_of_two_parts_never_cover_each_other() {
        let bodies = test_scene::bodies();
        for bearing in (0..360).step_by(10) {
            let ctx = egui::Context::default();
            let camera = around(JOINED_MIDDLE, bearing.into(), 30.0, 130.0);
            let shown = sizes(&ctx, &camera, &bodies, LengthUnit::Millimetre, 1.0);
            assert_labels_are_clear(&ctx, &shown, &format!("{bearing}°"));
        }
    }

    #[track_caller]
    fn assert_labels_are_clear(ctx: &egui::Context, shown: &Shown, place: &str) {
        for (index, (text, rect)) in shown.labels.iter().enumerate() {
            assert!(room(ctx).contains_rect(*rect), "{text} at {place}");
            for (other, taken) in &shown.labels[..index] {
                assert!(!rect.intersects(*taken), "{text}, {other} at {place}");
            }
        }
    }

    #[test]
    fn a_flat_view_shows_every_side_that_faces_it() {
        for (view, expected) in [
            (StandardView::Top, ["50 mm", "50 mm", "80 mm", "80 mm"]),
            (StandardView::Bottom, ["50 mm", "50 mm", "80 mm", "80 mm"]),
            (StandardView::Front, ["20 mm", "20 mm", "50 mm", "50 mm"]),
            (StandardView::Left, ["20 mm", "20 mm", "80 mm", "80 mm"]),
        ] {
            let shown = in_mm(&flat(view), &[body(BLOCK)]);
            assert_eq!(shown.words(), expected, "{view:?}");
        }
    }

    #[test]
    fn every_side_of_a_face_is_measured_when_looked_at_nearly_straight_on() {
        for (bearing, height) in [(-90.0, 0.0), (-83.0, 6.0), (-100.0, -12.0), (-78.0, 14.0)] {
            let camera = from(bearing, height, 200.0);
            let shown = in_mm(&camera, &[body(BLOCK)]);
            for x in [100.0, 150.0] {
                let ends = [5.0, 25.0].map(|z| {
                    let at = camera
                        .pixel_of(DVec3::new(x, 40.0, z), VIEWPORT)
                        .unwrap()
                        .as_vec2();
                    Pos2::new(at.x, at.y)
                });
                let is_here = |line: &[Pos2; 2]| {
                    let near = |a: Pos2, b: Pos2| a.distance(b) < 5.0;
                    near(line[0], ends[0]) && near(line[1], ends[1])
                };
                assert!(
                    shown.lines.iter().any(|(_, line)| is_here(line)),
                    "upright at {x} from {bearing}°, {height}° up"
                );
            }
            let wide = shown
                .words()
                .iter()
                .filter(|text| **text == "50 mm")
                .count();
            assert_eq!(wide, 2, "from {bearing}°, {height}° up");
        }
    }

    #[test]
    fn all_three_sides_of_a_triangle_are_measured() {
        let ramp = &test_scene::bodies()[4..];
        let middle = DVec3::new(-80.0, 45.0, 12.0);
        for (bearing, height) in [(0.0, 0.0), (180.0, 0.0), (15.0, 10.0), (35.0, 30.0)] {
            let camera = around(middle, bearing, height, 120.0);
            let shown = in_mm(&camera, ramp);
            for length in ["30 mm", "40 mm", "50 mm"] {
                assert!(
                    shown.words().contains(&length),
                    "{length} from {bearing}°, {height}° up"
                );
            }
            for (text, line) in shown.lines {
                assert!(is_true_of(&camera, &ramp[0], &text, line), "{text}");
            }
        }
    }

    /// The end wall of a house with a roof of 50 mm to either side, with nothing to it but its edges.
    fn house() -> Mesh {
        let outline = [
            [-40.0, 0.0],
            [40.0, 0.0],
            [40.0, 25.0],
            [0.0, 55.0],
            [-40.0, 25.0],
        ];
        let looks = [
            [0.0, -1.0],
            [1.0, 0.0],
            [0.6, 0.8],
            [-0.6, 0.8],
            [-1.0, 0.0],
        ];
        let mut house = Mesh::default();
        house.edges.extend((0..outline.len()).map(|start| {
            let ends = [outline[start], outline[(start + 1) % outline.len()]];
            let [y, z] = looks[start];
            Edge {
                ends: ends.map(|[y, z]| DVec3::new(0.0, y, z)),
                faces: [DVec3::X, DVec3::new(0.0, y, z)],
            }
        }));
        house
    }

    #[test]
    fn each_of_two_slopes_has_its_cut_and_the_one_nearest_the_pointer_its_fence() {
        let middle = DVec3::Z * 25.0;
        let camera = around(middle, 0.0, 0.0, 150.0);
        let house = [house()];
        let on_screen = |at| to_point(camera.pixel_of(at, VIEWPORT).expect("in view"), 1.0);
        for side in [-1.0, 1.0] {
            let ctx = egui::Context::default();
            let pointer = on_screen(DVec3::new(0.0, 20.0 * side, 45.0));
            let input = RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0))),
                events: vec![egui::Event::PointerMoved(pointer)],
                ..Default::default()
            };
            let mut output = ctx.run_pass(input, |ctx| {
                let space = Space::all_of(room(ctx));
                let unit = LengthUnit::Millimetre;
                let shown = SizeLabels::place(
                    ctx,
                    &camera,
                    VIEWPORT,
                    &house,
                    Measured::all_of(0),
                    unit,
                    &space,
                );
                let cuts = shown.sizes.iter().filter(|size| size.cut.is_some());
                let cuts: Vec<_> = cuts.map(|size| size.text.text()).collect();
                assert_eq!(cuts, ["50 mm\ncut 36.87°, 25 mm side on fence"; 2]);
                let [fence] = &shown.fences[..] else {
                    panic!("{} fences", shown.fences.len());
                };
                let is_right_of_middle = |at: Pos2| at.x > on_screen(middle).x;
                let [end, _] = fence.mark.ends();
                assert_eq!(is_right_of_middle(end), is_right_of_middle(pointer));
            });
            output.textures_delta.clear();
        }
    }

    #[test]
    fn a_fence_runs_along_the_side_to_hold_just_clear_of_the_body() {
        for scale in [1.0, 1.5] {
            for (rise, side, away) in [
                (30.0, [[60.0, 0.0], [60.0, 30.0]], DVec3::Y),
                (50.0, [[20.0, 0.0], [60.0, 0.0]], -DVec3::Z),
            ] {
                let camera = around(RAMP_MIDDLE, 0.0, 5.0, 130.0);
                let ctx = egui::Context::default();
                let unit = LengthUnit::Millimetre;
                let shown = sizes(&ctx, &camera, &[ramp(rise)], unit, scale);
                let [fence] = shown.fences[..] else {
                    panic!("{} fences", shown.fences.len());
                };
                let on_screen = |at| to_point(camera.pixel_of(at, VIEWPORT).unwrap(), scale);
                // The end of the ramp nearest to the eye.
                let side = side.map(|[y, z]| DVec3::new(-70.0, y, z));
                let [from, to] = side.map(on_screen);
                let along = (to - from).normalized();
                let away = on_screen(side[0] + away) - from;
                let away = (away - along * away.dot(along)).normalized();
                for end in fence {
                    let off = (end - from).dot(away);
                    assert!((8.0..16.0).contains(&off), "{off} off, {rise} mm high");
                }
                let reach = fence.map(|end| (end - from).dot(along));
                let [first, last] = [reach[0].min(reach[1]), reach[0].max(reach[1])];
                assert!((-15.0..0.0).contains(&first), "{first}");
                assert!((0.0..15.0).contains(&(last - from.distance(to))), "{last}");
            }
        }
    }

    const RAMP_MIDDLE: DVec3 = DVec3::new(-80.0, 45.0, 12.0);

    /// The one in the scene, 40 mm deep, made this high.
    fn ramp(height: f64) -> Mesh {
        let ramp = test_scene::bodies().remove(4);
        let contact = FloorContact::of(&ramp).expect("not empty");
        let change = Change::Resize {
            size: changes::Size::Stretched(Axis::Z, End::Max),
            called: Axis::Z,
            length: height,
        };
        change.apply(&ramp, &contact).expect("something is left").0
    }

    #[test]
    fn a_triangle_shows_the_angles_in_and_outside_both_ends_of_its_long_side_and_its_sizes() {
        for (bearing, height) in [(0.0, 0.0), (180.0, 0.0), (15.0, 10.0), (35.0, 30.0)] {
            let camera = around(RAMP_MIDDLE, bearing, height, 120.0);
            for (rise, expected, cut) in [
                (
                    30.0,
                    ["126.87°", "143.13°", "36.87°", "53.13°"],
                    "cut 36.87°, 30 mm side on fence",
                ),
                (
                    36.0,
                    ["131.99°", "138.01°", "41.99°", "48.01°"],
                    "cut 41.99°, 36 mm side on fence",
                ),
                (
                    40.0,
                    ["135°", "135°", "45°", "45°"],
                    "cut 45°, either side on fence",
                ),
                (
                    50.0,
                    ["128.66°", "141.34°", "38.66°", "51.34°"],
                    "cut 38.66°, 40 mm side on fence",
                ),
            ] {
                let shown = in_mm(&camera, &[ramp(rise)]);
                let place = format!("{rise} mm high from {bearing}°, {height}° up");
                let is_either = cut.contains("either");
                assert_eq!(shown.fences.len(), usize::from(!is_either), "{place}");
                assert_eq!(shown.words().contains(&"fence"), !is_either, "{place}");
                assert_eq!(shown.angles(), expected, "{place}");
                assert_eq!(shown.cuts, [cut], "{place}");
                let long_side = LengthUnit::Millimetre.describe(rise.hypot(40.0));
                for length in [&*format!("{rise} mm"), "40 mm", &long_side] {
                    assert!(shown.words().contains(&length), "{length}, {place}");
                }
            }
        }
    }

    #[test]
    fn an_angle_is_shown_with_an_arc_from_one_edge_or_what_carries_it_on_to_the_other() {
        let body = ramp(30.0);
        for scale in [1.0, 1.5] {
            for bearing in [-30.0, 0.0, 30.0] {
                let camera = around(RAMP_MIDDLE, bearing, 25.0, 120.0);
                let ctx = egui::Context::default();
                let unit = LengthUnit::Millimetre;
                let shown = sizes(&ctx, &camera, slice::from_ref(&body), unit, scale);
                assert_eq!(shown.arcs.len(), 4);
                for (text, arc) in &shown.arcs {
                    let is_on = |at: Pos2, spare: f32| {
                        body.edges.iter().any(|edge| {
                            let [from, to] = edge
                                .ends
                                .map(|end| camera.pixel_of(end, VIEWPORT).unwrap())
                                .map(|at| to_point(at, scale));
                            let along = to - from;
                            let share = (at - from).dot(along) / along.length_sq();
                            at.distance(from + along * share.clamp(-spare, 1.0 + spare)) < 0.1
                        })
                    };
                    let is_on_an_edge = |at| is_on(at, 0.0);
                    let (first, last) = (arc[0], arc[arc.len() - 1]);
                    let place = format!("{text} from {bearing}° at x{scale}");
                    let is_outside = is_outside(text);
                    assert!(is_on(first, 1.0) && is_on_an_edge(last), "{place}");
                    assert_eq!(is_on_an_edge(first), !is_outside, "{place}");
                    assert!(!is_on_an_edge(arc[arc.len() / 2]), "{place}");
                    assert!(first.distance(last) > 8.0, "{place}");
                }
            }
        }
    }

    #[test]
    fn the_angles_can_be_read_from_wherever_their_side_is_seen_and_leave_handles_free() {
        let ctx = egui::Context::default();
        let screen = Rect::from_min_size(Pos2::ZERO, vec2(1280.0, 800.0));
        let input = || RawInput {
            screen_rect: Some(screen),
            ..Default::default()
        };
        for (rise, height) in [(30, -20), (30, 5), (30, 25), (30, 45), (36, 5), (36, 25)] {
            let mut body = ramp(rise.into());
            body.sort_triangles();
            let sizes = Sizes::of(&body, &FloorContact::of(&body).expect("not empty"));
            for bearing in (-60..=60).step_by(15).chain((120..=240).step_by(15)) {
                let camera = around(RAMP_MIDDLE, bearing.into(), height.into(), 110.0);
                let handles = size_handles(&camera, VIEWPORT, &sizes, 1.0);
                let spaces = size_handles::spaces(&handles, 1.0);
                for taken in [Vec::new(), spaces] {
                    let space = Space {
                        room: screen,
                        taken,
                    };
                    let mut output = ctx.run_pass(input(), |ctx| {
                        let unit = LengthUnit::Millimetre;
                        let bodies = slice::from_ref(&body);
                        let shown = SizeLabels::place(
                            ctx,
                            &camera,
                            VIEWPORT,
                            bodies,
                            Measured::all_of(0),
                            unit,
                            &space,
                        );
                        let place = format!(
                            "{bearing}°, {height}° up, {rise} mm high, beside {} handles",
                            space.taken.len()
                        );
                        let words = shown.angles.iter().map(|angle| angle.text.text());
                        let (outside, inside): (Vec<_>, Vec<_>) =
                            words.partition(|text| is_outside(text));
                        assert_eq!(outside.len(), 2, "from {place}");
                        let is_brief = shown.cuts().any(|(_, cut)| cut.is_short);
                        let is_named = shown.fences.iter().any(|fence| fence.label.is_some());
                        assert!(is_named || !is_brief, "which side, from {place}");
                        for fence in &shown.fences {
                            let [start, end] = fence.mark.ends();
                            for step in 0..=20_u8 {
                                let at = start.lerp(end, f32::from(step) / 20.0);
                                let at = DVec2::new(at.x.into(), at.y.into());
                                let hit = body.nearest_to(camera.ray(at, VIEWPORT));
                                assert!(hit.is_none(), "a fence across it, from {place}");
                            }
                        }
                        assert_eq!(shown.cuts().count(), 1, "from {place}");
                        // Seen at a steep slant, there may be no room left inside.
                        let sight = camera.sight_to(RAMP_MIDDLE).normalize();
                        if sight.x.abs() > 0.7 {
                            assert_eq!(inside.len(), 2, "from {place}");
                        }
                        let sizes = shown.sizes.iter().map(|size| &size.says);
                        let sizes: BTreeSet<_> = sizes.collect();
                        // From the end, how deep it is can hardly be seen.
                        let least = if sight.x.abs() > 0.95 { 3 } else { 4 };
                        assert!(sizes.len() >= least, "from {place}: {sizes:?}");
                        let labels: Vec<_> = shown.labels().collect();
                        for (index, label) in labels.iter().enumerate() {
                            let others = labels[..index].iter().chain(&space.taken);
                            let arcs = shown.angles.iter().flat_map(|angle| angle.arc.space());
                            let others: Vec<_> = others.copied().chain(arcs).collect();
                            let is_clear = others.iter().all(|other| !other.intersects(*label));
                            assert!(is_clear, "{label} from {place}");
                        }
                    });
                    output.textures_delta.clear();
                }
            }
        }
    }

    #[test]
    fn angles_are_not_shown_through_anything_or_from_behind() {
        let straight_on = around(RAMP_MIDDLE, 0.0, 10.0, 120.0);
        let wall = body([Vec3::new(-50.0, 0.0, -20.0), Vec3::new(-48.0, 90.0, 60.0)]);
        assert_eq!(in_mm(&straight_on, &[ramp(30.0)]).arcs.len(), 4);
        assert!(in_mm(&straight_on, &[ramp(30.0), wall]).arcs.is_empty());
        // Facing the slope, from where both flat ends are seen edge-on.
        let along = around(RAMP_MIDDLE, -90.0, 30.0, 120.0);
        assert!(in_mm(&along, &[ramp(30.0)]).arcs.is_empty());
    }

    #[test]
    fn what_stands_in_the_way_outside_a_corner_leaves_the_angle_inside_it() {
        let camera = around(RAMP_MIDDLE, 0.0, 5.0, 120.0);
        let beside_foot = [Vec3::new(-90.0, -20.0, -30.0), Vec3::new(-69.0, 19.9, 60.0)];
        let shown = in_mm(&camera, &[ramp(30.0), body(beside_foot)]);
        assert_eq!(shown.angles(), ["126.87°", "36.87°", "53.13°"]);
    }

    #[test]
    fn a_block_shows_no_angles_and_no_cuts() {
        for bearing in (0..360).step_by(30) {
            let shown = in_mm(&from(bearing.into(), 30.0, 200.0), &[body(BLOCK)]);
            assert!(shown.arcs.is_empty() && shown.cuts.is_empty());
        }
    }

    #[test]
    fn a_cut_names_the_side_to_hold_in_the_unit_chosen() {
        let camera = around(RAMP_MIDDLE, 15.0, 10.0, 120.0);
        for (unit, expected) in [
            (LengthUnit::Centimetre, "cut 36.87°, 3 cm side on fence"),
            (LengthUnit::Inch, "cut 36.87°, 1.1811 in side on fence"),
        ] {
            let ctx = egui::Context::default();
            let shown = sizes(&ctx, &camera, &[ramp(30.0)], unit, 1.0);
            assert_eq!(shown.cuts, [expected]);
        }
    }

    #[test]
    fn equal_sides_in_line_with_each_other_are_both_measured() {
        // The wide part sticks out by the same amount on either side of the upright one.
        let camera = around(JOINED_MIDDLE, -90.0, 0.0, 130.0);
        let shown = in_mm(&camera, &test_scene::bodies());
        for (length, count) in [("15 mm", 2), ("20 mm", 2), ("30 mm", 2), ("40 mm", 2)] {
            let found = shown.words().iter().filter(|text| **text == length).count();
            assert_eq!(found, count, "{length} among {:?}", shown.words());
        }
    }

    #[test]
    fn sizes_are_exact_in_every_unit() {
        let block = [body([Vec3::ZERO, Vec3::new(25.4, 50.8, 12.345)])];
        let middle = DVec3::new(12.7, 25.4, 6.0);
        let camera = Camera::looking_at(middle, middle + DVec3::new(60.0, -70.0, 50.0));
        for (unit, expected) in [
            (LengthUnit::Millimetre, ["12.345 mm", "25.4 mm", "50.8 mm"]),
            (LengthUnit::Centimetre, ["1.2345 cm", "2.54 cm", "5.08 cm"]),
            (LengthUnit::Metre, ["0.012345 m", "0.0254 m", "0.0508 m"]),
            (LengthUnit::Inch, ["0.486 in", "1 in", "2 in"]),
        ] {
            let ctx = egui::Context::default();
            let shown = sizes(&ctx, &camera, &block, unit, 1.0);
            let mut words = shown.words();
            words.dedup();
            assert_eq!(words, expected);
        }
    }

    #[test]
    fn a_thin_sheet_says_how_thick_it_is_and_never_repeats_a_size_right_beside_itself() {
        let sheet = body([BLOCK[0], BLOCK[1].with_z(BLOCK[0].z + 0.5)]);
        let shown = in_mm(&from(-60.0, 30.0, 200.0), &[sheet]);
        assert_eq!(shown.words(), ["0.5 mm", "50 mm", "80 mm"]);
    }

    #[test]
    fn sizes_stay_in_view_when_the_edges_run_off_the_window() {
        // Close to a corner, with the far ends of the edges behind the camera or off to the side.
        let corner = DVec3::new(150.0, 40.0, 25.0);
        let camera = Camera::looking_at(corner, corner + DVec3::new(9.0, 14.0, 12.0));
        let ctx = egui::Context::default();
        let shown = sizes(&ctx, &camera, &[body(BLOCK)], LengthUnit::Millimetre, 1.0);
        assert!(shown.labels.len() >= 2, "{:?}", shown.labels);
        for (text, rect) in &shown.labels {
            assert!(room(&ctx).contains_rect(*rect), "{text} at {rect}");
        }
        assert!(shown.taken.iter().all(|rect| rect.is_finite()));
    }

    #[test]
    fn nothing_is_drawn_from_inside_or_facing_away() {
        let inside = Camera::looking_at(MIDDLE, MIDDLE + DVec3::new(5.0, 5.0, 5.0));
        let eye = MIDDLE + DVec3::new(0.0, -200.0, 0.0);
        let away = Camera::looking_at(eye - DVec3::Y, eye);
        for camera in [inside, away] {
            let shown = in_mm(&camera, &[body(BLOCK)]);
            assert!(shown.labels.is_empty() && shown.taken.is_empty());
        }
    }

    #[test]
    fn the_space_taken_covers_every_label_and_lets_presses_through() {
        let ctx = egui::Context::default();
        let camera = from(-60.0, 30.0, 200.0);
        let shown = sizes(&ctx, &camera, &[body(BLOCK)], LengthUnit::Millimetre, 1.0);
        assert_eq!(shown.labels.len(), 5);
        for (_, label) in &shown.labels {
            assert!(shown.taken.iter().any(|rect| rect.contains_rect(*label)));
            assert!(!owns_pointer(&ctx, label.center()));
        }
    }
}
