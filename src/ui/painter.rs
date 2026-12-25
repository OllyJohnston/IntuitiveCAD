//! Paints egui output over an already rendered scene.

use crate::gpu::Gpu;
use crate::viewport::targets::TargetSize;

pub struct EguiPainter {
    renderer: egui_wgpu::Renderer,
}

impl EguiPainter {
    pub fn new(device: &wgpu::Device, format: wgpu::TextureFormat) -> Self {
        Self {
            renderer: egui_wgpu::Renderer::new(device, format, Default::default()),
        }
    }

    /// Takes in a picture for panels to show.
    pub fn register(&mut self, device: &wgpu::Device, view: &wgpu::TextureView) -> egui::TextureId {
        let filter = wgpu::FilterMode::Linear;
        self.renderer.register_native_texture(device, view, filter)
    }

    pub fn paint(
        &mut self,
        gpu: &Gpu,
        encoder: &mut wgpu::CommandEncoder,
        view: &wgpu::TextureView,
        size: TargetSize,
        ctx: &egui::Context,
        mut output: egui::FullOutput,
    ) {
        for (id, deltas) in output.textures_delta.set.drain() {
            for delta in &deltas {
                self.renderer
                    .update_texture(&gpu.device, &gpu.queue, id, delta);
            }
        }

        let screen = egui_wgpu::ScreenDescriptor {
            size_in_pixels: [size.width(), size.height()],
            pixels_per_point: output.pixels_per_point,
        };
        let primitives = ctx.tessellate(output.shapes, output.pixels_per_point);
        let callback_commands =
            self.renderer
                .update_buffers(&gpu.device, &gpu.queue, encoder, &primitives, &screen);
        debug_assert!(callback_commands.is_empty(), "no paint callbacks are used");

        let mut pass = encoder
            .begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("egui"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Load,
                        store: wgpu::StoreOp::Store,
                    },
                })],
                ..Default::default()
            })
            .forget_lifetime();
        self.renderer.render(&mut pass, &primitives, &screen);
        drop(pass);

        for id in output.textures_delta.free.drain() {
            self.renderer.free_texture(&id);
        }
    }
}
