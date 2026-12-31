//! Triangle meshes in the layout the GPU consumes.

use std::collections::{BTreeMap, HashMap};
use std::f64::consts::TAU;
use std::mem;
use std::sync::Arc;

use bytemuck::{Pod, Zeroable};
use glam::{DMat3, DVec3, Vec3};

use super::blends::{Blended, Border};
use super::box_edges::Edge;
use super::changes::rounding;
use super::finish::{Coat, Finish};
use super::floor_contact::FloorContact;
use super::frame::{Frame, OwnBox};
use super::picking::{Part, Ray};
use super::polygon::Polygon;
use super::round::Round;
use super::slot::RoundEnds;
use super::triangle_tree::{Hit, TriangleTree};

/// The cosine of the sharpest turn, 15 degrees, between the short sides that stand in for a curve.
const SMOOTH_TURN: f32 = 0.966;
/// How many flat sides stand in for a round one that the kernel has not made.
const ROD_SIDES: u32 = 64;

#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct Vertex {
    pub position: Vec3,
    pub normal: Vec3,
    /// Linear RGB surface colour.
    pub color: Vec3,
    /// Which face of the body this belongs to. Faces never share vertices.
    pub face: u32,
}

impl Vertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 4] =
        wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x3, 2 => Float32x3, 3 => Uint32];

    pub const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Self::ATTRIBUTES,
    };
}

/// One end of a short straight piece of an edge. The GPU takes both ends at once.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct OutlineVertex {
    pub position: Vec3,
    /// Which edge of the body this belongs to.
    pub edge: u32,
}

impl OutlineVertex {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] = [
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: 0,
            shader_location: 0,
        },
        wgpu::VertexAttribute {
            format: wgpu::VertexFormat::Float32x3,
            offset: size_of::<Self>() as wgpu::BufferAddress,
            shader_location: 1,
        },
    ];

    /// One whole piece of an edge for each instance.
    pub const PIECE_LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: 2 * size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &Self::ATTRIBUTES,
    };
}

/// An indexed triangle list with counter-clockwise front faces, and the edges between its faces.
#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// The straight edges that stick out, which are the ones to measure.
    pub edges: Vec<Edge>,
    /// The other straight edges, which are corners to reach into, such as where a rib meets a plate.
    pub hollows: Vec<Edge>,
    /// The sides that go all the way round, to measure as well.
    pub rounds: Vec<Round>,
    /// The box around the exact points that `vertices` rounds, for a body from the kernel.
    pub reach: Option<[DVec3; 2]>,
    /// Which way its own sides look.
    pub frame: Frame,
    /// The box around the exact points as seen in that frame, for a body from the kernel.
    pub own_reach: Option<[DVec3; 2]>,
    /// The same as in an [`OwnBox`], for a body from the kernel.
    pub standing_out: [DVec3; 2],
    pub round_ends: Option<RoundEnds>,
    pub polygon: Option<Polygon>,
    /// What each face is made of, by its number. Those that are missing are plain.
    pub finishes: BTreeMap<u32, Finish>,
    /// The point it would balance on, for a body from the kernel.
    pub middle: Option<DVec3>,
    /// The lines where sides that are only partly round are as low as they go, for a body from the
    /// kernel that has not been turned since.
    pub undersides: Vec<[DVec3; 2]>,
    /// Every sharp edge, curved ones included, as a list of lines.
    pub outline: Vec<OutlineVertex>,
    /// What goes round each flat face, for a body from the kernel.
    pub borders: Vec<Border>,
    /// All of the edges that were rounded or bevelled, in the order that they were.
    pub blends: Vec<Blended>,
    /// What it was before any of its edges were rounded or bevelled, if some are. Its sizes are
    /// those of that.
    pub sharp: Option<Arc<Sharp>>,
    /// Empty until the triangles are sorted.
    tree: TriangleTree,
}

/// A body as it was with all of its edges sharp.
#[derive(Clone, Debug)]
pub struct Sharp {
    pub mesh: Mesh,
    pub contact: FloorContact,
}

impl From<(Mesh, FloorContact)> for Sharp {
    fn from((mesh, contact): (Mesh, FloorContact)) -> Self {
        Self { mesh, contact }
    }
}

