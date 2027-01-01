//! Works out the sheet's grid and edges, the axes and the floor contacts to draw for the current view.

use bytemuck::{Pod, Zeroable};
use glam::{DMat4, DVec2, DVec3, FloatExt, Mat4, Vec2, Vec3, Vec4};

use crate::workspace::Workspace;

use super::axes::{Axis, UNDERSIDE_COLOR, WorkPlane};
use super::camera::{
    Camera, Projection, StandardView, millimetres_per_pixel_at_unit_depth, smoothstep,
};
use super::floor_contact::{FloorContact, Standing};
use super::picking::{plane_under, span_in_front};
use super::sheet::Sheet;

/// How many pixels apart lines must be to be easy to see.
const EASY_GAP: f64 = 12.0;
/// Lines closer together than this many pixels are not drawn, as `grid.wgsl` has it too.
const HIDDEN_GAP: f64 = 7.0;
/// The grid fades out at this many times the camera's distance, and never nearer than this in mm:
/// single precision cannot place lines much further away than that.
const FADE_DISTANCES: f64 = 200.0;
const MIN_FADE_RADIUS: f64 = 2000.0;
/// How far guides are drawn towards the camera, as a share of depth, so that they win over a
/// surface in the same plane. Orthographic depth spans a far greater range.
const PERSPECTIVE_LIFT: f64 = 5e-4;
const ORTHOGRAPHIC_LIFT: f64 = 5e-6;

const TOP_FILL: f32 = 0.05;
const UNDERSIDE_FILL: f32 = 0.07;

const AXIS_HALF_WIDTH: f32 = 1.25;
const NEGATIVE_AXIS_OPACITY: f32 = 0.35;
/// How tall Z is where no upright sheet is shown, as a share of the sheet's shorter side.
const FREE_HEIGHT: f64 = 0.25;
/// The edge of the sheet and the numbers along it, as an sRGB colour.
pub const EDGE_COLOR: [u8; 3] = [170, 185, 210];
const EDGE_HALF_WIDTH: f32 = 0.9;
/// How strongly the floor's edges show while an upright sheet is being worked on.
const FLOOR_OUTLINE_OPACITY: f32 = 0.35;
/// Marks a body that hangs over the edge, and the edge itself, as an sRGB colour.
pub const OVERHANG_COLOR: [u8; 3] = [255, 60, 50];
const CROSSED_EDGE_HALF_WIDTH: f32 = 1.8;
/// Marks the point being pointed at, as an sRGB colour.
pub const MARKER_COLOR: [u8; 3] = [255, 210, 63];
/// Whatever is selected or about to be, as an sRGB colour that `scene.wgsl` has too.
const ACCENT_COLOR: [u8; 3] = [255, 140, 26];
const LIT_HALF_WIDTH: f32 = 1.6;
const CUT_HALF_WIDTH: f32 = 1.2;
/// Thin, as there can be a lot of them close together.
const COPY_HALF_WIDTH: f32 = 0.5;
/// The edges of a mirror, as an sRGB colour.
const MIRROR_COLOR: [u8; 3] = [170, 210, 255];
const MIRROR_HALF_WIDTH: f32 = 0.7;
/// The squares on a side that is being drawn on, which must not hide what it is made of, and its
/// edges.
const OPEN_COLOR: [u8; 3] = [64, 156, 255];
const PAPER_COLOR: [u8; 3] = [214, 232, 255];
const PAPER_OPACITY: f32 = 0.35;
const PAPER_HALF_WIDTH: f32 = 0.5;
const PAPER_EDGE_HALF_WIDTH: f32 = 0.9;
/// The lines through the middle of it.
const MIDDLE_HALF_WIDTH: f32 = 0.7;
const CONTACT_HALF_WIDTH: f32 = 2.0;
const GAP_HALF_WIDTH: f32 = 1.0;

/// One grid plane as the GPU receives it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct GridPlane {
    /// From millimetres in the plane, measured from the grid's centre, to clip space.
    clip_from_plane: Mat4,
    tint: Vec3,
    opacity: f32,
    /// Opposite corners of the sheet, measured from the grid's centre.
    sheet_min: Vec2,
    sheet_max: Vec2,
    /// The grid centre's own coordinates, less whole multiples of the coarsest spacing.
    origin: Vec2,
    radius: f32,
    /// Opacity of the tint between the lines.
    fill: f32,
    /// Every size of square to draw, in millimetres, finest first.
    spacings: [f32; 8],
}

impl GridPlane {
    const ATTRIBUTES: [wgpu::VertexAttribute; 10] = wgpu::vertex_attr_array![
        0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4,
        4 => Float32x4, 5 => Float32x4, 6 => Float32x2, 7 => Float32x2,
        8 => Float32x4, 9 => Float32x4
    ];

    pub const LAYOUT: wgpu::VertexBufferLayout<'static> =
        instance_layout::<Self>(&Self::ATTRIBUTES);
}

/// One straight line as the GPU receives it, already in clip space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Line {
    start: Vec4,
    end: Vec4,
    color: Vec3,
    start_opacity: f32,
    end_opacity: f32,
    /// In pixels.
    half_width: f32,
    /// The size of a pixel in normalised device coordinates.
    pixel: Vec2,
}

impl Line {
    const ATTRIBUTES: [wgpu::VertexAttribute; 4] = wgpu::vertex_attr_array![
        0 => Float32x4, 1 => Float32x4, 2 => Float32x4, 3 => Float32x4
    ];

    pub const LAYOUT: wgpu::VertexBufferLayout<'static> =
        instance_layout::<Self>(&Self::ATTRIBUTES);
}

const fn instance_layout<T>(
    attributes: &'static [wgpu::VertexAttribute],
) -> wgpu::VertexBufferLayout<'static> {
    wgpu::VertexBufferLayout {
        array_stride: size_of::<T>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes,
    }
}

#[derive(Debug, Default)]
pub struct Guides {
    pub planes: Vec<GridPlane>,
    pub lines: Vec<Line>,
}

