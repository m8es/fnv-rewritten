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

//!
//! Beside the colour, the scene pass writes *motion vectors*
//! ([`MOTION_FORMAT`]): for every pixel of a solid surface, how far that
//! surface moved on screen since the frame before, in screen widths (x,
//! to the right) and heights (y, down). So a pixel at `uv` was at
//! `uv - motion` one frame ago. Temporal passes (DLSS, anti-aliasing,
//! motion blur) are built on this. Camera jitter is left out of it. So
//! far everything drawn is static, so the motion is the camera's.
//! See-through surfaces write none; pixels nothing solid covers get the
//! motion of something infinitely far away (the sky turning with the
//! camera) from a last full-screen draw (`background_motion.wgsl`).
//!
//! Solid surfaces also write their world-space normal ([`NORMAL_FORMAT`],
//! packed from -1..1 into 0..1) and their own colour before lighting
//! ([`ALBEDO_FORMAT`]). Together with depth this is the *G-buffer* that
//! screen-space passes (ambient occlusion, reflections) and DLSS's
//! guided rendering read. Where nothing solid was drawn both are zero.

/// The format the scene is drawn in.
pub const SCENE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The format of the motion vectors.
pub const MOTION_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rg16Float;

/// The format of the normals.
pub const NORMAL_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

/// The format of the surface colours.
pub const ALBEDO_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// The targets written beside the scene colour, in attachment order.
pub(crate) const EXTRA_FORMATS: [wgpu::TextureFormat; 3] =
    [MOTION_FORMAT, NORMAL_FORMAT, ALBEDO_FORMAT];

/// One of the targets written beside the scene colour.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Extra {
    Motion,
    Normals,
    Albedo,
}

/// The sub-pixel offset of jittered frame number `index`, in pixels
/// (each axis from -0.5 to 0.5): the Halton sequence in bases 2 and 3,
/// repeating every 16 frames, which spreads the samples evenly over the
/// pixel.
pub fn jitter_offset(index: u32) -> [f32; 2] {
    fn halton(mut i: u32, base: u32) -> f32 {
        let (mut value, mut step) = (0.0, 1.0 / base as f32);
        while i > 0 {
            value += (i % base) as f32 * step;
            i /= base;
            step /= base as f32;
        }
        value
    }
    // The sequence proper starts at 1.
    let i = index % 16 + 1;
    [halton(i, 2) - 0.5, halton(i, 3) - 0.5]
}

/// A 16-bit float as an `f32`.
pub(crate) fn half_to_f32(half: u16) -> f32 {
    let sign = if half & 0x8000 != 0 { -1.0 } else { 1.0 };
    let (exponent, fraction) = ((half >> 10) & 0x1F, (half & 0x3FF) as f32);
    sign * match exponent {
        0 => fraction * 2f32.powi(-24),
        0x1F if fraction == 0.0 => f32::INFINITY,
        0x1F => f32::NAN,
        e => (1.0 + fraction / 1024.0) * 2f32.powi(e as i32 - 15),
    }
}

/// What the resolve pass needs; made once per device.
pub(crate) struct Resolve {
    pipeline: wgpu::RenderPipeline,
    layout: wgpu::BindGroupLayout,
}

/// The scene target for one picture size.
pub(crate) struct SceneTarget {
    pub size: (u32, u32),
    pub view: wgpu::TextureView,
    /// Motion vectors, normals and surface colours, written beside the
    /// colour (in the order of [`EXTRA_FORMATS`]).
    pub extras: [(wgpu::Texture, wgpu::TextureView); 3],
    group: wgpu::BindGroup,
}

/// The pipeline that gives the background its motion: a full-screen
/// triangle at the far depth, kept where the depth is still the far
/// depth, writing the motion target only. `frame_layout` is the layout of
/// the frame uniforms' bind group.
pub(crate) fn background_motion(
    device: &wgpu::Device,
    frame_layout: &wgpu::BindGroupLayout,
    depth_format: wgpu::TextureFormat,
) -> wgpu::RenderPipeline {
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("background motion"),
        source: wgpu::ShaderSource::Wgsl(
            concat!(
                include_str!("frame.wgsl"),
                include_str!("background_motion.wgsl")
            )
            .into(),
        ),
    });
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("background motion"),
        bind_group_layouts: &[Some(frame_layout)],
        immediate_size: 0,
    });
    let unwritten = |format| {
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::empty(),
        })
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("background motion"),
        layout: Some(&layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        primitive: Default::default(),
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Equal),
            stencil: crate::renderer::stencil_equal(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some("fs_main"),
            targets: &[
                unwritten(SCENE_FORMAT),
                Some(wgpu::ColorTargetState {
                    format: MOTION_FORMAT,
                    blend: None,
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                unwritten(NORMAL_FORMAT),
                unwritten(ALBEDO_FORMAT),
            ],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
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
        let extras = EXTRA_FORMATS.map(|format| {
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: Some("scene extra"),
                size: wgpu::Extent3d {
                    width: size.0.max(1),
                    height: size.1.max(1),
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC,
                view_formats: &[],
            });
            let view = texture.create_view(&Default::default());
            (texture, view)
        });
        SceneTarget {
            size,
            view,
            extras,
            group,
        }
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

#[cfg(test)]
mod tests {
    use super::half_to_f32;

    #[test]
    fn jitter_covers_the_pixel_and_repeats() {
        let samples: Vec<[f32; 2]> = (0..16).map(super::jitter_offset).collect();
        assert_eq!(samples[0], [0.0, 1.0 / 3.0 - 0.5]);
        assert_eq!(samples[1], [-0.25, 2.0 / 3.0 - 0.5]);
        assert!(samples.iter().flatten().all(|v| (-0.5..0.5).contains(v)));
        // All different, on both sides of the middle, and periodic.
        for (i, a) in samples.iter().enumerate() {
            assert!(samples[i + 1..].iter().all(|b| a != b));
        }
        let mean: f32 = samples.iter().map(|s| s[0]).sum::<f32>() / 16.0;
        assert!(mean.abs() < 0.05, "{mean}");
        assert_eq!(super::jitter_offset(16), samples[0]);
    }

    #[test]
    fn half_floats_decode() {
        for (half, value) in [
            (0x0000, 0.0),
            (0x3C00, 1.0),
            (0xC000, -2.0),
            (0x3800, 0.5),
            (0x0001, 2f32.powi(-24)),
            (0x7BFF, 65504.0),
        ] {
            assert_eq!(half_to_f32(half), value, "{half:#06x}");
        }
        assert_eq!(half_to_f32(0x7C00), f32::INFINITY);
        assert!(half_to_f32(0x7E00).is_nan());
    }
}