impl Sharp {
    /// Returns `None` for a mesh with no triangles.
    pub fn new(mesh: Mesh) -> Option<Self> {
        let contact = FloorContact::of(&mesh)?;
        Some(Self { mesh, contact })
    }
}

impl Mesh {
    /// The body as it was with all of its edges sharp, which is what its sizes are of.
    pub fn before_blends(&self) -> &Self {
        self.sharp.as_ref().map_or(self, |sharp| &sharp.mesh)
    }

    /// The corners of every triangle, in double precision for picking.
    pub fn triangles(&self) -> impl Iterator<Item = [DVec3; 3]> {
        let triangles = self.indices.as_chunks().0;
        triangles
            .iter()
            .map(|triangle| corners_of(&self.vertices, triangle))
    }

    /// The same, each with the number of the face that it is of.
    pub fn faced_triangles(&self) -> impl Iterator<Item = (u32, [DVec3; 3])> {
        let faces = self.indices.as_chunks::<3>().0.iter();
        let faces = faces.map(|[corner, ..]| self.vertices[*corner as usize].face);
        faces.zip(self.triangles())
    }

    /// Makes finding what is under a ray quick, however many triangles there are.
    pub fn sort_triangles(&mut self) {
        let triangles = self.indices.as_chunks_mut().0;
        self.tree = TriangleTree::sort(triangles, |triangle| corners_of(&self.vertices, triangle));
    }

    /// How far along the ray it first meets the mesh, from either side.
    pub fn nearest_to(&self, ray: Ray) -> Option<f64> {
        self.hit_by(ray).map(|hit| hit.distance)
    }

    /// How far along the ray it first meets the mesh, from either side, and the face it meets.
    pub fn face_under(&self, ray: Ray) -> Option<(f64, u32)> {
        let hit = self.hit_by(ray)?;
        let [corner, ..] = self.indices.as_chunks::<3>().0[hit.triangle];
        Some((hit.distance, self.vertices[corner as usize].face))
    }

    /// Where the ray first meets the mesh, and which way the triangle there faces, outwards or in.
    pub fn surface_under(&self, ray: Ray) -> Option<(DVec3, DVec3)> {
        let hit = self.hit_by(ray)?;
        let triangle = &self.indices.as_chunks().0[hit.triangle];
        let [a, b, c] = corners_of(&self.vertices, triangle);
        let normal = (b - a).cross(c - a).normalize_or_zero();
        Some((ray.origin + ray.direction * hit.distance, normal))
    }

    fn hit_by(&self, ray: Ray) -> Option<Hit> {
        let triangles = self.indices.as_chunks().0;
        let corners = |index: usize| corners_of(&self.vertices, &triangles[index]);
        if self.tree.is_empty() {
            return Hit::nearest(ray, 0..triangles.len(), corners);
        }
        self.tree.nearest(ray, corners)
    }

    /// The box around the triangles, once they are sorted.
    pub fn bounds(&self) -> Option<[DVec3; 2]> {
        self.tree.bounds()
    }

    /// The same body somewhere else.
    pub fn moved(&self, by: DVec3) -> Self {
        let mut moved = self.with_points(|point| point + by);
        moved.tree.shift(by);
        moved.frame = moved.frame.moved(by);
        moved.carry_finishes(|finish| finish.moved(by));
        moved
    }

    /// The same body with every point somewhere else, and each side still looking the same way.
    pub fn reshaped(&self, goes_to: impl Fn(DVec3) -> DVec3) -> Self {
        let mut reshaped = self.with_points(goes_to);
        if !reshaped.tree.is_empty() {
            reshaped.sort_triangles();
        }
        reshaped
    }

    /// The same body turned about a point, with its triangles still to be sorted.
    pub fn turned(&self, turn: DMat3, pivot: DVec3) -> Self {
        let mut turned = self.with_points(|point| pivot + turn * (point - pivot));
        turned.turn_sides(|normal| turn * normal);
        turned.undersides.clear();
        turned.frame = turned.frame.turned(turn, pivot);
        turned.carry_finishes(|finish| finish.turned(turn, pivot));
        turned
    }

