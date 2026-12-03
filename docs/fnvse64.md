# FNVSE64: the built-in 64-bit script extender

Status: design, 2026-12-03. Owner goal: mods that depend on NVSE and its plugins install and run on
this engine as easily as on the original game.

## 1. What has to be compatible

Mods depend on the script extender in three ways. Each one needs a different answer.

| Dependency | How it reaches the game | FNVSE64 answer |
|---|---|---|
| **Extender commands in compiled scripts** | Plugin files contain compiled script bytecode (`SCDA`) that calls opcodes in the NVSE range (0x1400+) and in plugin ranges. | The script VM implements those opcodes natively. No DLL needed. |
| **Extender data in saves** | NVSE writes a co-save (`.nvse`) beside each `.fos`: string/array variables, event handlers, plugin chunks. | Import the co-save format, and write our own co-save chunks in the same chunked layout. |
| **Native DLL plugins** | 32-bit DLLs loaded into `FalloutNV.exe`. They register commands and also patch the executable at fixed addresses. | Can't load in a 64-bit process, and the addresses don't exist here. A stable C ABI replaces them. Plugins mods rely on most are reimplemented in-tree. |

Mods that only use extender commands, which is most of them, need nothing beyond the engine. The
compatibility work is mainly about covering command sets, not about loading DLLs.

## 2. Opcode space

The game's compiled scripts store each statement as a 16-bit opcode. FNVSE64 keeps the original
numbering exactly, so bytecode compiled by the GECK (with or without NVSE) runs unchanged.

| Range | Owner |
|---|---|
| 0x0010–0x001F | Statement opcodes: `begin`, `end`, `short`/`long`/`float`/`ref` declarations, `set`, `if`, `else`, `elseif`, `endif`, `while`, `endwhile`, reference prefix, `scriptname`, `return` |
| 0x0100–0x01CD | Console commands (206) |
| 0x1000–0x127F | Vanilla script functions (640). The executable's table ends with a marker entry at 0x1280; the decomp's opcode enum stops at 0x127B, but shipped DLC scripts call 0x127C–0x127F |
| 0x1280–0x13FF | Unused padding NVSE reserves for the original developer |
| 0x1400–… | NVSE / xNVSE commands, in xNVSE's registration order |
| Plugin ranges | Blocks the NVSE team assigns to each plugin (JIP LN, JohnnyGuitar, ShowOff, kNVSE…). Registered by the plugin that owns them. |
| 0x2000 | Debug/test range; never appears in released mods |

**The opcode registry** (`fnv-script::opcodes`) maps each opcode to a `CommandInfo`:
name, short name, parameter list (types + optional flags), return type, whether it needs a calling
reference, the owning provider, and an `Executor`. The registry is filled at startup by providers in
a fixed order: vanilla, then NVSE, then built-in plugin sets, then external FNVSE64 plugins.
Registering an opcode that's already taken is a hard error that names both providers.

