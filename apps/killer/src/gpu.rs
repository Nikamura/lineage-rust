use killer_render::headless::RenderError;
use killer_render::pipeline::DEPTH_FORMAT;
use std::sync::{Arc, OnceLock};
use winit::dpi::PhysicalSize;
use winit::window::Window;

pub fn surface_size(window: &Window) -> PhysicalSize<u32> {
    if cfg!(target_os = "ios") { window.outer_size() } else { window.inner_size() }
}

pub struct Gpu {
    pub adapter: wgpu::Adapter,
    pub surface: Option<wgpu::Surface<'static>>,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    pub config: wgpu::SurfaceConfiguration,
    depth: wgpu::Texture,
}

/// The one instance of the process, shared by the splash and the game window and never
/// destroyed. On Wayland both windows use one connection to the display: when the splash
/// took an instance of its own with it, the game crashed in the NVIDIA driver on exit.
pub fn instance() -> &'static wgpu::Instance {
    static INSTANCE: OnceLock<wgpu::Instance> = OnceLock::new();
    INSTANCE.get_or_init(|| {
        let mut descriptor = wgpu::InstanceDescriptor::new_without_display_handle();
        if cfg!(target_os = "android") {
            // Ranchu crashes in vkSetDebugUtilsObjectNameEXT during device creation.
            descriptor.flags.remove(wgpu::InstanceFlags::DEBUG);
            descriptor.flags.insert(wgpu::InstanceFlags::DISCARD_HAL_LABELS);
        }
        wgpu::Instance::new(descriptor)
    })
}

impl Gpu {
    pub fn new(window: Arc<Window>) -> Result<Self, RenderError> {
        let instance = instance();
        let surface = instance.create_surface(window.clone()).map_err(|e| RenderError::Device(e.to_string()))?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions { compatible_surface: Some(&surface), ..Default::default() })).map_err(|_| RenderError::NoAdapter)?;
        let required_features = adapter.features() & (wgpu::Features::TEXTURE_COMPRESSION_BC | wgpu::Features::TEXTURE_ADAPTER_SPECIFIC_FORMAT_FEATURES);
        // The iOS simulator advertises 15 inter-stage variables, one below wgpu's default.
        let mut required_limits = wgpu::Limits::default();
        required_limits.max_inter_stage_shader_variables =
            required_limits.max_inter_stage_shader_variables.min(adapter.limits().max_inter_stage_shader_variables);
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor { required_features, required_limits, ..Default::default() })).map_err(|e| RenderError::Device(e.to_string()))?;
        let caps = surface.get_capabilities(&adapter);
        let format = caps.formats.iter().copied().find(|f| f.is_srgb()).unwrap_or(caps.formats[0]);
        let size = surface_size(&window);
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | (caps.usages & wgpu::TextureUsages::COPY_SRC);
        let config = wgpu::SurfaceConfiguration {
            usage,
            format,
            color_space: wgpu::SurfaceColorSpace::Auto,
            width: size.width.max(1),
            height: size.height.max(1),
            present_mode: wgpu::PresentMode::AutoVsync,
            alpha_mode: wgpu::CompositeAlphaMode::Auto,
            view_formats: vec![],
            desired_maximum_frame_latency: 2,
        };
        surface.configure(&device, &config);
        let depth = depth_texture(&device, config.width, config.height);
        Ok(Self {
            adapter, surface: Some(surface), device, queue, config, depth,
        })
    }

    // Android destroys the native window in the background. Keep the device,
    // uploaded assets and game session, and bind only the replacement surface.
    #[cfg(target_os = "android")]
    pub fn resume(&mut self, window: Arc<Window>) -> Result<(), RenderError> {
        if self.surface.is_none() {
            let size = surface_size(&window);
            self.surface = Some(instance().create_surface(window).map_err(|e| RenderError::Device(e.to_string()))?);
            self.resize(size.width, size.height);
        }
        Ok(())
    }

    pub fn resize(&mut self, width: u32, height: u32) {
        self.config.width = width.max(1);
        self.config.height = height.max(1);
        self.reconfigure();
    }

    pub fn reconfigure(&mut self) {
        let Some(surface) = &self.surface else { return };
        surface.configure(&self.device, &self.config);
        self.depth = depth_texture(&self.device, self.config.width, self.config.height);
    }

    pub fn size(&self) -> (u32, u32) {
        (self.config.width, self.config.height)
    }

    pub fn depth_view(&self) -> wgpu::TextureView {
        self.depth.create_view(&Default::default())
    }

    pub fn read_back(&self, texture: &wgpu::Texture) -> Result<Vec<u8>, RenderError> {
        if !self.config.usage.contains(wgpu::TextureUsages::COPY_SRC) {
            return Err(RenderError::Readback("superfície sem COPY_SRC".into()));
        }
        let (width, height) = self.size();
        let bytes_per_row = (width * 4).div_ceil(256) * 256;
        let buffer = self.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: (bytes_per_row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo { buffer: &buffer, layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(bytes_per_row), rows_per_image: None } },
            wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        );
        self.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        self.device.poll(wgpu::PollType::wait_indefinitely()).map_err(|e| RenderError::Readback(format!("{e:?}")))?;
        rx.recv().map_err(|e| RenderError::Readback(e.to_string()))?.map_err(|e| RenderError::Readback(e.to_string()))?;
        let data = slice.get_mapped_range().map_err(|e| RenderError::Readback(e.to_string()))?;
        let swap = matches!(self.config.format, wgpu::TextureFormat::Bgra8Unorm | wgpu::TextureFormat::Bgra8UnormSrgb);
        let mut rgba = Vec::with_capacity((width * height * 4) as usize);
        for row in 0..height as usize {
            let start = row * bytes_per_row as usize;
            for px in data[start..start + (width * 4) as usize].as_chunks::<4>().0 {
                if swap {
                    rgba.extend_from_slice(&[px[2], px[1], px[0], 255]);
                } else {
                    rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
                }
            }
        }
        drop(data);
        buffer.unmap();
        Ok(rgba)
    }
}

fn depth_texture(device: &wgpu::Device, width: u32, height: u32) -> wgpu::Texture {
    device.create_texture(&wgpu::TextureDescriptor {
        label: Some("profundidade"),
        size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: DEPTH_FORMAT,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    })
}