    /// The image of the body in a mirror through a point, with its triangles still to be sorted.
    pub fn mirrored(&self, reflection: DMat3, pivot: DVec3) -> Self {
        let mut image = self.turned(reflection, pivot);
        let (triangles, _) = image.indices.as_chunks_mut::<3>();
        for [_, second, third] in triangles {
            // Or they would look inwards.
            mem::swap(second, third);
        }
        for border in &mut image.borders {
            border.is_left = !border.is_left;
        }
        let goes_to = |point| pivot + reflection * (point - pivot);
        if reflection * DVec3::Z == DVec3::Z {
            let undersides = self.undersides.iter();
            image.undersides = undersides.map(|ends| ends.map(goes_to)).collect();
        }
        let blends = self.blends.iter();
        let blends = blends.map(|blended| blended.on(goes_to, reflection));
        image.blends = blends.collect();
        image
    }

    /// Puts what the faces are made of somewhere else, as their body goes there.
    pub fn carry_finishes(&mut self, goes: impl Fn(Finish) -> Finish) {
        for finish in self.finishes.values_mut() {
            *finish = goes(*finish);
        }
    }

    /// The same body, which just fits inside a box of its own, looking different.
    pub fn coated(&self, coat: Coat, own: &OwnBox) -> Self {
        let finish = Finish::new(coat, own);
        let faces = self.vertices.iter().map(|vertex| vertex.face);
        let finishes = faces.filter_map(|face| Some((face, finish?)));
        Self {
            finishes: finishes.collect(),
            ..self.clone()
        }
    }

    /// Makes every side look the way that this says of the way it looked.
    pub fn turn_sides(&mut self, looks: impl Fn(DVec3) -> DVec3) {
        for vertex in &mut self.vertices {
            vertex.normal = looks(vertex.normal.as_dvec3()).as_vec3();
        }
        for edge in self.edges.iter_mut().chain(&mut self.hollows) {
            edge.faces = edge.faces.map(&looks);
        }
        let before = self.blends.iter_mut().flat_map(Blended::borders);
        for border in self.borders.iter_mut().chain(before) {
            border.look = looks(border.look);
        }
    }

    /// The same body inside `bounds` once it is this much higher, with its triangles sorted.
    /// All of its lowest points are level again, which single precision had told apart.
    pub fn settled(&self, bounds: [DVec3; 2], lift: f64) -> Self {
        let height = bounds[0].z;
        let slack = rounding(bounds);
        let mut settled = self.reshaped(|point| {
            let is_lowest = (point.z - height).abs() < slack;
            point.with_z(if is_lowest { height } else { point.z } + lift)
        });
        let lift = DVec3::Z * lift;
        settled.reach = Some(bounds.map(|corner| corner + lift));
        settled.frame = settled.frame.moved(lift);
        settled.carry_finishes(|finish| finish.moved(lift));
        settled
    }

    /// Takes note of the box that is turned along with the body.
    pub fn put_in(&mut self, own: OwnBox) {
        self.frame = own.frame;
        self.own_reach = Some(own.reach);
        self.standing_out = own.standing_out;
        self.round_ends = own.round_ends;
        self.polygon = own.polygon;
    }

    /// The point that the body would balance on, or if that is not known, the middle of its bounds.
    pub fn balance_point(&self, [min, max]: [DVec3; 2]) -> DVec3 {
        self.middle.unwrap_or(min.midpoint(max))
    }

    /// The box around the body, as exactly as its straight edges and round sides tell.
    pub fn exact_bounds(&self) -> Option<[DVec3; 2]> {
        let vertices = self.vertices.iter();
        let rough = bounds_of(vertices.map(|vertex| vertex.position.as_dvec3()))?;
        let edges = self.edges.iter().flat_map(|edge| edge.ends);
        let rounds = self.rounds.iter().filter(|round| !round.is_hole);
        let Some(exact) = bounds_of(edges.chain(rounds.flat_map(Round::bounds))) else {
            return Some(rough);
        };
        // Whichever reaches further, unless that is only because it was rounded.
        let slack = rounding(rough);
        let [low, high] = [0, 1].map(|end| {
            let outwards = if end == 0 { -1.0 } else { 1.0 };
            let is_exact = ((rough[end] - exact[end]) * outwards).cmple(DVec3::splat(slack));
            DVec3::select(is_exact, exact[end], rough[end])
        });
        Some([low, high])
    }

