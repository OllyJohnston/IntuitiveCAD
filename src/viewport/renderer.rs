//! Draws shaded solids into a multisampled target and resolves them to the window.

use std::collections::HashMap;
use std::ops::Range;

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, DVec3, Mat4, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

use super::axes::Axis;
use super::camera::Camera;
use super::guide_renderer::GuideRenderer;
use super::guides::{self, Guides};
use super::mesh::{Mesh, OutlineVertex, Vertex};
use super::picking::Part;
use super::targets::{DEPTH_FORMAT, RenderTargets, SAMPLE_COUNT};

/// Neutral dark backdrop, in linear light.
const BACKGROUND: wgpu::Color = wgpu::Color {
    r: 0.012,
    g: 0.014,
    b: 0.018,
    a: 1.0,
};

/// Reversed-Z: the far plane is 0 and nearer surfaces have greater depth.
const FAR_DEPTH: f32 = 0.0;
/// Of the strip that each piece of an outline is widened to.
const PIECE_CORNERS: u32 = 4;

/// How far outlines are drawn towards the camera, as a share of how far guides are, which must win
/// over them.
const OUTLINE_LIFT: f64 = 0.6;
/// How strongly a body that is selected as a whole takes on the accent colour.
const BODY_TINT: f32 = 0.45;
/// How solid a body looks before it is put in place.
const PREVIEW_OPACITY: f32 = 0.45;
const COPY_OPACITY: f32 = 0.6;
/// Next to nothing, as there is a lot to see behind it.
const MIRROR_OPACITY: f32 = 0.14;

/// What a corner of a triangle is made of, beside the [`Vertex`] itself.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Grain {
    /// Where in the material it is, with X along the grain of that or the way it is brushed.
    at: Vec3,
    material: u32,
    /// Which way that X goes.
    along: Vec3,
}

impl Grain {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![6 => Float32x3, 7 => Uint32, 8 => Float32x3];

    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Self::ATTRIBUTES,
    };

    /// One for each vertex of a mesh.
    fn all_of(mesh: &Mesh) -> Vec<Self> {
        let mut normals: HashMap<u32, Vec<DVec3>> = HashMap::new();
        let made_of_something = |vertex: &&Vertex| mesh.finishes.contains_key(&vertex.face);
        for vertex in mesh.vertices.iter().filter(made_of_something) {
            let normals = normals.entry(vertex.face).or_default();
            normals.push(vertex.normal.as_dvec3());
        }
        let on_face = |(face, normals): (u32, Vec<DVec3>)| {
            let finish = mesh.finishes[&face];
            (face, (finish.on_face(&normals), finish.material.number()))
        };
        let faces: HashMap<_, _> = normals.into_iter().map(on_face).collect();
        let of = |vertex: &Vertex| {
            let face = faces.get(&vertex.face);
            face.map_or_else(Self::default, |&(frame, material)| Self {
                at: frame.to_own(vertex.position.as_dvec3()).as_vec3(),
                material,
                along: frame.direction(Axis::X).as_vec3(),
            })
        };
        mesh.vertices.iter().map(of).collect()
    }
}

/// A mesh resident in GPU memory.
pub struct GpuMesh {
    vertices: wgpu::Buffer,
    /// One for each vertex.
    grains: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    outline: wgpu::Buffer,
    piece_count: u32,
}

impl GpuMesh {
    pub fn upload(device: &wgpu::Device, mesh: &Mesh) -> Self {
        let buffer = |label, contents, usage| {
            device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some(label),
                contents,
                usage,
            })
        };
        let grains = Grain::all_of(mesh);
        Self {
            grains: buffer(
                "mesh grains",
                bytemuck::cast_slice(&grains),
                wgpu::BufferUsages::VERTEX,
            ),
            vertices: buffer(
                "mesh vertices",
                bytemuck::cast_slice(&mesh.vertices),
                wgpu::BufferUsages::VERTEX,
            ),
            indices: buffer(
                "mesh indices",
                bytemuck::cast_slice(&mesh.indices),
                wgpu::BufferUsages::INDEX,
            ),
            index_count: mesh.indices.len() as u32,
            outline: buffer(
                "mesh outline",
                bytemuck::cast_slice(&mesh.outline),
                wgpu::BufferUsages::VERTEX,
            ),
            piece_count: mesh.outline.len() as u32 / 2,
        }
    }
}

impl GpuMesh {
    /// Draws the triangles once for each of these looks, given their places among all of them.
    fn draw_faces(&self, pass: &mut wgpu::RenderPass<'_>, looks: Range<u32>) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_vertex_buffer(2, self.grains.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, looks);
    }
}

/// How to look at the scene.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
pub struct View {
    projection: Mat4,
    /// The size of a pixel in normalised device coordinates.
    pixel: Vec2,
    outline_lift: f32,
    /// The GPU wants whole rows of four.
    padding: f32,
    /// Where it is all seen from, times the last part, which is nothing for somewhere endlessly far
    /// away.
    viewpoint: Vec4,
}

impl View {
    pub fn new(camera: &Camera, viewport: DVec2) -> Self {
        Self {
            projection: camera.view_projection(viewport),
            pixel: (2.0 / viewport).as_vec2(),
            outline_lift: (guides::lift(camera) * OUTLINE_LIFT) as f32,
            padding: 0.0,
            viewpoint: (-camera.sight_to(DVec3::ZERO))
                .extend(camera.perspectivity())
                .as_vec4(),
        }
    }

    /// One straight down on something thin around the origin, which is this many millimetres across.
    /// The light plays over it as it does over something near by.
    pub fn from_above(across: f64) -> Self {
        let scale = (2.0 / across) as f32;
        let thinness = 0.1;
        Self {
            projection: Mat4::from_cols(
                Vec4::X * scale,
                Vec4::Y * scale,
                Vec4::Z * thinness,
                Vec4::new(0.0, 0.0, 0.5, 1.0),
            ),
            pixel: Vec2::ZERO,
            outline_lift: 0.0,
            padding: 0.0,
            viewpoint: Vec3::new(-0.45, -0.45, 1.0).extend(1.0 / across as f32),
        }
    }
}

