# Contributing

Thanks for helping. This project reimplements Fallout: New Vegas's engine from scratch, so a few rules
protect it and its users. Pull requests that break them are closed.

## 1. No game content, ever

Don't commit anything from the game: no `.esm`/`.esp`/`.bsa`/`.nif`/`.dds`/`.kf` files, no bytes,
strings or text extracted from them, no screenshots or renders of game assets, and nothing from
`FalloutNV.exe`. Tests use small synthetic data built in the test, or read the contributor's own
install through `FNV_DATA` / `FNV_EXE` in `#[ignore]` tests.

## 2. Clean-room implementation

Write original code from an understanding of how the game behaves. You may use public format
documentation (UESP, NifTools, the GECK wiki), observation of the game, and the
[fnv_decomp](https://github.com/momusdigital/fnv_decomp) project as a *reference* for behaviour. Never
copy, translate or closely paraphrase code from the decompilation, from the game, or from projects
without a compatible license (for example xNVSE, which has none). Facts needed for compatibility
(addresses, opcode numbers, record and field layouts) are fine: put a comment on them saying what
they are.

## 3. Quality bar

- `cargo fmt --all`, `cargo clippy --all-targets -- -D warnings` and `cargo test` pass; CI checks
  all of them on Linux and Windows.
- Parsers never panic on bad input: they return errors. Every parser has a mutation fuzz test
  (`fnv-testkit`), and a real-data `#[ignore]` test that checks exact sizes or invariants.
- No `unsafe` (`#![forbid(unsafe_code)]` in every crate).
- One crate per subsystem, a `//!` doc at the top of every module, doc comments on public items.
- Performance-sensitive code comes with a benchmark.

## 4. Licensing

By contributing you agree that your work is licensed under MIT OR Apache-2.0, like the rest of the
project.

## Where to start

`STATUS.md` lists what's next. `docs/` has the designs for rendering and the FNVSE64 script
extender.
