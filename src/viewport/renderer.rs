//! Draws shaded solids into a multisampled target and resolves them to the window.

use glam::Mat4;
use wgpu::util::DeviceExt;

use super::guide_renderer::GuideRenderer;
use super::guides::Guides;
use super::mesh::{Mesh, Vertex};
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

/// A mesh resident in GPU memory.
pub struct GpuMesh {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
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
        Self {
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
        }
    }
}

pub struct SceneRenderer {
    pipeline: wgpu::RenderPipeline,
    view_projection: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    guides: GuideRenderer,
}

impl SceneRenderer {
    /// `color_format` must be an sRGB format so lighting and MSAA resolve happen in linear light.
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        let view_projection = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("view projection"),
            size: size_of::<Mat4>() as wgpu::BufferAddress,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let pipeline = create_pipeline(device, color_format);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("scene"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: view_projection.as_entire_binding(),
            }],
        });
        Self {
            pipeline,
            view_projection,
            bind_group,
            guides: GuideRenderer::new(device, color_format),
        }
    }

    pub fn set_view_projection(&self, queue: &wgpu::Queue, view_projection: Mat4) {
        queue.write_buffer(
            &self.view_projection,
            0,
            bytemuck::bytes_of(&view_projection),
        );
    }

    /// Clears the targets, draws every mesh and then the guides over them, and resolves the result into `resolve_to`.
    pub fn draw(
        &mut self,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        targets: &RenderTargets,
        resolve_to: &wgpu::TextureView,
        meshes: &[GpuMesh],
        guides: &Guides,
    ) {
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
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        for mesh in meshes {
            pass.set_vertex_buffer(0, mesh.vertices.slice(..));
            pass.set_index_buffer(mesh.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..mesh.index_count, 0, 0..1);
        }
        self.guides.draw(queue, &mut pass, guides);
    }
}

fn create_pipeline(
    device: &wgpu::Device,
    color_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::include_wgsl!("scene.wgsl"));
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("solids"),
        layout: None,
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            compilation_options: Default::default(),
            buffers: &[Some(Vertex::LAYOUT)],
        },
        primitive: wgpu::PrimitiveState {
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: Default::default(),
            bias: Default::default(),
        }),
        multisample: wgpu::MultisampleState {
            count: SAMPLE_COUNT,
            ..Default::default()
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            compilation_options: Default::default(),
            targets: &[Some(color_format.into())],
        }),
        multiview_mask: None,
        cache: None,
    })
}

#[cfg(test)]
pub mod test_support {
    use glam::DVec2;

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
    pub fn render(
        view_projection: Mat4,
        viewport: DVec2,
        bodies: &[Mesh],
        guides: &Guides,
    ) -> Image {
        let gpu = Gpu::headless();
        let draw = |bodies: &[Mesh], guides: &Guides| {
            let size =
                TargetSize::new(viewport.x as u32, viewport.y as u32, 8192).expect("non-zero size");
            let color = resolve_texture(&gpu, size);
            let format = color.format().add_srgb_suffix();
            let view = color.create_view(&wgpu::TextureViewDescriptor {
                format: Some(format),
                ..Default::default()
            });
            let mut renderer = SceneRenderer::new(&gpu.device, format);
            let targets = RenderTargets::new(&gpu.device, size, format);
            let meshes: Vec<_> = bodies
                .iter()
                .map(|body| GpuMesh::upload(&gpu.device, body))
                .collect();
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            renderer.set_view_projection(&gpu.queue, view_projection);
            renderer.draw(&gpu.queue, &mut encoder, &targets, &view, &meshes, guides);
            gpu.queue.submit([encoder.finish()]);
            read_pixels(&gpu, &color, size)
        };
        let empty = draw(&[], &Guides::default())[0];
        Image {
            pixels: draw(bodies, guides),
            width: viewport.x as i32,
            height: viewport.y as i32,
            background: [empty[0], empty[1], empty[2]].map(i32::from),
        }
    }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::super::targets::TargetSize;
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
        let color = resolve_texture(&gpu, size);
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
        renderer.set_view_projection(&gpu.queue, Mat4::IDENTITY);
        renderer.draw(
            &gpu.queue,
            &mut encoder,
            &targets,
            &scene_view,
            &uploaded,
            &Guides::default(),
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
            painter.paint(&gpu, &mut encoder, &view, size, &ctx, output);
        }
        gpu.queue.submit([encoder.finish()]);
        read_pixels(&gpu, &color, size)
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
