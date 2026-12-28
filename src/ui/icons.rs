//! Pictures for the toolbar's buttons, drawn on the spot so that they stay sharp at any scale.

use std::f32::consts::TAU;

use egui::{Color32, Painter, Pos2, Rect, Shape, Stroke, pos2};

use super::to_color;
use crate::viewport::axes::{Axis, WorkPlane};

/// Icons are drawn on a square this many units wide.
const GRID: f32 = 24.0;
const LINE_WIDTH: f32 = 1.8;
const THIN_LINE_WIDTH: f32 = 1.2;
/// How much of its colour a plane keeps between its lines.
const PLANE_FILL: f32 = 0.45;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Icon {
    /// A sheet of paper with a corner folded over.
    Paper,
    Folder,
    Disk,
    /// The usual arrow of a mouse.
    Pointer,
    /// An arrow that turns back on itself.
    Undo,
    Redo,
    Clock,
    /// Lines of writing, each with a dot in front.
    List,
    /// A board with the cuts to saw it up.
    CutSheet,
    /// A plank with the cuts to saw it up.
    CutLength,
    Box,
    Cylinder,
    /// A sheet as it stands, in its own colour.
    Plane(WorkPlane),
    OpenPadlock,
    ClosedPadlock,
    Magnet,
    /// An eye over a line.
    EyeAboveFloor,
    Eye,
    /// An arrow between two marks, as on a drawing.
    Dimension,
    /// An arrow from a block down to a line.
    HeightAboveFloor,
}

impl Icon {
    /// Draws the icon in a square. `accent` picks out a part of some icons.
    pub fn paint(self, painter: &Painter, square: Rect, color: Color32, accent: Accent) {
        let pen = Pen {
            painter,
            square,
            color,
        };
        match self {
            Self::Paper => pen.paper(),
            Self::Folder => pen.folder(),
            Self::Disk => pen.disk(),
            Self::Pointer => pen.pointer(),
            Self::Undo => pen.turning_arrow(|x| x),
            Self::Redo => pen.turning_arrow(|x| GRID - x),
            Self::Clock => pen.clock(),
            Self::List => pen.list(),
            Self::CutSheet => pen.cut_sheet(),
            Self::CutLength => pen.cut_length(),
            Self::Box => pen.cuboid(),
            Self::Cylinder => pen.cylinder(),
            Self::Plane(plane) => pen.plane(plane),
            Self::OpenPadlock => pen.padlock(17.0),
            Self::ClosedPadlock => pen.padlock(12.0),
            Self::Magnet => pen.magnet(accent.color(Axis::X, color)),
            Self::EyeAboveFloor => {
                pen.eye(7.5);
                let floor = pen.colored(accent.color(Axis::Z, color));
                floor.line(&[(2.5, 18.5), (21.5, 18.5)], 2.4);
            }
            Self::Eye => pen.eye(12.0),
            Self::Dimension => pen.dimension(),
            Self::HeightAboveFloor => pen.height_above(accent.color(Axis::Z, color)),
        }
    }
}

/// Whether parts of an icon are picked out in a colour of their own.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Accent {
    Colored,
    Plain,
}

impl Accent {
    fn color(self, axis: Axis, plain: Color32) -> Color32 {
        match self {
            Self::Colored => to_color(axis.color()),
            Self::Plain => plain,
        }
    }
}

/// Draws in units of the icon's grid.
#[derive(Clone, Copy)]
struct Pen<'a> {
    painter: &'a Painter,
    square: Rect,
    color: Color32,
}

