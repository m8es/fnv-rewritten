//! A pool of threads for work that runs every frame.
//!
//! [`FramePool::run`] hands a list of shared items to threads that stay
//! alive between frames, has the calling thread work through the list too,
//! and returns once every item is done. Nothing is allocated per frame once
//! the list's storage has grown to the largest frame (the items are `Arc`s,
//! cloned into reused storage), and no thread is
//! started per frame.
//!
//! An item whose work panics is skipped: the rest of the frame goes on and
//! the pool keeps running.

use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::thread::JoinHandle;

/// The work done on each item, with the frame's context.
pub type Work<T, C> = fn(&T, &C);

/// A frame's work: read by every thread while it runs, written only by
/// [`FramePool::run`] between frames.
struct Frame<T, C> {
    items: Vec<Arc<T>>,
    context: Option<C>,
    /// Items taken per claim, so threads rarely meet on the counter.
    chunk: usize,
}

/// Which frame is posted, and whether the pool is closing.
struct Signal {
    frame: u64,
    quit: bool,
}

struct Shared<T, C> {
    work: Work<T, C>,
    frame: RwLock<Frame<T, C>>,
    /// The next item to claim.
    next: AtomicUsize,
    /// Items finished this frame.
    done: AtomicUsize,
    signal: Mutex<Signal>,
    /// Signalled when a frame's work is posted (or the pool closes).
    posted: Condvar,
    /// Signalled when the last item of a frame finishes.
    finished: Condvar,
}

impl<T, C> Shared<T, C> {
    /// Claim chunks of items and do them until none are left.
    fn drain(&self) {
        let frame = self.frame.read().unwrap_or_else(|p| p.into_inner());
        let Some(context) = frame.context.as_ref() else {
            return;
        };
        let len = frame.items.len();
        loop {
            let start = self.next.fetch_add(frame.chunk, Ordering::Relaxed);
            if start >= len {
                return;
            }
            let end = (start + frame.chunk).min(len);
            for item in &frame.items[start..end] {
                // An item whose work panics is skipped.
                let _ = catch_unwind(AssertUnwindSafe(|| (self.work)(item, context)));
            }
            if self.done.fetch_add(end - start, Ordering::AcqRel) + (end - start) == len {
                // Taking the lock orders this with the caller's check.
                drop(self.signal.lock().unwrap_or_else(|p| p.into_inner()));
                self.finished.notify_all();
            }
        }
    }
}

/// Threads that stay alive to share each frame's work with the calling
/// thread.
pub struct FramePool<T, C> {
    shared: Arc<Shared<T, C>>,
    threads: Vec<JoinHandle<()>>,
}

impl<T, C> std::fmt::Debug for FramePool<T, C> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("FramePool")
            .field("threads", &self.threads.len())
            .finish()
    }
}

impl<T: Send + Sync + 'static, C: Send + Sync + 'static> FramePool<T, C> {
    /// A pool doing `work` on `helpers` threads besides the caller's (a
    /// thread that cannot be started is left out; with none, the caller
    /// does everything).
    pub fn new(helpers: usize, work: Work<T, C>) -> Self {
        let shared = Arc::new(Shared {
            work,
            frame: RwLock::new(Frame {
                items: Vec::new(),
                context: None,
                chunk: 1,
            }),
            next: AtomicUsize::new(0),
            done: AtomicUsize::new(0),
            signal: Mutex::new(Signal {
                frame: 0,
                quit: false,
            }),
            posted: Condvar::new(),
            finished: Condvar::new(),
        });
        let threads = (0..helpers)
            .filter_map(|i| {
                let shared = shared.clone();
                std::thread::Builder::new()
                    .name(format!("frame-{i}"))
                    .spawn(move || helper(&shared))
                    .ok()
            })
            .collect();
        Self { shared, threads }
    }

    /// A pool with one helper per core besides the caller's.
    pub fn with_default_threads(work: Work<T, C>) -> Self {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        Self::new(cores.saturating_sub(1), work)
    }

    /// How many helper threads are running.
    pub fn helpers(&self) -> usize {
        self.threads.len()
    }