/// Everything there is to draw.
pub struct Scene<'a> {
    pub bodies: &'a [GpuMesh],
    /// The places of some bodies among them, and which part of each to light up.
    pub selected: &'a [(usize, Part)],
    /// The place of a body among them that only its edges are drawn of, so that it hides nothing.
    pub only_edges: Option<usize>,
    /// What is not there yet, in the order to draw it in.
    pub ghosts: &'a [Ghost<'a>],
    pub guides: &'a Guides,
}

/// Something see-through.
#[derive(Clone, Copy)]
pub struct Ghost<'a> {
    pub mesh: &'a GpuMesh,
    pub kind: GhostKind,
    /// How far from where the mesh is it is to be seen, which can be in several places.
    pub places: &'a [DVec3],
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GhostKind {
    /// A body not put in place yet.
    New,
    /// One made after another, which shows what it is made of.
    Copy,
    Mirror,
}

/// What sets a whole body apart from the others.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Look {
    lit_face: u32,
    /// The tint is only for the faces from the first of these numbers to just before the last.
    tinted: [u32; 2],
    tint: f32,
    opacity: f32,
    /// How far from its own place it is drawn.
    offset: Vec3,
}

impl Look {
    const ATTRIBUTES: [wgpu::VertexAttribute; 3] =
        wgpu::vertex_attr_array![4 => Uint32x3, 5 => Float32x2, 9 => Float32x3];

    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &Self::ATTRIBUTES,
    };

    const PLAIN: Self = Self {
        lit_face: u32::MAX,
        tinted: [0, u32::MAX],
        tint: 0.0,
        opacity: 1.0,
        offset: Vec3::ZERO,
    };
    /// One of the bodies that are not there yet. A copy shows what it is made of, unlike the body itself,
    /// which is selected.
    fn ghost(kind: GhostKind, place: DVec3) -> Self {
        let (opacity, tint) = match kind {
            GhostKind::New => (PREVIEW_OPACITY, 1.0),
            GhostKind::Copy => (COPY_OPACITY, 0.0),
            GhostKind::Mirror => (MIRROR_OPACITY, 0.0),
        };
        Self {
            opacity,
            tint,
            offset: place.as_vec3(),
            ..Self::PLAIN
        }
    }

    fn lit(part: Part) -> Self {
        match part {
            Part::Whole => Self {
                tint: BODY_TINT,
                ..Self::PLAIN
            },
            Part::Face(lit_face) => Self {
                lit_face,
                ..Self::PLAIN
            },
            Part::Faces { from, to } => Self {
                tinted: [from, to],
                tint: BODY_TINT,
                ..Self::PLAIN
            },
            // Lines are lit by the guides.
            Part::Edge(_) => Self::PLAIN,
        }
    }
}

pub struct SceneRenderer {
    device: wgpu::Device,
    solids: wgpu::RenderPipeline,
    previews: wgpu::RenderPipeline,
    outlines: wgpu::RenderPipeline,
    view: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    /// One for each body, and then one for each place of whatever is not there yet.
    looks: wgpu::Buffer,
    guides: GuideRenderer,
}

impl SceneRenderer {
    /// `color_format` must be an sRGB format so lighting and MSAA resolve happen in linear light.
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let view = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view"),
            size: size_of::<View>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("scene"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    min_binding_size: None,
                },
                count: None,
            }],
        });
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view.as_entire_binding(),
            }],
        });
        let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
        let outline_shader = device.create_shader_module(wgpu::include_wgsl!("outline.wgsl"));
        let bodies = PipelineParts {
            device,
            layout: &layout,
            color_format,
            shader: &shader,
            buffers: &[
                Some(Vertex::LAYOUT),
                Some(Look::LAYOUT),
                Some(Grain::LAYOUT),
            ],
            primitive: wgpu::PrimitiveState {
                cull_mode: Some(wgpu::Face::Back),
                ..Default::default()
            },
        };
        let outlines = PipelineParts {
            shader: &outline_shader,
            buffers: &[Some(OutlineVertex::PIECE_LAYOUT)],
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            ..bodies
        };
        Self {
            device: device.clone(),
            solids: bodies.pipeline("solids", true),
            previews: bodies.pipeline("previews", false),
            outlines: outlines.pipeline("outlines", true),
            view,
            bind_group,
            looks: look_buffer(device, 1),
            guides: GuideRenderer::new(device, color_format),
        }
    }

    pub fn set_view(&self, queue: &wgpu::Queue, view: View) {
        queue.write_buffer(&self.view, 0, bytemuck::bytes_of(&view));
    }

    /// Clears the targets, draws every body and then the guides over them, and resolves the result into `resolve_to`.
    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &RenderTargets,
        resolve_to: &wgpu::TextureView,
        scene: &Scene<'_>,
    ) {
        self.set_looks(queue, scene);
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("scene"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: &targets.color,
                depth_slice: None,
                resolve_target: Some(resolve_to),
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(BACKGROUND),
                    store: wgpu::StoreOp::Discard,
                },
            })],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: &targets.depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(FAR_DEPTH),
                    store: wgpu::StoreOp::Discard,
                }),
                stencil_ops: None,
            }),
            ..Default::default()
        });
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(1, self.looks.slice(..));
        pass.set_pipeline(&self.solids);
        for (index, body) in scene.bodies.iter().enumerate() {
            if scene.only_edges != Some(index) {
                let look = index as u32;
                body.draw_faces(&mut pass, look..look + 1);
            }
        }
        pass.set_pipeline(&self.outlines);
        for body in scene.bodies.iter().filter(|body| body.piece_count > 0) {
            pass.set_vertex_buffer(0, body.outline.slice(..));
            pass.draw(0..PIECE_CORNERS, 0..body.piece_count);
        }
        self.guides.draw_planes(queue, &mut pass, scene.guides);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.set_vertex_buffer(1, self.looks.slice(..));
        pass.set_pipeline(&self.previews);
        let mut first = scene.bodies.len() as u32;
        for ghost in scene.ghosts {
            let next = first + ghost.places.len() as u32;
            ghost.mesh.draw_faces(&mut pass, first..next);
            first = next;
        }
        self.guides.draw_lines(queue, &mut pass, scene.guides);
    }

    fn set_looks(&mut self, queue: &wgpu::Queue, scene: &Scene<'_>) {
        let mut looks = vec![Look::PLAIN; scene.bodies.len()];
        for &(body, part) in scene.selected {
            looks[body] = Look::lit(part);
        }
        looks.extend(scene.ghosts.iter().flat_map(|ghost| {
            let places = ghost.places.iter();
            places.map(|place| Look::ghost(ghost.kind, *place))
        }));
        let bytes: &[u8] = bytemuck::cast_slice(&looks);
        if self.looks.size() < bytes.len() as wgpu::BufferAddress {
            self.looks = look_buffer(&self.device, looks.len().next_power_of_two());
        }
        queue.write_buffer(&self.looks, 0, bytes);
    }
}