impl Pen<'_> {
    fn colored(self, color: Color32) -> Self {
        Self { color, ..self }
    }

    fn unit(self) -> f32 {
        self.square.width() / GRID
    }

    fn at(self, (x, y): (f32, f32)) -> Pos2 {
        self.square.min + pos2(x, y).to_vec2() * self.unit()
    }

    /// A line with round ends.
    fn line(self, points: &[(f32, f32)], width: f32) {
        let points: Vec<_> = points.iter().map(|&point| self.at(point)).collect();
        let width = width * self.unit();
        for end in [points[0], points[points.len() - 1]] {
            self.painter.circle_filled(end, width / 2.0, self.color);
        }
        self.painter
            .add(Shape::line(points, Stroke::new(width, self.color)));
    }

    /// Part of an ellipse, from one share of a turn to another, clockwise from the right.
    fn arc(self, center: (f32, f32), radius: (f32, f32), turns: [f32; 2], width: f32) {
        const STEPS: u8 = 24;
        let points: Vec<_> = (0..=STEPS)
            .map(|step| {
                let share = f32::from(step) / f32::from(STEPS);
                let (sin, cos) = (egui::lerp(turns[0]..=turns[1], share) * TAU).sin_cos();
                (center.0 + radius.0 * cos, center.1 + radius.1 * sin)
            })
            .collect();
        self.line(&points, width);
    }

    fn dot(self, center: (f32, f32), radius: f32) {
        self.painter
            .circle_filled(self.at(center), radius * self.unit(), self.color);
    }

    fn paper(self) {
        let around = [
            (14.0, 2.5),
            (5.0, 2.5),
            (5.0, 21.5),
            (19.0, 21.5),
            (19.0, 7.5),
            (14.0, 2.5),
            (14.0, 7.5),
            (19.0, 7.5),
        ];
        self.line(&around, LINE_WIDTH);
    }

    /// Open towards the viewer.
    fn folder(self) {
        let back = [
            (2.5, 19.5),
            (2.5, 4.5),
            (8.5, 4.5),
            (11.0, 7.5),
            (18.5, 7.5),
            (18.5, 11.0),
        ];
        self.line(&back, LINE_WIDTH);
        let front = [
            (2.5, 19.5),
            (6.5, 11.0),
            (21.5, 11.0),
            (17.5, 19.5),
            (2.5, 19.5),
        ];
        self.line(&front, LINE_WIDTH);
    }

    fn disk(self) {
        let around = [
            (3.5, 3.5),
            (16.5, 3.5),
            (20.5, 7.5),
            (20.5, 20.5),
            (3.5, 20.5),
            (3.5, 3.5),
        ];
        self.line(&around, LINE_WIDTH);
        let shutter = [(8.0, 3.5), (8.0, 8.5), (15.0, 8.5), (15.0, 3.5)];
        self.line(&shutter, LINE_WIDTH);
        let label = [(7.0, 20.5), (7.0, 13.5), (17.0, 13.5), (17.0, 20.5)];
        self.line(&label, LINE_WIDTH);
    }

    fn pointer(self) {
        let around = [
            (6.0, 3.0),
            (6.0, 18.5),
            (10.0, 15.0),
            (12.7, 21.0),
            (15.7, 19.7),
            (13.0, 13.8),
            (18.0, 13.5),
            (6.0, 3.0),
        ];
        self.line(&around, LINE_WIDTH);
    }

    /// An arrow to the left, unless `place` puts its left somewhere else.
    fn turning_arrow(self, place: impl Fn(f32) -> f32) {
        const STEPS: u8 = 12;
        let bend = (0..=STEPS).map(|step| {
            let (sin, cos) = (f32::from(step) / f32::from(STEPS) * TAU / 2.0).sin_cos();
            (14.5 + 5.0 * sin, 14.0 - 5.0 * cos)
        });
        let shaft = [(4.0, 9.0)].into_iter().chain(bend).chain([(8.0, 19.0)]);
        let place = |(x, y)| (place(x), y);
        let shaft: Vec<_> = shaft.map(place).collect();
        self.line(&shaft, LINE_WIDTH);
        self.line(
            &[(8.5, 4.5), (4.0, 9.0), (8.5, 13.5)].map(place),
            LINE_WIDTH,
        );
    }

    fn clock(self) {
        self.arc((12.0, 12.0), (9.0, 9.0), [0.0, 1.0], LINE_WIDTH);
        self.line(&[(12.0, 6.5), (12.0, 12.0), (15.8, 14.2)], LINE_WIDTH);
    }

    fn list(self) {
        for y in [5.5, 12.0, 18.5] {
            self.line(&[(3.0, y), (5.4, y)], 2.4);
            self.line(&[(9.0, y), (21.0, y)], LINE_WIDTH);
        }
    }

    /// The edges of something seen from the front.
    fn outline(self, [left, right, top, bottom]: [f32; 4]) {
        let around = [
            (left, top),
            (right, top),
            (right, bottom),
            (left, bottom),
            (left, top),
        ];
        self.line(&around, LINE_WIDTH);
    }

    fn cut_length(self) {
        let [top, bottom] = [8.0, 16.0];
        self.outline([2.5, 21.5, top, bottom]);
        for x in [9.5, 16.5] {
            self.line(&[(x, top), (x, bottom)], THIN_LINE_WIDTH);
        }
    }

    fn cut_sheet(self) {
        let [left, right, top, bottom] = [2.5, 21.5, 5.0, 19.0];
        self.outline([left, right, top, bottom]);
        self.line(&[(14.0, top), (14.0, bottom)], THIN_LINE_WIDTH);
        self.line(&[(left, 12.0), (14.0, 12.0)], THIN_LINE_WIDTH);
        self.line(&[(14.0, 14.5), (right, 14.5)], THIN_LINE_WIDTH);
    }

    fn cuboid(self) {
        let [top, middle, bottom] = [2.5, 12.0, 21.5];
        let [left, right] = [3.5, 20.5];
        let around = [
            (12.0, top),
            (right, 7.0),
            (right, 17.0),
            (12.0, bottom),
            (left, 17.0),
            (left, 7.0),
            (12.0, top),
        ];
        self.line(&around, LINE_WIDTH);
        self.line(&[(left, 7.0), (12.0, middle), (right, 7.0)], LINE_WIDTH);
        self.line(&[(12.0, middle), (12.0, bottom)], LINE_WIDTH);
    }

    fn cylinder(self) {
        let radius = (7.5, 3.0);
        self.arc((12.0, 5.8), radius, [0.0, 1.0], LINE_WIDTH);
        self.arc((12.0, 18.2), radius, [0.0, 0.5], LINE_WIDTH);
        for x in [4.5, 19.5] {
            self.line(&[(x, 5.8), (x, 18.2)], LINE_WIDTH);
        }
    }

    fn plane(self, plane: WorkPlane) {
        let corners = match plane {
            WorkPlane::XY => [(2.0, 13.0), (12.0, 7.0), (22.0, 13.0), (12.0, 19.0)],
            WorkPlane::XZ => [(5.0, 7.0), (19.0, 4.0), (19.0, 17.0), (5.0, 20.0)],
            WorkPlane::YZ => [(6.0, 4.0), (18.0, 8.0), (18.0, 21.0), (6.0, 17.0)],
        };
        let pen = self.colored(to_color(plane.normal().color()));
        self.painter.add(Shape::convex_polygon(
            corners.map(|corner| pen.at(corner)).to_vec(),
            pen.color.gamma_multiply(PLANE_FILL),
            Stroke::new(1.4 * pen.unit(), pen.color),
        ));
        let halfway = |a: usize, b: usize| {
            let ((ax, ay), (bx, by)) = (corners[a], corners[b]);
            ((ax + bx) / 2.0, (ay + by) / 2.0)
        };
        pen.line(&[halfway(0, 1), halfway(2, 3)], THIN_LINE_WIDTH);
        pen.line(&[halfway(1, 2), halfway(3, 0)], THIN_LINE_WIDTH);
    }

    /// A padlock whose shackle is centred on `middle`, which is off to one side when it is open.
    fn padlock(self, middle: f32) {
        let body = Rect::from_min_max(self.at((5.0, 11.0)), self.at((19.0, 21.0)));
        self.painter
            .rect_filled(body, 1.5 * self.unit(), self.color);
        let radius = 3.8;
        self.arc((middle, 7.5), (radius, radius), [0.5, 1.0], 2.0);
        self.line(&[(middle - radius, 7.5), (middle - radius, 11.0)], 2.0);
        if middle == 12.0 {
            self.line(&[(middle + radius, 7.5), (middle + radius, 11.0)], 2.0);
        }
        self.colored(Color32::BLACK).dot((12.0, 16.0), 1.7);
    }

    fn magnet(self, tips: Color32) {
        self.arc((12.0, 12.5), (5.9, 5.9), [0.0, 0.5], 4.2);
        for x in [6.1, 17.9] {
            self.line(&[(x, 12.5), (x, 9.0)], 4.2);
            self.colored(tips).line(&[(x, 4.5), (x, 5.5)], 4.2);
        }
    }

    fn eye(self, middle: f32) {
        // Two shallow curves that meet at the corners.
        for side in [-1.0, 1.0] {
            self.arc((12.0, middle), (9.0, side * 5.0), [0.5, 1.0], LINE_WIDTH);
        }
        self.dot((12.0, middle), 2.3);
    }

    fn dimension(self) {
        for x in [3.0, 21.0] {
            self.line(&[(x, 5.0), (x, 19.0)], LINE_WIDTH);
        }
        self.line(&[(5.5, 12.0), (18.5, 12.0)], LINE_WIDTH);
        self.line(&[(8.5, 9.0), (5.5, 12.0), (8.5, 15.0)], LINE_WIDTH);
        self.line(&[(15.5, 9.0), (18.5, 12.0), (15.5, 15.0)], LINE_WIDTH);
    }

    fn height_above(self, floor: Color32) {
        let block = [(5.0, 3.5), (19.0, 3.5), (19.0, 8.5), (5.0, 8.5), (5.0, 3.5)];
        self.line(&block, LINE_WIDTH);
        self.line(&[(12.0, 8.5), (12.0, 18.0)], LINE_WIDTH);
        self.line(&[(9.0, 15.0), (12.0, 18.0), (15.0, 15.0)], LINE_WIDTH);
        self.colored(floor).line(&[(2.5, 20.8), (21.5, 20.8)], 2.4);
    }
}