    /// The same body with every point somewhere else, and its triangles still to be sorted.
    pub fn with_points(&self, goes_to: impl Fn(DVec3) -> DVec3) -> Self {
        let mut mesh = self.clone();
        let vertices = mesh.vertices.iter_mut().map(|vertex| &mut vertex.position);
        let outline = mesh.outline.iter_mut().map(|end| &mut end.position);
        for position in vertices.chain(outline) {
            *position = goes_to(position.as_dvec3()).as_vec3();
        }
        let edges = mesh.edges.iter_mut().chain(&mut mesh.hollows);
        let edges = edges.flat_map(|edge| &mut edge.ends);
        let rounds = mesh.rounds.iter_mut().flat_map(|round| &mut round.ends);
        let before = mesh.blends.iter_mut().flat_map(Blended::borders);
        let borders = mesh.borders.iter_mut().chain(before);
        let borders = borders.flat_map(Border::places);
        let undersides = mesh.undersides.iter_mut().flatten();
        let others = mesh.reach.iter_mut().flatten().chain(&mut mesh.middle);
        let others = others.chain(undersides);
        for point in edges.chain(rounds).chain(borders).chain(others) {
            *point = goes_to(*point);
        }
        mesh
    }

    /// The short straight pieces of every sharp edge, each with the number of its edge.
    pub fn pieces(&self) -> impl Iterator<Item = (u32, [DVec3; 2])> {
        let pieces = self.outline.as_chunks().0;
        pieces
            .iter()
            .map(|[from, to]| (from.edge, [from, to].map(|end| end.position.as_dvec3())))
    }

    /// The pieces of the edges to light up when a part is selected. A face lights up by itself.
    pub fn pieces_of(&self, part: Part) -> impl Iterator<Item = [DVec3; 2]> {
        self.pieces()
            .filter(move |(edge, _)| match part {
                Part::Whole => true,
                Part::Edge(chosen) => *edge == chosen,
                Part::Face(_) | Part::Faces { .. } => false,
            })
            .map(|(_, ends)| ends)
    }

    /// The lines around what can be seen of the body, looking at each point as `sight_to` says. Round
    /// sides have no edges of their own there.
    pub fn silhouette(&self, sight_to: impl Fn(DVec3) -> DVec3) -> Vec<[DVec3; 2]> {
        // Between two triangles that are both in sight there is no such line.
        let mut lines = HashMap::new();
        for [a, b, c] in self.triangles() {
            if (b - a).cross(c - a).dot(sight_to(a)) >= 0.0 {
                continue;
            }
            for ends in [[a, b], [b, c], [c, a]] {
                // Zero has two signs, which are the same place.
                let mut key = ends.map(|end| (end + DVec3::ZERO).to_array().map(f64::to_bits));
                key.sort_unstable();
                if lines.remove(&key).is_none() {
                    lines.insert(key, ends);
                }
            }
        }
        lines.into_values().collect()
    }

    pub fn has(&self, part: Part) -> bool {
        match part {
            Part::Whole => true,
            Part::Face(face) => self.vertices.iter().any(|vertex| vertex.face == face),
            Part::Faces { from, to } => {
                let faces = self.vertices.iter().map(|vertex| vertex.face);
                faces.into_iter().any(|face| (from..to).contains(&face))
            }
            Part::Edge(edge) => self.outline.iter().any(|end| end.edge == edge),
        }
    }
}

/// The box around some points, if there are any.
pub fn bounds_of(points: impl Iterator<Item = DVec3>) -> Option<[DVec3; 2]> {
    points
        .map(|point| [point; 2])
        .reduce(|[min, max], [low, high]| [min.min(low), max.max(high)])
}

/// Bodies made without the kernel.
impl Mesh {
    /// Sweeps a flat outline with no dents, its corners in counter-clockwise order as seen from
    /// where it is swept to, along a straight line.
    pub fn prism(outline: &[DVec3], sweep: DVec3, color: Vec3) -> Self {
        let mut mesh = Self::default();
        let base: Vec<_> = outline.iter().map(|corner| corner.as_vec3()).collect();
        let top: Vec<_> = outline
            .iter()
            .map(|corner| (corner + sweep).as_vec3())
            .collect();
        for (from, to) in (0..base.len()).map(|corner| (corner, (corner + 1) % base.len())) {
            mesh.push_face(&[base[from], base[to], top[to], top[from]], color);
        }
        mesh.push_face(&top, color);
        let from_below: Vec<_> = base.iter().copied().rev().collect();
        mesh.push_face(&from_below, color);

        let mut draw = |edge: u32, from: Vec3, to: Vec3| {
            let ends = [from, to].map(|position| OutlineVertex { position, edge });
            mesh.outline.extend(ends);
        };
        for (corner, number) in (0..base.len()).zip(2..) {
            let next = (corner + 1) % base.len();
            let before = (corner + base.len() - 1) % base.len();
            draw(0, base[corner], base[next]);
            draw(1, top[corner], top[next]);
            let arriving = (base[corner] - base[before]).normalize();
            let leaving = (base[next] - base[corner]).normalize();
            if arriving.dot(leaving) < SMOOTH_TURN {
                draw(number, base[corner], top[corner]);
            }
        }
        mesh
    }