impl Guides {
    /// While a plane is `locked` its sheet is shown from every side. Otherwise the plane follows
    /// the view.
    pub fn new(
        camera: &Camera,
        viewport: DVec2,
        workspace: Workspace,
        locked: Option<WorkPlane>,
        contacts: &[FloorContact],
    ) -> Self {
        let pen = Pen::new(camera, viewport);
        let shown = plane_opacities(camera, locked);
        let visible = || shown.into_iter().filter(|(_, opacity)| *opacity > 0.0);
        let planes = visible()
            .map(|(plane, opacity)| grid_plane(camera, &pen, workspace, plane, opacity))
            .collect();
        // Axes come after edges, as in a side view one runs along the foot of the sheet.
        let outline = locked
            .filter(|&plane| plane != WorkPlane::XY)
            .map(|_| (WorkPlane::XY, [FLOOR_OUTLINE_OPACITY, 1.0]));
        let lines = outline
            .into_iter()
            .chain(visible().map(|(plane, opacity)| (plane, [opacity as f32; 2])))
            .flat_map(|(plane, opacities)| edge_lines(workspace, contacts, plane, opacities, &pen))
            .chain(axis_lines(workspace, shown, &pen))
            .chain(
                contacts
                    .iter()
                    .flat_map(|contact| contact_lines(contact, &pen)),
            )
            .flatten()
            .collect();
        Self { planes, lines }
    }

    /// Lights up some lines, beneath the guides that are there already.
    pub fn light(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
    ) {
        self.add_beneath(camera, viewport, lines, (ACCENT_COLOR, 1.0, LIT_HALF_WIDTH));
    }

    /// Draws the edges of copies that are about to be made, beneath the guides that are there already.
    pub fn mark_copies(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
    ) {
        self.add_beneath(
            camera,
            viewport,
            lines,
            (ACCENT_COLOR, 1.0, COPY_HALF_WIDTH),
        );
    }

    /// Draws the edges of a mirror, beneath the guides that are there already.
    pub fn mark_mirror(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
    ) {
        self.add_beneath(
            camera,
            viewport,
            lines,
            (MIRROR_COLOR, 1.0, MIRROR_HALF_WIDTH),
        );
    }

    /// Draws a side of a body as graph paper, by its squares, its edges and lines through the middle.
    pub fn mark_paper(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        [squares, edges, middle]: [Vec<[DVec3; 2]>; 3],
    ) {
        let squares = squares.into_iter();
        let edges = edges.into_iter();
        let middle = middle.into_iter();
        self.add_beneath(
            camera,
            viewport,
            middle,
            (Standing::Touching.color(), 1.0, MIDDLE_HALF_WIDTH),
        );
        let edge = (PAPER_COLOR, 1.0, PAPER_EDGE_HALF_WIDTH);
        self.add_beneath(camera, viewport, edges, edge);
        self.add_beneath(
            camera,
            viewport,
            squares,
            (PAPER_COLOR, PAPER_OPACITY, PAPER_HALF_WIDTH),
        );
    }

    /// Draws the edges of the sides that a body is to be open at, beneath the guides that are there already.
    pub fn mark_open(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
    ) {
        self.add_beneath(camera, viewport, lines, (OPEN_COLOR, 1.0, LIT_HALF_WIDTH));
    }

    /// Draws what is about to be cut away, beneath the guides that are there already.
    pub fn mark_cut(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
    ) {
        self.add_beneath(
            camera,
            viewport,
            lines,
            (OVERHANG_COLOR, 1.0, CUT_HALF_WIDTH),
        );
    }

    fn add_beneath(
        &mut self,
        camera: &Camera,
        viewport: DVec2,
        lines: impl Iterator<Item = [DVec3; 2]>,
        (color, opacity, half_width): ([u8; 3], f32, f32),
    ) {
        let pen = Pen::new(camera, viewport);
        let color = linear(color);
        let added = lines.filter_map(|ends| pen.line(ends, color, [opacity; 2], half_width));
        self.lines.splice(0..0, added);
    }
}

/// The plane whose grid is shown: the one facing an orthographic side view, otherwise the floor.
pub fn visible_plane(camera: &Camera) -> WorkPlane {
    match (camera.projection(), camera.standard_view()) {
        (Projection::Orthographic, Some(StandardView::Front | StandardView::Back)) => WorkPlane::XZ,
        (Projection::Orthographic, Some(StandardView::Left | StandardView::Right)) => WorkPlane::YZ,
        _ => WorkPlane::XY,
    }
}

/// The grid squares to be seen mid-view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Squares {
    /// In millimetres.
    pub size: f64,
    /// Whether they are too small on screen for their lines to be drawn.
    pub are_hidden: bool,
}

/// The squares of the size chosen, or else the smallest that are easy to see.
pub fn visible_squares(camera: &Camera, viewport: DVec2, sheet: Sheet) -> Squares {
    let Workspace { unit, grid, .. } = sheet.workspace;
    let distance = match camera.projection() {
        Projection::Orthographic => camera.distance(),
        // The plane in the middle of the view, unless it is too nearly edge-on there to judge by.
        Projection::Perspective => plane_under(camera.ray(viewport / 2.0, viewport), sheet.plane)
            .map_or(camera.distance(), |middle| middle.distance(camera.eye())),
    };
    let pixel = distance * millimetres_per_pixel_at_unit_depth(viewport);
    if let Some(size) = grid.millimetres(unit) {
        let are_hidden = size < HIDDEN_GAP * pixel;
        return Squares { size, are_hidden };
    }
    Squares {
        size: easy_square(grid.spacings(unit), pixel),
        are_hidden: false,
    }
}

/// The smallest of these squares that are easy to see where a pixel is this large.
pub fn easy_square(spacings: [f64; 8], pixel: f64) -> f64 {
    let mut sizes = spacings.into_iter();
    let size = sizes.find(|&spacing| spacing >= EASY_GAP * pixel);
    size.unwrap_or(spacings[spacings.len() - 1])
}

/// How strongly to show each plane: only the locked one, if there is one. Otherwise side planes
/// appear as an orthographic view faces them, where the floor would be edge-on.
fn plane_opacities(camera: &Camera, locked: Option<WorkPlane>) -> [(WorkPlane, f64); 3] {
    if let Some(locked) = locked {
        return WorkPlane::ALL.map(|plane| (plane, f64::from(u8::from(plane == locked))));
    }
    let forward = camera.orientation().z_axis;
    let facing = |plane: WorkPlane| {
        let alignment = forward.dot(plane.normal().direction()).abs();
        (1.0 - camera.perspectivity()) * smoothstep((alignment - 0.6) / 0.39)
    };
    let (front, side) = (facing(WorkPlane::XZ), facing(WorkPlane::YZ));
    [
        (WorkPlane::XY, 1.0 - front.max(side)),
        (WorkPlane::XZ, front),
        (WorkPlane::YZ, side),
    ]
}

