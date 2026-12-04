//! Prioritised background jobs for streaming and asset work.
//!
//! A fixed set of worker threads takes the oldest job of the highest
//! priority available. Jobs return typed results through a [`Handle`]
//! that can be waited on, polled each frame, or cancelled. Cancelling a job
//! that hasn't started removes its work; one already running finishes but
//! its result is dropped. A job that panics reports the panic through its
//! handle and the worker keeps running, so one bad asset can't take down
//! the engine.
//!
//! The main thread never blocks on this system unless it chooses to `wait`.
//!
//! Work that runs every frame and must finish within it (posing characters)
//! uses [`frame::FramePool`] instead: threads that stay alive between frames
//! and a call that returns when the frame's work is done.

#![forbid(unsafe_code)]

pub mod frame;

use std::collections::VecDeque;
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;

/// Job priority, highest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Priority {
    /// Needed this frame (e.g. the cell the player is standing in).
    Critical = 0,
    High = 1,
    Normal = 2,
    Low = 3,
    /// Prefetching and cache warm-up.
    Background = 4,
}

const PRIORITIES: usize = 5;

/// Runs the job. Returns whether it panicked and a closure that publishes
/// the result to the handle. The worker updates its counters *before*
/// publishing, so anyone who sees a result also sees it counted.
type Task = Box<dyn FnOnce() -> (bool, Publish) + Send>;
type Publish = Box<dyn FnOnce() + Send>;

struct Queued {
    task: Task,
}

struct Queues {
    lanes: [VecDeque<Queued>; PRIORITIES],
    shutdown: bool,
}

struct Shared {
    queues: Mutex<Queues>,
    ready: Condvar,
    running: AtomicUsize,
    completed: AtomicUsize,
    panicked: AtomicUsize,
}

/// Why a job produced no value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum JobError {
    Cancelled,
    /// The job panicked; the message, if it was a string.
    Panicked(String),
}

impl fmt::Display for JobError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            JobError::Cancelled => write!(f, "job was cancelled"),
            JobError::Panicked(m) => write!(f, "job panicked: {m}"),
        }
    }
}

impl std::error::Error for JobError {}

struct Slot<T> {
    value: Mutex<Option<Result<T, JobError>>>,
    done: Condvar,
}

/// The result of a submitted job.
pub struct Handle<T> {
    slot: Arc<Slot<T>>,
    cancelled: Arc<AtomicBool>,
}

impl<T> Handle<T> {
    /// Block until the job finishes.
    pub fn wait(self) -> Result<T, JobError> {
        let mut v = self.slot.value.lock().unwrap_or_else(|p| p.into_inner());
        loop {
            if let Some(r) = v.take() {
                return r;
            }
            v = self.slot.done.wait(v).unwrap_or_else(|p| p.into_inner());
        }
    }

    /// Take the result if the job has finished; never blocks.
    pub fn try_take(&self) -> Option<Result<T, JobError>> {
        self.slot
            .value
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .take()
    }

    pub fn is_done(&self) -> bool {
        self.slot.value.lock().map(|v| v.is_some()).unwrap_or(true)
    }

    /// Ask for the job not to run (or its result to be discarded).
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }
}

/// Counters for the timing overlay.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Stats {
    pub queued: [usize; PRIORITIES],
    pub running: usize,
    pub completed: usize,
    pub panicked: usize,
}

pub struct JobSystem {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

impl JobSystem {
    /// Start `threads` workers (at least one).
    pub fn new(threads: usize) -> Self {
        let shared = Arc::new(Shared {
            queues: Mutex::new(Queues {
                lanes: Default::default(),
                shutdown: false,
            }),
            ready: Condvar::new(),
            running: AtomicUsize::new(0),
            completed: AtomicUsize::new(0),
            panicked: AtomicUsize::new(0),
        });
        let workers = (0..threads.max(1))
            .map(|i| {
                let s = shared.clone();
                std::thread::Builder::new()
                    .name(format!("fnv-job-{i}"))
                    .spawn(move || worker(&s))
                    .expect("failed to start a job worker thread")
            })
            .collect();
        Self { shared, workers }
    }

    /// One worker per core, leaving one for the main thread.
    pub fn with_default_threads() -> Self {
        let n = std::thread::available_parallelism().map_or(2, |n| n.get());
        Self::new(n.saturating_sub(1).max(1))
    }

    pub fn threads(&self) -> usize {
        self.workers.len()
    }

    /// Queue `f` at `priority`.
    pub fn submit<T, F>(&self, priority: Priority, f: F) -> Handle<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        let slot = Arc::new(Slot {
            value: Mutex::new(None),
            done: Condvar::new(),
        });
        let cancelled = Arc::new(AtomicBool::new(false));
        let (s, c) = (slot.clone(), cancelled.clone());
        let task: Task = Box::new(move || {
            let mut panicked = false;
            let result = if c.load(Ordering::Acquire) {
                Err(JobError::Cancelled)
            } else {
                match catch_unwind(AssertUnwindSafe(f)) {
                    Ok(v) if c.load(Ordering::Acquire) => {
                        drop(v);
                        Err(JobError::Cancelled)
                    }
                    Ok(v) => Ok(v),
                    Err(p) => {
                        panicked = true;
                        Err(JobError::Panicked(panic_message(&*p)))
                    }
                }
            };
            let publish: Publish = Box::new(move || {
                *s.value.lock().unwrap_or_else(|p| p.into_inner()) = Some(result);
                s.done.notify_all();
            });
            (panicked, publish)
        });
        {
            let mut q = self.shared.queues.lock().unwrap_or_else(|p| p.into_inner());
            q.lanes[priority as usize].push_back(Queued { task });
        }
        self.shared.ready.notify_one();
        Handle { slot, cancelled }
    }

    pub fn stats(&self) -> Stats {
        let q = self.shared.queues.lock().unwrap_or_else(|p| p.into_inner());
        Stats {
            queued: std::array::from_fn(|i| q.lanes[i].len()),
            running: self.shared.running.load(Ordering::SeqCst),
            completed: self.shared.completed.load(Ordering::SeqCst),
            panicked: self.shared.panicked.load(Ordering::SeqCst),
        }
    }
}

fn panic_message(p: &(dyn std::any::Any + Send)) -> String {
    p.downcast_ref::<&str>()
        .map(|s| s.to_string())
        .or_else(|| p.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "non-string panic".into())
}

fn worker(s: &Shared) {
    loop {
        let job = {
            let mut q = s.queues.lock().unwrap_or_else(|p| p.into_inner());
            loop {
                if let Some(j) = q.lanes.iter_mut().find_map(VecDeque::pop_front) {
                    break Some(j);
                }
                if q.shutdown {
                    break None;
                }
                q = s.ready.wait(q).unwrap_or_else(|p| p.into_inner());
            }
        };
        let Some(job) = job else { return };
        s.running.fetch_add(1, Ordering::SeqCst);
        // Cancelled jobs still run their wrapper so the handle receives
        // `Cancelled`; the user's closure is skipped inside it.
        let (panicked, publish) = (job.task)();
        if panicked {
            s.panicked.fetch_add(1, Ordering::SeqCst);
        }
        s.running.fetch_sub(1, Ordering::SeqCst);
        s.completed.fetch_add(1, Ordering::SeqCst);
        publish();
    }
}

impl Drop for JobSystem {
    /// Finishes queued work, then joins the workers.
    fn drop(&mut self) {
        self.shared
            .queues
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .shutdown = true;
        self.shared.ready.notify_all();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests;
