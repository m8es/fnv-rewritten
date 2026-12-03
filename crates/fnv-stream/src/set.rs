//! The rules every streamed set follows, whatever its pieces are (grid
//! cells around the camera, interiors behind nearby doors):
//!
//! * a piece that is wanted and unknown is loaded on the job system,
//!   nearer pieces with a higher priority;
//! * loaded pieces are uploaded nearest first within the frame's byte
//!   budget (always at least one);
//! * a piece that is no longer near stops being drawn, and a load still
//!   running for it is cancelled;
//! * pieces on the GPU that are no longer drawn stay as a cache while
//!   everything loaded fits the memory budget; over it the farthest are
//!   freed first, and without a budget all of them at once.
//!
//! "Near" is a *rank* the owner gives each piece every frame: 0 is where
//! the camera is, and a piece is drawn while its rank is at most the
//! owner's keep rank.

use crate::Update;
use fnv_jobs::{Handle, JobSystem, Priority};
use fnv_render::{Model, PreparedModel, Renderer};
use std::collections::HashMap;
use std::hash::Hash;
use std::sync::Arc;

/// Loads one piece. `Ok(None)` means there is nothing to draw for it; an
/// error is kept and reported, and the piece is not retried.
pub type Loader<K> = dyn Fn(K) -> Result<Option<PreparedModel>, String> + Send + Sync;

enum Slot {
    Loading(Handle<Result<Option<PreparedModel>, String>>),
    /// Loaded, waiting for a frame with room to upload it.
    Prepared(PreparedModel),
    /// On the GPU, with the size it was uploaded as.
    Ready(Model, u64),
    /// Nothing there, or loading failed.
    Empty,
}

impl Slot {
    /// Bytes this piece holds on the GPU.
    fn bytes(&self) -> u64 {
        match self {
            Slot::Ready(_, bytes) => *bytes,
            _ => 0,
        }
    }
}

struct Entry {
    slot: Slot,
    /// Its rank at the last update.
    rank: i32,
}

/// A set of pieces kept loaded by rank.
pub(crate) struct Set<K> {
    jobs: Arc<JobSystem>,
    loader: Arc<Loader<K>>,
    entries: HashMap<K, Entry>,
    /// Loads that failed, with their piece.
    errors: Vec<(K, String)>,
    /// Reused each frame: pieces by rank.
    order: Vec<(i32, K)>,
    /// Bytes of loaded pieces allowed before cached ones are freed.
    pub memory_budget: u64,
    /// The keep rank of the last update.
    keep: i32,
}

