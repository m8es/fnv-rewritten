//! The GPU-driven drawing path's data.
//!
//! The per-draw path gives every batch its own vertex, index and material
//! bindings, so each batch is one draw call with several state changes.
//! This path removes the per-batch work on the CPU:
//!
//! * all of a model's vertices live in one buffer and all its indices in
//!   another; a batch is a range of them;
//! * all its materials live in one storage buffer, and every texture of
//!   the scene is in one binding array bound once per frame
//!   ([`crate::pool`], `material_bindless.wgsl`);
//! * each frame, the instances in view are written to one instance buffer,
//!   batch after batch, each instance carrying its batch's material ID;
//! * each batch becomes one 20-byte indirect draw command (index range,
//!   base vertex, instance range), and each run of consecutive batches
//!   that share a pipeline is submitted with a single multi-draw call.
//!
//! Batches keep the order the per-draw path draws them in (opaque first,
//! then surface layers, then other blended batches, each in model order),
//! so the picture is the same.
//!
//! It needs texture binding arrays indexed per pixel and indirect draws
//! that start at any instance (see [`crate::gpu::Gpu::texture_array_size`]).
//! Devices without them use the per-draw path.

use fnv_nif::BlendFactor;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

/// Bytes per instance: a model matrix and a material ID.
pub(crate) const INSTANCE_STRIDE: u64 = 68;
/// Bytes per entry of the material buffer (`MaterialEntry`).
pub(crate) const MATERIAL_BYTES: usize = 96;
/// Bytes per indirect draw command.
pub(crate) const INDIRECT_BYTES: u64 = 20;

/// What the renderer needs to draw this way; made once per device.
pub(crate) struct DrivenPath {
    pub shader: wgpu::ShaderModule,
    pub layout: wgpu::PipelineLayout,
    /// Layout of the scene's group: texture array and sampler.
    pub scene_layout: wgpu::BindGroupLayout,
    /// Layout of a model's group: its material buffer.
    pub model_layout: wgpu::BindGroupLayout,
    pub opaque: wgpu::RenderPipeline,
    /// Alpha-blended pipelines, built on first use per blend mode.
    pub blend: RefCell<HashMap<(BlendFactor, BlendFactor), Rc<wgpu::RenderPipeline>>>,
    /// Number of textures in the bound array.
    pub array_size: u32,
}

/// One batch: a range of the model's shared buffers.
pub(crate) struct DrivenBatch {
    /// The mesh's instance set in the model.
    pub set: usize,
    /// Mesh and batch it came from, and its vertex count.
    pub origin: (usize, usize),
    pub vertex_count: u32,
    pub index_count: u32,
    pub first_index: u32,
    pub base_vertex: i32,
    pub material: u32,
}

/// Consecutive batches drawn with one pipeline.
pub(crate) struct Run {
    pub phase: crate::renderer::Phase,
    /// `None` is the opaque pipeline.
    pub pipeline: Option<Rc<wgpu::RenderPipeline>>,
    pub first: u32,
    pub count: u32,
}

/// A model's GPU resources on this path.
pub(crate) struct DrivenModel {
    pub vertices: wgpu::Buffer,
    pub indices: wgpu::Buffer,
    /// Rewritten every frame with the instances in view.
    pub instances: wgpu::Buffer,
    /// Rewritten every frame: one command per batch.
    pub indirect: wgpu::Buffer,
    /// The model's material buffer.
    pub group: wgpu::BindGroup,
    pub batches: Vec<DrivenBatch>,
    pub runs: Vec<Run>,
}

/// Layout of the scene's bind group: texture array and sampler.
pub(crate) fn scene_layout(device: &wgpu::Device, array_size: u32) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("scene textures"),
        entries: &[
            wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: true },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: std::num::NonZeroU32::new(array_size),
            },
            wgpu::BindGroupLayoutEntry {
                binding: 1,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
        ],
    })
}

/// Layout of a model's bind group: its material buffer.
pub(crate) fn model_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("materials"),
        entries: &[wgpu::BindGroupLayoutEntry {
            binding: 0,
            // The vertex stage reads the texture coordinate offset.
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        }],
    })
}
