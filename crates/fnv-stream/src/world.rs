//! Loading cells from the game's data: the loaders for a real world.
//!
//! An exterior cell's model is its terrain (from the `LAND` record) plus
//! every reference placed in it; an interior's is its references. The
//! lights placed in the cell come with it. Both
//! are grouped by mesh so each mesh is stored once and drawn at all its
//! placements. Meshes are shared between cells through one cache;
//! texture files are read here too, so that everything slow happens on
//! the worker thread that runs the load. Files the renderer already holds
//! are not read again ([`GameWorld::share_textures`]). Doors that swing
//! are listed with the model ([`crate::doors::CellDoors`]).

use crate::doors::{CellDoors, DoorSlot};
use crate::portals::InteriorLoader;
use crate::travel::WorldSource;
use crate::{Grid, Loader};
use fnv_esm::{GlobalFormId, LoadOrder};
use fnv_render::{MeshInstances, PreparedModel, TextureIndex};
use fnv_vfs::Vfs;
use fnv_world::scene::{self, MeshCache};
use fnv_world::CellIndex;
use std::sync::{Arc, OnceLock};

/// A load order, one of its worldspaces and everything needed to load
/// their cells, shared by the worker threads.
pub struct GameWorld {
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

impl GameWorld {
    pub fn new(
        lo: LoadOrder,
        index: CellIndex,
        vfs: Vfs,
        world: GlobalFormId,
        land_uv_per_vertex: f32,
    ) -> Self {
        GameWorld {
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

    pub fn index(&self) -> &CellIndex {
        &self.index
    }

    /// The worldspace whose exterior cells this loads.
    pub fn worldspace(&self) -> GlobalFormId {
        self.world
    }

    /// Load the cell at `grid`: `Ok(None)` if the worldspace has no cell
    /// there. Reads records, meshes and texture files; no GPU work.
    pub fn load_cell(&self, grid: Grid) -> Result<Option<PreparedModel>, String> {
        self.load_exterior(self.world, grid)
    }

    /// As [`GameWorld::load_cell`], in any worldspace of the load order.
    pub fn load_exterior(
        &self,
        world: GlobalFormId,
        grid: Grid,
    ) -> Result<Option<PreparedModel>, String> {
        let Some(cell) = self.index.exterior(world, grid.0, grid.1) else {
            return Ok(None);
        };
        self.load(cell, Some(grid))
    }

    /// Load an interior cell: `Ok(None)` if `cell` is not an interior of
    /// this load order.
    pub fn load_interior(&self, cell: GlobalFormId) -> Result<Option<PreparedModel>, String> {
        match self.index.space_of(cell) {
            Some(fnv_world::Space::Interior(_)) => self.load(cell, None),
            _ => Ok(None),
        }
    }

    /// A cell's references and, for an exterior cell at `grid`, terrain.
    fn load(
        &self,
        cell: GlobalFormId,
        grid: Option<Grid>,
    ) -> Result<Option<PreparedModel>, String> {
        let scene = scene::assemble_cell(&self.lo, &self.index, &self.vfs, &self.meshes, cell)
            .map_err(|e| format!("cell {cell}: {e}"))?;
        let groups = scene.groups;
        let references = scene
            .references
            .into_iter()
            .map(|mut p| {
                for (g, _) in &mut p.instances {
                    *g += 1;
                }
                crate::visibility::RefSlot::new(p)
            })
            .collect::<Vec<_>>();
        // Group indices shift by one: the model's first mesh is the terrain.
        let actors: Vec<crate::actors::ActorSlot> = scene
            .characters
            .into_iter()
            .map(|mut c| {
                for (g, _) in &mut c.body {
                    *g += 1;
                }
                for (g, _, _) in &mut c.head {
                    *g += 1;
                }
                crate::actors::ActorSlot::new(c)
            })
            .collect();
        // The model's meshes are the terrain, then the groups in order.
        let doors = CellDoors(
            scene
                .animated
                .into_iter()
                .map(|a| DoorSlot {
                    reference: a.reference,
                    mesh: a.mesh,
                    placement: a.placement,
                    parts: a.parts.iter().map(|&(g, at)| (g + 1, at)).collect(),
                    starts_open: a.open,
                })
                .collect(),
        );
        let terrain = match self.index.land(cell).zip(grid) {
            Some((location, grid)) => {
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
        let lights = scene::cell_lights(&self.lo, &self.index, cell)
            .map_err(|e| format!("cell {cell} lights: {e}"))?
            .into_iter()
            .map(|light| fnv_render::PointLight {
                position: light.position.into(),
                radius: light.radius,
                color: light.color.into(),
            })
            .collect();
        let model = fnv_render::prepare_sharing(
            &meshes,
            &mut |path| read_texture(&self.vfs, path),
            self.pooled.get().cloned(),
        );
        let mut actors = actors;
        for slot in &mut actors {
            slot.reference_slot = references
                .iter()
                .position(|r: &crate::visibility::RefSlot| {
                    r.placements.reference == slot.character.reference
                });
        }
        let actors =
            crate::actors::CellActors(actors.into_iter().map(std::sync::Arc::new).collect());
        Ok(Some(model.with_lights(lights).with_payload(
            crate::CellPayload {
                doors,
                actors,
                references,
            },
        )))
    }

    /// This world's interiors as a loader for [`crate::portals::Portals`].
    pub fn interior_loader(self: &Arc<Self>) -> Arc<InteriorLoader> {
        let world = self.clone();
        Arc::new(move |cell| world.load_interior(cell))
    }

    /// This world as a [`Loader`] for a [`crate::Streamer`].
    pub fn loader(self: &Arc<Self>) -> Arc<Loader> {
        self.cell_loader(self.world)
    }
}

impl crate::travel::WorldSource for Arc<GameWorld> {
    fn index(&self) -> &CellIndex {
        &self.index
    }

    fn cell_loader(&self, world: GlobalFormId) -> Arc<Loader> {
        let source = self.clone();
        Arc::new(move |grid| source.load_exterior(world, grid))
    }

    fn interior_loader(&self) -> Arc<InteriorLoader> {
        GameWorld::interior_loader(self)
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
