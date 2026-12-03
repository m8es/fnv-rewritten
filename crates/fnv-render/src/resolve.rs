//! The scene target and the resolve pass.
//!
//! The scene is not drawn straight into the window. It is drawn into a
//! 16-bit floating point target ([`SCENE_FORMAT`]) in linear light, so
//! bright things keep their brightness (HDR) until the last step, and so
//! later passes (bloom, tone mapping, the game's image-space effects,
//! DLSS) get the picture before it is squeezed into 8 bits. A final
//! *resolve* pass (`resolve.wgsl`) then writes it to the target's own
//! format.
//!
//! For now the resolve passes colours through unchanged. Compared with
//! drawing straight into an 8-bit target, colours differ by the rounding
//! that target applied between blended layers (at most 3 of 255 in the
//! Goodsprings test scene), light added above white is no longer cut off
//! before later layers darken it, and the finished picture is always
//! opaque. The original game also renders in HDR and brings the result
//! into range with its image-space settings (`IMGS`), which are the next
//! thing this pass gets.

/// The format the scene is drawn in.
pub const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// What the resolve pass needs; made once per device.
pub(crate) struct Resolve {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// The scene target for one picture size.
pub(crate) struct SceneTarget {
    pub size: (u32, u32),
    pub view: wgpu::TextureView,
    group: wgpu::BindGroup,
}

impl Resolve {
    /// A resolve pass writing to targets of `output` format.
    pub fn new(device: &wgpu::Device, output: wgpu::TextureFormat) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("resolve"),
            source: wgpu::ShaderSource::Wgsl(include_str!("resolve.wgsl").into()),
        });
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("resolve"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Float { filterable: false },
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            }],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("resolve"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("resolve"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            primitive: Default::default(),
            depth_stencil: None,
            multisample: Default::default(),
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format: output,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            multiview_mask: None,
            cache: None,
        });
        Resolve { pipeline, layout }
    }

    /// A scene target of `size` pixels.
    pub fn target(&self, device: &wgpu::Device, size: (u32, u32)) -> SceneTarget {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("scene"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: SCENE_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&Default::default());
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("resolve"),
            layout: &self.layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::TextureView(&view),
            }],
        });
        SceneTarget { size, view, group }
    }

    /// Record the pass that writes `scene` to `output`.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        scene: &SceneTarget,
        output: &wgpu::TextureView,
    ) {
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("resolve"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: output,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    // Every pixel is written.
                    load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &scene.group, &[]);
        pass.draw(0..3, 0..1);
    }
}
