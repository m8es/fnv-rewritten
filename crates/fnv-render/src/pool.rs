//! The renderer's texture pool: every texture file is on the GPU once,
//! however many models use it.
//!
//! A world is streamed as one model per cell, and neighbouring cells use
//! mostly the same textures. The pool keeps one copy per file (by path
//! and colour space), shared by reference count: a texture leaves the
//! GPU when the last model using it is dropped.
//!
//! Each pooled texture also has a fixed place in the scene's texture
//! array, the one binding array the GPU-driven path binds for the whole
//! frame (`material_bindless.wgsl`). The first three places hold the
//! renderer's stand-in textures. The array's bind group is rebuilt only
//! in a frame where a texture arrived or left.

use crate::texture::GpuTexture;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};

/// A texture file's path (lowercase) and whether it holds colour (sRGB).
pub(crate) type Key = (String, bool);

/// Place of the plain white texture (materials that name no texture).
pub(crate) const SLOT_WHITE: u32 = 0;
/// Place of the stand-in for a texture that is missing or unreadable.
pub(crate) const SLOT_FALLBACK: u32 = 1;
/// Place of the flat normal map.
pub(crate) const SLOT_FLAT_NORMAL: u32 = 2;
const RESERVED: u32 = 3;

struct Inner {
    by_key: HashMap<Key, Weak<Pooled>>,
    /// Places of the array after the reserved ones; `None` is free.
    views: Vec<Option<wgpu::TextureView>>,
    free: Vec<u32>,
    /// Places in the scene's array; 0 without the GPU-driven path.
    capacity: u32,
    /// The array's contents differ from the last bind group made.
    changed: bool,
}

pub(crate) struct TexturePool {
    inner: Rc<RefCell<Inner>>,
}

/// A texture in the pool. Dropping the last reference frees it.
pub(crate) struct Pooled {
    pub texture: GpuTexture,
    /// Its place in the scene's array; `None` if the array was full.
    pub slot: Option<u32>,
    key: Key,
    pool: Weak<RefCell<Inner>>,
}

impl Drop for Pooled {
    fn drop(&mut self) {
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        let mut pool = pool.borrow_mut();
        pool.by_key.remove(&self.key);
        if let Some(slot) = self.slot {
            pool.views[(slot - RESERVED) as usize] = None;
            pool.free.push(slot);
            pool.changed = true;
        }
    }
}

impl TexturePool {
    /// `capacity` is the size of the scene's texture array (0 if the
    /// device has none).
    pub fn new(capacity: u32) -> Self {
        TexturePool {
            inner: Rc::new(RefCell::new(Inner {
                by_key: HashMap::new(),
                views: Vec::new(),
                free: Vec::new(),
                capacity,
                changed: true,
            })),
        }
    }

    /// The pooled texture for `key`, uploading it with `make` if no model
    /// holds it now. `None` if `make` cannot produce it (missing or
    /// unreadable file); that is not remembered.
    pub fn get_or_insert(
        &self,
        key: &Key,
        make: impl FnOnce() -> Option<GpuTexture>,
    ) -> Option<Rc<Pooled>> {
        if let Some(found) = self.inner.borrow().by_key.get(key).and_then(Weak::upgrade) {
            return Some(found);
        }
        let texture = make()?;
        let mut inner = self.inner.borrow_mut();
        let slot = inner.free.pop().or_else(|| {
            let next = RESERVED + inner.views.len() as u32;
            (next < inner.capacity).then(|| {
                inner.views.push(None);
                next
            })
        });
        if let Some(slot) = slot {
            inner.views[(slot - RESERVED) as usize] = Some(texture.view.clone());
            inner.changed = true;
        }
        let pooled = Rc::new(Pooled {
            texture,
            slot,
            key: key.clone(),
            pool: Rc::downgrade(&self.inner),
        });
        inner.by_key.insert(key.clone(), Rc::downgrade(&pooled));
        Some(pooled)
    }

    /// Number of textures in the pool.
    pub fn len(&self) -> usize {
        self.inner.borrow().by_key.len()
    }

    /// If the array changed since the last call, its views in order,
    /// passed to `build`: the three stand-ins, then every place up to the
    /// capacity, free ones holding the first stand-in (an array must be
    /// full).
    pub fn rebuild<T>(
        &self,
        reserved: [&wgpu::TextureView; RESERVED as usize],
        build: impl FnOnce(&[&wgpu::TextureView]) -> T,
    ) -> Option<T> {
        let mut inner = self.inner.borrow_mut();
        if !inner.changed {
            return None;
        }
        inner.changed = false;
        let mut views: Vec<&wgpu::TextureView> = Vec::with_capacity(inner.capacity as usize);
        views.extend(reserved);
        views.extend(
            inner
                .views
                .iter()
                .map(|v| v.as_ref().unwrap_or(reserved[0])),
        );
        views.resize(inner.capacity as usize, reserved[0]);
        Some(build(&views))
    }
}
