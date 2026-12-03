# fnv-engine

An open-source, 64-bit engine for Fallout: New Vegas, written in Rust. It runs on your own copy of
the game's data and aims to load existing mods, including ones that depend on NVSE, through a
built-in 64-bit script extender (FNVSE64).

> **You need to own Fallout: New Vegas** (the Steam PC release). This project contains no game files,
> assets or code from the game, and it never will. It is not affiliated with or endorsed by
> Bethesda Softworks, ZeniMax, Microsoft or Obsidian Entertainment. Fallout and related names are
> trademarks of their respective owners.

The behaviour reference is the matching decompilation at
[momusdigital/fnv_decomp](https://github.com/momusdigital/fnv_decomp) (Steam 1.4.0.525). This repository
contains no game files, and none are ever committed. Point the tools at your own install.

## Priorities

1. **Performance and stability** come first: no stutter, async streaming, bounded memory, measured
   frame budgets.
2. **Faithful by default**: the default look and every gameplay rule match New Vegas.
3. **Modern visual options** layered on top, each one optional: shadows, GI, volumetric clouds, dynamic
   weather, heat haze, parallax, seamless LOD, smoother animation, upscalers, HDR, ultrawide. See
   [docs/rendering.md](docs/rendering.md).

## Workspace

| Crate | Status | Purpose |
|---|---|---|
| `fnv-esm` | working | Read ESM/ESP files: TES4 header, masters, groups, records, subrecords, `XXXX` oversize fields, zlib-compressed records (std-only inflate) |
| `esmdump` | working | CLI to summarise, list, verify or disassemble a plugin |
| `fnv-script` | working | Command tables read from the player's FalloutNV.exe; decoding and source-like listings of all compiled scripts; the script VM and opcode registry |
| `fnv-game` | started | Game state scripts act on: globals, quests, stages and objectives, placed-reference state, inventories, factions, reputation, form lists, script scheduling, activation, script events, actor life, actor base values; 73 vanilla commands and their condition functions |
| `fnv-bsa` / `bsadump` | working | BSA v104 archives: index, compressed files, threaded positioned reads |
| `fnv-vfs` | working | Archives in game priority order + loose-file overrides |
| `fnv-records` | working | Typed render records: objects, references, cells, worldspaces, terrain, texture sets |
| `fnv-nif` | working | NIF meshes: strict block decoding, scene-graph flattening into render batches |
| `fnv-dds` | working | DDS textures: BC1–BC5, uncompressed, mips, cube maps, CPU decoder |
| `fnv-jobs` / `fnv-profile` | working | Prioritised background jobs; frame timing and regression gate |
| `fnv-render` | early | wgpu renderer: meshes, textures, lit shading, offscreen capture |
| `fnv-stream` | started | Streaming: cells around the camera and interiors behind nearby doors prepared on worker threads, uploaded under a per-frame byte budget, cached within a memory budget |
| `fnvtool` | working | Whole-install inspector: load order, records with overrides, assets, scripts |

```sh
cargo test
cargo run --release -p esmdump -- "<FNV>/Data/FalloutNV.esm"            # counts per record type
cargo run --release -p esmdump -- "<FNV>/Data/FalloutNV.esm" --verify   # parse everything
cargo run --release -p esmdump -- "<FNV>/Data/FalloutNV.esm" --list WEAP
```

## Mod compatibility and the script extender (FNVSE64)

The engine ships a built-in, 64-bit successor to NVSE, designed in from the start rather than bolted on:

1. **Data mods** (ESM/ESP, BSA, loose meshes/textures): load as-is.
2. **Script-extender commands in mod scripts**: mods store compiled script bytecode that calls NVSE
   and plugin opcodes. The engine's script VM implements the NVSE/xNVSE command set natively, so
   NVSE-dependent mods install and run with no extra download. The most-used plugin command sets
   (JIP LN, JohnnyGuitar, ShowOff, kNVSE, etc.) are implemented natively too, opcode-for-opcode.
3. **Native plugins**: 32-bit NVSE DLLs can't load into a 64-bit process, and they patch fixed addresses
   in the original executable that don't exist here. FNVSE64 instead gives plugin authors a stable
   C ABI (callable from C, C++ and Rust) shaped after NVSE's interfaces: command registration with
   opcode ranges, messaging, co-save serialization, string/array variables, and event handlers. It
   adds typed engine hooks (events, form and actor accessors) in place of memory patching. Existing
   plugins are ported by recompiling against it; the ones mods depend on most are ported in-tree.
4. **NVSE co-saves** (`.nvse`) are imported so existing saves keep their extender data.
5. **ENB / ReShade**: D3D9 hooks don't carry over; the engine provides its own post-processing.

## Roadmap

- **P0 Foundations**: workspace, CI, a test harness that runs against a local install (`FNV_DATA` env
  var), and a map from decomp classes to Rust modules.
- **P1 Data layer**: `fnv-esm` (done: raw reading) → typed records (`WEAP`, `NPC_`, `CELL`…),
  `fnv-bsa` (BSA v104), `fnv-vfs` (load order, overrides, loose-file priority).
  *Milestone: every record in FalloutNV.esm + DLC parses into typed structs.*
- **P2 Renderer**: `fnv-nif` (NIF 20.2.0.7), DDS textures, `fnv-render` on wgpu.
  *Milestone: free-camera walk through Goodsprings.*
- **P3 World**: cell streaming, exterior LOD, climate/weather, time of day.
- **P4 Simulation**: actor values, inventory, combat and VATS, AI packages, dialogue, quests, script VM
  with vanilla + NVSE/xNVSE opcodes; FNVSE64 plugin ABI and event hooks grow alongside each system.
- **P5 Animation and physics**: KF animation, a Havok replacement (e.g. Rapier) tuned to feel like the original.
- **P6 UI**: the XML Tile/Menu system, kept faithful so UI mods work.
- **P7 Extender ecosystem**: plugin command sets (JIP LN, JohnnyGuitar, ShowOff…), co-save import,
  in-tree ports of key plugins, a test run against curated popular mods.
- **Vertical slice**: Doc Mitchell's house through Goodsprings, playable end to end.

## Building

1. Install Rust from [rustup.rs](https://rustup.rs). The repository pins the compiler version, so
   rustup fetches the right one automatically.
2. `cargo build --release`
3. Point the tools at your install, for example on Windows:
   ```
   set FNV_DATA=C:\Program Files (x86)\Steam\steamapps\common\Fallout New Vegas\Data
   target\release\fnvtool info
   target\release\meshview meshes\architecture\goodsprings\gsprospectorsaloon.nif
   ```
4. `cargo test` runs everything that needs no game files. `cargo test --release -- --ignored`
   additionally checks every reader against your install (set `FNV_DATA`, and `FNV_EXE` for the
   script tables).

Prebuilt Windows tools from every commit on `main` are attached to its CI run on the Actions page
(artifact `fnv-rewritten-windows`). To run them from Mod Organizer 2 with your mods, see
[docs/mo2.md](docs/mo2.md).

## Contributing

Contributions are welcome. Please read [CONTRIBUTING.md](CONTRIBUTING.md) first: the clean-room
rule and "no game data in the repository" are strict.

## License

Licensed under either of [Apache License, Version 2.0](LICENSE-APACHE) or [MIT license](LICENSE-MIT)
at your option. Unless you explicitly state otherwise, any contribution intentionally submitted for
inclusion in this work, as defined in the Apache-2.0 license, shall be dual licensed as above,
without any additional terms or conditions.
