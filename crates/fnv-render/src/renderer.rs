//! The static-mesh renderer: one pipeline per alpha mode, meshes with
//! their materials, and a draw call per batch.

use crate::camera::Camera;
use crate::driven::{self, DrivenBatch, DrivenModel, DrivenPath, Run};
use crate::gpu::Gpu;
use crate::lights::{self, PointLight};
use crate::mesh;
use crate::pool::{self, Pins, Pooled, TextureIndex, TexturePool};
use crate::resolve::{Extra, Resolve, SceneTarget, EXTRA_FORMATS, SCENE_FORMAT};
use crate::texture::{self, GpuTexture};
use fnv_nif::Batch;
use fnv_nif::BlendFactor;
use glam::Vec3;
use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;
use std::sync::Arc;
use wgpu::util::DeviceExt;

pub const COLOR_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8UnormSrgb;

/// Distance fog as the game's shaders apply it: the share of fog at
/// distance `d` is `clamp((d - near) / (far - near), 0, 1) ^ power`, and
/// the lit colour is mixed towards the fog colour by that share.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fog {
    /// Linear colour.
    pub color: Vec3,
    /// Distance where fog starts.
    pub near: f32,
    /// Distance where everything is fog.
    pub far: f32,
    /// Exponent of the curve between the two: below 1 the fog thickens
    /// early, above 1 late. Values that are not positive count as 1.
    pub power: f32,
}

impl Fog {
    /// Fog with a straight-line curve (power 1).
    pub fn linear(color: Vec3, near: f32, far: f32) -> Self {
        Self {
            color,
            near,
            far,
            power: 1.0,
        }
    }

    /// The share of fog (0..1) at a distance, as the shader computes it.
    pub fn amount(&self, distance: f32) -> f32 {
        let power = if self.power > 0.0 { self.power } else { 1.0 };
        ((distance - self.near) / (self.far - self.near).max(1.0))
            .clamp(0.0, 1.0)
            .powf(power)
    }
}

/// Per-frame lighting.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Lighting {
    /// Direction the light travels (pointing away from the sun).
    pub direction: Vec3,
    pub color: Vec3,
    pub ambient: Vec3,
    /// Distance fog; `None` disables it.
    pub fog: Option<Fog>,
    /// Linear colour behind everything where no sky is drawn.
    pub background: Vec3,
    /// Sky dome behind the scene (exteriors); `None` leaves the background.
    pub sky: Option<Sky>,
}

/// Sky dome colours (linear RGB) and the sun.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Sky {
    pub upper: Vec3,
    pub lower: Vec3,
    pub horizon: Vec3,
    /// Sun disc colour; black hides it.
    pub sun: Vec3,
    /// Unit vector towards the sun.
    pub to_sun: Vec3,
    /// Cloud layers, lowest first (drawn only once `set_clouds` has given
    /// the geometry).
    pub clouds: [CloudLayer; 4],
}

/// Per-frame state of one cloud layer.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CloudLayer {
    /// Linear colour multiplied into the layer's texture; black hides it.
    pub color: Vec3,
    /// Texture coordinate offset, for scrolling.
    pub scroll: glam::Vec2,
}

impl Default for Lighting {
    fn default() -> Self {
        Self {
            direction: Vec3::new(-0.4, -0.3, -0.85).normalize(),
            color: Vec3::new(1.0, 0.95, 0.85),
            ambient: Vec3::new(0.35, 0.33, 0.32),
            fog: None,
            background: Vec3::new(0.05, 0.05, 0.06),
            sky: None,
        }
    }
}

/// Where and how a frame is drawn.
pub struct Target<'a> {
    /// Where the finished picture goes.
    pub color: &'a wgpu::TextureView,
    /// A depth target of the same size ([`Renderer::depth_target`]).
    pub depth: &'a wgpu::TextureView,
    /// Width and height in pixels.
    pub size: (u32, u32),
    pub clear: wgpu::Color,
}

struct DrawItem {
    vertices: wgpu::Buffer,
    /// Mesh and batch it came from, and its vertex count.
    origin: (usize, usize),
    vertex_count: u32,
    indices: wgpu::Buffer,
    index_count: u32,
    /// Per-instance model matrices, shared by every batch of one mesh.
    instances: std::rc::Rc<wgpu::Buffer>,
    /// Index of the mesh's [`InstanceSet`] in the model.
    set: usize,
    material: wgpu::BindGroup,
    /// The material uniform and the values written to it at load.
    material_buffer: wgpu::Buffer,
    params: [f32; MATERIAL_FLOATS],
    /// Blended pipeline; `None` draws opaque.
    blend: Option<Rc<wgpu::RenderPipeline>>,
    phase: Phase,
}

/// When in a frame a batch is drawn. Every model's batches of one phase
/// are drawn before any batch of the next.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum Phase {
    /// Solid geometry, writing depth.
    Opaque,
    /// Blended layers lying on solid surfaces (terrain texture layers).
    Surface,
    /// Everything else that is blended, in model order.
    Blended,
}

const PHASES: [Phase; 3] = [Phase::Opaque, Phase::Surface, Phase::Blended];

/// One mesh and every place it is drawn.
pub struct MeshInstances<'a> {
    pub batches: &'a [Batch],
    /// Column-major model matrices (mesh space to world space).
    pub transforms: &'a [glam::Mat4],
}

/// Every place one mesh is drawn, kept on the CPU for culling.
struct InstanceSet {
    /// Per-draw path: this mesh's instance buffer.
    buffer: Option<Rc<wgpu::Buffer>>,
    /// Model matrices, in the order they were given. Moving instances
    /// change them between frames ([`Model::move_instance`]).
    matrices: RefCell<Vec<[f32; 16]>>,
    /// World-space bounding sphere of each instance (centre, radius).
    spheres: RefCell<Vec<[f32; 4]>>,
    /// The mesh's own bounding sphere (centre, radius), for placing it.
    local: [f32; 4],
    /// Instances not drawn (a disabled reference); empty while none is.
    hidden: RefCell<Vec<bool>>,
    /// Where this mesh's instances in view start in the frame's list.
    first_visible: Cell<u32>,
    /// Instances in view this frame; on the per-draw path they are the
    /// first ones in `buffer`.
    visible: Cell<u32>,
    /// `buffer` holds every instance in the given order.
    holds_all: Cell<bool>,
}

/// A batch read and packed, before it goes to the GPU on either path.
struct Prepared {
    set: usize,
    /// The mesh it came from (index into the meshes given) and its index
    /// among that mesh's batches.
    origin: (usize, usize),
    vertices: Vec<u8>,
    indices: Vec<u8>,
    params: [f32; MATERIAL_FLOATS],
    /// Cache keys of the diffuse texture and normal map, if named.
    diffuse: Option<(String, bool)>,
    normal: Option<(String, bool)>,
    blend: Option<(BlendFactor, BlendFactor)>,
    phase: Phase,
}

/// GPU resources for one loaded model.
pub struct Model {
    /// Per-draw path: one item per batch. Empty on the GPU-driven path.
    items: Vec<DrawItem>,
    /// GPU-driven path: the model's shared buffers and batches.
    driven: Option<DrivenModel>,
    /// The pooled textures this model uses, kept loaded while it lives.
    _textures: Vec<Rc<Pooled>>,
    sets: Vec<InstanceSet>,
    /// For each mesh it was made from, its instance set.
    mesh_sets: Vec<Option<usize>>,
    payload: Option<Box<dyn std::any::Any + Send + Sync>>,
    /// What the last frame drew after culling.
    drawn: Cell<ModelStats>,
    /// The point lights that belong to the model (a cell's lamps).
    lights: Vec<PointLight>,
    pub bounds_min: Vec3,
    pub bounds_max: Vec3,
}

/// What drawing a model costs, for the timing overlay and benchmarks.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct ModelStats {
    /// Draw calls per frame.
    pub draws: usize,
    /// Mesh instances drawn per frame, over all draw calls.
    pub instances: u64,
    /// Triangles drawn per frame, instances included.
    pub triangles: u64,
}

impl Model {
    pub fn stats(&self) -> ModelStats {
        let batches = self.batch_sizes();
        let mut stats = ModelStats {
            draws: batches.len(),
            ..Default::default()
        };
        for (set, index_count) in batches {
            let instances = self.sets[set].matrices.borrow().len() as u64;
            stats.instances += instances;
            stats.triangles += index_count as u64 / 3 * instances;
        }
        stats
    }

    /// Every batch on either path: its instance set and index count.
    fn batch_sizes(&self) -> Vec<(usize, u32)> {
        match &self.driven {
            Some(d) => d.batches.iter().map(|b| (b.set, b.index_count)).collect(),
            None => self.items.iter().map(|i| (i.set, i.index_count)).collect(),
        }
    }

    /// Move one placement of one of the meshes the model was made from
    /// (`mesh` indexes the meshes given to [`prepare`], `instance` that
    /// mesh's transforms). It is drawn there from the next frame on; a
    /// moving door leaf is one such placement. Returns `false` if there
    /// is no such placement.
    pub fn move_instance(&self, mesh: usize, instance: usize, transform: glam::Mat4) -> bool {
        let Some(set) = self.mesh_sets.get(mesh).copied().flatten() else {
            return false;
        };
        let set = &self.sets[set];
        let mut matrices = set.matrices.borrow_mut();
        let Some(slot) = matrices.get_mut(instance) else {
            return false;
        };
        *slot = transform.to_cols_array();
        let hidden = set.hidden.borrow().get(instance).copied().unwrap_or(false);
        set.spheres.borrow_mut()[instance] = if hidden {
            HIDDEN
        } else {
            place_sphere(&transform, set.local)
        };
        // The per-draw path must send its instances again.
        set.holds_all.set(false);
        true
    }

    /// Stop drawing one placement of a mesh, or draw it again (a
    /// reference a script disabled or enabled). Moving it while hidden
    /// keeps it hidden. Returns `false` if there is no such placement.
    pub fn set_instance_hidden(&self, mesh: usize, instance: usize, hidden: bool) -> bool {
        let Some(set) = self.mesh_sets.get(mesh).copied().flatten() else {
            return false;
        };
        let set = &self.sets[set];
        let matrices = set.matrices.borrow();
        let Some(matrix) = matrices.get(instance) else {
            return false;
        };
        let mut flags = set.hidden.borrow_mut();
        if flags.len() < matrices.len() {
            flags.resize(matrices.len(), false);
        }
        if flags[instance] == hidden {
            return true;
        }
        flags[instance] = hidden;
        set.spheres.borrow_mut()[instance] = if hidden {
            HIDDEN
        } else {
            place_sphere(&glam::Mat4::from_cols_array(matrix), set.local)
        };
        set.holds_all.set(false);
        true
    }

