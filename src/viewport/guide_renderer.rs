//! Draws the grid planes and guide lines over the solids already in a render pass.

use super::guides::{GridPlane, Guides, Line};
use super::targets::{DEPTH_FORMAT, SAMPLE_COUNT};

const CORNERS: u32 = 4;

pub struct GuideRenderer {
    planes: InstancedQuads,
    lines: InstancedQuads,
}

impl GuideRenderer {
    pub fn new(device: &wgpu::Device, color_format: wgpu::TextureFormat) -> Self {
        Self {
            planes: InstancedQuads::new(
                device,
                color_format,
                wgpu::include_wgsl!("grid.wgsl"),
                GridPlane::LAYOUT,
            ),
            lines: InstancedQuads::new(
                device,
                color_format,
                wgpu::include_wgsl!("lines.wgsl"),
                Line::LAYOUT,
            ),
        }
    }

    pub fn draw_planes(
        &mut self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        guides: &Guides,
    ) {
        self.planes.draw(queue, pass, &guides.planes);
    }

    pub fn draw_lines(
        &mut self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        guides: &Guides,
    ) {
        self.lines.draw(queue, pass, &guides.lines);
    }
}

/// A pipeline that expands each instance to a four-cornered strip, blended over the scene.
struct InstancedQuads {
    device: wgpu::Device,
    pipeline: wgpu::RenderPipeline,
    instances: wgpu::Buffer,
}

impl InstancedQuads {
    fn new(
        device: &wgpu::Device,
        color_format: wgpu::TextureFormat,
        shader: wgpu::ShaderModuleDescriptor<'_>,
        layout: wgpu::VertexBufferLayout<'_>,
    ) -> Self {
        let label = shader.label;
        let instances = instance_buffer(device, 0);
        let module = device.create_shader_module(shader);
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label,
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_main"),
                compilation_options: Default::default(),
                buffers: &[Some(layout)],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil: Some(wgpu::DepthStencilState {
                format: DEPTH_FORMAT,
                // Guides are see-through, so they never hide one another.
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState {
                count: SAMPLE_COUNT,
                ..Default::default()
            },
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_main"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: color_format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
            }),
            multiview_mask: None,
            cache: None,
        });
        Self {
            device: device.clone(),
            pipeline,
            instances,
        }
    }

    fn draw<T: bytemuck::Pod>(
        &mut self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        instances: &[T],
    ) {
        if instances.is_empty() {
            return;
        }
        let bytes: &[u8] = bytemuck::cast_slice(instances);
        let needed = bytes.len() as wgpu::BufferAddress;
        if self.instances.size() < needed {
            self.instances = instance_buffer(&self.device, needed.next_power_of_two());
        }
        queue.write_buffer(&self.instances, 0, bytes);
        pass.set_pipeline(&self.pipeline);
        pass.set_vertex_buffer(0, self.instances.slice(..));
        pass.draw(0..CORNERS, 0..instances.len() as u32);
    }
}

fn instance_buffer(device: &wgpu::Device, size: wgpu::BufferAddress) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("guide instances"),
        size,
        usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}
