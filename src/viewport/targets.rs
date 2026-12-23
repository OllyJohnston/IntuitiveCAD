//! Size-dependent render targets: the multisampled colour buffer and its depth buffer.

pub const SAMPLE_COUNT: u32 = 4;
pub const DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

/// A drawable size in physical pixels: never zero, never beyond the GPU's texture limit.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TargetSize {
    width: u32,
    height: u32,
}

impl TargetSize {
    /// Returns `None` for a minimised window, which has nothing to draw into.
    pub fn new(width: u32, height: u32, max_dimension: u32) -> Option<Self> {
        (width > 0 && height > 0).then(|| Self {
            width: width.min(max_dimension),
            height: height.min(max_dimension),
        })
    }

    pub fn width(self) -> u32 {
        self.width
    }

    pub fn height(self) -> u32 {
        self.height
    }

    pub fn aspect_ratio(self) -> f32 {
        self.width as f32 / self.height as f32
    }

    pub fn extent(self) -> wgpu::Extent3d {
        wgpu::Extent3d {
            width: self.width,
            height: self.height,
            depth_or_array_layers: 1,
        }
    }
}

/// Multisampled colour and depth buffers matching one window size.
pub struct RenderTargets {
    pub size: TargetSize,
    pub color: wgpu::TextureView,
    pub depth: wgpu::TextureView,
}

impl RenderTargets {
    pub fn new(device: &wgpu::Device, size: TargetSize, color_format: wgpu::TextureFormat) -> Self {
        let create = |label, format| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: size.extent(),
                    mip_level_count: 1,
                    sample_count: SAMPLE_COUNT,
                    dimension: wgpu::TextureDimension::D2,
                    format,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self {
            size,
            color: create("scene color (msaa)", color_format),
            depth: create("scene depth (msaa)", DEPTH_FORMAT),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimised_window_has_no_drawable_size() {
        assert_eq!(TargetSize::new(0, 0, 8192), None);
        assert_eq!(TargetSize::new(1280, 0, 8192), None);
        assert_eq!(TargetSize::new(0, 720, 8192), None);
    }

    #[test]
    fn size_is_clamped_to_the_gpu_limit() {
        let size = TargetSize::new(20_000, 720, 8192).expect("non-zero size");
        assert_eq!((size.width(), size.height()), (8192, 720));
    }

    #[test]
    fn aspect_ratio_is_width_over_height() {
        let size = TargetSize::new(1600, 800, 8192).expect("non-zero size");
        assert_eq!(size.aspect_ratio(), 2.0);
    }
}