    /// A cylinder between the middles of its two ends, with flat sides that nearly make a round one.
    pub fn rod(ends: [DVec3; 2], radius: f64, color: Vec3) -> Self {
        let sweep = ends[1] - ends[0];
        let axis = sweep.normalize();
        let u = axis.any_orthonormal_vector();
        let v = axis.cross(u);
        let rim: Vec<_> = (0..ROD_SIDES)
            .map(|side| {
                let turn = f64::from(side) / f64::from(ROD_SIDES) * TAU;
                let (sin, cos) = turn.sin_cos();
                ends[0] + (u * cos + v * sin) * radius
            })
            .collect();
        Self {
            rounds: vec![Round {
                ends,
                radius,
                is_hole: false,
            }],
            ..Self::prism(&rim, sweep, color)
        }
    }

    /// Adds a flat face with no dents, given its corners in counter-clockwise order seen from the
    /// front.
    pub fn push_face(&mut self, corners: &[Vec3], color: Vec3) {
        let first = self.vertices.len() as u32;
        let face = self.vertices.last().map_or(0, |vertex| vertex.face + 1);
        let normal = (corners[1] - corners[0])
            .cross(corners[2] - corners[0])
            .normalize();
        self.vertices.extend(corners.iter().map(|&position| Vertex {
            position,
            normal,
            color,
            face,
        }));
        let last = first + corners.len() as u32 - 1;
        self.indices
            .extend((first + 1..last).flat_map(|corner| [first, corner, corner + 1]));
    }
}

/// Bodies made by hand, to test against.
#[cfg(test)]
impl Mesh {
    /// Adds an axis-aligned box spanning `min` to `max`.
    pub fn push_box(&mut self, min: Vec3, max: Vec3, color: Vec3) {
        let corner = |x: bool, y: bool, z: bool| {
            Vec3::new(
                if x { max.x } else { min.x },
                if y { max.y } else { min.y },
                if z { max.z } else { min.z },
            )
        };
        let (o, i) = (false, true);
        let faces = [
            [
                corner(i, o, o),
                corner(i, i, o),
                corner(i, i, i),
                corner(i, o, i),
            ],
            [
                corner(o, i, o),
                corner(o, o, o),
                corner(o, o, i),
                corner(o, i, i),
            ],
            [
                corner(i, i, o),
                corner(o, i, o),
                corner(o, i, i),
                corner(i, i, i),
            ],
            [
                corner(o, o, o),
                corner(i, o, o),
                corner(i, o, i),
                corner(o, o, i),
            ],
            [
                corner(o, o, i),
                corner(i, o, i),
                corner(i, i, i),
                corner(o, i, i),
            ],
            [
                corner(o, i, o),
                corner(i, i, o),
                corner(i, o, o),
                corner(o, o, o),
            ],
        ];
        for face in faces {
            self.push_face(&face, color);
        }
        self.edges
            .extend(super::box_edges::edges_of([min.as_dvec3(), max.as_dvec3()]));
    }

    /// The same body with its straight edges outlined.
    pub fn outlined(mut self) -> Self {
        let ends = (0..).zip(&self.edges).flat_map(|(edge, line)| {
            line.ends.map(|end| OutlineVertex {
                position: end.as_vec3(),
                edge,
            })
        });
        self.outline = ends.collect();
        self
    }
}

fn corners_of(vertices: &[Vertex], triangle: &[u32; 3]) -> [DVec3; 3] {
    triangle.map(|index| vertices[index as usize].position.as_dvec3())
}