**Unknown opcodes** (a mod needs a plugin set we don't implement yet) don't crash. The VM logs the
script, opcode and mod once, returns 0, and keeps running, matching what the original game does
when a plugin is missing. `fnvtool scripts --missing` lists every unimplemented opcode used by the
active load order, ranked by how many scripts call it. That's the to-do list for coverage.

## 3. Parameter and value model

Script commands take typed parameters (int, float, string, form of a given type, actor value,
axis, etc.), decoded from the bytecode by a shared extractor. NVSE added expression-evaluated
parameters, string variables and array variables. The engine models values as:

```rust
pub enum Value {
    Number(f64),             // the game stores every numeric result as a double
    Form(Option<FormRef>),   // ref / form ID; None for a null ref
    Str(StringVarId),        // NVSE string variable
    Array(ArrayVarId),       // NVSE array variable (map, stringmap or array)
}
```

String and array variables live in per-save tables with reference counting tied to the owning
script and its locals, which is how NVSE manages their lifetimes. The co-save import fills
these tables.

## 4. The plugin ABI (for new and ported plugins)

FNVSE64 plugins are 64-bit DLLs (Windows) or shared objects that export a C interface. C, C++ and
Rust can all implement it; a Rust crate `fnvse64-sdk` wraps it safely.

```c
// Exported by the plugin.
bool FNVSE64_Query(const FNVSE64Interface* fnvse, FNVSE64PluginInfo* info);
bool FNVSE64_Load(const FNVSE64Interface* fnvse);
```

`FNVSE64Interface` gives the engine version and `QueryInterface(id, version)`, which returns versioned
function tables. They mirror NVSE's interface set so ported code maps one to one:

| Interface | Purpose |
|---|---|
| `CommandTable` | Register commands in the plugin's assigned opcode block, with parameter and return types; look up commands by name or opcode |
| `Messaging` | Engine lifecycle events (post-load, new game, pre/post load game, save, exit, main loop, frame present, cell attach, ref 3D set/unset…), plus plugin-to-plugin messages |
| `Serialization` | Co-save chunks: register save/load/new-game callbacks, write typed records |
| `StringVar` / `ArrayVar` | Create and read string and array variables |
| `Script` | Call script functions and user-defined functions, compile snippets, read script locals |
| `Events` | Register native or script handlers for named events with filters (NVSE's event manager model) |
| `Data` | Typed accessors for game objects (below) |
| `Logging` | Per-plugin log files |

**What replaces memory patching.** Native NVSE plugins patch the executable to change engine
behaviour. FNVSE64 instead publishes **typed hook points** in engine systems: each one has a name,
a version and a typed context struct (e.g. `OnHit { attacker, target, weapon, damage: &mut f32 }`).
Plugins can observe or modify results through them, in priority order. Hook points are added in the
same commit as the system they belong to, so each engine subsystem ships with its hooks.

**Object access.** Plugins never get raw engine pointers or struct layouts. They get opaque handles
(`FormHandle`, `RefHandle`, `ActorHandle`) and accessor functions. That keeps the ABI stable while
the engine's internals change, which NVSE could never guarantee.

**Safety.** Plugins run in-process. A panicking Rust plugin is caught at the ABI boundary; a C/C++
crash can't be contained, but the crash log names the plugin whose frame faulted.

## 5. Built-in command sets

Implemented natively in the engine, opcode for opcode, in priority order:

1. Vanilla script functions and statements.
2. xNVSE core (string, array, form, inventory, UI, event, math, scripting commands; user-defined
   functions; lambdas; the NVSE expression evaluator).
3. JIP LN NVSE: the most-used plugin; huge command set.
4. JohnnyGuitar NVSE, ShowOff NVSE, kNVSE (animations), lStewieAl's Tweaks' script commands,
   then others in order of how often the active load order calls them.

Each set's commands are written from their documented behaviour and observed results, checked
against the behaviour of the original where possible. Their source is never copied.

## 6. Co-saves

The engine's own saves are new (64-bit, versioned). Importing an original `.fos` + `.nvse` pair is a
separate converter. It reads the co-save's chunked records (core NVSE chunks for string vars, array
vars and event handlers; plugin chunks by plugin) and maps form IDs through the save's load order.
Plugin chunks for built-in sets are imported by those sets; unknown chunks are kept as raw data and
written back so nothing is lost.

## 7. Milestones

1. **Disassembler**: parse `SCPT` and the embedded scripts in `QUST`/`INFO`/`TERM`/etc.; walk every
   statement in FalloutNV.esm + DLC with zero framing errors. Opcode histogram per range.
2. **Registry + extractor**: `CommandInfo`, parameter types, argument decoding for all vanilla commands.
3. **VM core**: statements, expressions, locals, `begin` blocks (`GameMode`, `OnActivate`, …), quest
   scripts on timers. Runs vanilla scripts in a headless world.
4. **xNVSE core** commands and string/array variables.
5. **Plugin ABI v1** (`CommandTable`, `Messaging`, `Serialization`, `Logging`) + a sample Rust plugin.
6. **Coverage tooling**: `--missing` report against popular mods; JIP LN next.
7. **Co-save import.**

## 8. Open questions

- **Opcode blocks for new plugins.** NVSE plugin opcode blocks are handed out by the NVSE team. New
  FNVSE64-only plugins need their own range that can't collide (proposal: 0x8000+, assigned in a
  registry file in this repository).
- **UI-heavy plugins.** Some plugins rewrite menus through the game's XML Tile system. Their commands
  can only be finished once the UI system (P6) exists.
