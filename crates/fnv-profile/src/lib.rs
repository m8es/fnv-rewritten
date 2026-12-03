//! Frame timing for the performance overlay and benchmarks.
//!
//! Each frame, named scopes record how long they took. The profiler keeps
//! the last `history` frames in fixed arrays, so after the first frame that
//! uses a scope no further allocation happens. Reports give the mean,
//! median, 95th and 99th percentile and worst time per scope and for the
//! whole frame: the numbers the frame-budget rules in docs/rendering.md are
//! written in.

#![forbid(unsafe_code)]

use std::time::{Duration, Instant};

/// Statistics over the recorded frames, in milliseconds.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Summary {
    pub samples: usize,
    pub mean: f64,
    pub p50: f64,
    pub p95: f64,
    pub p99: f64,
    pub max: f64,
}

impl Summary {
    /// Summarise millisecond samples. `scratch` is reused to avoid allocating.
    pub fn of(samples: &[f64], scratch: &mut Vec<f64>) -> Self {
        if samples.is_empty() {
            return Summary::default();
        }
        scratch.clear();
        scratch.extend_from_slice(samples);
        scratch.sort_by(|a, b| a.total_cmp(b));
        let pick = |q: f64| scratch[((scratch.len() - 1) as f64 * q).round() as usize];
        Summary {
            samples: scratch.len(),
            mean: scratch.iter().sum::<f64>() / scratch.len() as f64,
            p50: pick(0.50),
            p95: pick(0.95),
            p99: pick(0.99),
            max: scratch[scratch.len() - 1],
        }
    }
}

struct Scope {
    name: &'static str,
    /// Milliseconds per frame slot; a scope run several times in one frame
    /// accumulates.
    ring: Vec<f64>,
}

pub struct Profiler {
    history: usize,
    frame: usize,
    frames_recorded: usize,
    frame_start: Option<Instant>,
    frame_ring: Vec<f64>,
    scopes: Vec<Scope>,
    scratch: Vec<f64>,
}

impl Profiler {
    /// Keep timings for the last `history` frames (at least 1).
    pub fn new(history: usize) -> Self {
        let history = history.max(1);
        Self {
            history,
            frame: 0,
            frames_recorded: 0,
            frame_start: None,
            frame_ring: vec![0.0; history],
            scopes: Vec::new(),
            scratch: Vec::with_capacity(history),
        }
    }

    pub fn begin_frame(&mut self) {
        let slot = self.frame % self.history;
        for s in &mut self.scopes {
            s.ring[slot] = 0.0;
        }
        self.frame_start = Some(Instant::now());
    }

    pub fn end_frame(&mut self) {
        if let Some(start) = self.frame_start.take() {
            self.frame_ring[self.frame % self.history] = ms(start.elapsed());
            self.frame += 1;
            self.frames_recorded = (self.frames_recorded + 1).min(self.history);
        }
    }

    /// Add a measured duration to `name` for the current frame.
    pub fn record(&mut self, name: &'static str, d: Duration) {
        let slot = self.frame % self.history;
        let i = match self
            .scopes
            .iter()
            .position(|s| std::ptr::eq(s.name, name) || s.name == name)
        {
            Some(i) => i,
            None => {
                self.scopes.push(Scope {
                    name,
                    ring: vec![0.0; self.history],
                });
                self.scopes.len() - 1
            }
        };
        self.scopes[i].ring[slot] += ms(d);
    }

    /// Time `f` as scope `name`.
    pub fn scope<T>(&mut self, name: &'static str, f: impl FnOnce() -> T) -> T {
        let start = Instant::now();
        let out = f();
        self.record(name, start.elapsed());
        out
    }

