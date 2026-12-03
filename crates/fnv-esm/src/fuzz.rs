//! Mutation fuzzing: corrupted plugins and zlib streams must produce errors,
//! never panics, overflows or runaway allocations.

use crate::script::EmbeddedScript;
use crate::{inflate, Plugin, Sig};
use fnv_testkit::{mutate, Rng};

/// Exercise everything a consumer would do with a plugin.
fn exercise(bytes: Vec<u8>) {
    let Ok(p) = Plugin::from_bytes(bytes) else {
        return;
    };
    let _ = p.for_each_record(|_, r| {
        let _ = r.editor_id();
        if let Ok(subs) = r.subrecords() {
            if subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
                if let Ok(scripts) = EmbeddedScript::all_in(&subs) {
                    for s in scripts {
                        let _ = s.statements();
                        let _ = crate::script::disassemble(&s);
                    }
                }
            }
        }
        Ok(())
    });
}

#[test]
fn corrupted_plugins_never_panic() {
    let base = crate::tests::sample_plugin_bytes();
    let mut rng = Rng::new(0xF00D);
    for _ in 0..20_000 {
        exercise(mutate(&mut rng, &base));
    }
}

#[test]
fn random_bytes_never_panic_inflate() {
    let mut rng = Rng::new(7);
    let valid = crate::tests::compressed_sample();
    for _ in 0..20_000 {
        let d = if rng.below(2) == 0 {
            mutate(&mut rng, &valid)
        } else {
            (0..rng.below(64)).map(|_| rng.next_u64() as u8).collect()
        };
        let _ = inflate::zlib_decompress(&d, rng.next_u64() as usize);
    }
}
