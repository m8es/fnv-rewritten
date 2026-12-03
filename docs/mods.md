# Mods: use anything from Nexus Mods, edit it with the community's tools

Status: goal stated by the owner on 2026-12-03; design.

The owner's goal: **any mod from Nexus Mods can be installed and used, and any mod can still be opened
and edited with the tools the community already has.** The engine fits into the existing modding
ecosystem; it does not create a new one.

## The rule that makes this possible

**The engine reads the game's own formats, exactly as the tools write them, and never asks for a
converted copy.**

| What a mod contains | Format | Community tools | In the engine |
|---|---|---|---|
| Plugins | `.esm` / `.esp` | GECK, FNVEdit (xEdit), Wrye Flash | `fnv-esm`, `fnv-records`: read as they are, load order and overrides as the game resolves them |
| Archives | `.bsa` (v104) | BSArch, BSA Browser, FOMM | `fnv-bsa`, `fnv-vfs`: archives and loose files with the game's priority rules |
| Meshes | `.nif` (20.2.0.7) | NifSkope, Blender (niftools), Outfit Studio | `fnv-nif` |
| Textures | `.dds` | Paint.NET, GIMP, Photoshop, texconv | `fnv-dds`: any size, including 4K |
| Animation | `.kf`, `.hkx` skeleton data | Blender, hkxcmd | planned (`fnv-anim`) |
| Scripts | compiled bytecode inside plugins | GECK + xNVSE compiler, GECK Extender | `fnv-script`: runs the bytecode the GECK produced |
| Interface | `.xml` menus, fonts | any text editor | planned: the original XML menu system, so UI mods (DarNified, Vanilla UI Plus, MCM) load |
| Sound, music, voice, lip sync | `.wav`, `.ogg`, `.mp3`, `.lip` | Audacity, GECK | planned (`fnv-audio`) |
| Settings | `.ini`, `plugins.txt` | MO2, text editors | `fnv-install`: the game's own files and rules |

Consequences the engine holds itself to:

- **No conversion step, no engine-only formats in mods.** A mod downloaded from Nexus works from the
  same files; a mod edited in the GECK or FNVEdit works the moment it is saved.
- **The engine never writes into a mod or the Data folder.** Anything it derives (shader caches,
  generated LOD, streaming indexes) goes to its own cache folder, keyed by the source file's
  contents, and is rebuilt when the source changes.
- **Mod managers keep working.** The engine is launched like the game from Mod Organizer 2 (its
  virtual file system works with 64-bit programs) or Vortex, reads the same `plugins.txt` and
  load order, and honours loose-file and archive priority and archive invalidation as the game does.
  LOOT sorts as usual.
- **Behaviour matches the original, quirks included,** because mods rely on them (see `CLAUDE.md`).
- **Tolerance.** Mods contain malformed records, odd sizes and dirty edits the original shrugs off.
  The engine accepts what the original accepts, never crashes on bad data, and reports problems in
  a log a mod author can act on.

## Script extender mods

Most large mods need NVSE and its plugins (JIP LN, JohnnyGuitar, ShowOff, kNVSE, ...). See
`docs/fnvse64.md`. In short: commands those add are implemented natively, opcode for opcode, so mod
scripts compiled against them run unchanged, and NVSE co-saves are read.

## The honest limits

"Any mod" has three exceptions that follow from being a new 64-bit engine, and each has a plan:

1. **Native plugin DLLs** (the `.dll` files of NVSE plugins) are 32-bit code that patches the
   original executable's memory; they cannot run inside a different, 64-bit program. What they
   *provide* to mods (script commands, fixes, features) is implemented in the engine instead, in
   order of how many mods depend on each. A mod that needs a plugin not yet covered says so at
   start-up, by name.
2. **ENB, ReShade presets for the original, and other Direct3D 9 injectors** hook the old renderer,
   which does not exist here. The engine's own lighting and post-processing replace them.
3. **Engine-fix mods** (NVTF, NVAC, 4GB patcher, stutter removers) fix problems this engine does not
   have; they are recognised and skipped.

Everything else (plugins, assets, scripts, interface, animations, sound) is in scope, and "works
with the mod installed from Nexus, unmodified" is the test.

## How it is checked

- Each format reader runs over the owner's whole install in tests (`FNV_DATA`), and over a growing
  set of popular mods the owner has installed in Mod Organizer 2.
- A compatibility list in `STATUS.md` tracks the most-downloaded Nexus mods by category: loads,
  renders, scripts run, plays.
- Round trip: a plugin saved by the GECK or FNVEdit loads identically; a mesh saved by NifSkope or
  Blender renders; nothing the engine does changes a file a tool then opens.