    /// Where batch `batch` of mesh `mesh` (as given to [`prepare`]) has
    /// its vertices: the buffer, the first vertex and how many. Skinning
    /// writes posed vertices there.
    pub(crate) fn vertex_target(
        &self,
        mesh: usize,
        batch: usize,
    ) -> Option<(&wgpu::Buffer, u32, u32)> {
        match &self.driven {
            Some(d) => d
                .batches
                .iter()
                .find(|b| b.origin == (mesh, batch))
                .map(|b| (&d.vertices, b.base_vertex as u32, b.vertex_count)),
            None => self
                .items
                .iter()
                .find(|i| i.origin == (mesh, batch))
                .map(|i| (&i.vertices, 0, i.vertex_count)),
        }
    }

    /// What was attached with [`PreparedModel::with_payload`], if it is a
    /// `T`.
    pub fn payload<T: std::any::Any>(&self) -> Option<&T> {
        self.payload.as_ref()?.downcast_ref()
    }

    /// Whether this model is drawn by the GPU-driven path.
    pub fn is_gpu_driven(&self) -> bool {
        self.driven.is_some()
    }

    /// What the last frame actually drew, after culling what was out of
    /// view. Zero before the first frame.
    pub fn drawn(&self) -> ModelStats {
        self.drawn.get()
    }
}

/// The six planes of a view-projection matrix's frustum, normalised,
/// pointing inwards (depth range 0 to 1).
fn frustum_planes(view_projection: &glam::Mat4) -> [glam::Vec4; 6] {
    let (r0, r1, r2, r3) = (
        view_projection.row(0),
        view_projection.row(1),
        view_projection.row(2),
        view_projection.row(3),
    );
    [r3 + r0, r3 - r0, r3 + r1, r3 - r1, r2, r3 - r2].map(|p| {
        let length = p.truncate().length();
        if length > 0.0 {
            p / length
        } else {
            p
        }
    })
}

/// Whether a sphere is at least partly inside all six planes.
fn sphere_in_frustum(planes: &[glam::Vec4; 6], sphere: &[f32; 4]) -> bool {
    let centre = glam::Vec4::new(sphere[0], sphere[1], sphere[2], 1.0);
    planes.iter().all(|p| p.dot(centre) >= -sphere[3])
}

/// A colour and depth target that is not a window, kept between frames.
pub struct Offscreen {
    color: wgpu::Texture,
    view: wgpu::TextureView,
    depth: wgpu::TextureView,
    width: u32,
    height: u32,
}

impl Offscreen {
    /// This target, cleared to `clear`, to draw into.
    pub fn target(&self, clear: wgpu::Color) -> Target<'_> {
        Target {
            color: &self.view,
            depth: &self.depth,
            size: (self.width, self.height),
            clear,
        }
    }
}

/// Looks up a texture by its path from a texture set (relative to `textures\`
/// or already prefixed); returns DDS file bytes.
pub type TextureSource<'a> = dyn FnMut(&str) -> Option<Vec<u8>> + 'a;

pub struct Renderer {
    pub gpu: Gpu,
    opaque: wgpu::RenderPipeline,
    cloud_pipeline: wgpu::RenderPipeline,
    /// Cloud layer geometry (`meshes\\sky\\clouds.nif`), one item per layer.
    /// Reused each frame for the instance data that is in view.
    cull_scratch: RefCell<Vec<u8>>,
    /// Reused each frame for the GPU-driven path's draw commands.
    indirect_scratch: RefCell<Vec<u8>>,
    /// Reused each frame: which instances of each mesh are in view.
    cull_indices: RefCell<Vec<u32>>,
    /// The frame's point lights, for the shaders.
    light_buffer: wgpu::Buffer,
    /// Reused each frame: the scene's lights by nearness to the camera.
    light_scratch: RefCell<Vec<(f32, PointLight)>>,
    /// The GPU-driven path, where the device supports it.
    driven: Option<DrivenPath>,
    /// Every texture file on the GPU, shared by the models using it.
    textures: TexturePool,
    /// The scene's texture array (GPU-driven path), rebuilt when the
    /// pool's contents change.
    scene_group: RefCell<Option<wgpu::BindGroup>>,
    clouds: RefCell<Option<Model>>,
    /// Sky dome geometry (`meshes\\sky\\atmosphere.nif`).
    sky_dome: RefCell<Option<Model>>,
    /// The sun alone, added over a sky dome.
    sun: wgpu::RenderPipeline,
    /// Alpha-blended pipelines, built on first use per blend mode.
    blend_pipelines: RefCell<HashMap<(BlendFactor, BlendFactor), Rc<wgpu::RenderPipeline>>>,
    mesh_shader: wgpu::ShaderModule,
    mesh_layout: wgpu::PipelineLayout,
    /// The pass that writes the finished scene to the picture.
    resolve: Resolve,
    /// Gives the pixels nothing solid covers their motion.
    background_motion: wgpu::RenderPipeline,
    /// The view-projection of the last frame drawn.
    prev_view_proj: Cell<Option<glam::Mat4>>,
    /// Camera jitter: the number of the next sample, when it is on.
    jitter: Cell<Option<u32>>,
    /// The last frame's jitter in clip units.
    prev_jitter: Cell<[f32; 2]>,
    /// The target the scene is drawn in, remade when the size changes.
    scene_target: RefCell<Option<SceneTarget>>,
    /// GPU time per pass, where the device can measure it.
    timer: RefCell<Option<crate::timing::GpuTimer>>,
    sky: wgpu::RenderPipeline,
    frame_layout: wgpu::BindGroupLayout,
    material_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// Stand-in for a texture that could not be found or read.
    fallback: GpuTexture,
    /// For materials that name no texture.
    white: GpuTexture,
    /// For materials without a normal map, or whose map is missing.
    flat_normal: GpuTexture,
    frame_buffer: wgpu::Buffer,
    frame_group: wgpu::BindGroup,
    /// Frame uniforms and point lights for each doorway's far side.
    portal_frames: Vec<FrameSlot>,
    /// The sky's eye-following placement, one per pass (main, then each
    /// doorway).
    sky_follow: Vec<wgpu::Buffer>,
    portal_pipelines: crate::portal::PortalPipelines,
    pub(crate) skin_pipeline: crate::skinning::SkinPipeline,
}

/// A model read, packed and bounded on the CPU, ready to be sent to the
/// GPU by [`Renderer::upload`]. Making one needs no GPU, so it can be done
/// on a worker thread.
pub struct PreparedModel {
    sets: Vec<PreparedSet>,
    /// For each mesh given, its instance set (meshes placed nowhere have
    /// none).
    mesh_sets: Vec<Option<usize>>,
    batches: Vec<Prepared>,
    /// Textures found in the renderer's pool instead of being read; they
    /// stay pinned there for as long as this lives.
    _pins: Pins,
    /// The textures the batches name, by lowercase path and colour space.
    files: HashMap<pool::Key, File>,
    /// Point lights that come and go with the model.
    lights: Vec<PointLight>,
    /// What the model's maker attached (see [`PreparedModel::with_payload`]).
    payload: Option<Box<dyn std::any::Any + Send + Sync>>,
    bounds_min: Vec3,
    bounds_max: Vec3,
}

impl PreparedModel {
    /// The same model carrying `payload`, kept with it on the GPU side
    /// ([`Model::payload`]): for example which of its placements belong to
    /// a door that swings.
    pub fn with_payload<T: std::any::Any + Send + Sync>(mut self, payload: T) -> Self {
        self.payload = Some(Box::new(payload));
        self
    }

    /// The same model with `lights` shining while it is drawn (a cell's
    /// placed lights).
    pub fn with_lights(mut self, lights: Vec<PointLight>) -> Self {
        self.lights = lights;
        self
    }

    /// Roughly how many bytes uploading this model sends to the GPU:
    /// its vertices, indices, instance matrices and texture files.
    pub fn byte_size(&self) -> u64 {
        let batches: usize = self
            .batches
            .iter()
            .map(|b| b.vertices.len() + b.indices.len())
            .sum();
        let instances: usize = self.sets.iter().map(|s| s.matrices.len() * 64).sum();
        let files: usize = self
            .files
            .values()
            .map(|f| match f {
                File::Bytes(bytes) => bytes.len(),
                File::Missing | File::Pooled => 0,
            })
            .sum();
        (batches + instances + files) as u64
    }
}

/// A texture a prepared model names.
enum File {
    /// The DDS file, checked to parse.
    Bytes(Vec<u8>),
    /// Not found or not a texture.
    Missing,
    /// Already on the GPU (pinned in the pool until the upload).
    Pooled,
}

/// One mesh's instances: matrices and world-space bounding spheres.
struct PreparedSet {
    matrices: Vec<[f32; 16]>,
    spheres: Vec<[f32; 4]>,
    /// The mesh's own bounding sphere.
    local: [f32; 4],
}

/// A mesh's bounding sphere (`local`: centre and radius in mesh space)
/// where `t` places it.
/// The bounding sphere of a hidden instance: no frustum holds it.
const HIDDEN: [f32; 4] = [0.0, 0.0, 0.0, f32::NEG_INFINITY];

fn place_sphere(t: &glam::Mat4, local: [f32; 4]) -> [f32; 4] {
    let c = t.transform_point3(Vec3::new(local[0], local[1], local[2]));
    let scale = t
        .x_axis
        .truncate()
        .length()
        .max(t.y_axis.truncate().length())
        .max(t.z_axis.truncate().length());
    [c.x, c.y, c.z, local[3] * scale]
}

