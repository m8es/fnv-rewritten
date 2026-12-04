//! Rendering on wgpu: devices, cameras, GPU meshes and textures from the
//! game's NIF and DDS files, a lit static-mesh pipeline, and offscreen
//! capture for tools and image tests. The full renderer described in
//! `docs/rendering.md` grows from this.

#![forbid(unsafe_code)]

pub mod camera;
mod driven;
pub mod gpu;
pub mod lights;
pub mod mesh;
pub mod png;
mod pool;
pub mod portal;
pub mod renderer;
pub mod resolve;
pub mod skinning;
pub mod text;
pub mod texture;
pub mod timing;

pub use camera::{Camera, FlyCamera, OrbitCamera};
pub use gpu::{Gpu, GpuError};
pub use lights::{PointLight, MAX_POINT_LIGHTS};
pub use pool::TextureIndex;
pub use portal::{Portal, MAX_PORTALS};
pub use renderer::{
    prepare, prepare_sharing, CloudLayer, Fog, Lighting, MeshInstances, Model, ModelStats,
    Offscreen, PreparedModel, Renderer, Sky, Target,
};
pub use resolve::Extra;

#[cfg(test)]
mod tests;