fn grid_plane(
    camera: &Camera,
    pen: &Pen,
    workspace: Workspace,
    plane: WorkPlane,
    opacity: f64,
) -> GridPlane {
    let normal = plane.normal().direction();
    let [u, v] = plane.axes().map(Axis::direction);
    let in_plane = |point: DVec3| DVec2::new(point.dot(u), point.dot(v));
    // Beneath the eye, where lines are closest and need the most precision.
    let height = camera.eye().dot(normal);
    let center = camera.eye() - normal * height;
    let coordinates = in_plane(center);
    let [sheet_min, sheet_max] = workspace.sheet(plane);
    let from_underneath = plane == WorkPlane::XY && camera.is_beneath_floor();
    let (tint, fill) = if from_underneath {
        (UNDERSIDE_COLOR, UNDERSIDE_FILL)
    } else {
        (plane.normal().color(), TOP_FILL)
    };
    let world_from_plane = DMat4::from_cols(
        u.extend(0.0),
        v.extend(0.0),
        normal.extend(0.0),
        center.extend(1.0),
    );
    // Every spacing divides the coarsest, so whole ones can be taken off without moving a line.
    let spacings = workspace.grid.spacings(workspace.unit);
    let coarsest = spacings[spacings.len() - 1];
    let nearest_multiple = (coordinates / coarsest).round() * coarsest;
    GridPlane {
        clip_from_plane: (pen.clip_from_world * world_from_plane).as_mat4(),
        tint: linear(tint),
        opacity: opacity as f32,
        sheet_min: (in_plane(sheet_min) - coordinates).as_vec2(),
        sheet_max: (in_plane(sheet_max) - coordinates).as_vec2(),
        origin: (coordinates - nearest_multiple).as_vec2(),
        radius: fade_radius(camera, height) as f32,
        fill,
        spacings: spacings.map(|spacing| spacing as f32),
    }
}

/// How far the grid reaches when seen from a height above its plane, growing with the view so that
/// zooming out never empties it.
fn fade_radius(camera: &Camera, height: f64) -> f64 {
    (camera.distance().max(height.abs()) * FADE_DISTANCES).max(MIN_FADE_RADIUS)
}

/// The axes as far as the edges of the sheet. The negative halves are dimmer, and Z starts from
/// the floor as an upright sheet does.
fn axis_lines(
    workspace: Workspace,
    planes: [(WorkPlane, f64); 3],
    pen: &Pen,
) -> impl Iterator<Item = Option<Line>> {
    let [reach_x, reach_y] = (workspace.size / 2.0).to_array();
    let height: f64 = planes
        .into_iter()
        .map(|(plane, opacity)| {
            opacity
                * match plane {
                    WorkPlane::XY => workspace.size.min_element() * FREE_HEIGHT,
                    upright => workspace.sheet(upright)[1].z,
                }
        })
        .sum();
    // With no sheet behind it Z has nowhere to stop, so it fades away instead.
    let [(_, floor_opacity), ..] = planes;
    [
        (Axis::X, -reach_x, [NEGATIVE_AXIS_OPACITY; 2]),
        (Axis::X, reach_x, [1.0; 2]),
        (Axis::Y, -reach_y, [NEGATIVE_AXIS_OPACITY; 2]),
        (Axis::Y, reach_y, [1.0; 2]),
        (Axis::Z, height, [1.0, 1.0 - floor_opacity as f32]),
    ]
    .into_iter()
    .map(move |(axis, reach, opacities)| {
        pen.line(
            [DVec3::ZERO, axis.direction() * reach],
            linear(axis.color()),
            opacities,
            AXIS_HALF_WIDTH,
        )
    })
}

/// The edges of the sheet as shown in a plane, marking those a body hangs over. `opacities` are for
/// an ordinary edge and for one of those.
fn edge_lines(
    workspace: Workspace,
    contacts: &[FloorContact],
    plane: WorkPlane,
    [ordinary, crossed]: [f32; 2],
    pen: &Pen,
) -> impl Iterator<Item = Option<Line>> {
    plane
        .axes()
        .into_iter()
        .flat_map(|across| [(across, false), (across, true)])
        .map(move |(across, highest)| {
            // An upright sheet has no limit to its height.
            let is_crossed = across != Axis::Z
                && contacts.iter().any(|contact| {
                    let crossed = workspace.crossed_edges(contact.bounds);
                    crossed[usize::from(highest)][across as usize]
                });
            let (color, half_width, opacity) = if is_crossed {
                (OVERHANG_COLOR, CROSSED_EDGE_HALF_WIDTH, crossed)
            } else {
                (EDGE_COLOR, EDGE_HALF_WIDTH, ordinary)
            };
            let ends = workspace.edge(plane, across, highest);
            pen.line(ends, linear(color), [opacity; 2], half_width)
        })
}

/// The outline of where a body meets the floor, joined to its lowest points across any gap.
fn contact_lines(contact: &FloorContact, pen: &Pen) -> impl Iterator<Item = Option<Line>> {
    let color = linear(contact.standing.color());
    let outline = contact.outline.iter().map(move |edge| {
        let edge = edge.map(|end| end.extend(0.0));
        pen.line(edge, color, [1.0; 2], CONTACT_HALF_WIDTH)
    });
    let is_apart = contact.standing != Standing::Touching;
    let corners = contact.corners.iter().filter(move |_| is_apart);
    outline.chain(corners.map(move |corner| {
        let ends = [*corner, corner.with_z(0.0)];
        pen.line(ends, color, [1.0; 2], GAP_HALF_WIDTH)
    }))
}

/// Turns world-space lines into what the GPU draws.
struct Pen {
    clip_from_world: DMat4,
    pixel: Vec2,
}

/// How far guides are drawn towards the camera in this view, as a share of depth.
pub fn lift(camera: &Camera) -> f64 {
    ORTHOGRAPHIC_LIFT.lerp(PERSPECTIVE_LIFT, camera.perspectivity())
}