/// Read and pack meshes that are each drawn at many transforms, and
/// fetch the texture files they name (once per path). No GPU work.
pub fn prepare(meshes: &[MeshInstances<'_>], textures: &mut TextureSource<'_>) -> PreparedModel {
    prepare_sharing(meshes, textures, None)
}

/// As [`prepare`], without reading the texture files that are already on
/// the GPU of the renderer `pooled` comes from
/// ([`Renderer::texture_index`]). The result must be uploaded to that
/// renderer.
pub fn prepare_sharing(
    meshes: &[MeshInstances<'_>],
    textures: &mut TextureSource<'_>,
    pooled: Option<Arc<TextureIndex>>,
) -> PreparedModel {
    let mut pins = Pins::new(pooled);
    let mut sets: Vec<PreparedSet> = Vec::new();
    let mut mesh_sets = Vec::with_capacity(meshes.len());
    let mut prepared: Vec<Prepared> = Vec::new();
    let mut files: HashMap<pool::Key, File> = HashMap::new();
    let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
    for (mesh_index, m) in meshes.iter().enumerate() {
        if m.transforms.is_empty() {
            mesh_sets.push(None);
            continue;
        }
        mesh_sets.push(Some(sets.len()));
        // The mesh's bounding sphere, placed at every instance.
        let (mut mlo, mut mhi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
        for p in m.batches.iter().flat_map(|b| &b.positions) {
            mlo = mlo.min(Vec3::from(*p));
            mhi = mhi.max(Vec3::from(*p));
        }
        let centre = if mlo.x <= mhi.x {
            (mlo + mhi) / 2.0
        } else {
            Vec3::ZERO
        };
        let radius = m
            .batches
            .iter()
            .flat_map(|b| &b.positions)
            .map(|p| Vec3::from(*p).distance(centre))
            .fold(0.0f32, f32::max);
        let local = [centre.x, centre.y, centre.z, radius];
        sets.push(PreparedSet {
            matrices: m.transforms.iter().map(|t| t.to_cols_array()).collect(),
            spheres: m
                .transforms
                .iter()
                .map(|t| place_sphere(t, local))
                .collect(),
            local,
        });
        for (batch_index, b) in m.batches.iter().enumerate() {
            let indices = mesh::pack_indices(b);
            if indices.is_empty() {
                continue;
            }
            let (mut blo, mut bhi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
            for p in &b.positions {
                blo = blo.min(Vec3::from(*p));
                bhi = bhi.max(Vec3::from(*p));
            }
            for t in m.transforms {
                for i in 0..8 {
                    let c = Vec3::new(
                        if i & 1 == 0 { blo.x } else { bhi.x },
                        if i & 2 == 0 { blo.y } else { bhi.y },
                        if i & 4 == 0 { blo.z } else { bhi.z },
                    );
                    let w = t.transform_point3(c);
                    lo = lo.min(w);
                    hi = hi.max(w);
                }
            }
            let mut load = |slot: usize, srgb: bool| -> Option<(String, bool)> {
                let key = (
                    b.material.textures[slot].as_deref()?.to_ascii_lowercase(),
                    srgb,
                );
                files.entry(key.clone()).or_insert_with(|| {
                    if pins.pin(&key) {
                        return File::Pooled;
                    }
                    // Kept only if it reads as a texture.
                    textures(&key.0)
                        .filter(|bytes| fnv_dds::Dds::parse(bytes).is_ok())
                        .map_or(File::Missing, File::Bytes)
                });
                Some(key)
            };
            let (diffuse, normal) = (load(0, true), load(1, false));
            prepared.push(Prepared {
                set: sets.len() - 1,
                origin: (mesh_index, batch_index),
                vertices: mesh::pack_vertices(b),
                indices,
                params: material_params(b),
                diffuse,
                normal,
                blend: b
                    .material
                    .alpha
                    .filter(|a| a.blend())
                    .map(|a| (a.src(), a.dst())),
                phase: match b.material.alpha.filter(|a| a.blend()) {
                    None => Phase::Opaque,
                    Some(_) if b.surface_layer => Phase::Surface,
                    Some(_) => Phase::Blended,
                },
            });
        }
    }
    if prepared.is_empty() {
        (lo, hi) = (Vec3::ZERO, Vec3::ZERO);
    }
    PreparedModel {
        sets,
        mesh_sets,
        batches: prepared,
        _pins: pins,
        files,
        lights: Vec::new(),
        payload: None,
        bounds_min: lo,
        bounds_max: hi,
    }
}

/// Frame uniforms and point lights for one pass, and their bind group.
struct FrameSlot {
    frame: wgpu::Buffer,
    lights: wgpu::Buffer,
    group: wgpu::BindGroup,
}

impl FrameSlot {
    fn new(device: &wgpu::Device, layout: &wgpu::BindGroupLayout) -> Self {
        let frame = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: FRAME_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let lights = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("point lights"),
            size: lights::BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: lights.as_entire_binding(),
                },
            ],
        });
        Self {
            frame,
            lights,
            group,
        }
    }
}

/// Size of `Frame` in frame.wgsl: two matrices and eleven vectors.
const FRAME_BYTES: usize = 64 * 3 + 16 * 12;

impl Renderer {
    /// A renderer on the best drawing path the device supports.
    pub fn new(gpu: Gpu, color_format: wgpu::TextureFormat) -> Self {
        Self::with_path(gpu, color_format, true)
    }