#[cfg(test)]
mod tests {
    use egui::{RawInput, vec2};

    use super::*;

    const ALL: [Icon; 22] = [
        Icon::Paper,
        Icon::Folder,
        Icon::Disk,
        Icon::Pointer,
        Icon::Undo,
        Icon::Redo,
        Icon::Clock,
        Icon::List,
        Icon::CutSheet,
        Icon::CutLength,
        Icon::Box,
        Icon::Cylinder,
        Icon::Plane(WorkPlane::XY),
        Icon::Plane(WorkPlane::XZ),
        Icon::Plane(WorkPlane::YZ),
        Icon::OpenPadlock,
        Icon::ClosedPadlock,
        Icon::Magnet,
        Icon::EyeAboveFloor,
        Icon::Eye,
        Icon::Dimension,
        Icon::HeightAboveFloor,
    ];

    fn shapes(icon: Icon, square: Rect, accent: Accent) -> Vec<Shape> {
        let ctx = egui::Context::default();
        let mut output = ctx.run_pass(RawInput::default(), |ctx| {
            let painter = ctx.layer_painter(egui::LayerId::background());
            icon.paint(&painter, square, Color32::WHITE, accent);
        });
        output.textures_delta.clear();
        output
            .shapes
            .into_iter()
            .map(|clipped| clipped.shape)
            .collect()
    }