fn look_buffer(device: &wgpu::Device, count: usize) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("looks"),
        size: (count * size_of::<Look>()) as wgpu::BufferAddress,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// What the pipelines for drawing bodies are put together from.
#[derive(Clone, Copy)]
struct PipelineParts<'a> {
    device: &'a wgpu::Device,
    layout: &'a wgpu::BindGroupLayout,
    color_format: wgpu::TextureFormat,
    shader: &'a wgpu::ShaderModule,
    buffers: &'a [Option<wgpu::VertexBufferLayout<'a>>],
    primitive: wgpu::PrimitiveState,
}

impl PipelineParts<'_> {
    /// Whatever is not solid lets what is behind it show through.
    fn pipeline(&self, label: &str, is_solid: bool) -> wgpu::RenderPipeline {
        let layout = self
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[Some(self.layout)],
                ..Default::default()
            });
        self.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: self.shader,
                    entry_point: Some("vs_main"),
                    compilation_options: Default::default(),
                    buffers: self.buffers,
                },
                primitive: self.primitive,
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: DEPTH_FORMAT,
                    depth_write_enabled: Some(is_solid),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState {
                    count: SAMPLE_COUNT,
                    ..Default::default()
                },
                fragment: Some(wgpu::FragmentState {
                    module: self.shader,
                    entry_point: Some("fs_main"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: self.color_format,
                        blend: (!is_solid).then_some(wgpu::BlendState::ALPHA_BLENDING),
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: None,
            })
    }
}

#[cfg(test)]
pub mod test_support {
    use super::super::targets::TargetSize;
    use super::*;
    use crate::gpu::Gpu;
    use crate::gpu::test_support::{read_pixels, resolve_texture};

    pub struct Image {
        pixels: Vec<[u8; 4]>,
        width: i32,
        height: i32,
        background: [i32; 3],
    }

    impl Image {
        pub fn rgb(&self, x: i32, y: i32) -> [i32; 3] {
            let (x, y) = (x.clamp(0, self.width - 1), y.clamp(0, self.height - 1));
            let [r, g, b, _] = self.pixels[(y * self.width + x) as usize];
            [r, g, b].map(i32::from)
        }

        pub fn at(&self, pixel: DVec2) -> [i32; 3] {
            self.rgb(pixel.x as i32, pixel.y as i32)
        }

        /// The largest difference from the background in any channel.
        pub fn contrast(&self, rgb: [i32; 3]) -> i32 {
            (0..3)
                .map(|c| (rgb[c] - self.background[c]).abs())
                .max()
                .unwrap_or(0)
        }

        /// The share of pixels whose contrast passes a test.
        pub fn share_where(&self, passes: impl Fn(i32) -> bool) -> f64 {
            let count = self
                .pixels
                .iter()
                .filter(|p| passes(self.contrast([p[0], p[1], p[2]].map(i32::from))))
                .count();
            count as f64 / self.pixels.len() as f64
        }
    }

    /// Draws one frame offscreen.
    pub fn render(camera: &Camera, viewport: DVec2, bodies: &[Mesh], guides: &Guides) -> Image {
        render_scene(camera, viewport, bodies, &[], None, guides)
    }

    /// Draws one frame offscreen, with parts of bodies lit up and another body not yet in place.
    pub fn render_scene(
        camera: &Camera,
        viewport: DVec2,
        bodies: &[Mesh],
        selected: &[(usize, Part)],
        preview: Option<&Mesh>,
        guides: &Guides,
    ) -> Image {
        let looks = (selected, None, &[][..]);
        render_all(camera, viewport, bodies, looks, preview, guides)
    }