    /// A renderer that uses the GPU-driven path only if `gpu_driven` is
    /// set and the device supports it; otherwise the per-draw path.
    pub fn with_path(gpu: Gpu, color_format: wgpu::TextureFormat, gpu_driven: bool) -> Self {
        let device = &gpu.device;
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("static mesh"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("frame.wgsl"),
                    include_str!("shader.wgsl"),
                    include_str!("material_classic.wgsl")
                )
                .into(),
            ),
        });
        let frame_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("frame"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // The frame's point lights.
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
            ],
        });
        let material_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("material"),
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
                wgpu::BindGroupLayoutEntry {
                    binding: 2,
                    // The vertex stage reads the texture coordinate offset.
                    visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: None,
                    },
                    count: None,
                },
                // Normal map (linear), specular mask in alpha.
                wgpu::BindGroupLayoutEntry {
                    binding: 3,
                    visibility: wgpu::ShaderStages::FRAGMENT,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Float { filterable: true },
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
            ],
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("static mesh"),
            bind_group_layouts: &[Some(&frame_layout), Some(&material_layout)],
            immediate_size: 0,
        });
        let sky_shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("sky"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(include_str!("frame.wgsl"), include_str!("sky.wgsl")).into(),
            ),
        });
        let sky_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[Some(&frame_layout)],
            immediate_size: 0,
        });
        let sky_pipeline = |entry: &'static str, blend: Option<wgpu::BlendState>| {
            device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some(entry),
                layout: Some(&sky_layout),
                vertex: wgpu::VertexState {
                    module: &sky_shader,
                    entry_point: Some("vs_sky"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                primitive: Default::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: gpu.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Always),
                    stencil: stencil_equal(),
                    bias: Default::default(),
                }),
                multisample: Default::default(),
                fragment: Some(wgpu::FragmentState {
                    module: &sky_shader,
                    entry_point: Some(entry),
                    targets: &[
                        Some(wgpu::ColorTargetState {
                            format: SCENE_FORMAT,
                            blend,
                            write_mask: wgpu::ColorWrites::ALL,
                        }),
                        // The sky writes nothing beside its colour.
                        unwritten(EXTRA_FORMATS[0]),
                        unwritten(EXTRA_FORMATS[1]),
                        unwritten(EXTRA_FORMATS[2]),
                    ],
                    compilation_options: Default::default(),
                }),
                multiview_mask: None,
                cache: None,
            })
        };
        let sky = sky_pipeline("fs_sky", None);
        let additive = wgpu::BlendComponent {
            src_factor: wgpu::BlendFactor::One,
            dst_factor: wgpu::BlendFactor::One,
            operation: wgpu::BlendOperation::Add,
        };
        let sun = sky_pipeline(
            "fs_sun",
            Some(wgpu::BlendState {
                color: additive,
                alpha: additive,
            }),
        );
        let opaque = mesh_pipeline(
            device,
            &layout,
            &shader,
            TargetFormats {
                color: SCENE_FORMAT,
                depth: gpu.depth_format,
            },
            None,
            wgpu::CompareFunction::LessEqual,
            mesh::instance_layout(),
        );
        // Sky objects sit behind everything: no depth test or write.
        let cloud_pipeline = mesh_pipeline(
            device,
            &layout,
            &shader,
            TargetFormats {
                color: SCENE_FORMAT,
                depth: gpu.depth_format,
            },
            Some(wgpu::BlendState::ALPHA_BLENDING),
            wgpu::CompareFunction::Always,
            mesh::instance_layout(),
        );
        // The GPU-driven path, where the device has what it needs.
        let driven = gpu
            .texture_array_size
            .filter(|_| gpu_driven)
            .map(|array_size| {
                let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
                    label: Some("static mesh, GPU-driven"),
                    source: wgpu::ShaderSource::Wgsl(
                        // The extension must be enabled before anything else.
                        concat!(
                            "enable wgpu_binding_array;\n",
                            include_str!("frame.wgsl"),
                            include_str!("shader.wgsl"),
                            include_str!("material_bindless.wgsl")
                        )
                        .into(),
                    ),
                });
                let scene_layout = driven::scene_layout(device, array_size);
                let model_layout = driven::model_layout(device);
                let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some("static mesh, GPU-driven"),
                    bind_group_layouts: &[
                        Some(&frame_layout),
                        Some(&scene_layout),
                        Some(&model_layout),
                    ],
                    immediate_size: 0,
                });
                let opaque = mesh_pipeline(
                    device,
                    &layout,
                    &shader,
                    TargetFormats {
                        color: SCENE_FORMAT,
                        depth: gpu.depth_format,
                    },
                    None,
                    wgpu::CompareFunction::LessEqual,
                    mesh::driven_instance_layout(),
                );
                DrivenPath {
                    shader,
                    layout,
                    scene_layout,
                    model_layout,
                    opaque,
                    blend: Default::default(),
                    array_size,
                }
            });
        let textures = TexturePool::new(driven.as_ref().map_or(0, |d| d.array_size));
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("diffuse"),
            address_mode_u: wgpu::AddressMode::Repeat,
            address_mode_v: wgpu::AddressMode::Repeat,
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let fallback = texture::solid(
            device,
            &gpu.queue,
            [200, 200, 200, 255],
            true,
            "missing texture",
        );
        let white = texture::solid(device, &gpu.queue, [255; 4], true, "no texture");
        // Straight up, no specular.
        let flat_normal =
            texture::solid(device, &gpu.queue, [128, 128, 255, 0], false, "flat normal");
        let frame_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("frame"),
            size: FRAME_BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let light_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("point lights"),
            size: lights::BYTES as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let frame_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: &frame_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: frame_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: light_buffer.as_entire_binding(),
                },
            ],
        });
        let skin_pipeline = crate::skinning::SkinPipeline::new(device);
        let portal_frames = (0..crate::portal::MAX_PORTALS)
            .map(|_| FrameSlot::new(device, &frame_layout))
            .collect();
        let sky_follow = (0..=crate::portal::MAX_PORTALS)
            .map(|_| {
                device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("sky placement"),
                    size: 64,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                })
            })
            .collect();
        let mut pass_targets = vec![SCENE_FORMAT];
        pass_targets.extend(EXTRA_FORMATS);
        let portal_pipelines = crate::portal::PortalPipelines::new(
            device,
            &frame_layout,
            gpu.depth_format,
            &pass_targets,
        );
        let resolve = Resolve::new(device, color_format);
        let background_motion =
            crate::resolve::background_motion(device, &frame_layout, gpu.depth_format);
        let timer = crate::timing::GpuTimer::new(device, &gpu.queue);
        Self {
            gpu,
            opaque,
            cloud_pipeline,
            cull_scratch: RefCell::new(Vec::new()),
            indirect_scratch: RefCell::new(Vec::new()),
            cull_indices: RefCell::new(Vec::new()),
            light_buffer,
            light_scratch: RefCell::new(Vec::new()),
            driven,
            clouds: RefCell::new(None),
            sky_dome: RefCell::new(None),
            sun,
            blend_pipelines: Default::default(),
            mesh_shader: shader,
            mesh_layout: layout,
            resolve,
            background_motion,
            prev_view_proj: Cell::new(None),
            jitter: Cell::new(None),
            prev_jitter: Cell::new([0.0; 2]),
            scene_target: RefCell::new(None),
            timer: RefCell::new(timer),
            sky,
            frame_layout,
            material_layout,
            sampler,
            textures,
            scene_group: RefCell::new(None),
            fallback,
            white,
            flat_normal,
            frame_buffer,
            frame_group,
            portal_frames,
            sky_follow,
            portal_pipelines,
            skin_pipeline,
        }
    }

    fn blend_pipeline(&self, src: BlendFactor, dst: BlendFactor) -> Rc<wgpu::RenderPipeline> {
        self.blend_pipelines
            .borrow_mut()
            .entry((src, dst))
            .or_insert_with(|| {
                Rc::new(mesh_pipeline(
                    &self.gpu.device,
                    &self.mesh_layout,
                    &self.mesh_shader,
                    TargetFormats {
                        color: SCENE_FORMAT,
                        depth: self.gpu.depth_format,
                    },
                    Some(blend_state(src, dst)),
                    wgpu::CompareFunction::LessEqual,
                    mesh::instance_layout(),
                ))
            })
            .clone()
    }

    /// Upload a flattened model drawn once, unmoved.
    pub fn load_model(&self, batches: &[Batch], textures: &mut TextureSource<'_>) -> Model {
        self.load_instanced(
            &[MeshInstances {
                batches,
                transforms: &[glam::Mat4::IDENTITY],
            }],
            textures,
        )
    }

    /// Upload meshes that are each drawn at many transforms. Every unique
    /// mesh's vertices go to the GPU once, so a cell with hundreds of
    /// copies of a rock stores the rock once. Textures are uploaded once
    /// per path. Missing or unreadable textures fall back to a neutral
    /// grey. Uses the GPU-driven path where the device supports it.
    pub fn load_instanced(
        &self,
        meshes: &[MeshInstances<'_>],
        textures: &mut TextureSource<'_>,
    ) -> Model {
        self.load(meshes, textures, self.driven.is_some())
    }

    /// As [`Renderer::load_instanced`], always on the per-draw path (which
    /// the sky's own drawing uses).
    fn load_per_draw(&self, batches: &[Batch], textures: &mut TextureSource<'_>) -> Model {
        self.load(
            &[MeshInstances {
                batches,
                transforms: &[glam::Mat4::IDENTITY],
            }],
            textures,
            false,
        )
    }

    fn load(
        &self,
        meshes: &[MeshInstances<'_>],
        textures: &mut TextureSource<'_>,
        gpu_driven: bool,
    ) -> Model {
        self.upload_on(prepare(meshes, textures), gpu_driven)
    }

    /// Send a prepared model to the GPU, on the best path the device
    /// supports.
    pub fn upload(&self, model: PreparedModel) -> Model {
        self.upload_on(model, self.driven.is_some())
    }

    fn upload_on(&self, model: PreparedModel, gpu_driven: bool) -> Model {
        let device = &self.gpu.device;
        let cache: HashMap<pool::Key, Option<Rc<Pooled>>> = model
            .files
            .into_iter()
            .map(|(key, file)| {
                let texture = self.textures.get_or_insert(&key, || {
                    // A pooled file is pinned, so it never gets here.
                    let File::Bytes(bytes) = file else {
                        return None;
                    };
                    let dds = fnv_dds::Dds::parse(&bytes).ok()?;
                    Some(texture::upload(
                        device,
                        &self.gpu.queue,
                        self.gpu.bc_textures,
                        &dds,
                        key.1,
                        if key.1 { "diffuse" } else { "normal" },
                    ))
                });
                (key, texture)
            })
            .collect();
        let mut sets: Vec<InstanceSet> = model
            .sets
            .into_iter()
            .map(|set| InstanceSet {
                buffer: None,
                first_visible: Cell::new(0),
                visible: Cell::new(set.matrices.len() as u32),
                holds_all: Cell::new(true),
                matrices: RefCell::new(set.matrices),
                spheres: RefCell::new(set.spheres),
                local: set.local,
                hidden: RefCell::new(Vec::new()),
            })
            .collect();
        let prepared = model.batches;
        let driven = match &self.driven {
            Some(path) if gpu_driven => self.finish_driven(path, &sets, &prepared, &cache),
            _ => None,
        };
        let items = if driven.is_some() {
            Vec::new()
        } else {
            self.finish_per_draw(&mut sets, &prepared, &cache)
        };
        Model {
            items,
            driven,
            _textures: cache.into_values().flatten().collect(),
            sets,
            mesh_sets: model.mesh_sets,
            payload: model.payload,
            drawn: Cell::new(ModelStats::default()),
            lights: model.lights,
            bounds_min: model.bounds_min,
            bounds_max: model.bounds_max,
        }
    }

    /// The texture view a batch's diffuse slot uses.
    fn diffuse_view<'a>(
        &'a self,
        key: &Option<(String, bool)>,
        cache: &'a HashMap<pool::Key, Option<Rc<Pooled>>>,
    ) -> &'a wgpu::TextureView {
        match (key, key.as_ref().and_then(|k| cache.get(k)?.as_ref())) {
            (Some(_), Some(t)) => t.view().unwrap_or(&self.fallback.view),
            (Some(_), None) => &self.fallback.view,
            (None, _) => &self.white.view,
        }
    }

    /// The texture view a batch's normal map slot uses.
    fn normal_view<'a>(
        &'a self,
        key: &Option<(String, bool)>,
        cache: &'a HashMap<pool::Key, Option<Rc<Pooled>>>,
    ) -> &'a wgpu::TextureView {
        key.as_ref()
            .and_then(|k| cache.get(k)?.as_ref())
            .and_then(|t| t.view())
            .unwrap_or(&self.flat_normal.view)
    }

    /// Per-draw path: buffers and a bind group for every batch, and an
    /// instance buffer for every mesh.
    fn finish_per_draw(
        &self,
        sets: &mut [InstanceSet],
        prepared: &[Prepared],
        cache: &HashMap<pool::Key, Option<Rc<Pooled>>>,
    ) -> Vec<DrawItem> {
        let device = &self.gpu.device;
        for set in sets.iter_mut() {
            let matrices: Vec<u8> = set
                .matrices
                .borrow()
                .iter()
                .flatten()
                .flat_map(|v| v.to_le_bytes())
                .collect();
            set.buffer = Some(Rc::new(device.create_buffer_init(
                &wgpu::util::BufferInitDescriptor {
                    label: Some("instances"),
                    contents: &matrices,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                },
            )));
        }
        let mut items = Vec::with_capacity(prepared.len());
        for p in prepared {
            let Some(instances) = sets[p.set].buffer.clone() else {
                continue;
            };
            let material_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("material"),
                contents: &floats_to_bytes(&p.params),
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            });
            let material = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("material"),
                layout: &self.material_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(
                            self.diffuse_view(&p.diffuse, cache),
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: material_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(
                            self.normal_view(&p.normal, cache),
                        ),
                    },
                ],
            });
            items.push(DrawItem {
                vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("vertices"),
                    contents: &p.vertices,
                    usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
                }),
                origin: p.origin,
                vertex_count: (p.vertices.len() as u64 / mesh::VERTEX_STRIDE) as u32,
                index_count: (p.indices.len() / 4) as u32,
                indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("indices"),
                    contents: &p.indices,
                    usage: wgpu::BufferUsages::INDEX,
                }),
                instances,
                set: p.set,
                material,
                material_buffer,
                params: p.params,
                blend: p.blend.map(|(src, dst)| self.blend_pipeline(src, dst)),
                phase: p.phase,
            });
        }
        items
    }

    /// GPU-driven path: one vertex, index, material, instance and command
    /// buffer for the whole model. `None` (use the per-draw path) if one
    /// of its textures has no place in the scene's array (the array is
    /// full).
    fn finish_driven(
        &self,
        path: &DrivenPath,
        sets: &[InstanceSet],
        prepared: &[Prepared],
        cache: &HashMap<pool::Key, Option<Rc<Pooled>>>,
    ) -> Option<DrivenModel> {
        let device = &self.gpu.device;
        let pooled = |key: &Option<pool::Key>| key.as_ref().and_then(|k| cache.get(k)?.as_ref());
        // Phase by phase, each in model order: the order the per-draw path
        // draws in.
        let order = PHASES
            .iter()
            .flat_map(|phase| (0..prepared.len()).filter(move |i| prepared[*i].phase == *phase));
        let (mut vertices, mut indices) = (Vec::new(), Vec::new());
        let mut materials = Vec::with_capacity(prepared.len() * driven::MATERIAL_BYTES);
        let mut batches = Vec::with_capacity(prepared.len());
        let mut runs: Vec<Run> = Vec::new();
        let mut last_run = None;
        let mut total_instances = 0u64;
        for i in order {
            let p = &prepared[i];
            let textures = [
                match (&p.diffuse, pooled(&p.diffuse)) {
                    (_, Some(t)) => t.slot?,
                    (Some(_), None) => pool::SLOT_FALLBACK,
                    (None, None) => pool::SLOT_WHITE,
                },
                match pooled(&p.normal) {
                    Some(t) => t.slot?,
                    None => pool::SLOT_FLAT_NORMAL,
                },
            ];
            materials.extend_from_slice(&floats_to_bytes(&p.params));
            for index in [textures[0], textures[1], 0, 0] {
                materials.extend_from_slice(&index.to_le_bytes());
            }
            batches.push(DrivenBatch {
                set: p.set,
                origin: p.origin,
                vertex_count: (p.vertices.len() as u64 / mesh::VERTEX_STRIDE) as u32,
                index_count: (p.indices.len() / 4) as u32,
                first_index: (indices.len() / 4) as u32,
                base_vertex: (vertices.len() as u64 / mesh::VERTEX_STRIDE) as i32,
                material: batches.len() as u32,
            });
            vertices.extend_from_slice(&p.vertices);
            indices.extend_from_slice(&p.indices);
            total_instances += sets[p.set].matrices.borrow().len() as u64;
            match runs.last_mut() {
                Some(run) if last_run == Some((p.phase, p.blend)) => run.count += 1,
                _ => runs.push(Run {
                    phase: p.phase,
                    pipeline: p
                        .blend
                        .map(|(src, dst)| self.driven_blend_pipeline(path, src, dst)),
                    first: batches.len() as u32 - 1,
                    count: 1,
                }),
            }
            last_run = Some((p.phase, p.blend));
        }
        if batches.is_empty() {
            return None;
        }
        let material_buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("materials"),
            contents: &materials,
            usage: wgpu::BufferUsages::STORAGE,
        });
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("materials"),
            layout: &path.model_layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: material_buffer.as_entire_binding(),
            }],
        });
        Some(DrivenModel {
            vertices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("vertices"),
                contents: &vertices,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::STORAGE,
            }),
            indices: device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("indices"),
                contents: &indices,
                usage: wgpu::BufferUsages::INDEX,
            }),
            instances: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("instances in view"),
                size: total_instances.max(1) * driven::INSTANCE_STRIDE,
                usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            indirect: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("draw commands"),
                size: batches.len() as u64 * driven::INDIRECT_BYTES,
                usage: wgpu::BufferUsages::INDIRECT | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            group,
            batches,
            runs,
        })
    }

    fn driven_blend_pipeline(
        &self,
        path: &DrivenPath,
        src: BlendFactor,
        dst: BlendFactor,
    ) -> Rc<wgpu::RenderPipeline> {
        path.blend
            .borrow_mut()
            .entry((src, dst))
            .or_insert_with(|| {
                Rc::new(mesh_pipeline(
                    &self.gpu.device,
                    &path.layout,
                    &path.shader,
                    TargetFormats {
                        color: SCENE_FORMAT,
                        depth: self.gpu.depth_format,
                    },
                    Some(blend_state(src, dst)),
                    wgpu::CompareFunction::LessEqual,
                    mesh::driven_instance_layout(),
                ))
            })
            .clone()
    }

    /// Set the cloud layer geometry: `layers[i]` is layer `i`, carrying its
    /// texture in the diffuse slot. The game's `Clouds.nif` has the cloud
    /// dome, two horizon layers and a lower layer as its geometry children,
    /// matched to the weather's four cloud textures in order. An empty
    /// slice removes the clouds.
    pub fn set_clouds(&self, layers: &[Batch], textures: &mut TextureSource<'_>) {
        // The sky shader uses only the vertex alpha (the fade towards the
        // edges); the shipped mesh's vertex colours are red, unused.
        let layers: Vec<Batch> = layers
            .iter()
            .map(|b| {
                let mut b = b.clone();
                for c in &mut b.colors {
                    c[..3].fill(1.0);
                }
                b
            })
            .collect();
        let mut model = (!layers.is_empty()).then(|| self.load_per_draw(&layers, textures));
        if let Some(m) = &mut model {
            for item in &mut m.items {
                // Unlit, no fog, colour from the layer each frame.
                item.params[2] = 1.0;
                item.params[14] = 1.0;
            }
        }
        *self.clouds.borrow_mut() = model;
    }

    /// Set the sky dome geometry (the game's `meshes\\sky\\atmosphere.nif`).
    /// Its vertex colours are weights, not colours: red for the horizon
    /// colour, green for sky-lower, blue for sky-upper (they need not sum
    /// to 1: the shipped dome darkens towards the zenith), and alpha fades
    /// the dome out below the horizon, where the background shows. With no
    /// dome set, the sky is an analytic gradient. An empty slice removes it.
    pub fn set_sky_dome(&self, dome: &[Batch]) {
        let mut model = (!dome.is_empty()).then(|| self.load_per_draw(dome, &mut |_| None));
        if let Some(m) = &mut model {
            for item in &mut m.items {
                // Unlit, no fog, colour from the frame's sky colours.
                item.params[2] = 1.0;
                item.params[14] = 1.0;
                item.params[15] = 1.0;
            }
        }
        *self.sky_dome.borrow_mut() = model;
    }

    /// Draw sky geometry around the camera, behind the scene. `adjust`
    /// edits each item's material values for this frame, or returns false
    /// to skip the item.
    /// The sky of `light`, if it has one: the dome (or, without one, the
    /// gradient), the sun, the clouds. `pass_index`: 0 for the main pass,
    /// k for doorway k (each has its own copy of the eye-following
    /// placement), whose frame uniforms are `group`.
    fn draw_sky(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pass_index: usize,
        eye: Vec3,
        light: &Lighting,
        group: &wgpu::BindGroup,
    ) {
        let Some(sky) = &light.sky else { return };
        let follow = &self.sky_follow[pass_index];
        let dome = self.sky_dome.borrow();
        match dome.as_ref() {
            Some(model) => {
                self.draw_sky_items(pass, eye, follow, model, &|_, _| true);
                pass.set_pipeline(&self.sun);
            }
            None => pass.set_pipeline(&self.sky),
        }
        pass.set_bind_group(0, group, &[]);
        pass.draw(0..3, 0..1);
        if let Some(model) = self.clouds.borrow().as_ref() {
            self.draw_sky_items(pass, eye, follow, model, &|i, params| {
                let Some(layer) = sky.clouds.get(i).filter(|l| l.color != Vec3::ZERO) else {
                    return false;
                };
                params[8..11].copy_from_slice(&layer.color.to_array());
                params[12..14].copy_from_slice(&layer.scroll.to_array());
                true
            });
        }
    }

    fn draw_sky_items(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        eye: Vec3,
        follow_buffer: &wgpu::Buffer,
        model: &Model,
        adjust: &dyn Fn(usize, &mut [f32; MATERIAL_FLOATS]) -> bool,
    ) {
        // Centred on the eye; size does not matter with depth off, as long
        // as it stays inside the far plane.
        let follow = glam::Mat4::from_translation(eye);
        let mut matrix = [0u8; 64];
        for (dst, v) in matrix
            .as_chunks_mut::<4>()
            .0
            .iter_mut()
            .zip(follow.to_cols_array())
        {
            *dst = v.to_le_bytes();
        }
        self.gpu.queue.write_buffer(follow_buffer, 0, &matrix);
        pass.set_pipeline(&self.cloud_pipeline);
        for (i, item) in model.items.iter().enumerate() {
            let mut params = item.params;
            if !adjust(i, &mut params) {
                continue;
            }
            let mut bytes = [0u8; MATERIAL_FLOATS * 4];
            for (dst, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(params) {
                *dst = v.to_le_bytes();
            }
            self.gpu
                .queue
                .write_buffer(&item.material_buffer, 0, &bytes);
            pass.set_bind_group(1, &item.material, &[]);
            pass.set_vertex_buffer(0, item.vertices.slice(..));
            pass.set_vertex_buffer(1, follow_buffer.slice(..));
            pass.set_index_buffer(item.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..item.index_count, 0, 0..1);
        }
    }

    fn write_frame(&self, camera: &dyn Camera, size: (u32, u32), light: &Lighting) {
        // This frame's sub-pixel offset, in clip units (a pixel is 2 / size).
        let (jitter, jitter_before) = match self.jitter.get() {
            Some(index) => {
                let offset = crate::resolve::jitter_offset(index);
                self.jitter.set(Some(index.wrapping_add(1)));
                let clip = [
                    2.0 * offset[0] / size.0 as f32,
                    2.0 * offset[1] / size.1 as f32,
                ];
                (clip, self.prev_jitter.replace(clip))
            }
            None => ([0.0; 2], self.prev_jitter.replace([0.0; 2])),
        };
        let view_proj = glam::Mat4::from_translation(Vec3::new(jitter[0], jitter[1], 0.0))
            * camera.view_projection(size.0 as f32 / size.1 as f32);
        // The frame before, for motion vectors; this one if there is none.
        let prev_view_proj = self
            .prev_view_proj
            .replace(Some(view_proj))
            .unwrap_or(view_proj);
        let bytes = frame_bytes(
            &view_proj,
            &prev_view_proj,
            camera.position(),
            light,
            [jitter, jitter_before],
        );
        self.gpu.queue.write_buffer(&self.frame_buffer, 0, &bytes);
    }

    /// The sub-pixel offset this frame is drawn with, as a clip-space
    /// translation (identity without jitter).
    fn jitter_matrix(&self) -> glam::Mat4 {
        let j = self.prev_jitter.get();
        glam::Mat4::from_translation(Vec3::new(j[0], j[1], 0.0))
    }
}