    #[test]
    fn every_icon_fills_its_square_without_spilling_out() {
        for size in [18.0, 22.0, 40.0] {
            let square = Rect::from_min_size(pos2(10.0, 20.0), vec2(size, size));
            for icon in ALL {
                let drawn = shapes(icon, square, Accent::Colored)
                    .iter()
                    .map(Shape::visual_bounding_rect)
                    .reduce(Rect::union)
                    .expect("something is drawn");
                assert!(
                    square.expand(0.5).contains_rect(drawn),
                    "{icon:?}: {drawn:?}"
                );
                assert!(drawn.width() > size * 0.55, "{icon:?} is narrow: {drawn:?}");
                assert!(drawn.height() > size * 0.4, "{icon:?} is flat: {drawn:?}");
                let shift = (drawn.center() - square.center()).length();
                assert!(shift < size * 0.12, "{icon:?} is off centre by {shift}");
            }
        }
    }

    #[test]
    fn no_two_icons_look_the_same() {
        let square = Rect::from_min_size(Pos2::ZERO, vec2(22.0, 22.0));
        let drawn = ALL.map(|icon| shapes(icon, square, Accent::Plain));
        for (index, shapes) in drawn.iter().enumerate() {
            assert!(!drawn[..index].contains(shapes), "{:?}", ALL[index]);
        }
    }
}