    /// The same, with only the edges of one of the bodies, and copies of the first one.
    pub fn render_all(
        camera: &Camera,
        viewport: DVec2,
        bodies: &[Mesh],
        (selected, only_edges, copies): (&[(usize, Part)], Option<usize>, &[DVec3]),
        preview: Option<&Mesh>,
        guides: &Guides,
    ) -> Image {
        let gpu = &*Gpu::headless();
        let size =
            TargetSize::new(viewport.x as u32, viewport.y as u32, 8192).expect("non-zero size");
        let color = resolve_texture(gpu, size);
        let format = color.format().add_srgb_suffix();
        let view = color.create_view(&wgpu::TextureViewDescriptor {
            format: Some(format),
            ..Default::default()
        });
        let mut renderer = SceneRenderer::new(&gpu.device, format);
        let targets = RenderTargets::new(&gpu.device, size, format);
        let mut draw = |bodies: &[Mesh], preview: Option<&Mesh>, guides: &Guides| {
            let meshes: Vec<_> = bodies
                .iter()
                .map(|body| GpuMesh::upload(&gpu.device, body))
                .collect();
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            renderer.set_view(&gpu.queue, View::new(camera, viewport));
            let preview = preview.map(|body| GpuMesh::upload(&gpu.device, body));
            let new = preview.iter().map(|mesh| Ghost {
                mesh,
                kind: GhostKind::New,
                places: &[DVec3::ZERO],
            });
            let copies = meshes.first().map(|mesh| Ghost {
                mesh,
                kind: GhostKind::Copy,
                places: copies,
            });
            let scene = Scene {
                bodies: &meshes,
                selected: if bodies.is_empty() { &[] } else { selected },
                only_edges: only_edges.filter(|_| !bodies.is_empty()),
                ghosts: &new.chain(copies).collect::<Vec<_>>(),
                guides,
            };
            renderer.draw(&gpu.queue, &mut encoder, &targets, &view, &scene);
            gpu.queue.submit([encoder.finish()]);
            read_pixels(gpu, &color, size)
        };
        let empty = draw(&[], None, &Guides::default())[0];
        Image {
            pixels: draw(bodies, preview, guides),
            width: viewport.x as i32,
            height: viewport.y as i32,
            background: [empty[0], empty[1], empty[2]].map(i32::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::slice;
    use std::time::Duration;

    use super::super::camera::StandardView;
    use super::super::finish::{Coat, Material};
    use super::super::floor_contact::FloorContact;
    use super::super::frame::OwnBox;
    use super::super::targets::TargetSize;
    use super::test_support::{Image, render_all, render_scene};
    use super::*;
    use crate::gpu::Gpu;
    use crate::gpu::test_support::{read_pixels, resolve_texture};
    use crate::shape_maker::PLAIN_COLOR;
    use crate::shape_maker::Placed;
    use crate::ui::painter::EguiPainter;

    const SIZE: u32 = 64;
    const RED: Vec3 = Vec3::new(1.0, 0.0, 0.0);
    const GREEN: Vec3 = Vec3::new(0.0, 1.0, 0.0);

    /// A screen-facing diamond in clip space; its slanted edges exercise anti-aliasing.
    fn diamond(depth: f32, radius: f32, color: Vec3) -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_face(
            &[
                Vec3::new(0.0, -radius, depth),
                Vec3::new(radius, 0.0, depth),
                Vec3::new(0.0, radius, depth),
                Vec3::new(-radius, 0.0, depth),
            ],
            color,
        );
        mesh
    }

    fn render(meshes: &[Mesh], overlay: Option<egui::Color32>) -> Vec<[u8; 4]> {
        let gpu = &*Gpu::headless();
        let size = TargetSize::new(SIZE, SIZE, 8192).expect("non-zero size");
        let color = resolve_texture(gpu, size);
        let scene_view = color.create_view(&wgpu::TextureViewDescriptor {
            format: Some(color.format().add_srgb_suffix()),
            ..Default::default()
        });
        let mut renderer = SceneRenderer::new(&gpu.device, color.format().add_srgb_suffix());
        let targets = RenderTargets::new(&gpu.device, size, color.format().add_srgb_suffix());
        let uploaded: Vec<_> = meshes
            .iter()
            .map(|m| GpuMesh::upload(&gpu.device, m))
            .collect();

        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        let flat = View {
            projection: Mat4::IDENTITY,
            pixel: Vec2::splat(2.0 / SIZE as f32),
            outline_lift: 0.0,
            padding: 0.0,
            viewpoint: Vec4::Z,
        };
        renderer.set_view(&gpu.queue, flat);
        renderer.draw(
            &gpu.queue,
            &mut encoder,
            &targets,
            &scene_view,
            &Scene {
                bodies: &uploaded,
                selected: &[],
                only_edges: None,
                ghosts: &[],
                guides: &Guides::default(),
            },
        );
        if let Some(fill) = overlay {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::Pos2::ZERO,
                    egui::Vec2::splat(SIZE as f32),
                )),
                ..Default::default()
            };
            let output = ctx.run_pass(input, |ctx| {
                let left_half = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(32.0, 64.0));
                ctx.debug_painter().rect_filled(left_half, 0.0, fill);
            });
            let mut painter = EguiPainter::new(&gpu.device, color.format());
            let view = color.create_view(&Default::default());
            painter.paint(gpu, &mut encoder, &view, size, &ctx, output);
        }
        gpu.queue.submit([encoder.finish()]);
        read_pixels(gpu, &color, size)
    }

    fn pixel(pixels: &[[u8; 4]], x: u32, y: u32) -> [u8; 4] {
        pixels[(y * SIZE + x) as usize]
    }

    fn is_red([r, g, _, _]: [u8; 4]) -> bool {
        r > 60 && g < 20
    }

    fn is_green([r, g, _, _]: [u8; 4]) -> bool {
        g > 60 && r < 20
    }

    const VIEWPORT: DVec2 = DVec2::new(512.0, 320.0);

    fn block() -> Mesh {
        let mut mesh = Mesh::default();
        mesh.push_box(Vec3::ZERO, Vec3::splat(20.0), Vec3::splat(0.4));
        mesh.outlined()
    }

    fn front_right(distance: f64) -> Camera {
        let middle = DVec3::splat(10.0);
        let towards = DVec3::new(0.6, -0.7, 0.5).normalize();
        Camera::looking_at(middle, middle + towards * distance)
    }

    fn shot(camera: &Camera, selected: Option<Part>, preview: Option<&Mesh>) -> Image {
        let selected = selected.map(|part| (0, part));
        let mut bodies = vec![block()];
        if preview.is_some() {
            bodies.clear();
        }
        let guides = Guides::default();
        render_scene(
            camera,
            VIEWPORT,
            &bodies,
            selected.as_slice(),
            preview,
            &guides,
        )
    }

    fn pixel_at(camera: &Camera, point: [f64; 3]) -> DVec2 {
        let point = DVec3::from(point);
        camera.pixel_of(point, VIEWPORT).expect("in view")
    }

    fn is_dark([r, g, b]: [i32; 3]) -> bool {
        r.max(g).max(b) < 40
    }

    fn is_orange([r, g, b]: [i32; 3]) -> bool {
        r > g + 40 && g > b + 15
    }

    #[test]
    fn edges_are_thin_and_dark_however_near_they_are() {
        for distance in [45.0, 70.0, 130.0] {
            let camera = front_right(distance);
            let image = shot(&camera, None, None);
            // Between two faces in sight, so that both sides of the line are pale.
            for middle in [[20.0, 0.0, 10.0], [10.0, 0.0, 20.0], [20.0, 10.0, 20.0]] {
                let pixel = pixel_at(&camera, middle);
                assert!(
                    is_dark(image.at(pixel)),
                    "{distance}: {:?}",
                    image.at(pixel)
                );
                for aside in [[3.0, 3.0], [-3.0, -3.0]] {
                    let beside = image.at(pixel + DVec2::from(aside));
                    assert!(!is_dark(beside), "{distance}: {beside:?}");
                }
            }
            // An edge at the back, seen through the middle of the front.
            let hidden = image.at(pixel_at(&camera, [0.0, 20.0, 8.0]));
            assert!(!is_dark(hidden), "{distance}: {hidden:?}");
        }
    }

    #[test]
    fn an_edge_that_runs_past_the_camera_is_drawn_where_it_is() {
        let mut beam = Mesh::default();
        let (min, max) = (Vec3::new(-5.0, -500.0, -10.0), Vec3::new(5.0, 500.0, 0.0));
        beam.push_box(min, max, Vec3::splat(0.4));
        let camera = Camera::looking_at(DVec3::new(0.0, 60.0, 0.0), DVec3::new(0.0, 0.0, 30.0));
        let guides = Guides::default();
        let render_beam = |beam: &Mesh| {
            render_scene(&camera, VIEWPORT, slice::from_ref(beam), &[], None, &guides)
        };
        let bare = render_beam(&beam);
        let image = render_beam(&beam.outlined());
        for y in [35.0, 50.0, 80.0] {
            let pixel = pixel_at(&camera, [5.0, y, 0.0]);
            // The line is darker than either the beam or the background.
            let has_line = |image: &Image| {
                let mut across = [-1.0, 0.0, 1.0]
                    .iter()
                    .map(|x| image.at(pixel + DVec2::X * *x)[0]);
                across.any(|red| red < 25)
            };
            assert!(!has_line(&bare), "{y}");
            assert!(has_line(&image), "{y}");
        }
        let middle = image.at(pixel_at(&camera, [0.0, 50.0, 0.0]));
        assert!(!is_dark(middle), "{middle:?}");
    }

    #[test]
    fn a_lit_edge_covers_its_dark_outline_from_end_to_end() {
        let block = block().outlined();
        let camera = front_right(70.0);
        let mut guides = Guides::default();
        guides.light(&camera, VIEWPORT, block.pieces_of(Part::Whole));
        let bodies = slice::from_ref(&block);
        let image = render_scene(&camera, VIEWPORT, bodies, &[], None, &guides);
        // Two that run away from the camera, one either way, from their near ends to their far ones.
        for far in [[0.0, 0.0, 20.0], [20.0, 20.0, 20.0]].map(DVec3::from) {
            let near = DVec3::new(20.0, 0.0, 20.0);
            for step in 2..=38 {
                let pixel = pixel_at(&camera, near.lerp(far, f64::from(step) / 40.0).to_array());
                assert!(
                    is_orange(image.at(pixel)),
                    "{far} at {step}: {:?}",
                    image.at(pixel)
                );
            }
        }
    }

    #[test]
    fn only_the_face_that_is_selected_turns_orange() {
        let camera = front_right(70.0);
        // The one that looks towards the front.
        let image = shot(&camera, Some(Part::Face(3)), None);
        let front = image.at(pixel_at(&camera, [10.0, 0.0, 10.0]));
        assert!(is_orange(front), "{front:?}");
        for other in [[20.0, 10.0, 10.0], [10.0, 10.0, 20.0]] {
            let other = image.at(pixel_at(&camera, other));
            assert!(!is_orange(other), "{other:?}");
        }
    }

    #[test]
    fn only_the_faces_that_are_asked_for_are_tinted() {
        let camera = front_right(70.0);
        let faces = [[10.0, 0.0, 10.0], [20.0, 10.0, 10.0], [10.0, 10.0, 20.0]];
        let block = block();
        let number = |at: [f64; 3]| {
            let ray = camera.ray(pixel_at(&camera, at), VIEWPORT);
            block.face_under(ray).expect("in view").1
        };
        for some in faces.map(number).map(|from| from..from + 2) {
            let (from, to) = (some.start, some.end);
            let image = shot(&camera, Some(Part::Faces { from, to }), None);
            for face in faces {
                let is_tinted = is_orange(image.at(pixel_at(&camera, face)));
                assert_eq!(is_tinted, some.contains(&number(face)), "{face:?}");
            }
        }
    }

    #[test]
    fn a_body_selected_as_a_whole_turns_orange_all_over() {
        let camera = front_right(70.0);
        let image = shot(&camera, Some(Part::Whole), None);
        for face in [[10.0, 0.0, 10.0], [20.0, 10.0, 10.0], [10.0, 10.0, 20.0]] {
            let face = image.at(pixel_at(&camera, face));
            assert!(is_orange(face), "{face:?}");
        }
    }

    #[test]
    fn several_bodies_selected_are_all_orange() {
        let camera = front_right(110.0);
        let bodies = [0.0, 25.0, 50.0].map(|x| block().moved(DVec3::X * x));
        let selected = [0, 2].map(|body| (body, Part::Whole));
        let guides = Guides::default();
        let image = render_scene(&camera, VIEWPORT, &bodies, &selected, None, &guides);
        let tops = [10.0, 35.0, 60.0].map(|x| image.at(pixel_at(&camera, [x, 10.0, 20.0])));
        assert_eq!(tops.map(is_orange), [true, false, true], "{tops:?}");
    }

    #[test]
    fn a_body_not_yet_in_place_is_see_through() {
        let camera = front_right(70.0);
        let front = pixel_at(&camera, [10.0, 0.0, 10.0]);
        let preview = shot(&camera, None, Some(&block()));
        let solid = shot(&camera, Some(Part::Face(3)), None);
        assert!(is_orange(preview.at(front)));
        let strength = |image: &Image| image.contrast(image.at(front));
        assert!(strength(&preview) > 40);
        assert!(strength(&preview) < strength(&solid) - 20);
    }

    #[test]
    fn a_body_with_only_its_edges_hides_nothing() {
        let camera = front_right(70.0);
        let front = pixel_at(&camera, [10.0, 0.0, 10.0]);
        let inside = Placed::Box {
            min: DVec3::splat(1.0),
            size: DVec3::splat(18.0),
        };
        let shot = |bodies: &[Mesh], only_edges| {
            let guides = Guides::default();
            let looks = (&[][..], only_edges, &[][..]);
            let image = render_all(&camera, VIEWPORT, bodies, looks, None, &guides);
            image.at(front)
        };
        let both = [block(), inside.preview()];
        assert_eq!(shot(&both, None), shot(&[block()], None), "it is hidden");
        assert_eq!(shot(&both, Some(0)), shot(&[inside.preview()], None));
    }

    #[test]
    fn copies_are_see_through_and_as_far_from_the_body_as_they_are_going_to_be() {
        let camera = front_right(200.0);
        let away = [DVec3::X * 40.0, DVec3::X * 80.0];
        let looks = (&[][..], None, &away[..]);
        let guides = Guides::default();
        let image = render_all(&camera, VIEWPORT, &[block()], looks, None, &guides);
        let contrast = |x: f64| {
            let top = pixel_at(&camera, [x, 10.0, 20.0]);
            image.contrast(image.at(top))
        };
        let [own, first, second] = [10.0, 50.0, 90.0].map(contrast);
        assert!(
            first > 20 && second > 20 && own > first + 20,
            "{own} {first} {second}"
        );
        assert!(contrast(30.0) < 5, "there is nothing in between");
    }

    /// A board with its grain along X, as seen straight from above.
    fn board_from_above(material: Material, distance: f64) -> Image {
        let eye = DVec3::new(0.0, -distance * 0.001, distance);
        board_from(material, &Camera::looking_at(DVec3::ZERO, eye))
    }

    fn board_from(material: Material, camera: &Camera) -> Image {
        let size = Vec3::new(1000.0, 1000.0, 20.0);
        let mut mesh = Mesh::default();
        mesh.push_box(-size / 2.0, size / 2.0, Vec3::splat(0.4));
        let contact = FloorContact::of(&mesh).expect("not empty");
        let own = OwnBox::of(&mesh, &contact);
        let mesh = mesh.coated(Coat::new(material, Axis::X, &own), &own);
        render_scene(camera, VIEWPORT, &[mesh], &[], None, &Guides::default())
    }

    /// How different pixels beside each other are on the whole, going across and going down.
    fn roughness(image: &Image) -> [f64; 2] {
        [[1, 0], [0, 1]].map(|[x, y]| {
            let pixels = (200..300).flat_map(|at| (110..210).map(move |down| (at, down)));
            let steps = pixels.map(|(at, down)| {
                let [here, next] = [image.rgb(at, down), image.rgb(at + x, down + y)];
                f64::from((here[0] - next[0]).abs())
            });
            steps.sum::<f64>() / 10_000.0
        })
    }

    #[test]
    fn grain_runs_along_a_board_and_is_not_drawn_too_fine_to_see() {
        for wood in Material::WOODS {
            let [along, across] = roughness(&board_from_above(wood, 100.0));
            assert!(
                across > 3.0 * along && across > 0.8,
                "{wood:?} {along} {across}"
            );
            let far = roughness(&board_from_above(wood, 3000.0));
            assert!(far.iter().all(|rough| *rough < 1.5), "{wood:?} {far:?}");
        }
        let plain = roughness(&board_from_above(Material::Plain, 100.0));
        assert_eq!(plain, [0.0; 2]);
    }

    /// How many streaks there are from the top of the middle of a picture to the bottom.
    fn streaks(image: &Image) -> f64 {
        let lightness = |x, y| image.rgb(x, y).iter().sum::<i32>();
        let streaks = (100..300).map(|x| {
            let steps = (50..250).map(|y| lightness(x, y + 2) - lightness(x, y));
            let steps: Vec<_> = steps.filter(|step| step.abs() > 2).collect();
            let turns = steps.windows(2).filter(|pair| pair[0] * pair[1] < 0);
            turns.count() / 2
        });
        streaks.sum::<usize>() as f64 / 200.0
    }

    #[test]
    fn grain_is_mostly_fine_streaks_rather_than_a_few_broad_bands() {
        for wood in Material::WOODS {
            // This shows 25 mm of it.
            let each_millimetre = streaks(&board_from_above(wood, 50.0)) / 25.0;
            assert!(each_millimetre > 0.7, "{wood:?} {each_millimetre}");
        }
    }

    #[test]
    fn grain_looks_finer_on_something_larger_that_fills_the_view_as_much() {
        for wood in Material::WOODS {
            let [small, large] = [50.0, 500.0].map(|far| board_from_above(wood, far));
            let [small, large] = [&small, &large].map(streaks);
            assert!(large > 1.1 * small, "{wood:?} {small} {large}");
            // From twice as far it is faint, but still there.
            let [_, faint] = roughness(&board_from_above(wood, 1000.0));
            assert!(faint > 1.0, "{wood:?} {faint}");
        }
    }

    #[test]
    fn woods_look_like_themselves() {
        let average = |wood| {
            let image = board_from_above(wood, 400.0);
            let pixels = (180..330).flat_map(|x| (90..230).map(move |y| (x, y)));
            let sum = pixels.fold([0; 3], |sum, (x, y)| {
                let pixel = image.rgb(x, y);
                [0, 1, 2].map(|part| sum[part] + pixel[part])
            });
            sum.map(|part| part / (150 * 140))
        };
        let [pine, oak, beech, walnut] = Material::WOODS.map(average);
        for [r, g, b] in [pine, oak, beech, walnut] {
            assert!(r > g + 8 && g > b + 5, "{r} {g} {b} is no brown");
        }
        assert!(
            pine[0] > oak[0] + 25 && beech[0] > oak[0] + 25,
            "{pine:?} {beech:?}"
        );
        assert!(oak[0] > walnut[0] + 40, "{oak:?} {walnut:?}");
    }

    /// The middle of a picture, without the streaks in it.
    fn middle_of(image: &Image) -> [i32; 3] {
        let pixels = (180..220).flat_map(|x| (130..170).map(move |y| (x, y)));
        let sum = pixels.fold([0; 3], |sum, (x, y)| {
            let pixel = image.rgb(x, y);
            [0, 1, 2].map(|part| sum[part] + pixel[part])
        });
        sum.map(|part| part / 1600)
    }

    /// What the middle of a board looks like from all around it.
    fn board_from_around(material: Material) -> [[i32; 3]; 8] {
        [0, 1, 2, 3, 4, 5, 6, 7].map(|step| {
            let way = DVec2::from_angle(f64::from(step) * std::f64::consts::TAU / 8.0);
            let eye = way.extend(0.8).normalize() * 100.0;
            middle_of(&board_from(material, &Camera::looking_at(DVec3::ZERO, eye)))
        })
    }

    #[test]
    fn metal_and_plastic_shine_as_the_view_turns_and_nothing_else_does() {
        let change = |around: [[i32; 3]; 8]| {
            let green = around.map(|[_, green, _]| green);
            green.iter().max().unwrap_or(&0) - green.iter().min().unwrap_or(&0)
        };
        for material in Material::all() {
            let change = change(board_from_around(material));
            let expected = if Material::METALS.contains(&material) {
                30..=140
            } else if Material::PLASTICS.contains(&material) {
                4..=90
            } else if material.has_grain() {
                // Only from the grain being seen at a slant.
                0..=20
            } else {
                0..=0
            };
            assert!(expected.contains(&change), "{material:?} {change}");
        }
    }

    #[test]
    fn everything_looks_the_same_in_a_flat_view_as_from_straight_above() {
        let mut flat = Camera::looking_at(DVec3::ZERO, DVec3::new(0.0, -0.1, 100.0));
        flat.show(StandardView::Top);
        flat.advance(Duration::from_secs(2));
        assert_eq!(flat.perspectivity(), 0.0);
        for material in Material::all() {
            let flat = middle_of(&board_from(material, &flat));
            let above = middle_of(&board_from_above(material, 100.0));
            let is_near = |(one, other): (i32, i32)| (one - other).abs() < 16;
            assert!(
                flat.into_iter().zip(above).all(is_near),
                "{material:?} {flat:?} {above:?}"
            );
        }
    }

    #[test]
    fn metals_and_plastics_look_like_themselves_from_all_around() {
        let average = |material| {
            let around = board_from_around(material);
            assert!(
                around.iter().flatten().all(|part| *part < 252),
                "{material:?} is glaring: {around:?}"
            );
            [0, 1, 2].map(|part| around.iter().map(|pixel| pixel[part]).sum::<i32>() / 8)
        };
        let [steel, aluminium, brass, copper] = Material::METALS.map(average);
        for [r, g, b] in [steel, aluminium] {
            assert!((r - g).abs() < 10 && (b - g).abs() < 14, "{r} {g} {b}");
        }
        assert!(aluminium[1] > steel[1] + 20, "{steel:?} {aluminium:?}");
        let [r, g, b] = brass;
        assert!(r > g + 8 && g > b + 40, "{brass:?}");
        let [r, g, b] = copper;
        assert!(r > g + 35 && g > b + 8, "{copper:?}");

        let [white, black, red, blue, yellow, green] = Material::PLASTICS.map(average);
        assert!(white.iter().all(|part| *part > 170), "{white:?}");
        assert!(
            black.iter().all(|part| (30..85).contains(part)),
            "{black:?}"
        );
        assert!(red[0] > red[1] + 80 && red[0] > red[2] + 80, "{red:?}");
        assert!(blue[2] > blue[0] + 60 && blue[2] > blue[1] + 30, "{blue:?}");
        assert!(yellow[1] > yellow[2] + 80, "{yellow:?}");
        assert!(
            green[1] > green[0] + 40 && green[1] > green[2] + 30,
            "{green:?}"
        );
    }

    #[test]
    fn metal_is_brushed_and_plastic_is_smooth() {
        for metal in Material::METALS {
            let [along, across] = roughness(&board_from_above(metal, 60.0));
            assert!(
                across > 3.0 * along && across > 0.6,
                "{metal:?} {along} {across}"
            );
            // The lines are so fine that they are gone long before the grain of wood is, which it
            // would be taken for otherwise.
            let [_, further] = roughness(&board_from_above(metal, 400.0));
            assert!(further < 1.0, "{metal:?} {further}");
            let far = roughness(&board_from_above(metal, 3000.0));
            assert!(far.iter().all(|rough| *rough < 1.5), "{metal:?} {far:?}");
        }
        for plastic in Material::PLASTICS {
            let rough = roughness(&board_from_above(plastic, 60.0));
            assert!(rough.iter().all(|rough| *rough < 0.4), "{plastic:?}");
        }
    }

    /// A block of some material that a view of a whole sheet is as far away from as usual.
    fn block_on_a_sheet(material: Material, selected: &[(usize, Part)]) -> [[i32; 3]; 3] {
        let mut block = Mesh::default();
        block.push_box(Vec3::ZERO, Vec3::splat(80.0), PLAIN_COLOR);
        let own = OwnBox::of(&block, &FloorContact::of(&block).expect("not empty"));
        let block = block.coated(Coat::new(material, Axis::X, &own), &own);
        let camera = Camera::framing(DVec3::new(-85.0, -85.0, 0.0), DVec3::new(165.0, 165.0, 0.0));
        let guides = Guides::default();
        let image = render_scene(&camera, VIEWPORT, &[block], selected, None, &guides);
        [[40.0, 0.0, 40.0], [80.0, 40.0, 40.0], [40.0, 40.0, 80.0]].map(|face| {
            let [x, y] = pixel_at(&camera, face).as_ivec2().to_array();
            let around = (-6..6).flat_map(|down| (-6..6).map(move |at| (x + at, y + down)));
            let sum = around.fold([0; 3], |sum, (x, y)| {
                let pixel = image.rgb(x, y);
                [0, 1, 2].map(|part| sum[part] + pixel[part])
            });
            sum.map(|part| part / 144)
        })
    }

    fn difference(one: [i32; 3], other: [i32; 3]) -> i32 {
        let parts = [0, 1, 2].map(|part| (one[part] - other[part]).abs());
        parts.into_iter().max().unwrap_or(0)
    }

    #[test]
    fn a_selected_face_stands_out_on_every_material() {
        for material in Material::all() {
            let before = block_on_a_sheet(material, &[]);
            let after = block_on_a_sheet(material, &[(0, Part::Face(3))]);
            let change = [0, 1, 2].map(|face| difference(before[face], after[face]));
            assert!(change[0] > 18, "{material:?} {change:?}");
            assert_eq!(change[1..], [0, 0], "{material:?}");
        }
    }

    #[test]
    fn no_material_could_be_taken_for_another_from_as_far_as_usual() {
        let all: Vec<_> = Material::all()
            .map(|material| (material, block_on_a_sheet(material, &[])))
            .collect();
        for (index, (one, faces)) in all.iter().enumerate() {
            for (other, others) in &all[index + 1..] {
                let apart = (0..3).map(|face| difference(faces[face], others[face]));
                let apart = apart.max().unwrap_or(0);
                // Woods are told apart by their grain as well.
                let enough = if one.has_grain() && other.has_grain() {
                    10
                } else {
                    30
                };
                assert!(apart > enough, "{one:?} {other:?} {apart}");
            }
        }
    }

    #[test]
    fn what_a_body_is_made_of_can_still_be_told_once_it_is_selected() {
        let camera = front_right(70.0);
        let own = OwnBox::of(&block(), &FloorContact::of(&block()).expect("not empty"));
        let front = |material: Material, chosen: &[(usize, Part)]| {
            let body = block().coated(Coat::new(material, Axis::X, &own), &own);
            let guides = Guides::default();
            let image = render_scene(&camera, VIEWPORT, &[body], chosen, None, &guides);
            let middle = pixel_at(&camera, [10.0, 0.0, 10.0]).as_ivec2();
            let [x, y] = middle.to_array();
            let around = (-15..15).flat_map(|down| (-15..15).map(move |at| (x + at, y + down)));
            let sum = around.fold([0; 3], |sum, (x, y)| {
                let pixel = image.rgb(x, y);
                [0, 1, 2].map(|part| sum[part] + pixel[part])
            });
            sum.map(|part| part / 900)
        };
        let whole = [(0, Part::Whole)];
        for material in Material::all().filter(|material| *material != Material::Plain) {
            let [before, after] = [front(material, &[]), front(material, &whole)];
            let change = [0, 1, 2].map(|part| (after[part] - before[part]).abs());
            assert!(
                change.iter().max() < Some(&45),
                "{material:?} {before:?} {after:?}"
            );
            assert_ne!(after, before, "{material:?}");
        }
        assert!(is_orange(front(Material::Plain, &whole)));
    }

    #[test]
    fn nearer_surface_wins_regardless_of_draw_order() {
        // Reversed-Z: greater depth is nearer.
        let near = || diamond(0.9, 0.4, RED);
        let far = || diamond(0.1, 0.9, GREEN);
        for meshes in [[near(), far()], [far(), near()]] {
            let pixels = render(&meshes, None);
            assert!(
                is_red(pixel(&pixels, 32, 32)),
                "{:?}",
                pixel(&pixels, 32, 32)
            );
            assert!(
                is_green(pixel(&pixels, 32, 8)),
                "{:?}",
                pixel(&pixels, 32, 8)
            );
        }
    }

    #[test]
    fn slanted_edges_are_anti_aliased() {
        let pixels = render(&[diamond(0.5, 0.83, GREEN)], None);
        let inside = pixel(&pixels, 32, 32)[1];
        let outside = pixel(&pixels, 1, 1)[1];
        let blended = pixels
            .iter()
            .filter(|p| p[1] > outside + 10 && p[1] + 10 < inside)
            .count();
        assert!(blended > 40, "only {blended} blended edge pixels");
    }

    #[test]
    fn overlay_draws_on_top_and_leaves_the_rest_of_the_scene() {
        let fill = egui::Color32::from_rgb(20, 40, 200);
        let pixels = render(&[diamond(0.9, 0.9, RED)], Some(fill));
        assert_eq!(pixel(&pixels, 28, 32), [20, 40, 200, 255]);
        assert!(
            is_red(pixel(&pixels, 40, 32)),
            "{:?}",
            pixel(&pixels, 40, 32)
        );
    }
}
