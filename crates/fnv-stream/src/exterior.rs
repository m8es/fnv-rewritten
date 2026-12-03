//! Loading one exterior cell of a worldspace from the game's data: the
//! [`crate::Loader`] for a real world.
//!
//! A cell's model is its terrain (from the `LAND` record) plus every
//! reference placed in it, grouped by mesh so each mesh is stored once
//! and drawn at all its placements. Meshes are shared between cells
//! through one cache; texture files are read here too, so that everything
//! slow happens on the worker thread that runs the load. Files the
//! renderer already holds are not read again ([`ExteriorWorld::share_textures`]).

use crate::{Grid, Loader};
use fnv_esm::{GlobalFormId, LoadOrder};
use fnv_render::{MeshInstances, PreparedModel, TextureIndex};
use fnv_vfs::Vfs;
use fnv_world::scene::{self, MeshCache};
use fnv_world::CellIndex;
use std::sync::{Arc, OnceLock};

/// A worldspace and everything needed to load its cells, shared by the
/// worker threads.
pub struct ExteriorWorld {
    lo: LoadOrder,
    index: CellIndex,
    vfs: Vfs,
    world: GlobalFormId,
    /// Terrain texture coordinates per grid vertex
    /// (`fnv_install::Ini::land_uv_per_vertex`).
    land_uv_per_vertex: f32,
    meshes: MeshCache,
    /// The renderer's textures, once it has said which it holds.
    pooled: OnceLock<Arc<TextureIndex>>,
}

impl ExteriorWorld {
    pub fn new(
        lo: LoadOrder,
        index: CellIndex,
        vfs: Vfs,
        world: GlobalFormId,
        land_uv_per_vertex: f32,
    ) -> Self {
        ExteriorWorld {
            lo,
            index,
            vfs,
            world,
            land_uv_per_vertex,
            meshes: MeshCache::default(),
            pooled: OnceLock::new(),
        }
    }

    /// From now on, do not read texture files that are already on the GPU
    /// of the renderer this index comes from
    /// (`fnv_render::Renderer::texture_index`). Cells loaded afterwards
    /// must be uploaded to that renderer; the first call decides.
    pub fn share_textures(&self, index: Arc<TextureIndex>) {
        let _ = self.pooled.set(index);
    }

    pub fn load_order(&self) -> &LoadOrder {
        &self.lo
    }

    pub fn vfs(&self) -> &Vfs {
        &self.vfs
    }

    /// Whether the worldspace has a cell at this grid position.
    pub fn has_cell(&self, grid: Grid) -> bool {
        self.index.exterior(self.world, grid.0, grid.1).is_some()
    }

    /// Load the cell at `grid`: `Ok(None)` if the worldspace has no cell
    /// there. Reads records, meshes and texture files; no GPU work.
    pub fn load_cell(&self, grid: Grid) -> Result<Option<PreparedModel>, String> {
        let Some(cell) = self.index.exterior(self.world, grid.0, grid.1) else {
            return Ok(None);
        };
        let (groups, _stats) =
            scene::assemble_instanced(&self.lo, &self.index, &self.vfs, &self.meshes, cell)
                .map_err(|e| format!("cell {cell}: {e}"))?;
        let terrain = match self.index.land(cell) {
            Some(location) => {
                let (owner, record) = self
                    .lo
                    .record_at(location)
                    .map_err(|e| format!("cell {cell} terrain: {e}"))?;
                let land = fnv_records::Land::parse(&record, owner)
                    .map_err(|e| format!("cell {cell} terrain: {e}"))?;
                fnv_world::terrain::land_batches(
                    &land,
                    grid.0,
                    grid.1,
                    0.0,
                    self.land_uv_per_vertex,
                    &mut |texture| {
                        texture.map_or([None, None], |t| scene::land_texture_paths(&self.lo, t))
                    },
                )
            }
            None => Vec::new(),
        };
        let identity = [fnv_render::camera::Mat4::IDENTITY];
        let transforms: Vec<Vec<fnv_render::camera::Mat4>> = groups
            .iter()
            .map(|g| {
                g.placements
                    .iter()
                    .map(|p| fnv_render::camera::Mat4::from_cols_array(&p.to_cols_array()))
                    .collect()
            })
            .collect();
        let mut meshes = vec![MeshInstances {
            batches: &terrain,
            transforms: &identity,
        }];
        for (group, transforms) in groups.iter().zip(&transforms) {
            meshes.push(MeshInstances {
                batches: &group.batches,
                transforms,
            });
        }
        Ok(Some(fnv_render::prepare_sharing(
            &meshes,
            &mut |path| read_texture(&self.vfs, path),
            self.pooled.get().cloned(),
        )))
    }

    /// This world as a [`Loader`] for a [`crate::Streamer`].
    pub fn loader(self: &Arc<Self>) -> Arc<Loader> {
        let world = self.clone();
        Arc::new(move |grid| world.load_cell(grid))
    }
}

/// A texture file by its path, with or without the `textures\` prefix.
pub fn read_texture(vfs: &Vfs, path: &str) -> Option<Vec<u8>> {
    let lower = path.to_ascii_lowercase();
    let path = if lower.starts_with("textures\\") {
        lower
    } else {
        format!("textures\\{lower}")
    };
    vfs.read(&path).ok().flatten()
}