    fn recorded<'a>(&self, ring: &'a [f64]) -> &'a [f64] {
        // Until the ring fills, only the first `frames_recorded` slots are real.
        &ring[..self.frames_recorded]
    }

    pub fn frame_summary(&mut self) -> Summary {
        let n = self.frames_recorded;
        Summary::of(&self.frame_ring[..n], &mut self.scratch)
    }

    /// Per-scope summaries, in first-use order.
    pub fn scope_summaries(&mut self) -> Vec<(&'static str, Summary)> {
        let mut out = Vec::with_capacity(self.scopes.len());
        for i in 0..self.scopes.len() {
            let samples = self.recorded(&self.scopes[i].ring).to_vec();
            out.push((
                self.scopes[i].name,
                Summary::of(&samples, &mut self.scratch),
            ));
        }
        out
    }

    pub fn frames(&self) -> usize {
        self.frame
    }
}

fn ms(d: Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

/// Compare a measured summary against a stored baseline. A benchmark has
/// regressed only if its median is more than `tolerance` slower (0.05 = 5%)
/// *and* above the baseline's 95th percentile, i.e. outside the noise the
/// baseline itself showed. Differences under `floor_ms` are ignored, which
/// keeps very fast benchmarks from flapping.
pub fn regressed(baseline: &Summary, now: &Summary, tolerance: f64, floor_ms: f64) -> bool {
    let slower = now.p50 - baseline.p50 > floor_ms && now.p50 > baseline.p50 * (1.0 + tolerance);
    slower && now.p50 > baseline.p95
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn summary_percentiles() {
        let samples: Vec<f64> = (1..=100).map(f64::from).collect();
        let s = Summary::of(&samples, &mut Vec::new());
        assert_eq!(
            (s.samples, s.p50, s.p95, s.p99, s.max),
            (100, 51.0, 95.0, 99.0, 100.0)
        );
        assert!((s.mean - 50.5).abs() < 1e-9);
        assert_eq!(Summary::of(&[], &mut Vec::new()), Summary::default());
    }

    #[test]
    fn records_scopes_per_frame_and_wraps() {
        let mut p = Profiler::new(4);
        for f in 0..10 {
            p.begin_frame();
            p.record("cull", Duration::from_millis(1));
            p.record("cull", Duration::from_millis(1)); // accumulates within a frame
            if f % 2 == 0 {
                p.record("stream", Duration::from_millis(3));
            }
            p.end_frame();
        }
        assert_eq!(p.frames(), 10);
        let s = p.scope_summaries();
        assert_eq!(s[0].0, "cull");
        assert_eq!(s[0].1.samples, 4);
        assert!((s[0].1.p50 - 2.0).abs() < 1e-6);
        // Last 4 frames are 6..9: stream ran in 6 and 8.
        assert_eq!(s[1].0, "stream");
        assert!((s[1].1.max - 3.0).abs() < 1e-6);
        assert!((s[1].1.mean - 1.5).abs() < 1e-6, "ran in 2 of the 4 frames");
        assert_eq!(p.frame_summary().samples, 4);
    }

    #[test]
    fn scope_measures_real_time() {
        let mut p = Profiler::new(8);
        p.begin_frame();
        let v = p.scope("sleep", || {
            std::thread::sleep(Duration::from_millis(5));
            42
        });
        p.end_frame();
        assert_eq!(v, 42);
        let s = p.scope_summaries()[0].1;
        assert!(s.max >= 5.0, "{s:?}");
        assert!(p.frame_summary().max >= s.max);
    }

    #[test]
    fn regression_gate() {
        let base = Summary {
            samples: 100,
            mean: 10.0,
            p50: 10.0,
            p95: 12.0,
            p99: 13.0,
            max: 15.0,
        };
        let same = base;
        let slower = Summary { p50: 13.0, ..base };
        let within_noise = Summary { p50: 11.0, ..base }; // +10% but under the old p95
        let tiny = Summary {
            p50: 0.010,
            p95: 0.012,
            ..base
        };
        let tiny_slower = Summary {
            p50: 0.013,
            p95: 0.015,
            ..base
        };
        assert!(!regressed(&base, &same, 0.05, 0.05));
        assert!(regressed(&base, &slower, 0.05, 0.05));
        assert!(!regressed(&base, &within_noise, 0.05, 0.05));
        assert!(
            !regressed(&tiny, &tiny_slower, 0.05, 0.05),
            "noise below the floor is ignored"
        );
    }
}
