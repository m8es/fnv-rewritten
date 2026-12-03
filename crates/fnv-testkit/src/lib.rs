//! Test-only helpers shared by the fuzz tests of every parser crate.
//!
//! Fuzz tests take valid inputs, corrupt them with [`mutate`], and require
//! the parser to return an error or a value: never panic, overflow or
//! allocate without bound. The PRNG is deterministic so failures reproduce.
//!
//! [`ScratchDir`] gives tests a private folder that is removed afterwards,
//! even when the test fails.

#![forbid(unsafe_code)]

/// Small deterministic PRNG (xorshift64*), so failures reproduce.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed.max(1))
    }
    pub fn next_u64(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }
    pub fn below(&mut self, n: usize) -> usize {
        (self.next_u64() % n.max(1) as u64) as usize
    }
}

/// Apply 1–4 random corruptions: bit flips, byte overwrites, truncation,
/// insertion, or a size field set to an extreme value.
pub fn mutate(rng: &mut Rng, base: &[u8]) -> Vec<u8> {
    let mut d = base.to_vec();
    for _ in 0..1 + rng.below(4) {
        if d.is_empty() {
            break;
        }
        let i = rng.below(d.len());
        match rng.below(5) {
            0 => d[i] ^= 1 << rng.below(8),
            1 => d[i] = rng.next_u64() as u8,
            2 => d.truncate(i),
            3 => d.insert(i, rng.next_u64() as u8),
            _ => {
                let v = [0u32, 1, 0xFFFF, 0x7FFF_FFFF, 0xFFFF_FFFF][rng.below(5)];
                let end = (i + 4).min(d.len());
                d[i..end].copy_from_slice(&v.to_le_bytes()[..end - i]);
            }
        }
    }
    d
}

/// Run `f` on `n` mutations of each base input, with a fixed seed.
pub fn fuzz(seed: u64, n: usize, bases: &[Vec<u8>], mut f: impl FnMut(Vec<u8>)) {
    let mut rng = Rng::new(seed);
    for _ in 0..n {
        let base = &bases[rng.below(bases.len())];
        f(mutate(&mut rng, base));
    }
}

/// A uniquely named folder under the system temp folder, removed (with its
/// contents) when dropped, including when a test panics. Drop anything
/// holding files open inside it first: Windows will not delete open files.
pub struct ScratchDir(std::path::PathBuf);

impl ScratchDir {
    pub fn new(prefix: &str) -> Self {
        use std::sync::atomic::{AtomicU64, Ordering};
        static N: AtomicU64 = AtomicU64::new(0);
        let dir = std::env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            std::process::id(),
            N.fetch_add(1, Ordering::Relaxed)
        ));
        // A folder left by a killed run with a reused process id: start clean.
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).expect("create scratch folder");
        Self(dir)
    }

    pub fn path(&self) -> &std::path::Path {
        &self.0
    }
}

impl Drop for ScratchDir {
    fn drop(&mut self) {
        // Best effort: a failure here must not mask the test's own result.
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scratch_dirs_are_unique_and_removed() {
        let (a, b) = (
            ScratchDir::new("fnv-testkit"),
            ScratchDir::new("fnv-testkit"),
        );
        assert_ne!(a.path(), b.path());
        std::fs::write(a.path().join("f"), b"x").unwrap();
        let kept = a.path().to_path_buf();
        drop(a);
        assert!(!kept.exists());
        let held = b.path().to_path_buf();
        let r = std::panic::catch_unwind(move || {
            let _b = b;
            panic!("test failure");
        });
        assert!(r.is_err() && !held.exists());
    }
}
