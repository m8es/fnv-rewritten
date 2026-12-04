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

## Physics mods

New Vegas Skinned Mesh Physics (cloth, hair and accessory physics from Skyrim's SMP framework) is an
xNVSE plugin; the engine implements its framework natively and reads the files its mods ship. See
`physics.md`.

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

## Tale of Two Wastelands and the massive overhauls

Goal stated by the owner on 2026-12-03: **Tale of Two Wastelands (TTW) is integrated, and on top of it
massive overhaul mods such as The Frontier and Fallout: New California can be added without issue.**

What "integrated" means here: TTW is a first-class, always-tested load order, not an afterthought.
The engine does not bundle or redistribute TTW or anything from Fallout 3: the owner runs TTW's own
installer against their own copies of both games, and the engine loads the result exactly as it is.

What these mods demand, beyond what a small mod does:

| Demand | Why | In the engine |
|---|---|---|
| **The script extender and its plugins, natively** | TTW needs NVSE and the JIP LN plugin to start at all; its scripts and those of the overhauls call hundreds of extender commands (JIP LN, JohnnyGuitar, ShowOff, and others) and use event handlers, arrays, strings and user-defined functions. | FNVSE64 (docs/fnvse64.md): this moves from "later" to a main track. Coverage is measured per load order: `fnvtool commands` lists every command each plugin's scripts call and which are missing. |
| **Scale** | TTW roughly doubles the game: two wastelands, all DLC of both games. The Frontier and New California add whole worldspaces, thousands of scripts and tens of gigabytes of assets. Together they pass the original's limits. | 64-bit address space, streaming with memory budgets, no fixed limits on forms, references, archives or loaded cells; more than 255 plugins handled (the original's form ID space allows 255: the engine keeps the file-format rule and lifts the practical caps around it, such as archive counts and the "mod limit" of open files). |
| **Everything the original engine does** | Overhauls use every corner: vehicles and flight built from scripts and animation tricks, custom creatures and skeletons, scripted cameras and cinematics, new weapons and animations (kNVSE), heavy quest and dialogue trees, their own menus. | No shortcuts in behaviour: the systems are built to match the original, quirks included, and each overhaul is a regression suite. |
| **Fallout 3 content rules** | TTW keeps Fallout 3's quests, perks and rules working alongside New Vegas's (karma, repair, levelling tweaks, travel between the wastelands). These are TTW's own plugins and scripts. | Nothing special: they are data and scripts like any other, which is why matching behaviour exactly matters. The engine matched is still New Vegas's (TTW runs Fallout 3's content on it); the Fallout 3 decompilation (`f3_decomp`, see CLAUDE.md) is the reference for what that content originally relied on, and for telling a New Vegas change from a shared rule. |
| **Travel between worlds** | TTW's train between the Mojave and the Capital Wasteland; the overhauls' entry points. | Treated like travel to a DLC area: a loading screen is allowed there (to confirm with the owner); everything inside each world is seamless. |

Order of work this implies:

1. The base game running end to end (the current tracks).
2. Extender core: NVSE's language features (variables of string and array type, `while`/`foreach`,
   user-defined functions, event handlers) and the NVSE + JIP LN commands TTW's own scripts call.
   TTW is "integrated" when its start-up checks pass and both wastelands load and play.
3. The commands and systems The Frontier and New California call, measured from their plugins.
4. Each of the three becomes a standing test load order: loads, renders, scripts run with no
   unimplemented command, the main quest line can be completed.

"Without issue" is the bar; these mods also have bugs of their own, which the engine must reproduce
rather than fix, unless a setting says otherwise.

## Built-in content: quest mods as part of the game

The owner wants chosen quest mods (New California, The Frontier, Dry Wells Legion Expansion, Long 15
NCR Expansion, more later) to be part of the experience rather than entries in a mod list. The
engine supports that as **content sets**, without ever shipping the mods' files:

- **The files stay the player's own downloads.** Mods are their authors' work, under their terms;
  this public repository never contains them or bytes from them (see `CLAUDE.md`). The engine
  finds them where the player installed them (the Data folder, an MO2 instance, or a folder the
  engine manages) and checks each by name and size or hash against what the set expects.
- **A content set is a small engine file** naming the plugins in order, the archives they bring,
  which optional patches go with them, and what the player sees: they load with the base game
  without a mod list, appear in the main menu's content screen (on/off per set, with what a set
  needs that is missing), and are on by default once present.
- **Integration lives in the engine, not in patches of the mods.** Where two sets clash (two
  overhauls replacing the opening, worldspace edges, the same NPC edited twice) the engine's own
  rules for that set resolve it at load time, written as data next to the set, and never written
  into the mods (they stay editable with GECK/FNVEdit).
- **Saves record the sets and their versions**, so a save made with a set says so when loaded
  without it, as the game does with missing masters.
- **Today** (`fnv_install::content`): sets are `.cset` files in the engine's `content` folder
  (the repository ships ones for The Frontier, Long 15, Dry Wells and New California, naming
  only their files). The engine looks for each set's files in the Data folder and enabled mods,
  then in every Mod Organizer 2 mod folder (enabled or not), then in `content/<id>/`; a
  complete, enabled set whose required sets are active joins the load order after the official
  masters and its folders join the Data folder just above the real one. `fnvtool sets` shows
  what was found; `--no-set ID` leaves one out.
- **Later**, the engine can also offer a set's download link and verify it, but downloading stays
  the player's action from the author's page.

## How it is checked

- Each format reader runs over the owner's whole install in tests (`FNV_DATA`), and over a growing
  set of popular mods the owner has installed in Mod Organizer 2.
- A compatibility list in `STATUS.md` tracks the most-downloaded Nexus mods by category: loads,
  renders, scripts run, plays.
- Round trip: a plugin saved by the GECK or FNVEdit loads identically; a mesh saved by NifSkope or
  Blender renders; nothing the engine does changes a file a tool then opens.