/// The middle of the box that encloses every mesh given.
pub fn center_of<'a>(meshes: impl IntoIterator<Item = &'a Mesh>) -> Option<DVec3> {
    let (min, max) = meshes
        .into_iter()
        .flat_map(|mesh| &mesh.vertices)
        .map(|vertex| (vertex.position, vertex.position))
        .reduce(|(min, max), (position, _)| (min.min(position), max.max(position)))?;
    Some((min.as_dvec3() + max.as_dvec3()) / 2.0)
}

#[cfg(test)]
mod tests {
    use glam::DVec2;

    use super::*;

    #[test]
    fn box_faces_all_point_outwards() {
        let (min, max) = (Vec3::new(-1.0, 2.0, 0.0), Vec3::new(5.0, 9.0, 3.0));
        let mut mesh = Mesh::default();
        mesh.push_box(min, max, Vec3::ONE);

        assert_eq!(mesh.indices.len(), 36);
        let center = (min + max) / 2.0;
        for triangle in mesh.indices.as_chunks::<3>().0 {
            let [a, b, c] = [0, 1, 2].map(|i| mesh.vertices[triangle[i] as usize]);
            let winding_normal = (b.position - a.position).cross(c.position - a.position);
            assert!(winding_normal.dot(a.position - center) > 0.0);
            assert!(winding_normal.normalize().abs_diff_eq(a.normal, 1e-6));
        }
    }

    #[test]
    fn box_spans_exactly_its_corners() {
        let (min, max) = (Vec3::ZERO, Vec3::new(50.0, 40.0, 30.0));
        let mut mesh = Mesh::default();
        mesh.push_box(min, max, Vec3::ONE);
        let positions = || mesh.vertices.iter().map(|v| v.position);
        assert_eq!(positions().reduce(Vec3::min), Some(min));
        assert_eq!(positions().reduce(Vec3::max), Some(max));
    }

    #[test]
    fn a_prism_is_closed_and_only_its_sharp_edges_are_outlined() {
        let outline_of = |sides: u32| -> Vec<_> {
            let turns = (0..sides).map(|side| f64::from(side) / f64::from(sides));
            turns
                .map(|turn| DVec2::from_angle(turn * std::f64::consts::TAU).extend(0.0) * 10.0)
                .collect()
        };
        for (sides, uprights) in [(4, 4), (64, 0)] {
            for up in [20.0, -20.0] {
                let mut outline = outline_of(sides);
                if up < 0.0 {
                    outline.reverse();
                }
                let mesh = Mesh::prism(&outline, DVec3::Z * up, Vec3::ONE);
                let volume: f64 = mesh
                    .triangles()
                    .map(|[a, b, c]| a.dot(b.cross(c)) / 6.0)
                    .sum();
                let area =
                    f64::from(sides) * 50.0 * (std::f64::consts::TAU / f64::from(sides)).sin();
                assert!((volume - area * 20.0).abs() < 1e-2, "{volume}");
                assert_eq!(mesh.pieces().count(), (2 * sides + uprights) as usize);
            }
        }
    }

    #[test]
    fn a_round_side_ends_where_it_turns_out_of_sight() {
        let rod = Mesh::rod([DVec3::ZERO, DVec3::Z * 20.0], 10.0, Vec3::ONE);
        let upright = |ends: &[DVec3; 2]| (ends[0].z - ends[1].z).abs() > 1.0;
        assert!(!rod.pieces().any(|(_, ends)| upright(&ends)), "no edge");
        // From in front and a little above, by a direction that no facet lies along.
        let sight = DVec3::new(0.01, 1.0, -0.4);
        let lines = rod.silhouette(|_| sight);
        let mut sides: Vec<_> = lines.iter().filter(|ends| upright(ends)).collect();
        sides.sort_by(|a, b| a[0].x.total_cmp(&b[0].x));
        let [left, right] = &*sides else {
            panic!("one on each side: {sides:?}");
        };
        assert!(left[0].x < -9.5 && right[0].x > 9.5);
    }

    #[test]
    fn center_encloses_every_mesh_and_needs_at_least_one() {
        let mut meshes = [Mesh::default(), Mesh::default()];
        meshes[0].push_box(Vec3::ZERO, Vec3::splat(10.0), Vec3::ONE);
        meshes[1].push_box(Vec3::splat(-30.0), Vec3::splat(-20.0), Vec3::ONE);
        assert_eq!(center_of(&meshes), Some(DVec3::splat(-10.0)));
        assert_eq!(center_of(&[]), None);
    }
}
