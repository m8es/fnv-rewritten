# Working rules for this repository

Public open-source project (MIT OR Apache-2.0): a 64-bit Rust engine for Fallout: New Vegas. See `README.md` for the roadmap
and `STATUS.md` for where work stands. Work runs continuously in one long session; keep commits small so progress is never lost.

## Each session

1. Read `STATUS.md`. Take the first unchecked item in **Next up**. If it's too big for one session,
   split it in `STATUS.md` and do the first piece.
2. Do the work. Every change keeps `cargo test`, `cargo clippy --all-targets` (no warnings) and
   `cargo build --release` green. Add tests with every feature.
3. Update `STATUS.md`: tick the item, add follow-ups you discovered, append one line to the **Log**
   (date, what changed, anything learned about the game's formats).
4. Commit with a clear message and push to `main`. Small, frequent commits.
5. Message the owner only when a **milestone** (marked 🏁 in `STATUS.md`) is ready to test on their PC,
   or when a decision truly can't be made without them. Otherwise stay quiet.

## Reference material

- Behaviour reference: the matching decompilation at https://github.com/momusdigital/fnv_decomp
  (clone with `--depth 1`). Clean-room rule: read it to learn *what* the game does (formats,
  formulas, ordering, quirks, addresses), then write original Rust from that understanding. Never
  copy, translate or closely paraphrase its C++, and never paste it into this repository. Facts
  needed for compatibility (addresses, opcode numbers, field layouts) are fine, with a comment
  saying what they are.
- Second reference, for Fallout 3: https://github.com/momusdigital/f3_decomp (same engine family, one game
  earlier; clone with `--depth 1`). The engine being matched is New Vegas, so `fnv_decomp` decides. Use
  the Fallout 3 one for what Tale of Two Wastelands brings along (how Fallout 3's own records and scripts
  were meant to behave, where New Vegas changed a rule) and as a second view where the New Vegas source
  is hard to read. The same clean-room rule applies to it in full.
- Game data lives only on the owner's PC (`E:\SteamLibrary\steamapps\common\Fallout New Vegas\Data`).
  Cloud sessions don't have it, so test with synthetic data built in the tests. Code that needs real
  files reads them from the `FNV_DATA` environment variable and is skipped (`#[ignore]` or an early
  return) when it isn't set.

## Engineering priorities

The owner's targets (docs/rendering.md has the acceptance scenes): 4K textures, realistic lighting
and shadows, hundreds of NPCs in one area, no LOD pop-in, no loading screens (entering and leaving
interiors is seamless; only travel to DLC areas may show one) with quests working exactly as in the
original, all at a stable 60 fps minimum, in an
optimised, stable, organised engine. The target machine is the owner's PC (RTX 5090); other hardware is
tuned later, once the owner is satisfied. Design every system so it can meet them; never trade them away
for a quicker feature.

Mods (docs/mods.md): any mod from Nexus Mods must install and work unmodified, and stay editable
with the community's tools (GECK, FNVEdit, NifSkope, Blender, Mod Organizer 2...). So the engine reads
the game's own formats as those tools write them, never requires converted or engine-only files, and
never writes into a mod or the Data folder (derived data goes to the engine's own cache). Tale of Two
Wastelands is a first-class, always-tested load order, and massive overhauls (The Frontier, Fallout:
New California) must work on top of it; so the script extender (FNVSE64) and scale without fixed
limits are core requirements, not extras.

Workshop mode (docs/workshop.md): a Fallout 4-style build mode at some locations is a planned,
optional engine feature, defined by plugin data and driven by scripts, built after the base game
plays; it must leave vanilla behaviour untouched when unused, and uses nothing from Fallout 4.

DLSS 5 (docs/rendering.md): NVIDIA DLSS 5 with an in-game panel to tune it is a goal. NVIDIA's SDK
and DLLs are never committed; the one crate that talks to them (`fnv-dlss`) is the only place `unsafe`
and foreign code are allowed, and the engine must run unchanged without it. The renderer produces
motion vectors, depth, jitter and G-buffer data from the start so the feature slots in.

Performance and stability come before features. No blocking I/O on the main thread, no per-frame
allocations in hot paths, data-oriented layouts for anything iterated per frame, and a benchmark
for every system that runs per frame. Default behaviour and look are faithful to the original;
enhancements (docs/rendering.md) are optional settings.

## Quality bar (every change)

The owner wants this extremely organised, efficient, stable, optimised and bug-free. Concretely:

- **Organisation.** One crate per subsystem (`fnv-<area>`); tools are separate binary crates. Each
  module starts with a `//!` doc that explains the format or system it handles. Public items have
  doc comments. No dead code, no commented-out code, no scratch examples left in the tree.
- **No panics on data.** Parsers return errors for any malformed input; `unwrap`/`expect`/indexing
  that can fail on file contents are bugs. Sizes and counts read from files are checked against the
  available bytes before allocating.
- **Fuzzing.** Every parser has a mutation fuzz test (`fnv-testkit::fuzz`) over valid samples, run in
  debug builds so integer overflow also fails.
- **Real-data verification.** Every format reader has an `#[ignore]` test that runs over the owner's
  full install (`FNV_DATA`/`FNV_EXE`) and checks exact sizes or invariants, not just "no error".
- **No unsafe.** Every crate has `#![forbid(unsafe_code)]`. If a future system (GPU, SIMD, FFI for
  plugins) truly needs it, isolate it in one module with a safety comment per block.
- **Performance.** Hot paths get a benchmark before optimisation and a regression gate after.
  Prefer flat arrays, no per-frame allocation, positioned reads, and work on worker threads.
- **CI is the gate.** fmt, clippy `-D warnings`, tests and a release build on Linux and Windows must
  all pass before moving on. Check the run after every push (`gh run list`), not just local results.
- **Pinned toolchain.** `rust-toolchain.toml` fixes the compiler; upgrade it deliberately in its own
  commit. In cloud sessions (no access to rust-lang.org) prefix cargo with `RUSTUP_TOOLCHAIN=stable`.

## Hard rules

- Never commit game data, executables, BSA/ESM contents, extracted assets or bytes from them.
- The repository is public. Nothing from the game (files, bytes, extracted text, renders of game
  assets) and nothing copied from the decomp or other unlicensed sources (e.g. xNVSE) goes in it.
- Match the game's behaviour, including its quirks (e.g. zlib checksums are not verified because the
  game's patched zlib doesn't verify them, and shipped data depends on that).
- Prefer the standard library; add a crate only when it saves real work, and note why in the log.
- Windows x64 is the primary target; keep everything building on Linux too (CI and cloud sessions).