    /// Do the work on every item with `context`, spread over the helpers
    /// and the calling thread; returns when all are done.
    pub fn run<'i>(&self, items: impl IntoIterator<Item = &'i Arc<T>>, context: C) {
        let s = &self.shared;
        let len = {
            // Helpers still finishing the last frame hold read access;
            // this waits for them to let go.
            let mut frame = s.frame.write().unwrap_or_else(|p| p.into_inner());
            frame.items.clear();
            frame.items.extend(items.into_iter().cloned());
            let len = frame.items.len();
            // About four claims per thread: few meetings on the counter,
            // and a slow item does not hold up a large share.
            frame.chunk = len.div_ceil((self.threads.len() + 1) * 4).max(1);
            frame.context = Some(context);
            s.next.store(0, Ordering::Relaxed);
            s.done.store(0, Ordering::Relaxed);
            len
        };
        if len == 0 {
            return;
        }
        {
            let mut signal = s.signal.lock().unwrap_or_else(|p| p.into_inner());
            signal.frame = signal.frame.wrapping_add(1);
        }
        s.posted.notify_all();
        s.drain();
        let mut signal = s.signal.lock().unwrap_or_else(|p| p.into_inner());
        while s.done.load(Ordering::Acquire) < len {
            signal = s.finished.wait(signal).unwrap_or_else(|p| p.into_inner());
        }
        drop(signal);
        // The items are not kept alive past their frame (the storage is).
        let mut frame = s.frame.write().unwrap_or_else(|p| p.into_inner());
        frame.items.clear();
        frame.context = None;
    }
}

/// A helper thread: wait for a frame, share its work, repeat.
fn helper<T, C>(shared: &Shared<T, C>) {
    let mut seen = 0u64;
    loop {
        {
            let mut signal = shared.signal.lock().unwrap_or_else(|p| p.into_inner());
            while !signal.quit && signal.frame == seen {
                signal = shared
                    .posted
                    .wait(signal)
                    .unwrap_or_else(|p| p.into_inner());
            }
            if signal.quit {
                return;
            }
            seen = signal.frame;
        }
        shared.drain();
    }
}

impl<T, C> Drop for FramePool<T, C> {
    fn drop(&mut self) {
        {
            let mut signal = self.shared.signal.lock().unwrap_or_else(|p| p.into_inner());
            signal.quit = true;
        }
        self.shared.posted.notify_all();
        for t in self.threads.drain(..) {
            let _ = t.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU32, Ordering};

    fn add(item: &AtomicU32, amount: &u32) {
        if *amount == 13 && item.load(Ordering::Relaxed) == 99 {
            panic!("unlucky item");
        }
        item.fetch_add(*amount, Ordering::Relaxed);
    }

    #[test]
    fn every_item_is_done_once_per_frame() {
        let pool = FramePool::new(3, add);
        let items: Vec<Arc<AtomicU32>> = (0..500).map(|_| Arc::new(AtomicU32::new(0))).collect();
        for frame in 1..=20u32 {
            pool.run(&items, frame);
        }
        let expected: u32 = (1..=20).sum();
        assert!(items.iter().all(|i| i.load(Ordering::Relaxed) == expected));
        // Items are let go after their frame.
        assert!(items.iter().all(|i| Arc::strong_count(i) == 1));
    }

    #[test]
    fn a_panicking_item_does_not_stop_the_frame() {
        let pool = FramePool::new(2, add);
        let items: Vec<Arc<AtomicU32>> = (0..120).map(|n| Arc::new(AtomicU32::new(n))).collect();
        pool.run(&items, 13);
        for (n, i) in items.iter().enumerate() {
            let want = if n == 99 { 99 } else { n as u32 + 13 };
            assert_eq!(i.load(Ordering::Relaxed), want);
        }
        // The pool still works afterwards, with no helpers too.
        pool.run(&items[..1], 1);
        assert_eq!(items[0].load(Ordering::Relaxed), 14);
        let alone = FramePool::new(0, add);
        alone.run(&items[..1], 1);
        alone.run(std::iter::empty(), 1);
        assert_eq!((alone.helpers(), items[0].load(Ordering::Relaxed)), (0, 15));
    }
}