impl Pen {
    fn new(camera: &Camera, viewport: DVec2) -> Self {
        Self {
            clip_from_world: DMat4::from_scale(DVec3::new(1.0, 1.0, 1.0 + lift(camera)))
                * camera.clip_from_world(viewport),
            pixel: (2.0 / viewport).as_vec2(),
        }
    }

    /// Returns `None` for a line entirely behind the camera.
    fn line(
        &self,
        ends: [DVec3; 2],
        color: Vec3,
        opacities: [f32; 2],
        half_width: f32,
    ) -> Option<Line> {
        let [start, end] = ends.map(|end| self.clip_from_world * end.extend(1.0));
        let [from, to] = span_in_front(start, end)?;
        let point = |t: f64| start.lerp(end, t).as_vec4();
        let opacity = |t: f64| opacities[0].lerp(opacities[1], t as f32);
        Some(Line {
            start: point(from),
            end: point(to),
            color,
            start_opacity: opacity(from),
            end_opacity: opacity(to),
            half_width,
            pixel: self.pixel,
        })
    }
}

/// An sRGB colour as the linear light that shaders blend in.
fn linear(color: [u8; 3]) -> Vec3 {
    Vec3::from(color.map(egui::ecolor::linear_f32_from_gamma_u8))
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::super::camera::StandardView::*;
    use super::super::mesh::Mesh;
    use super::super::renderer::test_support::{Image, render};
    use super::*;
    use crate::grid::Grid;
    use crate::units::LengthUnit;

    const VIEWPORT: DVec2 = DVec2::new(512.0, 320.0);
    /// How far a pixel must stand out from the background to count as drawn on.
    const VISIBLE: i32 = 8;

    /// Bigger than any view here, so that only tests about the edge come across it.
    fn endless() -> Workspace {
        sheet(100_000.0, 100_000.0)
    }

    fn sheet(x: f64, y: f64) -> Workspace {
        Workspace {
            size: DVec2::new(x, y),
            ..Default::default()
        }
    }

    fn floor_in(unit: LengthUnit) -> Sheet {
        Sheet {
            workspace: Workspace { unit, ..endless() },
            plane: WorkPlane::XY,
        }
    }

    fn spacing_seen(camera: &Camera, viewport: DVec2, sheet: Sheet) -> f64 {
        visible_squares(camera, viewport, sheet).size
    }

    fn draw(camera: &Camera, bodies: &[Mesh]) -> Image {
        draw_on(endless(), camera, bodies)
    }

    /// Draws bodies on a sheet, without marking how they stand.
    fn draw_on(workspace: Workspace, camera: &Camera, bodies: &[Mesh]) -> Image {
        let guides = Guides::new(camera, VIEWPORT, workspace, None, &[]);
        render(camera, VIEWPORT, bodies, &guides)
    }

    fn view(view: StandardView, distance: f64) -> Camera {
        let mut camera = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -distance, 0.0));
        camera.show(view);
        camera.advance(Duration::from_secs(1));
        assert!(!camera.is_moving());
        camera
    }

    fn pixel_of(camera: &Camera, point: DVec3) -> DVec2 {
        let ndc = camera.clip_from_world(VIEWPORT).project_point3(point);
        DVec2::new(ndc.x + 1.0, 1.0 - ndc.y) * 0.5 * VIEWPORT
    }

    /// The most distinct pixel within one of where a point is drawn.
    fn at(image: &Image, camera: &Camera, point: DVec3) -> [i32; 3] {
        let center = pixel_of(camera, point).floor().as_ivec2();
        (-1..=1)
            .flat_map(|y| (-1..=1).map(move |x| (x, y)))
            .map(|(x, y)| image.rgb(center.x + x, center.y + y))
            .max_by_key(|&rgb| image.contrast(rgb))
            .unwrap()
    }

    fn body(min: [f32; 3], max: [f32; 3]) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(min.into(), max.into(), Vec3::splat(0.5));
        mesh
    }

    fn draw_contacts(workspace: Workspace, camera: &Camera, bodies: &[Mesh]) -> Image {
        let contacts: Vec<_> = bodies.iter().filter_map(FloorContact::of).collect();
        let guides = Guides::new(camera, VIEWPORT, workspace, None, &contacts);
        render(camera, VIEWPORT, bodies, &guides)
    }

    /// Whether a point is drawn in a colour, give or take blending at its edges.
    fn shows(image: &Image, camera: &Camera, point: DVec3, color: [u8; 3]) -> bool {
        let center = pixel_of(camera, point).floor().as_ivec2();
        (-2..=2)
            .flat_map(|y| (-2..=2).map(move |x| image.rgb(center.x + x, center.y + y)))
            .any(|rgb| (0..3).all(|c| (rgb[c] - i32::from(color[c])).abs() < 40))
    }

    #[test]
    fn floor_contact_is_outlined_in_its_own_colour_from_every_side() {
        let views = [
            Camera::looking_at(DVec3::ZERO, DVec3::new(60.0, -90.0, 70.0)),
            Camera::looking_at(DVec3::ZERO, DVec3::new(60.0, -90.0, -70.0)),
            view(Front, 120.0),
            view(Top, 120.0),
        ];
        for bottom in [0.0, 0.02, 9.0, -0.5] {
            let bodies = [body([-15.0, -15.0, bottom], [15.0, 15.0, 25.0])];
            let color = FloorContact::of(&bodies[0]).unwrap().standing.color();
            for (index, camera) in views.iter().enumerate() {
                let image = draw_contacts(endless(), camera, &bodies);
                let near_edge = DVec3::new(7.0, -15.0, 0.0);
                assert!(
                    shows(&image, camera, near_edge, color),
                    "bottom at {bottom}, view {index}"
                );
                let nearby = DVec3::new(7.0, -28.0, 0.0);
                assert!(index == 2 || !shows(&image, camera, nearby, color));
            }
        }
    }

    #[test]
    fn a_gap_is_bridged_by_lines_down_to_the_floor() {
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(60.0, -90.0, 50.0));
        let bodies = [body([-15.0, -15.0, 20.0], [15.0, 15.0, 30.0])];
        let image = draw_contacts(endless(), &camera, &bodies);
        let color = FloorContact::of(&bodies[0]).unwrap().standing.color();
        for (x, y) in [(-15.0, -15.0), (15.0, -15.0), (15.0, 15.0)] {
            assert!(
                shows(&image, &camera, DVec3::new(x, y, 10.0), color),
                "({x}, {y})"
            );
        }
    }

    #[test]
    fn any_number_of_bodies_can_be_outlined() {
        let camera = view(Top, 300.0);
        let bodies: Vec<_> = (0..60)
            .map(|i| {
                let (x, y) = ((i % 10) as f32 * 14.0 - 70.0, (i / 10) as f32 * 14.0 - 42.0);
                body([x, y, 0.0], [x + 8.0, y + 8.0, 5.0])
            })
            .collect();
        let image = draw_contacts(endless(), &camera, &bodies);
        let color = FloorContact::of(&bodies[59]).unwrap().standing.color();
        for corner in [DVec3::new(-66.0, -42.0, 0.0), DVec3::new(60.0, 28.0, 0.0)] {
            assert!(shows(&image, &camera, corner, color), "{corner}");
        }
    }

    #[test]
    fn grid_lines_are_drawn_where_their_coordinates_say() {
        let camera = view(Top, 120.0); // about 3 pixels per mm
        let image = draw(&camera, &[]);
        for (x, y) in [(20.0, 33.0), (-40.0, 13.0), (33.0, -30.0)] {
            let line = at(&image, &camera, DVec3::new(x, y, 0.0));
            let gap = image.at(pixel_of(&camera, DVec3::new(x + 2.5, y + 2.5, 0.0)));
            let (line, gap) = (image.contrast(line), image.contrast(gap));
            assert!(line > gap + 15, "({x}, {y}): line {line}, gap {gap}");
        }
    }

    #[test]
    fn grid_lines_follow_inches_when_those_are_chosen() {
        let camera = view(Top, 120.0); // about 3 pixels per mm
        let workspace = Workspace {
            unit: LengthUnit::Inch,
            ..endless()
        };
        let guides = Guides::new(&camera, VIEWPORT, workspace, None, &[]);
        let image = render(&camera, VIEWPORT, &[], &guides);
        let y = 28.6; // midway between quarter inches
        for x in [25.4, -50.8, 6.35] {
            let line = at(&image, &camera, DVec3::new(x, y, 0.0));
            let gap = image.at(pixel_of(&camera, DVec3::new(x + 3.2, y, 0.0)));
            let (line, gap) = (image.contrast(line), image.contrast(gap));
            assert!(line > gap + 10, "{x}: line {line}, gap {gap}");
        }
    }

    #[test]
    fn squares_of_the_size_chosen_stay_that_size_at_any_zoom() {
        let workspace = Workspace {
            grid: Grid::Own(25.0),
            ..endless()
        };
        // About 6, 3 and 1 pixels per mm, near the origin and far from it.
        for (distance, middle) in [(60.0, 0.0), (120.0, 0.0), (400.0, 0.0), (120.0, 40_000.0)] {
            let mut camera =
                Camera::looking_at(DVec3::X * middle, DVec3::new(middle, -distance, 0.0));
            camera.show(Top);
            camera.advance(Duration::from_secs(1));
            let image = draw_on(workspace, &camera, &[]);
            let strength = |x| {
                let point = DVec3::new(middle + x, 13.0, 0.0);
                image.contrast(at(&image, &camera, point))
            };
            let gap = strength(12.0);
            assert!(strength(25.0) > gap + 10, "{distance}: no line at 25");
            // Where lines would be if they followed the zoom.
            for x in [5.0, 10.0, 20.0, 30.0] {
                assert!(strength(x) <= gap + 1, "{distance}: a line at {x}");
            }
        }
    }

    #[test]
    fn every_tenth_line_is_brighter() {
        let workspace = Workspace {
            grid: Grid::Own(25.0),
            ..endless()
        };
        let camera = view(Top, 800.0);
        let image = draw_on(workspace, &camera, &[]);
        let strength = |x| image.contrast(at(&image, &camera, DVec3::new(x, 60.0, 0.0)));
        for x in [-250.0, 250.0] {
            assert!(strength(x) > strength(x + 25.0) + 10, "{x}");
        }
    }

    #[test]
    fn squares_too_small_to_draw_are_said_to_be_hidden() {
        let squares = |grid, distance| {
            let mut sheet = floor_in(LengthUnit::Millimetre);
            sheet.workspace.grid = grid;
            visible_squares(&view(Top, distance), VIEWPORT, sheet)
        };
        for distance in [30.0, 120.0, 600.0, 3_000.0] {
            let camera = view(Top, distance);
            let pixels = pixel_of(&camera, DVec3::X * 5.0).distance(pixel_of(&camera, DVec3::ZERO));
            let expected = Squares {
                size: 5.0,
                are_hidden: pixels < 7.0,
            };
            assert_eq!(squares(Grid::Preset(1), distance), expected);
            assert!(!squares(Grid::FollowsZoom, distance).are_hidden);
        }
        assert!(squares(Grid::Preset(1), 3_000.0).are_hidden);
        assert!(squares(Grid::Own(10_000.0), 1e6).are_hidden);
    }

    #[test]
    fn nothing_is_drawn_beyond_the_edge_of_the_sheet() {
        let workspace = sheet(200.0, 120.0);
        let angled = |z| Camera::looking_at(DVec3::ZERO, DVec3::new(150.0, -260.0, z));
        for (camera, plane) in [
            (view(Top, 330.0), WorkPlane::XY),
            (angled(200.0), WorkPlane::XY),
            (angled(-200.0), WorkPlane::XY),
            (view(Front, 700.0), WorkPlane::XZ),
            (view(Right, 700.0), WorkPlane::YZ),
        ] {
            assert_eq!(visible_plane(&camera), plane);
            let mut guides = Guides::new(&camera, VIEWPORT, workspace, None, &[]);
            // Upwards in a free view, so not part of the sheet.
            let axes = guides.lines.split_off(4);
            guides.lines.extend(&axes[..4]);
            let image = render(&camera, VIEWPORT, &[], &guides);
            let [min, max] = workspace.sheet(plane);
            let middle = (min + max) / 2.0;
            for across in plane.axes() {
                for (highest, outwards) in [(false, -1.0), (true, 1.0)] {
                    let [from, to] = workspace.edge(plane, across, highest);
                    for along in [0.13, 0.41, 0.77] {
                        let edge = from.lerp(to, along);
                        let outside = edge + across.direction() * outwards * 12.0;
                        let inside = edge.lerp(middle, 0.1);
                        let contrast = |at| image.contrast(image.at(pixel_of(&camera, at)));
                        let label = format!("{plane:?} from {}, {edge}", camera.eye());
                        assert_eq!(contrast(outside), 0, "beyond {label}");
                        assert!(contrast(inside) > 4, "within {label}");
                        let line = image.contrast(at(&image, &camera, edge));
                        assert!(line > 60, "{label} is faint: {line}");
                    }
                }
            }
        }
    }

    #[test]
    fn axes_stop_at_the_edge_of_the_sheet() {
        let workspace = sheet(200.0, 120.0);
        for (side, plane) in [
            (Top, WorkPlane::XY),
            (Front, WorkPlane::XZ),
            (Right, WorkPlane::YZ),
        ] {
            let camera = view(side, 700.0);
            let image = draw_on(workspace, &camera, &[]);
            let [min, max] = workspace.sheet(plane);
            for axis in plane.axes() {
                let along = axis as usize;
                for (end, outwards) in [(min[along], -1.0), (max[along], 1.0)] {
                    let near = |distance: f64| {
                        let point = axis.direction() * (end + outwards * distance);
                        image.contrast(at(&image, &camera, point))
                    };
                    assert_eq!(near(9.0), 0, "{side:?}: {axis:?} runs on past {end}");
                    assert!(near(-9.0) > 40, "{side:?}: {axis:?} ends before {end}");
                }
            }
        }
    }

    #[test]
    fn the_upward_axis_stays_short_in_a_free_view() {
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(250.0, -350.0, 260.0));
        let image = draw_on(sheet(400.0, 200.0), &camera, &[]);
        let strength = |z| image.contrast(at(&image, &camera, DVec3::Z * z));
        assert!(strength(20.0) > strength(45.0) + 20, "it fades upwards");
        assert_eq!(strength(130.0), 0);
    }

    #[test]
    fn only_the_edges_a_body_hangs_over_turn_red() {
        let workspace = sheet(250.0, 250.0);
        let bodies = [body([0.0, -10.0, 0.0], [140.0, 10.0, 90.0])];
        for (side, plane) in [
            (Top, WorkPlane::XY),
            (Front, WorkPlane::XZ),
            (Right, WorkPlane::YZ),
        ] {
            let camera = view(side, 900.0);
            let image = draw_contacts(workspace, &camera, &bodies);
            for across in plane.axes() {
                for highest in [false, true] {
                    let [from, to] = workspace.edge(plane, across, highest);
                    let red = shows(&image, &camera, from.lerp(to, 0.9), OVERHANG_COLOR);
                    let expected = across == Axis::X && highest;
                    assert_eq!(red, expected, "{side:?}: {across:?}, highest {highest}");
                }
            }
        }
    }

    #[test]
    fn a_large_sheet_reaches_its_far_edge_when_seen_from_one_corner() {
        let camera = Camera::looking_at(
            DVec3::new(-4_500.0, -4_500.0, 0.0),
            DVec3::new(-4_900.0, -5_100.0, 500.0),
        );
        let mut guides = Guides::new(&camera, VIEWPORT, sheet(10_000.0, 10_000.0), None, &[]);
        guides.lines.clear();
        let image = render(&camera, VIEWPORT, &[], &guides);
        let far = pixel_of(&camera, DVec3::new(4_000.0, 4_000.0, 0.0));
        assert!(image.contrast(image.at(far)) > 4);
    }

    #[test]
    fn stated_spacing_is_the_smallest_square_that_is_easy_to_see() {
        for (unit, distance) in LengthUnit::ALL.into_iter().flat_map(|unit| {
            [1.0, 30.0, 120.0, 188.0, 600.0, 4_000.0, 30_000.0, 100_000.0]
                .map(|distance| (unit, distance))
        }) {
            let spacings = unit.grid_spacings();
            for camera in [
                view(Top, distance),
                Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -0.6, 0.8) * distance),
            ] {
                let spacing = spacing_seen(&camera, VIEWPORT, floor_in(unit));
                let gap = |size: f64| {
                    pixel_of(&camera, DVec3::X * size / 2.0)
                        .distance(pixel_of(&camera, DVec3::X * size / -2.0))
                };
                let position = spacings.iter().position(|&s| s == spacing).expect("listed");
                assert!(
                    gap(spacing) >= 12.0,
                    "{distance}: {spacing} mm is {} px",
                    gap(spacing)
                );
                if position > 0 {
                    let finer = spacings[position - 1];
                    assert!(gap(finer) < 12.5, "{distance}: {finer} mm shows too");
                }
            }
        }
    }

    #[test]
    fn stated_spacing_follows_the_floor_while_flying() {
        let unit = LengthUnit::default();
        let mut camera = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -60.0, 80.0));
        let before = spacing_seen(&camera, VIEWPORT, floor_in(unit));
        for _ in 0..100 {
            camera.fly(DVec3::Z, true, Duration::from_millis(100));
        }
        assert!(spacing_seen(&camera, VIEWPORT, floor_in(unit)) > before);
    }

    #[test]
    fn coarser_lines_stand_out_more() {
        let camera = view(Top, 120.0);
        let image = draw(&camera, &[]);
        let strength = |x| image.contrast(at(&image, &camera, DVec3::new(x, 33.0, 0.0)));
        assert!(strength(50.0) > strength(40.0) + 5);
        assert!(strength(40.0) > strength(35.0) + 5);
    }

    #[test]
    fn grid_stays_readable_from_one_millimetre_to_a_hundred_metres() {
        for distance in [1.5, 5.0, 40.0, 300.0, 2_000.0, 15_000.0, 90_000.0] {
            for camera in [
                view(Top, distance),
                Camera::looking_at(
                    DVec3::ZERO,
                    DVec3::new(0.3, -0.6, 0.74).normalize() * distance,
                ),
            ] {
                let image = draw(&camera, &[]);
                let drawn = image.share_where(|contrast| contrast > VISIBLE);
                let strong = image.share_where(|contrast| contrast > 60);
                assert!(drawn > 0.02, "{distance} mm: only {drawn} drawn on");
                assert!(strong < 0.5, "{distance} mm: {strong} is a solid mass");
            }
        }
    }

    #[test]
    fn grazing_view_is_sharp_nearby_and_smooth_far_away() {
        let camera = Camera::looking_at(DVec3::new(0.0, 0.0, 15.0), DVec3::new(0.0, -300.0, 30.0));
        let image = draw(&camera, &[]);
        let roughness = |y: i32| {
            let step =
                |x| (image.contrast(image.rgb(x, y)) - image.contrast(image.rgb(x + 1, y))).abs();
            (20..490).map(step).max().unwrap()
        };
        let horizon = pixel_of(&camera, DVec3::new(0.0, 1e6, 0.0)).y as i32;
        let near = (300..318).map(roughness).max().unwrap();
        assert!(near > 25, "nearby lines are blurred: {near}");
        // Clear of the axes and the workspace, the last rows must not shimmer.
        let far = (horizon + 1..horizon + 4)
            .flat_map(|y| (20..80).map(move |x| (x, y)))
            .map(|(x, y)| {
                (image.contrast(image.rgb(x, y)) - image.contrast(image.rgb(x + 1, y))).abs()
            })
            .max()
            .unwrap();
        assert!(far < 12, "the horizon shimmers: {far}");
    }

    #[test]
    fn each_plane_is_tinted_with_the_colour_of_its_normal() {
        for (side, plane, channel) in [
            (Top, WorkPlane::XY, 2),
            (Front, WorkPlane::XZ, 1),
            (Back, WorkPlane::XZ, 1),
            (Left, WorkPlane::YZ, 0),
            (Right, WorkPlane::YZ, 0),
        ] {
            let camera = view(side, 120.0);
            assert_eq!(visible_plane(&camera), plane);
            let [u, v] = plane.axes().map(Axis::direction);
            let image = draw(&camera, &[]);
            let line = at(&image, &camera, u * 20.0 + v * 33.0);
            let others = (0..3).filter(|&c| c != channel).map(|c| line[c]).max();
            assert!(line[channel] > others.unwrap() + 8, "{side:?}: {line:?}");
        }
    }

    #[test]
    fn floor_grid_returns_as_soon_as_the_view_is_free() {
        let mut camera = view(Front, 120.0);
        camera.orbit(DVec3::ZERO, DVec2::new(10.0, 20.0), VIEWPORT);
        assert_eq!(visible_plane(&camera), WorkPlane::XY);
        camera.advance(Duration::from_secs(1));
        let guides = Guides::new(&camera, VIEWPORT, endless(), None, &[]);
        assert_eq!(guides.planes.len(), 1);
        assert_eq!(guides.planes[0].opacity, 1.0);
    }

    #[test]
    fn planes_cross_fade_while_the_view_turns() {
        let mut camera = view(Top, 120.0);
        camera.show(Front);
        let mut previous = [1.0, 0.0];
        while camera.is_moving() {
            camera.advance(Duration::from_millis(10));
            let guides = Guides::new(&camera, VIEWPORT, endless(), None, &[]);
            let opacity = |normal: Axis| {
                let tint = guides.planes.iter().find(|p| {
                    let strongest = p.tint.to_array().into_iter().fold(0.0, f32::max);
                    p.tint.to_array()[normal as usize] == strongest
                });
                tint.map_or(0.0, |plane| plane.opacity)
            };
            let current = [opacity(Axis::Z), opacity(Axis::Y)];
            for (now, before) in current.into_iter().zip(previous) {
                assert!((now - before).abs() < 0.35, "{previous:?} to {current:?}");
            }
            previous = current;
        }
        assert_eq!(previous, [0.0, 1.0]);
    }

    #[test]
    fn floor_looks_different_from_below() {
        let angled = |z| Camera::looking_at(DVec3::ZERO, DVec3::new(60.0, -90.0, z));
        let point = DVec3::new(20.0, 33.0, 0.0);
        let (above, below) = (angled(90.0), angled(-90.0));
        let from_above = at(&draw(&above, &[]), &above, point);
        let from_below = at(&draw(&below, &[]), &below, point);
        assert!(from_above[2] > from_above[0] + 8, "above: {from_above:?}");
        assert!(from_below[0] > from_below[2] + 8, "below: {from_below:?}");
    }

    #[test]
    fn axes_have_their_own_colours_and_all_show_in_a_free_view() {
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(90.0, -120.0, 80.0));
        let image = draw(&camera, &[]);
        for axis in Axis::ALL {
            let shown = at(&image, &camera, axis.direction() * 37.0);
            let channel = axis as usize;
            for other in (0..3).filter(|&c| c != channel) {
                assert!(shown[channel] > shown[other] + 40, "{axis:?}: {shown:?}");
            }
        }
    }

    #[test]
    fn negative_half_of_an_axis_is_dimmer() {
        let camera = view(Top, 120.0);
        let image = draw(&camera, &[]);
        let strength = |x| image.contrast(at(&image, &camera, DVec3::new(x, 0.0, 0.0)));
        assert!(strength(37.0) > strength(-37.0) + 20);
    }

    #[test]
    fn bodies_hide_the_grid_behind_them() {
        let camera = view(Top, 120.0);
        let image = draw(&camera, &[body([-30.0, -30.0, 0.0], [30.0, 30.0, 20.0])]);
        let face = image.at(pixel_of(&camera, DVec3::new(2.0, 2.0, 20.0)));
        for x in -25..25 {
            let point = DVec3::new(f64::from(x), 10.0, 20.0);
            assert_eq!(image.at(pixel_of(&camera, point)), face, "at {point}");
        }
    }

    #[test]
    fn a_body_standing_on_the_grid_does_not_flicker_from_below() {
        for distance in [80.0, 400.0, 3_000.0] {
            let size = distance as f32 * 0.2;
            let camera = Camera::looking_at(
                DVec3::ZERO,
                DVec3::new(0.35, -0.5, -0.79).normalize() * distance,
            );
            let draw_grid_only = |bodies: &[Mesh]| {
                let mut guides = Guides::new(&camera, VIEWPORT, endless(), None, &[]);
                guides.lines.clear();
                render(&camera, VIEWPORT, bodies, &guides)
            };
            let solid = draw_grid_only(&[body([-size, -size, 0.0], [size, size, 5.0])]);
            // The body's own colour is uniform, so the grid over it must match the grid over a
            // body that is clearly behind the floor.
            let behind =
                draw_grid_only(&[body([-size, -size, 0.02 * size], [size, size, 5.0 + size])]);
            let half = f64::from(size) * 0.8;
            let mut wrong = 0;
            for i in 0..400 {
                let point = DVec3::new(
                    half * (f64::from(i % 20) / 10.0 - 1.0),
                    half * (f64::from(i / 20) / 10.0 - 1.0),
                    0.0,
                );
                let pixel = pixel_of(&camera, point);
                let (a, b) = (solid.at(pixel), behind.at(pixel));
                wrong += usize::from((0..3).any(|c| (a[c] - b[c]).abs() > 12));
            }
            assert!(wrong == 0, "{distance} mm: {wrong} of 400 samples speckled");
        }
    }

    #[test]
    fn standing_on_the_sheet_draws_no_streaks() {
        // Edges and axes pass behind the camera here.
        let camera =
            Camera::looking_at(DVec3::new(60.0, 60.0, 120.0), DVec3::new(-20.0, 5.0, 125.0));
        let workspace = Workspace::default();
        let guides = Guides::new(&camera, VIEWPORT, workspace, None, &[]);
        assert!(guides.lines.len() < 9, "nothing was clipped away");
        for line in &guides.lines {
            for point in [line.start, line.end] {
                assert!(point.is_finite() && point.w > 0.0 && point.z <= point.w * 1.001);
            }
        }
        let upwards = draw_on(workspace, &camera, &[]);
        let strong = upwards.share_where(|contrast| contrast > 25);
        assert!(strong < 0.12, "{strong} of the picture is covered");
    }

    #[test]
    fn end_on_lines_leave_no_invalid_pixels() {
        for side in [Top, Bottom, Front, Back, Left, Right] {
            let camera = view(side, 400.0);
            let locked = WorkPlane::ALL.map(|plane| draw_locked(endless(), &camera, plane));
            for image in locked.into_iter().chain([draw(&camera, &[])]) {
                let strong = image.share_where(|contrast| contrast > 60);
                assert!((0.001..0.3).contains(&strong), "{side:?}: {strong}");
            }
        }
    }

    /// Draws the sheet for a locked plane.
    fn draw_locked(workspace: Workspace, camera: &Camera, plane: WorkPlane) -> Image {
        let guides = Guides::new(camera, VIEWPORT, workspace, Some(plane), &[]);
        render(camera, VIEWPORT, &[], &guides)
    }

    #[test]
    fn a_locked_sheet_stays_put_however_the_view_turns() {
        for plane in WorkPlane::ALL {
            let [u, v] = plane.axes().map(Axis::direction);
            for eye in [
                [90.0, -120.0, 80.0],
                [-60.0, -90.0, 130.0],
                [120.0, 90.0, 70.0],
            ] {
                let camera = Camera::looking_at(DVec3::ZERO, eye.into());
                let image = draw_locked(endless(), &camera, plane);
                let point = u * 20.0 + v * 10.0;
                let line = at(&image, &camera, point);
                let gap = image.at(pixel_of(&camera, point + (u + v) * 2.5));
                let label = format!("{plane:?} from {eye:?}: {line:?}");
                assert!(image.contrast(line) > image.contrast(gap) + 10, "{label}");
                let channel = plane.normal() as usize;
                let others = (0..3).filter(|&c| c != channel).map(|c| line[c]).max();
                assert!(line[channel] > others.unwrap() + 8, "{label}");
            }
        }
    }

    #[test]
    fn only_the_locked_sheet_is_shown_even_in_a_flat_view_of_another() {
        for side in [Top, Front, Right] {
            for plane in WorkPlane::ALL {
                let guides = Guides::new(&view(side, 120.0), VIEWPORT, endless(), Some(plane), &[]);
                let tints: Vec<_> = guides.planes.iter().map(|plane| plane.tint).collect();
                assert_eq!(tints, [linear(plane.normal().color())], "{side:?}");
            }
        }
    }

    #[test]
    fn the_floor_fades_to_an_outline_behind_an_upright_sheet() {
        let workspace = sheet(200.0, 200.0);
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(150.0, -350.0, 260.0));
        for plane in [WorkPlane::XZ, WorkPlane::YZ] {
            let image = draw_locked(workspace, &camera, plane);
            let [near, far] = [[-70.0, -100.0, 0.0], [-70.0, -70.0, 0.0]].map(DVec3::from);
            let outline = image.contrast(at(&image, &camera, near));
            assert_eq!(image.contrast(image.at(pixel_of(&camera, far))), 0);
            let edge = plane.axes()[0].direction() * 100.0 + DVec3::Z * 30.0;
            let edge = image.contrast(at(&image, &camera, edge));
            assert!((12..edge - 40).contains(&outline), "{outline} and {edge}");
        }
    }

    #[test]
    fn a_body_over_the_edge_is_still_marked_behind_an_upright_sheet() {
        let workspace = sheet(200.0, 200.0);
        let camera = Camera::looking_at(DVec3::ZERO, DVec3::new(150.0, -350.0, 260.0));
        let over = FloorContact::of(&body([20.0, -120.0, 0.0], [40.0, -80.0, 20.0])).unwrap();
        let mut guides = Guides::new(&camera, VIEWPORT, workspace, Some(WorkPlane::XZ), &[over]);
        guides.planes.clear();
        let image = render(&camera, VIEWPORT, &[], &guides);
        let crossed = DVec3::new(-60.0, -100.0, 0.0);
        assert!(shows(&image, &camera, crossed, OVERHANG_COLOR));
    }

    #[test]
    fn stated_spacing_is_measured_on_the_sheet_being_worked_on() {
        // Close to the upright sheet, far above the floor.
        let camera = Camera::looking_at(DVec3::Z * 5_000.0, DVec3::new(0.0, -60.0, 5_010.0));
        let spacing = |plane| {
            let sheet = Sheet {
                workspace: endless(),
                plane,
            };
            spacing_seen(&camera, VIEWPORT, sheet)
        };
        assert_eq!(spacing(WorkPlane::XZ), 5.0);
        assert!(spacing(WorkPlane::XY) > 100.0);
    }

    #[test]
    fn a_locked_sheet_far_from_the_eye_does_not_fade_away() {
        let eye = DVec3::new(0.0, -50_000.0, 10.0);
        let camera = Camera::looking_at(eye + DVec3::Y * 100.0, eye);
        let guides = Guides::new(&camera, VIEWPORT, endless(), Some(WorkPlane::XZ), &[]);
        assert!(guides.planes[0].radius > 1e6);
    }
}
