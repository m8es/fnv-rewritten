# fnv-engine

A personal research project: a 64-bit engine for Fallout: New Vegas, written in Rust, that runs on the
player's own game data and loads existing mods.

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
| `fnv-script` | working | Command tables read from the player's FalloutNV.exe; argument, expression and statement decoding for all compiled scripts |
| `fnv-bsa` / `bsadump` | working | BSA v104 archives: index, compressed files, threaded positioned reads |
| `fnv-vfs` | working | Archives in game priority order + loose-file overrides |
| `fnv-records` | working | Typed render records: objects, references, cells, worldspaces, terrain, texture sets |
| `fnv-nif` | working | NIF meshes: strict block decoding, scene-graph flattening into render batches |
| `fnv-dds` | working | DDS textures: BC1–BC5, uncompressed, mips, cube maps, CPU decoder |
| `fnv-jobs` / `fnv-profile` | working | Prioritised background jobs; frame timing and regression gate |
| `fnv-render` | early | wgpu renderer: meshes, textures, lit shading, offscreen capture |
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

## Ground rules

- Never commit game data, executables, or bytes from them.
- Keep this repository private while it contains logic ported closely from the decomp.