/// The frame uniforms (`Frame` in frame.wgsl) for a camera and lighting.
/// `jitter`: this frame's and the last frame's sub-pixel offsets.
fn frame_bytes(
    view_proj: &glam::Mat4,
    prev_view_proj: &glam::Mat4,
    eye: Vec3,
    light: &Lighting,
    jitter: [[f32; 2]; 2],
) -> [u8; FRAME_BYTES] {
    let [jitter, jitter_before] = jitter;
    {
        let (fog_color, fog_near, fog_far, fog_power, fog_on) = match light.fog {
            Some(f) if f.power > 0.0 => (f.color, f.near, f.far, f.power, 1.0),
            Some(f) => (f.color, f.near, f.far, 1.0, 1.0),
            None => (Vec3::ZERO, 0.0, 1.0, 1.0, 0.0),
        };
        let (sky, sky_on) = match light.sky {
            Some(s) => (s, 1.0),
            None => (
                Sky {
                    upper: Vec3::ZERO,
                    lower: Vec3::ZERO,
                    horizon: Vec3::ZERO,
                    sun: Vec3::ZERO,
                    to_sun: Vec3::Z,
                    clouds: Default::default(),
                },
                0.0,
            ),
        };
        let vectors = [
            light.direction.extend(0.0),
            light.color.extend(1.0),
            light.ambient.extend(1.0),
            fog_color.extend(fog_on),
            glam::Vec4::new(fog_near, fog_far, fog_power, 0.0),
            eye.extend(1.0),
            sky.upper.extend(1.0),
            sky.lower.extend(1.0),
            sky.horizon.extend(sky_on),
            sky.sun.extend(1.0),
            sky.to_sun.normalize_or(Vec3::Z).extend(0.0),
        ];
        let floats = view_proj
            .to_cols_array()
            .into_iter()
            .chain(view_proj.inverse().to_cols_array())
            .chain(prev_view_proj.to_cols_array())
            .chain(vectors.iter().flat_map(|v| v.to_array()))
            .chain([jitter[0], jitter[1], jitter_before[0], jitter_before[1]]);
        // Fixed-size staging: no allocation per frame.
        let mut bytes = [0u8; FRAME_BYTES];
        for (dst, v) in bytes.as_chunks_mut::<4>().0.iter_mut().zip(floats) {
            *dst = v.to_le_bytes();
        }
        bytes
    }
}

