//! GPU time per pass, from timestamp queries.
//!
//! The GPU runs a frame some time after the CPU records it, so its times
//! are read back a few frames late and never waited for. A frame is
//! measured by *marks*: each [`GpuTimer::mark`] records the GPU's clock as
//! the work recorded so far reaches it (an empty compute pass that writes
//! a timestamp as it begins), and the time from one mark to the next is
//! the time of the work between them, named by the later mark. Three
//! frames are kept in flight; when the oldest has not come back yet the
//! new frame is simply not measured, so the CPU never waits on the GPU.
//!
//! Timestamp queries are an optional device feature: without it there is
//! no timer and nothing is measured. Nothing is allocated per frame once
//! the label and result lists have grown.

use std::sync::atomic::{AtomicU8, Ordering};
use std::sync::Arc;

/// The most marks in one frame.
pub const MAX_MARKS: u32 = 16;

/// Frames measured at once.
const SLOTS: usize = 3;

/// Room for one frame's timestamps in the resolve buffer: resolving must
/// start at a multiple of the API's alignment.
const SLOT_BYTES: u64 =
    (MAX_MARKS as u64 * 8).next_multiple_of(wgpu::QUERY_RESOLVE_BUFFER_ALIGNMENT);

/// A slot's state.
const FREE: u8 = 0;
const PENDING: u8 = 1;
const READY: u8 = 2;

struct Slot {
    /// The frame's timestamps, copied for the CPU to read.
    readback: wgpu::Buffer,
    labels: Vec<&'static str>,
    state: Arc<AtomicU8>,
}

/// Measures GPU time between marks in each frame.
pub struct GpuTimer {
    queries: wgpu::QuerySet,
    /// Where queries are resolved before copying out.
    resolved: wgpu::Buffer,
    slots: Vec<Slot>,
    /// The slot of the frame being recorded, if it is measured.
    active: Option<usize>,
    next: usize,
    /// Nanoseconds per timestamp tick.
    period: f32,
    /// The last frame read back: (label, milliseconds since the mark
    /// before it).
    times: Vec<(&'static str, f32)>,
}

impl std::fmt::Debug for GpuTimer {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GpuTimer")
            .field("times", &self.times)
            .finish()
    }
}

impl GpuTimer {
    /// The device features a timer needs.
    pub const FEATURES: wgpu::Features = wgpu::Features::TIMESTAMP_QUERY;

    /// A timer, if the device was made with [`GpuTimer::FEATURES`].
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Option<Self> {
        if !device.features().contains(Self::FEATURES) {
            return None;
        }
        let per_slot = SLOT_BYTES;
        let queries = device.create_query_set(&wgpu::QuerySetDescriptor {
            label: Some("gpu timer"),
            ty: wgpu::QueryType::Timestamp,
            count: MAX_MARKS * SLOTS as u32,
        });
        let resolved = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gpu timer resolve"),
            size: SLOT_BYTES * SLOTS as u64,
            usage: wgpu::BufferUsages::QUERY_RESOLVE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let slots = (0..SLOTS)
            .map(|_| Slot {
                readback: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some("gpu timer readback"),
                    size: per_slot,
                    usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                    mapped_at_creation: false,
                }),
                labels: Vec::with_capacity(MAX_MARKS as usize),
                state: Arc::new(AtomicU8::new(FREE)),
            })
            .collect();
        Some(Self {
            queries,
            resolved,
            slots,
            active: None,
            next: 0,
            period: queue.get_timestamp_period(),
            times: Vec::with_capacity(MAX_MARKS as usize),
        })
    }

    /// Start recording a frame: take in any frame that has come back, and
    /// measure this one if a slot is free.
    pub fn begin_frame(&mut self) {
        for i in 0..self.slots.len() {
            if self.slots[i].state.load(Ordering::Acquire) == READY {
                self.read(i);
            }
        }
        let slot = &mut self.slots[self.next];
        self.active = (slot.state.load(Ordering::Acquire) == FREE).then_some(self.next);
        if self.active.is_some() {
            slot.labels.clear();
        }
    }

    /// Record a timestamp named `label` once the work recorded so far into
    /// `encoder` is done. Nothing happens outside a measured frame or past
    /// [`MAX_MARKS`].
    pub fn mark(&mut self, encoder: &mut wgpu::CommandEncoder, label: &'static str) {
        let Some(s) = self.active else { return };
        let slot = &mut self.slots[s];
        let used = slot.labels.len() as u32;
        if used >= MAX_MARKS {
            return;
        }
        encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gpu timer mark"),
            timestamp_writes: Some(wgpu::ComputePassTimestampWrites {
                query_set: &self.queries,
                beginning_of_pass_write_index: Some(s as u32 * MAX_MARKS + used),
                end_of_pass_write_index: None,
            }),
        });
        slot.labels.push(label);
    }

    /// Finish recording the frame: copy its timestamps out. Call before
    /// the encoder is submitted, then [`GpuTimer::submitted`] after.
    pub fn end_frame(&mut self, encoder: &mut wgpu::CommandEncoder) {
        let Some(s) = self.active else { return };
        let count = self.slots[s].labels.len() as u32;
        if count == 0 {
            return;
        }
        let first = s as u32 * MAX_MARKS;
        let offset = s as u64 * SLOT_BYTES;
        encoder.resolve_query_set(&self.queries, first..first + count, &self.resolved, offset);
        encoder.copy_buffer_to_buffer(
            &self.resolved,
            offset,
            &self.slots[s].readback,
            0,
            u64::from(count) * 8,
        );
    }

    /// The frame was submitted: ask for its timestamps.
    pub fn submitted(&mut self) {
        let Some(s) = self.active.take() else { return };
        let slot = &self.slots[s];
        if slot.labels.is_empty() {
            return;
        }
        let bytes = slot.labels.len() as u64 * 8;
        let state = slot.state.clone();
        state.store(PENDING, Ordering::Release);
        slot.readback
            .slice(..bytes)
            .map_async(wgpu::MapMode::Read, move |result| {
                // A failed map frees the slot without a reading.
                state.store(if result.is_ok() { READY } else { FREE }, Ordering::Release);
            });
        self.next = (self.next + 1) % self.slots.len();
    }

    /// Turn slot `i`'s timestamps into times.
    fn read(&mut self, i: usize) {
        let slot = &self.slots[i];
        let bytes = slot.labels.len() as u64 * 8;
        let mut ticks = [0u64; MAX_MARKS as usize];
        if let Ok(data) = slot.readback.slice(..bytes).get_mapped_range() {
            for (t, chunk) in ticks.iter_mut().zip(data.chunks_exact(8)) {
                *t = u64::from_le_bytes(chunk.try_into().unwrap_or([0; 8]));
            }
        }
        slot.readback.unmap();
        self.times.clear();
        for (k, label) in slot.labels.iter().enumerate().skip(1) {
            // A clock that went backwards (some drivers between passes)
            // counts as no time.
            let delta = ticks[k].saturating_sub(ticks[k - 1]);
            self.times.push((*label, delta as f32 * self.period / 1e6));
        }
        slot.state.store(FREE, Ordering::Release);
    }

    /// The last measured frame: each mark after the first with the
    /// milliseconds since the mark before it.
    pub fn times(&self) -> &[(&'static str, f32)] {
        &self.times
    }
}
