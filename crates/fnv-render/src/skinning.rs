//! Skinned batches posed on the GPU.
//!
//! A batch with a `SkinBinding` keeps its rest vertices and a stream of
//! (up to four) bone indices and weights per vertex. Each time it is
//! posed, the palette (one matrix per bone: the bone's transform in the
//! model's space times the binding's offset into that bone's space) is
//! sent and a compute pass (`skin.wgsl`) writes the posed vertices over
//! the batch's vertices in the model's vertex buffer, so it is drawn by
//! the same pipelines as everything else.

use crate::mesh;
use crate::renderer::{Model, Renderer};
use fnv_nif::Batch;
use glam::Mat4;
use wgpu::util::DeviceExt;

/// The skinning compute pipeline.
pub(crate) struct SkinPipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
}

impl SkinPipeline {
    pub fn new(device: &wgpu::Device) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("skin"),
            source: wgpu::ShaderSource::Wgsl(include_str!("skin.wgsl").into()),
        });
        let storage = |binding, read_only| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only },
                has_dynamic_offset: false,
                min_binding_size: None,
            },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("skin"),
            entries: &[
                storage(0, true),
                storage(1, true),
                storage(2, true),
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                storage(4, false),
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("skin"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("skin"),
            layout: Some(&pipeline_layout),
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self { pipeline, layout }
    }
}

/// One skinned batch of a model, ready to be posed.
pub struct Skinned {
    palette: wgpu::Buffer,
    bones: usize,
    count: u32,
    group: wgpu::BindGroup,
}

impl Skinned {
    /// How many bones its palette holds.
    pub fn bones(&self) -> usize {
        self.bones
    }
}

impl Renderer {
    /// Get batch `batch` of mesh `mesh` of `model` (`source` is that
    /// batch as it was given) ready to pose. `None` if the batch has no
    /// skin or is not in the model.
    pub fn skinned(
        &self,
        model: &Model,
        mesh: usize,
        batch: usize,
        source: &Batch,
    ) -> Option<Skinned> {
        let skin = source.skin.as_ref()?;
        let (target, first, count) = model.vertex_target(mesh, batch)?;
        if count as usize != source.positions.len() || skin.indices.len() != source.positions.len()
        {
            return None;
        }
        let device = &self.gpu.device;
        let rest = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("rest vertices"),
            contents: &mesh::pack_vertices(source),
            usage: wgpu::BufferUsages::STORAGE,
        });
        let mut words = Vec::with_capacity(source.positions.len() * 20);
        for (i, w) in skin.indices.iter().zip(&skin.weights) {
            words.extend_from_slice(&u32::from_le_bytes(*i).to_le_bytes());
            for v in w {
                words.extend_from_slice(&v.to_le_bytes());
            }
        }
        let stream = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin weights"),
            contents: &words,
            usage: wgpu::BufferUsages::STORAGE,
        });
        let bones = skin.bones.len().max(1);
        let palette = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("bone palette"),
            size: bones as u64 * 64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let first_float = first * (mesh::VERTEX_STRIDE as u32 / 4);
        let mut params = Vec::with_capacity(16);
        for v in [first_float, count, 0, 0] {
            params.extend_from_slice(&v.to_le_bytes());
        }
        let params = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("skin params"),
            contents: &params,
            usage: wgpu::BufferUsages::UNIFORM,
        });
        fn entry(binding: u32, buffer: &wgpu::Buffer) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry {
                binding,
                resource: buffer.as_entire_binding(),
            }
        }
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("skin"),
            layout: &self.skin_pipeline.layout,
            entries: &[
                entry(0, &rest),
                entry(1, &stream),
                entry(2, &palette),
                entry(3, &params),
                entry(4, target),
            ],
        });
        Some(Skinned {
            palette,
            bones,
            count,
            group,
        })
    }

    /// Pose a skinned batch: `palette` holds, for each of its bones, the
    /// bone's transform in the model's space times the binding's offset
    /// (missing ones count as the identity). Takes effect for the frames
    /// drawn after this call.
    pub fn pose(&self, skinned: &Skinned, palette: &[Mat4]) {
        let mut bytes = vec![0u8; skinned.bones * 64];
        for (i, chunk) in bytes.chunks_exact_mut(64).enumerate() {
            let m = palette.get(i).copied().unwrap_or(Mat4::IDENTITY);
            for (dst, v) in chunk.chunks_exact_mut(4).zip(m.to_cols_array()) {
                dst.copy_from_slice(&v.to_le_bytes());
            }
        }
        self.gpu.queue.write_buffer(&skinned.palette, 0, &bytes);
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.skin_pipeline.pipeline);
            pass.set_bind_group(0, &skinned.group, &[]);
            pass.dispatch_workgroups(skinned.count.div_ceil(64), 1, 1);
        }
        self.gpu.queue.submit([encoder.finish()]);
    }
}