impl Renderer {
    /// Send the point lights of `models` that matter most to a camera at
    /// `eye` to the shaders: the nearest, counting from the edge of each
    /// light's reach, up to [`lights::MAX_POINT_LIGHTS`], with the screen tiles
    /// each can touch ([`crate::lights`]).
    fn write_lights(
        &self,
        buffer: &wgpu::Buffer,
        models: &[&Model],
        eye: Vec3,
        view_proj: &glam::Mat4,
        size: (u32, u32),
    ) {
        let mut nearest = self.light_scratch.borrow_mut();
        nearest.clear();
        for light in models.iter().flat_map(|m| &m.lights) {
            nearest.push((light.position.distance(eye) - light.radius, *light));
        }
        nearest.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        // Fixed-size staging: no allocation per frame.
        let mut bytes = [0u8; lights::BYTES];
        lights::pack(nearest.iter().map(|(_, l)| *l), view_proj, size, &mut bytes);
        self.gpu.queue.write_buffer(buffer, 0, &bytes);
    }

    /// Work out which instances of `model` are in view and send them to
    /// the GPU. Per-draw path: each mesh's instances in view go to the
    /// front of its instance buffer (a mesh that is wholly in view keeps
    /// its buffer as it is). GPU-driven path: the instances in view of
    /// every batch go into the model's one instance buffer, with one draw
    /// command per batch.
    fn cull(&self, model: &Model, view_projection: &glam::Mat4) {
        let planes = frustum_planes(view_projection);
        let mut in_view = self.cull_indices.borrow_mut();
        in_view.clear();
        for set in &model.sets {
            set.first_visible.set(in_view.len() as u32);
            for (i, sphere) in set.spheres.borrow().iter().enumerate() {
                if sphere_in_frustum(&planes, sphere) {
                    in_view.push(i as u32);
                }
            }
            set.visible
                .set(in_view.len() as u32 - set.first_visible.get());
        }
        let visible_of = |set: &InstanceSet| {
            let first = set.first_visible.get() as usize;
            &in_view[first..first + set.visible.get() as usize]
        };
        let mut scratch = self.cull_scratch.borrow_mut();
        match &model.driven {
            None => {
                for set in &model.sets {
                    let visible = visible_of(set);
                    let matrices = set.matrices.borrow();
                    let all = visible.len() == matrices.len();
                    let Some(buffer) = &set.buffer else { continue };
                    if visible.is_empty() || (all && set.holds_all.get()) {
                        continue;
                    }
                    scratch.clear();
                    for &i in visible {
                        scratch.extend(matrices[i as usize].iter().flat_map(|v| v.to_le_bytes()));
                    }
                    self.gpu.queue.write_buffer(buffer, 0, &scratch);
                    set.holds_all.set(all);
                }
            }
            Some(d) => {
                let mut commands = self.indirect_scratch.borrow_mut();
                scratch.clear();
                commands.clear();
                let mut first_instance = 0u32;
                for batch in &d.batches {
                    let set = &model.sets[batch.set];
                    let visible = visible_of(set);
                    let matrices = set.matrices.borrow();
                    for &i in visible {
                        scratch.extend(matrices[i as usize].iter().flat_map(|v| v.to_le_bytes()));
                        scratch.extend_from_slice(&batch.material.to_le_bytes());
                    }
                    for word in [
                        batch.index_count,
                        visible.len() as u32,
                        batch.first_index,
                        batch.base_vertex as u32,
                        first_instance,
                    ] {
                        commands.extend_from_slice(&word.to_le_bytes());
                    }
                    first_instance += visible.len() as u32;
                }
                if !scratch.is_empty() {
                    self.gpu.queue.write_buffer(&d.instances, 0, &scratch);
                }
                self.gpu.queue.write_buffer(&d.indirect, 0, &commands);
            }
        }
        let mut drawn = ModelStats::default();
        for (set, index_count) in model.batch_sizes() {
            let visible = model.sets[set].visible.get() as u64;
            drawn.draws += (visible > 0) as usize;
            drawn.instances += visible;
            drawn.triangles += index_count as u64 / 3 * visible;
        }
        model.drawn.set(drawn);
    }

    /// Record drawing `model` into `target`.
    pub fn draw(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target<'_>,
        model: &Model,
        camera: &dyn Camera,
        light: &Lighting,
    ) {
        self.draw_scene(encoder, target, &[model], camera, light);
    }

    /// Record drawing several models into `target` in one pass, as one
    /// scene: everything opaque from every model first, then every
    /// surface layer (terrain texture layers), then everything else that
    /// is blended. So a see-through surface of one model shows the solid
    /// parts and the ground of the others behind it.
    pub fn draw_scene(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target<'_>,
        models: &[&Model],
        camera: &dyn Camera,
        light: &Lighting,
    ) {
        self.draw_scene_through(encoder, target, models, camera, light, &[]);
    }

