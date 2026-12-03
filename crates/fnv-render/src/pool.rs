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
//!
//! Loading threads can ask the pool's [`TextureIndex`] whether a file is
//! already on the GPU and skip reading it. Asking *pins* the texture: if
//! its last model is dropped before the new one is uploaded, the texture
//! waits (in `held`) instead of being freed, so the upload always finds
//! it. The pin ends when the prepared model is uploaded or dropped.

use crate::texture::GpuTexture;
use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::{Rc, Weak};
use std::sync::{Arc, Mutex, PoisonError};

/// A texture file's path (lowercase) and whether it holds colour (sRGB).
pub(crate) type Key = (String, bool);

/// Place of the plain white texture (materials that name no texture).
pub(crate) const SLOT_WHITE: u32 = 0;
/// Place of the stand-in for a texture that is missing or unreadable.
pub(crate) const SLOT_FALLBACK: u32 = 1;
/// Place of the flat normal map.
pub(crate) const SLOT_FLAT_NORMAL: u32 = 2;
const RESERVED: u32 = 3;

/// Which texture files are on a renderer's GPU now, for loading threads.
#[derive(Default)]
pub struct TextureIndex {
    /// Every texture in the pool, with its number of pins.
    pins: Mutex<HashMap<Key, u32>>,
}

impl TextureIndex {
    fn lock(&self) -> std::sync::MutexGuard<'_, HashMap<Key, u32>> {
        self.pins.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// If the texture is in the pool, pin it there and return true.
    fn pin(&self, key: &Key) -> bool {
        self.lock().get_mut(key).map(|pins| *pins += 1).is_some()
    }

    fn unpin(&self, key: &Key) {
        if let Some(pins) = self.lock().get_mut(key) {
            *pins = pins.saturating_sub(1);
        }
    }
}

/// The textures a prepared model found in the pool and pinned there.
/// Dropping it ends the pins.
#[derive(Default)]
pub(crate) struct Pins {
    index: Option<Arc<TextureIndex>>,
    keys: Vec<Key>,
}

impl Pins {
    pub fn new(index: Option<Arc<TextureIndex>>) -> Self {
        Pins {
            index,
            keys: Vec::new(),
        }
    }

    /// Whether the texture is in the pool; if so it is now pinned.
    pub fn pin(&mut self, key: &Key) -> bool {
        let pinned = self.index.as_ref().is_some_and(|i| i.pin(key));
        if pinned {
            self.keys.push(key.clone());
        }
        pinned
    }
}

impl Drop for Pins {
    fn drop(&mut self) {
        if let Some(index) = &self.index {
            for key in &self.keys {
                index.unpin(key);
            }
        }
    }
}

struct Inner {
    by_key: HashMap<Key, Weak<Pooled>>,
    /// Textures no model uses any more that a prepared model has pinned.
    held: HashMap<Key, (GpuTexture, Option<u32>)>,
    index: Arc<TextureIndex>,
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
    /// Always present until the drop.
    texture: Option<GpuTexture>,
    /// Its place in the scene's array; `None` if the array was full.
    pub slot: Option<u32>,
    key: Key,
    pool: Weak<RefCell<Inner>>,
}

impl Pooled {
    /// The texture's view. Falls back to nothing only during the drop.
    pub fn view(&self) -> Option<&wgpu::TextureView> {
        self.texture.as_ref().map(|t| &t.view)
    }
}

impl Drop for Pooled {
    fn drop(&mut self) {
        let Some(pool) = self.pool.upgrade() else {
            return;
        };
        let mut pool = pool.borrow_mut();
        pool.by_key.remove(&self.key);
        let index = pool.index.clone();
        let mut pins = index.lock();
        if pins.get(&self.key).is_some_and(|p| *p > 0) {
            // A prepared model counts on it: keep it for the upload.
            if let Some(texture) = self.texture.take() {
                pool.held.insert(self.key.clone(), (texture, self.slot));
            }
            return;
        }
        pins.remove(&self.key);
        pool.release(self.slot);
    }
}

impl Inner {
    /// Give a place in the array back.
    fn release(&mut self, slot: Option<u32>) {
        if let Some(slot) = slot {
            self.views[(slot - RESERVED) as usize] = None;
            self.free.push(slot);
            self.changed = true;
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
                held: HashMap::new(),
                index: Arc::default(),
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
        let mut inner = self.inner.borrow_mut();
        if let Some((texture, slot)) = inner.held.remove(key) {
            // Its place in the array was kept with it.
            let pooled = Rc::new(Pooled {
                texture: Some(texture),
                slot,
                key: key.clone(),
                pool: Rc::downgrade(&self.inner),
            });
            inner.by_key.insert(key.clone(), Rc::downgrade(&pooled));
            return Some(pooled);
        }
        let texture = make()?;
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
            texture: Some(texture),
            slot,
            key: key.clone(),
            pool: Rc::downgrade(&self.inner),
        });
        inner.by_key.insert(key.clone(), Rc::downgrade(&pooled));
        inner.index.lock().entry(key.clone()).or_insert(0);
        Some(pooled)
    }

    /// Number of textures in the pool.
    pub fn len(&self) -> usize {
        let inner = self.inner.borrow();
        inner.by_key.len() + inner.held.len()
    }

    /// The index loading threads ask.
    pub fn index(&self) -> Arc<TextureIndex> {
        self.inner.borrow().index.clone()
    }

    /// Free the held textures whose pins have ended (their prepared
    /// models were uploaded without them or dropped). Cheap when nothing
    /// is held, which is nearly always.
    pub fn sweep(&self) {
        let mut inner = self.inner.borrow_mut();
        if inner.held.is_empty() {
            return;
        }
        let index = inner.index.clone();
        let mut pins = index.lock();
        let ended: Vec<Key> = inner
            .held
            .keys()
            .filter(|k| pins.get(*k).is_none_or(|p| *p == 0))
            .cloned()
            .collect();
        for key in ended {
            pins.remove(&key);
            if let Some((_, slot)) = inner.held.remove(&key) {
                inner.release(slot);
            }
        }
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
