//! Doorways that show another space: the interior behind an open door,
//! seen from the street, drawn through the opening as if it were there.
//!
//! A [`Portal`] is the opening (a quad in the near space), the doorway's
//! plane, the transform from the near space into the far one, and what to
//! draw there with which lighting. After the scene, each portal k (from 1)
//! marks the stencil with k where its opening is visible, sets the depth
//! there to the far plane, then draws the far side's models with the
//! camera carried through the doorway and its near plane on the doorway's
//! plane, only where the stencil holds k. Every scene pipeline already
//! draws only where the stencil equals the pass's reference (0 for the
//! main pass).

use crate::renderer::{stencil_equal, Lighting, Model};
use glam::{Mat4, Vec3, Vec4};

/// How many doorways one frame can show.
pub const MAX_PORTALS: usize = 4;

/// One doorway and what is seen through it.
pub struct Portal<'a> {
    /// The opening's corners in the near space, in order around it.
    pub opening: [Vec3; 4],
    /// The doorway's plane in the near space (a, b, c, d), with
    /// a·x + b·y + c·z + d ≥ 0 on the far side of the doorway.
    pub plane: Vec4,
    /// Near space to far space.
    pub link: Mat4,
    /// What is on the far side, in the far space.
    pub models: Vec<&'a Model>,
    /// The far side's lighting.
    pub light: Lighting,
}

impl Portal<'_> {
    /// The two triangles of the opening.
    pub(crate) fn triangles(&self) -> [Vec3; 6] {
        let [a, b, c, d] = self.opening;
        [a, b, c, a, c, d]
    }

    /// The far side's view-projection for a camera (`view`, `projection`)
    /// in the near space: the camera carried through the doorway, with
    /// its near plane on the doorway. `None` if the camera is not in front
    /// of the doorway.
    pub(crate) fn far_view_projection(&self, view: Mat4, projection: Mat4) -> Option<Mat4> {
        // Planes go to view space by the inverse transpose.
        let plane = view.inverse().transpose() * self.plane;
        if plane.w >= 0.0 {
            return None;
        }
        Some(crate::camera::oblique_near(projection, plane) * view * self.link.inverse())
    }
}

/// The two pipelines that open a doorway in the stencil and depth.
pub(crate) struct PortalPipelines {
    pub mark: wgpu::RenderPipeline,
    pub punch: wgpu::RenderPipeline,
    /// Opening triangles, six vertices per portal.
    pub vertices: wgpu::Buffer,
}

/// Bytes of one vertex (a position).
const VERTEX_BYTES: u64 = 12;

impl PortalPipelines {
    pub fn new(
        device: &wgpu::Device,
        frame_layout: &wgpu::BindGroupLayout,
        depth_format: wgpu::TextureFormat,
        targets: &[wgpu::TextureFormat],
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("portal"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("frame.wgsl"), include_str!("portal.wgsl")).into(),
            ),
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("portal"),
            bind_group_layouts: &[Some(frame_layout)],
            immediate_size: 0,
        });
        let colour: Vec<Option<wgpu::ColorTargetState>> = targets
            .iter()
            .map(|&format| {
                Some(wgpu::ColorTargetState {
                    format,
                    blend: None,
                    write_mask: wgpu::ColorWrites::empty(),
                })
            })
            .collect();
        let pipeline = |entry: &str, depth: wgpu::DepthStencilState| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&layout),
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &wgpu::vertex_attr_array![0 => Float32x3],
                    })],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: Some(depth),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some(entry),
                    targets: &colour,
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let replace = wgpu::StencilFaceState {
            compare: wgpu::CompareFunction::Always,
            fail_op: wgpu::StencilOperation::Keep,
            depth_fail_op: wgpu::StencilOperation::Keep,
            pass_op: wgpu::StencilOperation::Replace,
        };
        let mark = pipeline(
            "fs_mark",
            wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::LessEqual),
                stencil: wgpu::StencilState {
                    front: replace,
                    back: replace,
                    read_mask: 0xFF,
                    write_mask: 0xFF,
                },
                bias: Default::default(),
            },
        );
        let punch = pipeline(
            "fs_punch",
            wgpu::DepthStencilState {
                format: depth_format,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Always),
                stencil: stencil_equal(),
                bias: Default::default(),
            },
        );
        let vertices = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("portal openings"),
            size: VERTEX_BYTES * 6 * MAX_PORTALS as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Self {
            mark,
            punch,
            vertices,
        }
    }
}
