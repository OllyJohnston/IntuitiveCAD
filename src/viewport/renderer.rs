//! Draws shaded solids into a multisampled target and resolves them to the window.

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, Mat4, Vec2, Vec3, Vec4};
use wgpu::util::DeviceExt;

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

/// What a corner of a triangle is made of, beside the [`Vertex`] itself.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Pod, Zeroable)]
struct Grain {
    in_tree: Vec3,
    wood: u32,
}

impl Grain {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![6 => Float32x3, 7 => Uint32];

    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Vertex,
        attributes: &Self::ATTRIBUTES,
    };

    fn of(mesh: &Mesh, vertex: &Vertex) -> Self {
        let finish = mesh.finishes.get(&vertex.face);
        finish.map_or_else(Self::default, |finish| Self {
            in_tree: finish.in_tree(vertex.position.as_dvec3()).as_vec3(),
            wood: finish.material.number(),
        })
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
        let vertices = mesh.vertices.iter();
        let grains: Vec<_> = vertices.map(|vertex| Grain::of(mesh, vertex)).collect();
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
    /// Draws the triangles, given the place of the body's look among all the others.
    fn draw_faces(&self, pass: &mut wgpu::RenderPass<'_>, look: u32) {
        pass.set_vertex_buffer(0, self.vertices.slice(..));
        pass.set_vertex_buffer(2, self.grains.slice(..));
        pass.set_index_buffer(self.indices.slice(..), wgpu::IndexFormat::Uint32);
        pass.draw_indexed(0..self.index_count, 0, look..look + 1);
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
}

impl View {
    pub fn new(camera: &Camera, viewport: DVec2) -> Self {
        Self {
            projection: camera.view_projection(viewport),
            pixel: (2.0 / viewport).as_vec2(),
            outline_lift: (guides::lift(camera) * OUTLINE_LIFT) as f32,
            padding: 0.0,
        }
    }

    /// One straight down on something thin around the origin, which is this many millimetres across.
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
        }
    }
}

/// Everything there is to draw.
pub struct Scene<'a> {
    pub bodies: &'a [GpuMesh],
    /// The places of some bodies among them, and which part of each to light up.
    pub selected: &'a [(usize, Part)],
    /// A body not put in place yet, which is see-through.
    pub preview: Option<&'a GpuMesh>,
    pub guides: &'a Guides,
}

/// What sets a whole body apart from the others.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct Look {
    lit_face: u32,
    tint: f32,
    opacity: f32,
}

impl Look {
    const ATTRIBUTES: [wgpu::VertexAttribute; 2] =
        wgpu::vertex_attr_array![4 => Uint32, 5 => Float32x2];

    const LAYOUT: wgpu::VertexBufferLayout<'static> = wgpu::VertexBufferLayout {
        array_stride: size_of::<Self>() as wgpu::BufferAddress,
        step_mode: wgpu::VertexStepMode::Instance,
        attributes: &Self::ATTRIBUTES,
    };

    const PLAIN: Self = Self {
        lit_face: u32::MAX,
        tint: 0.0,
        opacity: 1.0,
    };
    const PREVIEW: Self = Self {
        opacity: PREVIEW_OPACITY,
        tint: 1.0,
        ..Self::PLAIN
    };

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
    /// One for each body, and then one for the preview.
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
        for (look, body) in (0..).zip(scene.bodies) {
            body.draw_faces(&mut pass, look);
        }
        pass.set_pipeline(&self.outlines);
        for body in scene.bodies.iter().filter(|body| body.piece_count > 0) {
            pass.set_vertex_buffer(0, body.outline.slice(..));
            pass.draw(0..PIECE_CORNERS, 0..body.piece_count);
        }
        self.guides.draw_planes(queue, &mut pass, scene.guides);
        if let Some(preview) = scene.preview {
            pass.set_bind_group(0, &self.bind_group, &[]);
            pass.set_vertex_buffer(1, self.looks.slice(..));
            pass.set_pipeline(&self.previews);
            preview.draw_faces(&mut pass, scene.bodies.len() as u32);
        }
        self.guides.draw_lines(queue, &mut pass, scene.guides);
    }

    fn set_looks(&mut self, queue: &wgpu::Queue, scene: &Scene<'_>) {
        let mut looks = vec![Look::PLAIN; scene.bodies.len()];
        for &(body, part) in scene.selected {
            looks[body] = Look::lit(part);
        }
        looks.push(Look::PREVIEW);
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
        let gpu = Gpu::headless();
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
        let mut draw = |bodies: &[Mesh], selected, preview: Option<&Mesh>, guides: &Guides| {
            let meshes: Vec<_> = bodies
                .iter()
                .map(|body| GpuMesh::upload(&gpu.device, body))
                .collect();
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            renderer.set_view(&gpu.queue, View::new(camera, viewport));
            let preview = preview.map(|body| GpuMesh::upload(&gpu.device, body));
            let scene = Scene {
                bodies: &meshes,
                selected,
                preview: preview.as_ref(),
                guides,
            };
            renderer.draw(&gpu.queue, &mut encoder, &targets, &view, &scene);
            gpu.queue.submit([encoder.finish()]);
            read_pixels(gpu, &color, size)
        };
        let empty = draw(&[], &[], None, &Guides::default())[0];
        Image {
            pixels: draw(bodies, selected, preview, guides),
            width: viewport.x as i32,
            height: viewport.y as i32,
            background: [empty[0], empty[1], empty[2]].map(i32::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::slice;

    use glam::{DVec3, Vec3};

    use super::super::axes::Axis;
    use super::super::finish::{Coat, Material};
    use super::super::floor_contact::FloorContact;
    use super::super::frame::OwnBox;
    use super::super::targets::TargetSize;
    use super::test_support::{Image, render_scene};
    use super::*;
    use crate::gpu::Gpu;
    use crate::gpu::test_support::{read_pixels, resolve_texture};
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
        let gpu = Gpu::headless();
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
                preview: None,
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

    /// A board with its grain along X, as seen straight from above.
    fn board_from_above(material: Material, distance: f64) -> Image {
        let size = Vec3::new(1000.0, 1000.0, 20.0);
        let mut mesh = Mesh::default();
        mesh.push_box(-size / 2.0, size / 2.0, Vec3::splat(0.4));
        let contact = FloorContact::of(&mesh).expect("not empty");
        let own = OwnBox::of(&mesh, &contact);
        let mesh = mesh.coated(Coat::new(material, Axis::X, &own), &own);
        let eye = DVec3::new(0.0, -distance * 0.001, distance);
        let camera = Camera::looking_at(DVec3::ZERO, eye);
        render_scene(&camera, VIEWPORT, &[mesh], &[], None, &Guides::default())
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

    #[test]
    fn wood_can_still_be_told_apart_once_it_is_selected() {
        let camera = front_right(70.0);
        let own = OwnBox::of(&block(), &FloorContact::of(&block()).expect("not empty"));
        let front = |material, chosen: &[(usize, Part)]| {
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
        for wood in Material::WOODS {
            let [before, after] = [front(wood, &[]), front(wood, &whole)];
            let change = [0, 1, 2].map(|part| (after[part] - before[part]).abs());
            assert!(
                change.iter().max() < Some(&35),
                "{wood:?} {before:?} {after:?}"
            );
            assert!(after[0] > before[0], "{wood:?} {before:?} {after:?}");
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