impl<K: Copy + Eq + Hash + Ord + Send + 'static> Set<K> {
    pub fn new(jobs: Arc<JobSystem>, loader: Arc<Loader<K>>) -> Self {
        Set {
            jobs,
            loader,
            entries: HashMap::new(),
            errors: Vec::new(),
            order: Vec::new(),
            memory_budget: 0,
            keep: 0,
        }
    }

    /// One frame's work. `wanted` are the pieces to have loaded, nearest
    /// first; `rank` gives any piece's rank now; pieces ranked above
    /// `keep` are not drawn. Never blocks.
    pub fn update(
        &mut self,
        renderer: &Renderer,
        wanted: impl Iterator<Item = K>,
        rank: impl Fn(&K) -> i32,
        keep: i32,
        byte_budget: u64,
    ) -> Update {
        let mut update = Update::default();
        self.keep = keep;
        // Far pieces: cancel their loads and forget what is not on the GPU.
        self.entries.retain(|key, entry| {
            entry.rank = rank(key);
            if entry.rank <= keep || matches!(entry.slot, Slot::Ready(..)) {
                return true;
            }
            if let Slot::Loading(handle) = &entry.slot {
                handle.cancel();
            }
            update.dropped += !matches!(entry.slot, Slot::Empty) as usize;
            false
        });
        for key in wanted {
            if self.entries.contains_key(&key) {
                continue;
            }
            let rank = rank(&key);
            let priority = match rank {
                i32::MIN..=0 => Priority::Critical,
                1 => Priority::High,
                2 => Priority::Normal,
                _ => Priority::Low,
            };
            let loader = self.loader.clone();
            let slot = Slot::Loading(self.jobs.submit(priority, move || loader(key)));
            self.entries.insert(key, Entry { slot, rank });
            update.requested += 1;
        }
        self.collect_finished();
        // Upload prepared pieces, nearest first, while the budget lasts.
        self.order.clear();
        self.order.extend(
            self.entries
                .iter()
                .filter(|(_, e)| matches!(e.slot, Slot::Prepared(_)))
                .map(|(key, e)| (e.rank, *key)),
        );
        self.order.sort_unstable();
        for (_, key) in &self.order {
            let Some(entry) = self.entries.get_mut(key) else {
                continue;
            };
            let size = match &entry.slot {
                Slot::Prepared(p) => p.byte_size(),
                _ => continue,
            };
            if update.uploaded > 0 && update.uploaded_bytes + size > byte_budget {
                break;
            }
            if let Slot::Prepared(prepared) = std::mem::replace(&mut entry.slot, Slot::Empty) {
                entry.slot = Slot::Ready(renderer.upload(prepared), size);
                update.uploaded += 1;
                update.uploaded_bytes += size;
            }
        }
        // Far pieces on the GPU are a cache: free the farthest while
        // everything loaded is over the memory budget.
        let mut loaded: u64 = self.entries.values().map(|e| e.slot.bytes()).sum();
        self.order.clear();
        self.order.extend(
            self.entries
                .iter()
                .filter(|(_, e)| e.rank > keep)
                .map(|(key, e)| (e.rank, *key)),
        );
        self.order.sort_unstable_by(|a, b| b.cmp(a));
        for (_, key) in &self.order {
            if self.memory_budget != 0 && loaded <= self.memory_budget {
                break;
            }
            if let Some(entry) = self.entries.remove(key) {
                loaded -= entry.slot.bytes();
                update.dropped += 1;
            }
        }
        for entry in self.entries.values() {
            match entry.slot {
                Slot::Loading(_) | Slot::Prepared(_) => update.pending += 1,
                Slot::Ready(..) if entry.rank <= keep => update.ready += 1,
                Slot::Ready(..) => update.cached += 1,
                Slot::Empty => {}
            }
            update.loaded_bytes += entry.slot.bytes();
        }
        update
    }

    /// Move loads that have finished out of the job system.
    fn collect_finished(&mut self) {
        for (key, entry) in &mut self.entries {
            let Slot::Loading(handle) = &entry.slot else {
                continue;
            };
            let Some(result) = handle.try_take() else {
                continue;
            };
            entry.slot = match result {
                Ok(Ok(Some(prepared))) => Slot::Prepared(prepared),
                Ok(Ok(None)) => Slot::Empty,
                Ok(Err(e)) => {
                    self.errors.push((*key, e));
                    Slot::Empty
                }
                // Cancelled, or the loader panicked.
                Err(e) => {
                    self.errors.push((*key, e.to_string()));
                    Slot::Empty
                }
            };
        }
    }

    /// The drawn pieces' models, by key, so the order does not change
    /// from frame to frame.
    pub fn models(&self) -> Vec<(K, &Model)> {
        let mut ready: Vec<(K, &Model)> = self
            .entries
            .iter()
            .filter_map(|(key, e)| match &e.slot {
                Slot::Ready(model, _) if e.rank <= self.keep => Some((*key, model)),
                _ => None,
            })
            .collect();
        ready.sort_unstable_by_key(|(key, _)| *key);
        ready
    }

    /// One piece's model, if it is on the GPU (drawn or cached).
    pub fn model(&self, key: &K) -> Option<&Model> {
        match &self.entries.get(key)?.slot {
            Slot::Ready(model, _) => Some(model),
            _ => None,
        }
    }

    pub fn errors(&self) -> &[(K, String)] {
        &self.errors
    }
}
