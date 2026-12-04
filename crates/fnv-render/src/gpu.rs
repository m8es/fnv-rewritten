//! Adapter and device selection.
//!
//! Prefers a real GPU on any native backend. When none is present (CI,
//! cloud sessions) it falls back to the OpenGL backend, which Mesa serves
//! with the llvmpipe software rasterizer, so the same code renders
//! everywhere, only slower.
//!
//! The device is asked for the features of the GPU-driven drawing path
//! when the adapter has them all; [`Gpu::texture_array_size`] tells the
//! renderer which path it can use.

use std::fmt;

#[derive(Debug)]
pub enum GpuError {
    NoAdapter,
    Device(wgpu::RequestDeviceError),
    Surface(wgpu::CreateSurfaceError),
}

impl fmt::Display for GpuError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            GpuError::NoAdapter => write!(f, "no graphics adapter available (GPU or software)"),
            GpuError::Device(e) => write!(f, "could not create the graphics device: {e}"),
            GpuError::Surface(e) => write!(f, "could not create a window surface: {e}"),
        }
    }
}

impl std::error::Error for GpuError {}

pub struct Gpu {
    pub instance: wgpu::Instance,
    pub adapter: wgpu::Adapter,
    pub device: wgpu::Device,
    pub queue: wgpu::Queue,
    /// Block-compressed (BC1–BC5) textures can be uploaded as they are.
    pub bc_textures: bool,
    /// How many textures one bind group can hold as an array, when the
    /// device supports everything the GPU-driven path needs (texture
    /// binding arrays indexed per pixel, and indirect draws that start at
    /// any instance). `None` selects the per-draw path that works
    /// everywhere.
    pub texture_array_size: Option<u32>,
    /// The depth buffer's format: 32-bit float depth with an 8-bit stencil
    /// where the device has it, 24-bit depth with stencil otherwise. The
    /// stencil marks doorways that show another space.
    pub depth_format: wgpu::TextureFormat,
}

/// Textures the GPU-driven path asks for in one array, if the device
/// offers that many.
pub const WANTED_TEXTURE_ARRAY_SIZE: u32 = 4096;

/// Smallest texture array worth switching paths for.
const MIN_TEXTURE_ARRAY_SIZE: u32 = 256;

/// Features the GPU-driven path needs, all together.
fn gpu_driven_features() -> wgpu::Features {
    wgpu::Features::TEXTURE_BINDING_ARRAY
        | wgpu::Features::SAMPLED_TEXTURE_AND_STORAGE_BUFFER_ARRAY_NON_UNIFORM_INDEXING
        | wgpu::Features::INDIRECT_FIRST_INSTANCE
}

impl Gpu {
    /// A device with no window, for offscreen rendering and tests.
    pub fn headless() -> Result<Self, GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::all(),
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: None,
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;
        Self::with_adapter(instance, adapter)
    }

    /// A device that can present to `window` (anything wgpu accepts as a
    /// surface target, such as an `Arc<winit::window::Window>`).
    pub fn for_window(
        window: impl Into<wgpu::SurfaceTarget<'static>>,
    ) -> Result<(Self, wgpu::Surface<'static>), GpuError> {
        let instance = wgpu::Instance::new(wgpu::InstanceDescriptor {
            backends: wgpu::Backends::PRIMARY,
            ..wgpu::InstanceDescriptor::new_without_display_handle()
        });
        let surface = instance.create_surface(window).map_err(GpuError::Surface)?;
        let adapter = pollster::block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            force_fallback_adapter: false,
            compatible_surface: Some(&surface),
            apply_limit_buckets: false,
        }))
        .map_err(|_| GpuError::NoAdapter)?;
        Ok((Self::with_adapter(instance, adapter)?, surface))
    }

    pub fn with_adapter(
        instance: wgpu::Instance,
        adapter: wgpu::Adapter,
    ) -> Result<Self, GpuError> {
        let bc_textures = adapter
            .features()
            .contains(wgpu::Features::TEXTURE_COMPRESSION_BC);
        let mut required_features = wgpu::Features::empty();
        if bc_textures {
            required_features |= wgpu::Features::TEXTURE_COMPRESSION_BC;
        }
        let mut required_limits =
            wgpu::Limits::downlevel_defaults().using_resolution(adapter.limits());
        let offered = adapter
            .limits()
            .max_binding_array_elements_per_shader_stage
            .min(WANTED_TEXTURE_ARRAY_SIZE);
        // `FNV_RENDER_PATH=classic` forces the per-draw path, to compare
        // the two or to work around a driver.
        let forced_classic = std::env::var_os("FNV_RENDER_PATH").is_some_and(|v| v == "classic");
        let texture_array_size = (!forced_classic
            && adapter.features().contains(gpu_driven_features())
            && offered >= MIN_TEXTURE_ARRAY_SIZE)
            .then_some(offered);
        if let Some(size) = texture_array_size {
            required_features |= gpu_driven_features();
            required_limits.max_binding_array_elements_per_shader_stage = size;
        }
        // GPU time per pass, where the device can measure it.
        if adapter
            .features()
            .contains(crate::timing::GpuTimer::FEATURES)
        {
            required_features |= crate::timing::GpuTimer::FEATURES;
        }
        let depth_format = if adapter
            .features()
            .contains(wgpu::Features::DEPTH32FLOAT_STENCIL8)
        {
            required_features |= wgpu::Features::DEPTH32FLOAT_STENCIL8;
            wgpu::TextureFormat::Depth32FloatStencil8
        } else {
            wgpu::TextureFormat::Depth24PlusStencil8
        };
        let (device, queue) = pollster::block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("fnv"),
            required_features,
            required_limits,
            ..Default::default()
        }))
        .map_err(GpuError::Device)?;
        Ok(Self {
            instance,
            adapter,
            device,
            queue,
            bc_textures,
            texture_array_size,
            depth_format,
        })
    }

    pub fn adapter_name(&self) -> String {
        let i = self.adapter.get_info();
        let path = match self.texture_array_size {
            Some(n) => format!("GPU-driven path available, {n} textures per array"),
            None => "per-draw path".to_string(),
        };
        format!(
            "{} ({:?}, {:?}; {path}; depth {:?})",
            i.name, i.backend, i.device_type, self.depth_format
        )
    }
}