    /// As [`Renderer::draw_scene`], and the far side of each doorway in
    /// `portals` (at most [`crate::portal::MAX_PORTALS`]) drawn through
    /// its opening (see [`crate::portal`]).
    pub fn draw_scene_through(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        target: &Target<'_>,
        models: &[&Model],
        camera: &dyn Camera,
        light: &Lighting,
        portals: &[crate::portal::Portal<'_>],
    ) {
        let cleared = |view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        };
        self.gpu_mark(encoder, "start");
        let size = (target.size.0.max(1), target.size.1.max(1));
        let (aspect, clear) = (size.0 as f32 / size.1 as f32, target.clear);
        let (output, depth) = (target.color, target.depth);
        // The scene is drawn in its own target and resolved at the end.
        let mut scene_target = self.scene_target.borrow_mut();
        if scene_target.as_ref().is_none_or(|t| t.size != size) {
            *scene_target = Some(self.resolve.target(&self.gpu.device, size));
        }
        let Some(scene) = scene_target.as_ref() else {
            return;
        };
        self.write_frame(camera, size, light);
        let view_projection = camera.view_projection(aspect);
        self.write_lights(
            &self.light_buffer,
            models,
            camera.position(),
            &view_projection,
            size,
        );
        for model in models {
            self.cull(model, &view_projection);
        }
        // Each doorway's far side: its own frame, lights and culling.
        let (view, projection) = (camera.view(), camera.projection(aspect));
        let jittered = self.jitter_matrix();
        let jitter = self.prev_jitter.get();
        let mut shown = [false; crate::portal::MAX_PORTALS];
        let mut openings = [0u8; 12 * 6 * crate::portal::MAX_PORTALS];
        for (k, portal) in portals.iter().take(crate::portal::MAX_PORTALS).enumerate() {
            let Some(far) = portal.far_view_projection(view, projection) else {
                continue;
            };
            let far = jittered * far;
            let slot = &self.portal_frames[k];
            let eye = portal.link.transform_point3(camera.position());
            let bytes = frame_bytes(&far, &far, eye, &portal.light, [jitter, jitter]);
            self.gpu.queue.write_buffer(&slot.frame, 0, &bytes);
            self.write_lights(&slot.lights, &portal.models, eye, &far, size);
            for model in &portal.models {
                self.cull(model, &far);
            }
            for (i, corner) in portal.triangles().iter().enumerate() {
                for (j, v) in corner.to_array().iter().enumerate() {
                    let at = (k * 6 + i) * 12 + j * 4;
                    openings[at..at + 4].copy_from_slice(&v.to_le_bytes());
                }
            }
            shown[k] = true;
        }
        if shown.contains(&true) {
            self.gpu
                .queue
                .write_buffer(&self.portal_pipelines.vertices, 0, &openings);
        }
        self.refresh_scene_group();
        let scene_group = self.scene_group.borrow();
        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("model"),
            color_attachments: &[
                Some(wgpu::RenderPassColorAttachment {
                    view: &scene.view,
                    depth_slice: None,
                    resolve_target: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(clear),
                        store: wgpu::StoreOp::Store,
                    },
                }),
                cleared(&scene.extras[0].1),
                cleared(&scene.extras[1].1),
                cleared(&scene.extras[2].1),
            ],
            depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                view: depth,
                depth_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(1.0),
                    store: wgpu::StoreOp::Store,
                }),
                stencil_ops: Some(wgpu::Operations {
                    load: wgpu::LoadOp::Clear(0),
                    store: wgpu::StoreOp::Store,
                }),
            }),
            timestamp_writes: None,
            occlusion_query_set: None,
            multiview_mask: None,
        });
        pass.set_bind_group(0, &self.frame_group, &[]);
        self.draw_sky(&mut pass, 0, camera.position(), light, &self.frame_group);
        if let Some(group) = scene_group.as_ref() {
            pass.set_bind_group(1, group, &[]);
        }
        for phase in PHASES {
            for model in models {
                self.draw_phase(&mut pass, model, phase);
            }
        }
        // Last: motion for what is still at the far depth.
        pass.set_pipeline(&self.background_motion);
        pass.set_bind_group(0, &self.frame_group, &[]);
        pass.draw(0..3, 0..1);
        // Then the doorways: mark each visible opening with its number,
        // clear the depth there, and draw the far side where it is marked.
        for (k, portal) in portals.iter().enumerate() {
            if !shown.get(k).copied().unwrap_or(false) {
                continue;
            }
            let number = k as u32 + 1;
            let vertices = (k as u32 * 6)..(k as u32 * 6 + 6);
            pass.set_stencil_reference(number);
            pass.set_bind_group(0, &self.frame_group, &[]);
            pass.set_vertex_buffer(0, self.portal_pipelines.vertices.slice(..));
            pass.set_pipeline(&self.portal_pipelines.mark);
            pass.draw(vertices.clone(), 0..1);
            pass.set_pipeline(&self.portal_pipelines.punch);
            pass.draw(vertices, 0..1);
            let slot = &self.portal_frames[k];
            pass.set_bind_group(0, &slot.group, &[]);
            let eye = portal.link.transform_point3(camera.position());
            self.draw_sky(&mut pass, k + 1, eye, &portal.light, &slot.group);
            if let Some(group) = scene_group.as_ref() {
                pass.set_bind_group(1, group, &[]);
            }
            for phase in PHASES {
                for model in &portal.models {
                    self.draw_phase(&mut pass, model, phase);
                }
            }
        }
        drop(pass);
        self.gpu_mark(encoder, "scene");
        self.resolve.draw(encoder, scene, output);
        self.gpu_mark(encoder, "resolve");
    }

    /// Bring the scene's texture array up to date with the pool, if a
    /// texture arrived or left since the last frame.
    fn refresh_scene_group(&self) {
        self.textures.sweep();
        let Some(path) = &self.driven else { return };
        let group = self.textures.rebuild(
            [
                &self.white.view,
                &self.fallback.view,
                &self.flat_normal.view,
            ],
            |views| {
                self.gpu
                    .device
                    .create_bind_group(&wgpu::BindGroupDescriptor {
                        label: Some("scene textures"),
                        layout: &path.scene_layout,
                        entries: &[
                            wgpu::BindGroupEntry {
                                binding: 0,
                                resource: wgpu::BindingResource::TextureViewArray(views),
                            },
                            wgpu::BindGroupEntry {
                                binding: 1,
                                resource: wgpu::BindingResource::Sampler(&self.sampler),
                            },
                        ],
                    })
            },
        );
        if let Some(group) = group {
            *self.scene_group.borrow_mut() = Some(group);
        }
    }

    /// Which texture files are on the GPU, for loading threads
    /// ([`prepare_sharing`]).
    pub fn texture_index(&self) -> Arc<TextureIndex> {
        self.textures.index()
    }

    /// Turn camera jitter on or off (off at the start). With it on, every
    /// frame is drawn shifted by a different fraction of a pixel
    /// ([`crate::resolve::jitter_offset`]), which is what temporal
    /// anti-aliasing and DLSS gather detail from; without such a pass the
    /// picture only shimmers, so it stays off until one is in use. Motion
    /// vectors do not include the shift.
    pub fn set_jitter(&self, on: bool) {
        self.jitter.set(on.then_some(0));
    }

    /// Forget the frame before: the next frame's motion vectors are zero.
    /// For a change of scene (through a door, a fast travel, a new view)
    /// where "where was this the frame before" has no meaning.
    pub fn reset_history(&self) {
        self.prev_view_proj.set(None);
    }

    /// The motion vectors of the last frame drawn, one per pixel in rows
    /// from the top: how far the surface there moved on screen since the
    /// frame before, in screen widths (x, to the right) and heights (y,
    /// down). Zero where nothing solid was drawn. Reads the target back
    /// from the GPU: for tests and debugging views, not for every frame.
    pub fn read_motion(&self) -> Vec<[f32; 2]> {
        let half = |b: &[u8]| crate::resolve::half_to_f32(u16::from_le_bytes([b[0], b[1]]));
        self.read_extra(Extra::Motion)
            .chunks_exact(4)
            .map(|texel| [half(&texel[..2]), half(&texel[2..])])
            .collect()
    }

    /// One of the last frame's extra targets as an RGBA8 picture (rows
    /// from the top), for looking at: normals and surface colours as they
    /// are stored; motion as a colour around mid-grey, one full step of
    /// red or green per `1 / motion_scale` of the screen. Reads the
    /// target back from the GPU.
    pub fn extra_to_rgba(&self, which: Extra, motion_scale: f32) -> Vec<u8> {
        match which {
            Extra::Normals | Extra::Albedo => self.read_extra(which),
            Extra::Motion => self
                .read_motion()
                .iter()
                .flat_map(|m| {
                    let shade =
                        |v: f32| ((0.5 + v * motion_scale * 0.5).clamp(0.0, 1.0) * 255.0) as u8;
                    [shade(m[0]), shade(m[1]), 128, 255]
                })
                .collect(),
        }
    }

    /// The bytes of one extra target of the last frame, four per pixel,
    /// rows from the top. Empty before any frame was drawn.
    fn read_extra(&self, which: Extra) -> Vec<u8> {
        let scene = self.scene_target.borrow();
        let Some(scene) = scene.as_ref() else {
            return Vec::new();
        };
        let (width, height) = scene.size;
        let device = &self.gpu.device;
        // Every extra format has four bytes per pixel.
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("extra readback"),
            size: row as u64 * height as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            scene.extras[which as usize].0.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let slice = buffer.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let Ok(data) = slice.get_mapped_range() else {
            return Vec::new();
        };
        let mut bytes = Vec::with_capacity((width * height * 4) as usize);
        for line in data.chunks_exact(row as usize) {
            bytes.extend_from_slice(&line[..(width * 4) as usize]);
        }
        bytes
    }

    /// Number of texture files on the GPU now, each counted once however
    /// many models use it.
    pub fn texture_count(&self) -> usize {
        self.textures.len()
    }

    /// Draw a model's batches of one phase (in model order) into an open
    /// pass.
    fn draw_phase(&self, pass: &mut wgpu::RenderPass<'_>, model: &Model, phase: Phase) {
        if let (Some(d), Some(path)) = (&model.driven, &self.driven) {
            // The model's buffers are bound once (the scene's textures
            // already are); each run of batches that share a pipeline is
            // one multi-draw.
            let mut bound = false;
            for run in d.runs.iter().filter(|r| r.phase == phase) {
                if !bound {
                    pass.set_bind_group(2, &d.group, &[]);
                    pass.set_vertex_buffer(0, d.vertices.slice(..));
                    pass.set_vertex_buffer(1, d.instances.slice(..));
                    pass.set_index_buffer(d.indices.slice(..), wgpu::IndexFormat::Uint32);
                    bound = true;
                }
                pass.set_pipeline(run.pipeline.as_deref().unwrap_or(&path.opaque));
                pass.multi_draw_indexed_indirect(
                    &d.indirect,
                    run.first as u64 * driven::INDIRECT_BYTES,
                    run.count,
                );
            }
            return;
        }
        if phase == Phase::Opaque {
            pass.set_pipeline(&self.opaque);
        }
        let mut current: Option<&Rc<wgpu::RenderPipeline>> = None;
        for item in model.items.iter().filter(|i| i.phase == phase) {
            if let Some(p) = &item.blend {
                if !current.is_some_and(|c| Rc::ptr_eq(c, p)) {
                    pass.set_pipeline(p);
                    current = Some(p);
                }
            }
            let visible = model.sets[item.set].visible.get();
            if visible == 0 {
                continue;
            }
            pass.set_bind_group(1, &item.material, &[]);
            pass.set_vertex_buffer(0, item.vertices.slice(..));
            pass.set_vertex_buffer(1, item.instances.slice(..));
            pass.set_index_buffer(item.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..item.index_count, 0, 0..visible);
        }
    }

    pub fn depth_target(&self, width: u32, height: u32) -> wgpu::TextureView {
        self.gpu
            .device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("depth"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: self.gpu.depth_format,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
                view_formats: &[],
            })
            .create_view(&Default::default())
    }

    /// Make an offscreen target of this size.
    pub fn offscreen(&self, width: u32, height: u32) -> Offscreen {
        let color = self.gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("offscreen"),
            size: wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: COLOR_FORMAT,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        Offscreen {
            view: color.create_view(&Default::default()),
            depth: self.depth_target(width, height),
            color,
            width,
            height,
        }
    }

    /// Record one frame into an offscreen target.
    fn encode_offscreen(
        &self,
        target: &Offscreen,
        models: &[&Model],
        camera: &dyn Camera,
        light: &Lighting,
        portals: &[crate::portal::Portal<'_>],
    ) -> wgpu::CommandEncoder {
        let mut encoder = self.gpu.device.create_command_encoder(&Default::default());
        let b = light.background;
        let t = Target {
            color: &target.view,
            depth: &target.depth,
            size: (target.width, target.height),
            clear: wgpu::Color {
                r: b.x as f64,
                g: b.y as f64,
                b: b.z as f64,
                a: 1.0,
            },
        };
        self.draw_scene_through(&mut encoder, &t, models, camera, light, portals);
        encoder
    }

    /// Draw one frame offscreen and wait until the GPU has finished it,
    /// so the time this call takes is the whole cost of the frame. Returns
    /// how long this thread spent preparing and submitting the frame; the
    /// rest of the call is waiting for the GPU.
    pub fn render_offscreen(
        &self,
        target: &Offscreen,
        model: &Model,
        camera: &dyn Camera,
        light: &Lighting,
    ) -> std::time::Duration {
        self.render_scene_offscreen(target, &[model], camera, light)
    }

    /// As [`Renderer::render_offscreen`], for several models drawn as one
    /// scene.
    pub fn render_scene_offscreen(
        &self,
        target: &Offscreen,
        models: &[&Model],
        camera: &dyn Camera,
        light: &Lighting,
    ) -> std::time::Duration {
        let start = std::time::Instant::now();
        let encoder = self.encode_offscreen(target, models, camera, light, &[]);
        self.gpu.queue.submit([encoder.finish()]);
        let prepared = start.elapsed();
        let _ = self.gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        prepared
    }

    /// Render offscreen and read the image back as RGBA8 (rows top to bottom).
    pub fn render_to_rgba(
        &self,
        model: &Model,
        camera: &dyn Camera,
        width: u32,
        height: u32,
        light: &Lighting,
    ) -> Vec<u8> {
        self.render_scene_to_rgba(&[model], camera, width, height, light)
    }

    /// As [`Renderer::render_to_rgba`], for several models drawn as one
    /// scene.
    pub fn render_scene_to_rgba(
        &self,
        models: &[&Model],
        camera: &dyn Camera,
        width: u32,
        height: u32,
        light: &Lighting,
    ) -> Vec<u8> {
        self.render_through_to_rgba(models, camera, (width, height), light, &[])
    }

    /// As [`Renderer::render_scene_to_rgba`], with doorways showing their
    /// far sides ([`Renderer::draw_scene_through`]).
    pub fn render_through_to_rgba(
        &self,
        models: &[&Model],
        camera: &dyn Camera,
        (width, height): (u32, u32),
        light: &Lighting,
        portals: &[crate::portal::Portal<'_>],
    ) -> Vec<u8> {
        let device = &self.gpu.device;
        let offscreen = self.offscreen(width, height);
        let target = &offscreen.color;
        let row = (width * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("readback"),
            size: (row * height) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self.encode_offscreen(&offscreen, models, camera, light, portals);
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(row),
                    rows_per_image: Some(height),
                },
            },
            wgpu::Extent3d {
                width,
                height,
                depth_or_array_layers: 1,
            },
        );
        self.gpu.queue.submit([encoder.finish()]);
        let slice = readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, |_| {});
        let _ = device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let mut out = Vec::with_capacity((width * height * 4) as usize);
        // A failed map (device lost) yields an empty image rather than a panic.
        if let Ok(data) = slice.get_mapped_range() {
            for y in 0..height as usize {
                let start = y * row as usize;
                out.extend_from_slice(&data[start..start + width as usize * 4]);
            }
        }
        readback.unmap();
        out
    }

    /// Start measuring a frame's GPU time (see [`crate::timing`]): the
    /// scene's passes are marked as they are recorded; the caller may add
    /// marks of its own and must end and submit the frame.
    pub fn gpu_begin_frame(&self) {
        if let Some(t) = self.timer.borrow_mut().as_mut() {
            t.begin_frame();
        }
    }

    /// Mark the GPU's progress through `encoder` (see
    /// [`crate::timing::GpuTimer::mark`]).
    pub fn gpu_mark(&self, encoder: &mut wgpu::CommandEncoder, label: &'static str) {
        if let Some(t) = self.timer.borrow_mut().as_mut() {
            t.mark(encoder, label);
        }
    }

    /// Finish the measured frame before `encoder` is submitted.
    pub fn gpu_end_frame(&self, encoder: &mut wgpu::CommandEncoder) {
        if let Some(t) = self.timer.borrow_mut().as_mut() {
            t.end_frame(encoder);
        }
    }

    /// The measured frame was submitted.
    pub fn gpu_submitted(&self) {
        if let Some(t) = self.timer.borrow_mut().as_mut() {
            t.submitted();
        }
    }

    /// Hand the last measured frame's GPU times (pass name, milliseconds)
    /// to `f`; empty without a timer or before a frame came back.
    pub fn gpu_times<R>(&self, f: impl FnOnce(&[(&'static str, f32)]) -> R) -> R {
        match self.timer.borrow().as_ref() {
            Some(t) => f(t.times()),
            None => f(&[]),
        }
    }

    pub fn frame_layout(&self) -> &wgpu::BindGroupLayout {
        &self.frame_layout
    }
}

/// The static-mesh pipeline: opaque (`None`) or alpha-blended with `blend`.
/// Every scene pipeline draws only where the stencil holds the pass's
/// reference: 0 in the main pass (the whole picture, as the buffer starts
/// clear), a doorway's number when drawing what is seen through it.
pub(crate) fn stencil_equal() -> wgpu::StencilState {
    let face = wgpu::StencilFaceState {
        compare: wgpu::CompareFunction::Equal,
        fail_op: wgpu::StencilOperation::Keep,
        depth_fail_op: wgpu::StencilOperation::Keep,
        pass_op: wgpu::StencilOperation::Keep,
    };
    wgpu::StencilState {
        front: face,
        back: face,
        read_mask: 0xFF,
        write_mask: 0,
    }
}

/// The formats a pipeline draws into.
#[derive(Clone, Copy)]
struct TargetFormats {
    color: wgpu::TextureFormat,
    depth: wgpu::TextureFormat,
}

/// Blended pipelines test depth but do not write it.
fn mesh_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    shader: &wgpu::ShaderModule,
    formats: TargetFormats,
    blend: Option<wgpu::BlendState>,
    depth_compare: wgpu::CompareFunction,
    instances: wgpu::VertexBufferLayout<'static>,
) -> wgpu::RenderPipeline {
    // The mesh shaders write the extra targets; the cloud shader, also
    // drawn through here, is always blended and does not.
    let solid = blend.is_none();
    let extra = |format| {
        if solid {
            Some(wgpu::ColorTargetState {
                format,
                blend: None,
                write_mask: wgpu::ColorWrites::ALL,
            })
        } else {
            unwritten(format)
        }
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if blend.is_some() {
            "static mesh blended"
        } else {
            "static mesh opaque"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: shader,
            entry_point: Some("vs_main"),
            buffers: &[Some(mesh::vertex_layout()), Some(instances)],
            compilation_options: Default::default(),
        },
        primitive: wgpu::PrimitiveState {
            // NIF triangles are wound clockwise; most game meshes are
            // single-sided, but some rely on two-sided drawing, so culling
            // stays off until materials say otherwise.
            cull_mode: None,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: formats.depth,
            depth_write_enabled: Some(blend.is_none()),
            depth_compare: Some(depth_compare),
            stencil: stencil_equal(),
            bias: Default::default(),
        }),
        multisample: Default::default(),
        fragment: Some(wgpu::FragmentState {
            module: shader,
            entry_point: Some("fs_main"),
            targets: &[
                Some(wgpu::ColorTargetState {
                    format: formats.color,
                    blend,
                    write_mask: wgpu::ColorWrites::ALL,
                }),
                // Solid surfaces say how they moved and what they are;
                // see-through ones leave what is behind them.
                extra(EXTRA_FORMATS[0]),
                extra(EXTRA_FORMATS[1]),
                extra(EXTRA_FORMATS[2]),
            ],
            compilation_options: Default::default(),
        }),
        multiview_mask: None,
        cache: None,
    })
}

