//! Small pictures of every material, drawn just like the bodies are.

use egui::TextureId;
use glam::DVec3;

use super::painter::EguiPainter;
use crate::gpu::Gpu;
use crate::shape_maker::PLAIN_COLOR;
use crate::viewport::axes::Axis;
use crate::viewport::finish::{Coat, Material};
use crate::viewport::floor_contact::FloorContact;
use crate::viewport::frame::OwnBox;
use crate::viewport::guides::Guides;
use crate::viewport::mesh::Mesh;
use crate::viewport::renderer::{GpuMesh, Scene, SceneRenderer, View};
use crate::viewport::targets::{RenderTargets, TargetSize};

/// How many pixels each picture is across, which is plenty for any screen.
const PIXELS: u32 = 128;
/// How much of a board it shows, in millimetres.
const ACROSS: f64 = 52.0;

/// Where to find the picture of each material.
#[derive(Debug, Default)]
pub struct Swatches(Vec<(Material, TextureId)>);

impl Swatches {
    /// Draws them with the renderer of the window, whose colours have this format.
    pub fn new(
        gpu: &Gpu,
        scene: &mut SceneRenderer,
        painter: &mut EguiPainter,
        format: wgpu::TextureFormat,
    ) -> Self {
        let size = TargetSize::new(PIXELS, PIXELS, PIXELS).expect("not empty");
        let targets = RenderTargets::new(&gpu.device, size, format.add_srgb_suffix());
        scene.set_view(&gpu.queue, View::from_above(ACROSS));
        let all = [Material::Plain].into_iter().chain(Material::WOODS);
        let pictures = all.map(|material| {
            let picture = picture(gpu, scene, &targets, format, material);
            let view = picture.create_view(&Default::default());
            (material, painter.register(&gpu.device, &view))
        });
        Self(pictures.collect())
    }

    pub fn of(&self, material: Material) -> Option<TextureId> {
        let found = self.0.iter().find(|(shown, _)| *shown == material);
        found.map(|(_, picture)| *picture)
    }
}

fn picture(
    gpu: &Gpu,
    scene: &mut SceneRenderer,
    targets: &RenderTargets,
    format: wgpu::TextureFormat,
    material: Material,
) -> wgpu::Texture {
    let lit = format.add_srgb_suffix();
    let picture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("swatch"),
        size: targets.size.extent(),
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
        view_formats: &[lit],
    });
    let view = picture.create_view(&wgpu::TextureViewDescriptor {
        format: Some(lit),
        ..Default::default()
    });
    let board = GpuMesh::upload(&gpu.device, &board(material));
    let mut encoder = gpu.device.create_command_encoder(&Default::default());
    let scene_shown = Scene {
        bodies: &[board],
        selected: &[],
        preview: None,
        guides: &Guides::default(),
    };
    scene.draw(&gpu.queue, &mut encoder, targets, &view, &scene_shown);
    gpu.queue.submit([encoder.finish()]);
    picture
}

/// A square board just as large as the picture, with its grain from left to right.
fn board(material: Material) -> Mesh {
    let half = ACROSS / 2.0;
    let corners = [[-half, -half], [half, -half], [half, half], [-half, half]];
    let corners = corners.map(|[x, y]| DVec3::new(x, y, 0.0));
    let board = Mesh::prism(&corners, DVec3::Z, PLAIN_COLOR);
    let Some(contact) = FloorContact::of(&board) else {
        return board;
    };
    let own = OwnBox::of(&board, &contact);
    board.coated(Coat::new(material, Axis::X, &own), &own)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::test_support::read_pixels;

    #[test]
    fn every_material_has_a_picture_of_its_own_that_fills_it() {
        let gpu = Gpu::headless();
        let format = wgpu::TextureFormat::Bgra8Unorm;
        let lit = format.add_srgb_suffix();
        let mut scene = SceneRenderer::new(&gpu.device, lit);
        let size = TargetSize::new(PIXELS, PIXELS, PIXELS).expect("not empty");
        let targets = RenderTargets::new(&gpu.device, size, lit);
        scene.set_view(&gpu.queue, View::from_above(ACROSS));
        let all = [Material::Plain].into_iter().chain(Material::WOODS);
        let mut seen = Vec::new();
        for material in all {
            let picture = picture(gpu, &mut scene, &targets, format, material);
            let pixels = read_pixels(gpu, &picture, size);
            let last = PIXELS as usize - 1;
            for (x, y) in [(0, 0), (last, 0), (0, last), (last, last), (64, 64)] {
                let [a, b, c, _] = pixels[y * PIXELS as usize + x];
                assert!(a.max(b).max(c) > 40, "{material:?} at {x} {y}");
            }
            let shades: std::collections::HashSet<_> = pixels.iter().collect();
            assert_eq!(shades.len() > 20, material.has_grain(), "{material:?}");
            assert!(!seen.contains(&pixels), "{material:?}");
            seen.push(pixels);
        }
        let mut painter = EguiPainter::new(&gpu.device, format);
        let swatches = Swatches::new(gpu, &mut scene, &mut painter, format);
        assert!(swatches.of(Material::Walnut).is_some());
        assert_ne!(swatches.of(Material::Walnut), swatches.of(Material::Oak));
    }
}
