//! DirectX 12 device setup and the window's swapchain.

use std::error::Error;
use std::sync::Arc;

use winit::window::Window;

use crate::viewport::targets::TargetSize;

pub type InitError = Box<dyn Error + Send + Sync>;

/// The GPU device and the handles needed to talk to it.
pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
}

fn create_instance() -> wgpu::Instance {
    let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
    descriptor.backends = wgpu::Backends::DX12;
    // FXC ships with Windows; DXC would need an extra DLL beside the .exe.
    descriptor.backend_options.dx12.shader_compiler = wgpu::Dx12Compiler::Fxc;
    wgpu::Instance::new(descriptor)
}

impl Gpu {
    fn request(
        instance: wgpu::Instance,
        surface: Option<&wgpu::Surface<'_>>,
    ) -> Result<Self, InitError> {
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            compatible_surface: surface,
            ..Default::default()
        }))?;
        let (device, queue) =
            pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
                label: Some("IntuitiveCAD"),
                required_limits: wgpu::Limits::default().using_resolution(adapter.limits()),
                memory_hints: wgpu::MemoryHints::MemoryUsage,
                ..Default::default()
            }))?;
        device.set_device_lost_callback(|reason, message| {
            log::error!(reason:?, message; "GPU device lost");
        });
        let name = adapter.get_info().name;
        log::info!(name; "GPU device ready");
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
        })
    }

    pub fn max_texture_dimension(&self) -> u32 {
        self.device.limits().max_texture_dimension_2d
    }
}

/// The outcome of asking the window for a texture to draw into.
pub enum Acquired {
    Frame(wgpu::SurfaceTexture),
    /// The window is hidden, so drawing would be wasted.
    Hidden,
    /// The swapchain was stale and has been rebuilt; try again.
    Retry,
}

/// The window's swapchain. Unconfigured while minimised.
pub struct WindowSurface {
    window: Arc<Window>,
    surface: wgpu::Surface<'static>,
    config: wgpu::SurfaceConfiguration,
}

/// Creates the GPU device together with the swapchain for `window`.
pub fn attach(window: Arc<Window>, size: TargetSize) -> Result<(Gpu, WindowSurface), InitError> {
    let instance = create_instance();
    let surface = instance.create_surface(window.clone())?;
    let gpu = Gpu::request(instance, Some(&surface))?;

    let mut config = surface
        .get_default_config(&gpu.adapter, size.width(), size.height())
        .ok_or("the GPU cannot present to this window")?;
    // egui blends in gamma space; the scene renders through an sRGB view of the same texture.
    config.format = config.format.remove_srgb_suffix();
    config.view_formats = vec![config.format.add_srgb_suffix()];
    config.present_mode = wgpu::PresentMode::Fifo;
    // Frames take little of the time between refreshes, so none need queue to keep the pace.
    config.desired_maximum_frame_latency = 1;
    surface.configure(&gpu.device, &config);

    let surface = WindowSurface {
        window,
        surface,
        config,
    };
    Ok((gpu, surface))
}

impl WindowSurface {
    pub fn overlay_format(&self) -> wgpu::TextureFormat {
        self.config.format
    }

    pub fn scene_format(&self) -> wgpu::TextureFormat {
        self.config.format.add_srgb_suffix()
    }

    pub fn resize(&mut self, gpu: &Gpu, size: TargetSize) {
        if (self.config.width, self.config.height) != (size.width(), size.height()) {
            self.config.width = size.width();
            self.config.height = size.height();
            self.surface.configure(&gpu.device, &self.config);
        }
    }

    pub fn acquire(&mut self, gpu: &Gpu) -> Result<Acquired, InitError> {
        use wgpu::CurrentSurfaceTexture as Current;
        match self.surface.get_current_texture() {
            Current::Success(texture) | Current::Suboptimal(texture) => {
                return Ok(Acquired::Frame(texture));
            }
            Current::Occluded => return Ok(Acquired::Hidden),
            Current::Timeout => log::warn!("Timed out acquiring a frame"),
            Current::Outdated => self.surface.configure(&gpu.device, &self.config),
            Current::Lost => {
                log::warn!("Swapchain lost, recreating it");
                self.surface = gpu.instance.create_surface(self.window.clone())?;
                self.surface.configure(&gpu.device, &self.config);
            }
            Current::Validation => return Err("the GPU rejected the swapchain".into()),
        }
        Ok(Acquired::Retry)
    }
}

#[cfg(test)]
pub mod test_support {
    use std::sync::{LazyLock, Mutex, MutexGuard, PoisonError};

    use super::*;

    const BYTES_PER_PIXEL: u32 = 4;

    impl Gpu {
        /// The one that all tests draw with, as it takes long to get ready. They take turns, for the app
        /// never draws from more than one thread either.
        pub fn headless() -> MutexGuard<'static, Self> {
            static SHARED: LazyLock<Mutex<Gpu>> = LazyLock::new(|| {
                let gpu = Gpu::request(create_instance(), None);
                Mutex::new(gpu.expect("tests need a DirectX 12 adapter"))
            });
            SHARED.lock().unwrap_or_else(PoisonError::into_inner)
        }
    }

    /// An offscreen stand-in for a swapchain texture.
    pub fn resolve_texture(gpu: &Gpu, size: TargetSize) -> wgpu::Texture {
        let format = wgpu::TextureFormat::Rgba8Unorm;
        gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("test frame"),
            size: size.extent(),
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[format.add_srgb_suffix()],
        })
    }

    /// Copies a texture back to the CPU. Its row size must be a multiple of 256 bytes.
    pub fn read_pixels(gpu: &Gpu, texture: &wgpu::Texture, size: TargetSize) -> Vec<[u8; 4]> {
        let bytes_per_row = size.width() * BYTES_PER_PIXEL;
        assert_eq!(bytes_per_row % wgpu::COPY_BYTES_PER_ROW_ALIGNMENT, 0);
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: u64::from(bytes_per_row * size.height()),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: None,
                },
            },
            size.extent(),
        );
        gpu.queue.submit([encoder.finish()]);
        buffer.map_async(wgpu::MapMode::Read, .., |result| {
            result.expect("readback buffer maps");
        });
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .expect("GPU finishes the test frame");
        let bytes = buffer.get_mapped_range(..).expect("buffer is mapped");
        bytemuck::cast_slice(&bytes).to_vec()
    }
}