/// A colour target a pipeline leaves untouched.
fn unwritten(format: wgpu::TextureFormat) -> Option<wgpu::ColorTargetState> {
    Some(wgpu::ColorTargetState {
        format,
        blend: None,
        write_mask: wgpu::ColorWrites::empty(),
    })
}

fn factor(f: BlendFactor) -> wgpu::BlendFactor {
    use wgpu::BlendFactor as W;
    match f {
        BlendFactor::One => W::One,
        BlendFactor::Zero => W::Zero,
        BlendFactor::SrcColor => W::Src,
        BlendFactor::InvSrcColor => W::OneMinusSrc,
        BlendFactor::DstColor => W::Dst,
        BlendFactor::InvDstColor => W::OneMinusDst,
        BlendFactor::SrcAlpha => W::SrcAlpha,
        BlendFactor::InvSrcAlpha => W::OneMinusSrcAlpha,
        BlendFactor::DstAlpha => W::DstAlpha,
        BlendFactor::InvDstAlpha => W::OneMinusDstAlpha,
        BlendFactor::SrcAlphaSaturate => W::SrcAlphaSaturated,
    }
}

/// The same factors for colour and alpha, as the game's fixed-function
/// blending uses.
fn blend_state(src: BlendFactor, dst: BlendFactor) -> wgpu::BlendState {
    let c = wgpu::BlendComponent {
        src_factor: factor(src),
        dst_factor: factor(dst),
        operation: wgpu::BlendOperation::Add,
    };
    wgpu::BlendState { color: c, alpha: c }
}

/// Floats in `Material` (shader.wgsl): five vectors.
const MATERIAL_FLOATS: usize = 20;

/// Shader flag (first word) that turns specular highlights on.
const SHADER_SPECULAR: u32 = 1;

/// The material uniform for a batch: params, falloff, tint, uv, specular.
fn material_params(b: &Batch) -> [f32; MATERIAL_FLOATS] {
    let alpha = b.material.alpha;
    let threshold = alpha
        .filter(|a| a.test())
        .map_or(0.0, |a| a.threshold as f32 / 255.0);
    let [f0, f1, f2, f3] = b.material.falloff.unwrap_or([1.0, 0.0, 1.0, 1.0]);
    // Unlit effects take their colour from the material's emissive (black
    // meaning no material property at all), and every material's alpha
    // scales its opacity.
    let e = b.material.emissive;
    let [t0, t1, t2] = if b.material.unlit && e != [0.0; 3] {
        e
    } else {
        [1.0; 3]
    };
    let additive = alpha.is_some_and(|a| a.blend() && a.dst() == BlendFactor::One);
    let lit_specular = !b.material.unlit && b.material.shader_flags & SHADER_SPECULAR != 0;
    // The game's lit shaders take no specular colour: the highlight is
    // in the light's colour wherever the flag is set.
    let [s0, s1, s2] = if lit_specular { [1.0; 3] } else { [0.0; 3] };
    [
        threshold,
        if b.colors.is_empty() { 0.0 } else { 1.0 },
        if b.material.unlit { 1.0 } else { 0.0 },
        // Additive blends fade to nothing in fog, not to the fog colour.
        if additive { 1.0 } else { 0.0 },
        f0,
        f1,
        f2,
        f3,
        t0,
        t1,
        t2,
        b.material.alpha_multiplier.clamp(0.0, 1.0),
        0.0,
        0.0,
        0.0,
        0.0,
        s0,
        s1,
        s2,
        b.material.glossiness.max(1.0),
    ]
}

fn floats_to_bytes<const N: usize>(v: &[f32; N]) -> Vec<u8> {
    v.iter().flat_map(|f| f.to_le_bytes()).collect()
}
