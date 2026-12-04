//! fnvtool: look inside a complete Fallout: New Vegas install.
//!
//! ```text
//! fnvtool [options] info                 load order, archives, counts
//! fnvtool [options] record <EDID|FORMID> winning record, overrides, subrecords
//! fnvtool [options] asset <PATH> [OUT]   where an asset comes from; extract to OUT
//! fnvtool [options] find <TEXT>          assets whose path contains TEXT
//! fnvtool [options] script <EDID>        disassemble a record's scripts
//! fnvtool [options] commands             script commands by use, and which the engine lacks
//! fnvtool [options] sets                 content sets: found, missing files, active
//!
//! options:
//!   --data DIR      the game's Data folder (default: $FNV_DATA)
//!   --exe FILE      FalloutNV.exe for command names (default: $FNV_EXE, or ../FalloutNV.exe)
//!   --plugins FILE  plugins.txt (default: %LOCALAPPDATA%\FalloutNV\plugins.txt)
//!   --ini FILE      Fallout.ini (default: Documents\My Games\FalloutNV\Fallout.ini,
//!                   then Fallout_default.ini next to Data)
//!   --mo2 DIR       a Mod Organizer 2 instance: its profile's enabled mods are layered
//!                   over Data and its plugins.txt is the load order
//!   --profile NAME  the MO2 profile (default: Default)
//!   --content DIR   the content-set folder (default: $FNV_CONTENT, or `content` beside fnvtool)
//!   --no-set ID     leave a content set out (repeatable)
//! ```

#![forbid(unsafe_code)]

use fnv_esm::script::{self, EmbeddedScript};
use fnv_esm::{GlobalFormId, LoadOrder};
use fnv_install::{Install, InstallPaths};
use fnv_script::program::Program;
use fnv_script::ExeTables;
use fnv_vfs::{Source, Vfs};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

struct Opts {
    data: PathBuf,
    exe: Option<PathBuf>,
    plugins_txt: Option<PathBuf>,
    ini: Option<PathBuf>,
    mo2: Option<PathBuf>,
    profile: Option<String>,
    content: Option<PathBuf>,
    disabled_sets: Vec<String>,
    command: Vec<String>,
}

fn parse_args() -> Result<Opts, String> {
    let mut args = std::env::args().skip(1);
    let mut data = std::env::var_os("FNV_DATA").map(PathBuf::from);
    let mut exe = std::env::var_os("FNV_EXE").map(PathBuf::from);
    let (mut plugins_txt, mut ini, mut command) = (None, None, Vec::new());
    let (mut mo2, mut profile) = (None, None);
    let (mut content, mut disabled_sets) = (None, Vec::new());
    while let Some(a) = args.next() {
        let mut value = || {
            args.next()
                .map(PathBuf::from)
                .ok_or(format!("{a} needs a value"))
        };
        match a.as_str() {
            "--data" => data = Some(value()?),
            "--exe" => exe = Some(value()?),
            "--plugins" => plugins_txt = Some(value()?),
            "--ini" => ini = Some(value()?),
            "--mo2" => mo2 = Some(value()?),
            "--profile" => profile = Some(value()?.to_string_lossy().into_owned()),
            "--content" => content = Some(value()?),
            "--no-set" => disabled_sets.push(value()?.to_string_lossy().into_owned()),
            _ => command.push(a),
        }
    }
    let data = data.ok_or("no Data folder: pass --data or set FNV_DATA")?;
    let exe = exe
        .or_else(|| Some(data.parent()?.join("FalloutNV.exe")))
        .filter(|p| p.exists());
    Ok(Opts {
        data,
        exe,
        plugins_txt,
        ini,
        mo2,
        profile,
        content,
        disabled_sets,
        command,
    })
}

struct Game {
    lo: LoadOrder,
    vfs: Vfs,
}

fn install(opts: &Opts) -> Result<Install, String> {
    Install::locate(&InstallPaths {
        data: Some(opts.data.clone()),
        exe: opts.exe.clone(),
        plugins_txt: opts.plugins_txt.clone(),
        ini: opts.ini.clone(),
        mo2: opts.mo2.clone(),
        profile: opts.profile.clone(),
        content: opts.content.clone(),
        disabled_sets: opts.disabled_sets.clone(),
    })
}

fn cmd_sets(opts: &Opts) -> Result<(), String> {
    let inst = install(opts)?;
    for (path, error) in &inst.set_errors {
        println!("unreadable: {}: {error}", path.display());
    }
    if inst.sets.is_empty() {
        println!("no content sets");
    }
    for s in &inst.sets {
        let state = match (s.active, s.enabled) {
            (true, _) => "active",
            (false, false) => "turned off",
            (false, true) if !s.presence.complete() => "incomplete",
            (false, true) if !s.missing_masters.is_empty() => "missing masters",
            (false, true) => "needs another set",
        };
        println!("{} ({}): {state}", s.set.name, s.set.id);
        for f in &s.presence.found {
            let note = if f.other_version {
                "  (another version)"
            } else {
                ""
            };
            println!("  found    {}{note}", f.path.display());
        }
        for m in &s.presence.missing {
            println!("  missing  {m}");
        }
        for m in &s.presence.missing_optional {
            println!("  optional {m} (not found)");
        }
        for e in &s.presence.unsupported_extenders {
            println!("  extender {e}: the engine does not do its work yet");
        }
        for (plugin, master) in &s.missing_masters {
            println!("  master   {master} (needed by {plugin}) does not load");
        }
        for r in &s.set.requires {
            println!("  requires {r}");
        }
    }
    println!("load order: {} plugins", inst.plugins.len());
    Ok(())
}

fn load(opts: &Opts, with_vfs: bool) -> Result<Game, String> {
    let inst = install(opts)?;
    let lo = inst.load_order()?;
    let vfs = if with_vfs { inst.vfs()? } else { Vfs::new() };
    Ok(Game { lo, vfs })
}

fn find_form(game: &Game, key: &str) -> Result<Option<GlobalFormId>, String> {
    let hex = key.trim_start_matches("0x");
    if hex.len() == 8 {
        if let Ok(v) = u32::from_str_radix(hex, 16) {
            return Ok(Some(GlobalFormId(v)));
        }
    }
    let idx = game.lo.editor_id_index().map_err(|e| e.to_string())?;
    Ok(idx.get(&key.to_ascii_lowercase()).copied())
}

fn printable(d: &[u8]) -> Option<String> {
    let body = d.strip_suffix(&[0])?;
    (!body.is_empty()
        && body
            .iter()
            .all(|&b| b >= 0x20 || b == b'\t' || b == b'\r' || b == b'\n'))
    .then(|| fnv_esm::decode_cp1252(body))
}

fn cmd_record(game: &Game, key: &str) -> Result<(), String> {
    let Some(id) = find_form(game, key)? else {
        return Err(format!("{key}: no such EditorID or form ID"));
    };
    let versions = game.lo.versions(id);
    if versions.is_empty() {
        return Err(format!("{id}: not defined by any loaded plugin"));
    }
    println!("{id}");
    for (i, loc) in versions.iter().enumerate() {
        let (p, r) = game.lo.record_at(*loc).map_err(|e| e.to_string())?;
        let tag = if i + 1 == versions.len() {
            "wins"
        } else {
            "overridden"
        };
        println!("  {:<24} {} flags {:08X} [{tag}]", p.name, r.sig, r.flags);
    }
    let (owner, rec) = game.lo.get(id).map_err(|e| e.to_string())?.unwrap();
    let edids = game.lo.editor_id_index().map_err(|e| e.to_string())?;
    let by_id: std::collections::HashMap<GlobalFormId, &str> =
        edids.iter().map(|(k, v)| (*v, k.as_str())).collect();
    println!("\nsubrecords ({}):", owner.name);
    for s in rec.subrecords().map_err(|e| e.to_string())? {
        let shown = if let Some(text) = printable(&s.data) {
            format!("\"{}\"", text.replace('\n', "\\n"))
        } else if s.data.len() == 4 {
            let raw = u32::from_le_bytes(s.data[..4].try_into().unwrap());
            let gid = owner.resolve(fnv_esm::FormId(raw));
            match by_id.get(&gid) {
                Some(e) if raw != 0 => format!("{raw:08X} -> {gid} {e}"),
                _ => format!("{raw:08X}  ({} as float)", f32::from_bits(raw)),
            }
        } else {
            let hex: Vec<String> = s.data.iter().take(32).map(|b| format!("{b:02X}")).collect();
            format!(
                "{}{}",
                hex.join(" "),
                if s.data.len() > 32 { " …" } else { "" }
            )
        };
        println!("  {} {:>5}  {shown}", s.sig, s.data.len());
    }
    Ok(())
}

/// The player's reference, which has no EditorID in the game's data.
const PLAYER_REF: GlobalFormId = GlobalFormId(0x14);

/// Name of variable `index` of the script attached to `form`: the form's
/// own script (`SCPT`), its `SCRI` script, or for a placed reference the
/// script of its base object.
fn variable_name(game: &Game, form: GlobalFormId, index: u32) -> Option<String> {
    let mut id = form;
    // Reference -> base object -> script: at most two hops.
    for _ in 0..3 {
        let (owner, rec) = game.lo.get(id).ok()??;
        let subs = rec.subrecords().ok()?;
        if &rec.sig.0 == b"SCPT" {
            let script = EmbeddedScript::all_in(&subs).ok()?.into_iter().next()?;
            return script
                .locals
                .into_iter()
                .find(|l| l.index == index)
                .map(|l| l.name);
        }
        let link = subs
            .iter()
            .find(|s| &s.sig.0 == b"SCRI")
            .or_else(|| subs.iter().find(|s| &s.sig.0 == b"NAME"))?;
        let raw = u32::from_le_bytes(link.data.get(..4)?.try_into().ok()?);
        id = owner.resolve(fnv_esm::FormId(raw));
    }
    None
}

fn cmd_script(game: &Game, opts: &Opts, key: &str) -> Result<(), String> {
    let id = find_form(game, key)?.ok_or(format!("{key}: not found"))?;
    let (owner, rec) = game
        .lo
        .get(id)
        .map_err(|e| e.to_string())?
        .ok_or(format!("{id}: not defined"))?;
    let tables = match &opts.exe {
        Some(p) => std::fs::read(p)
            .map_err(|e| e.to_string())
            .and_then(|b| ExeTables::from_exe(&b).map_err(|e| e.to_string()))
            .unwrap_or_else(|e| {
                eprintln!("exe: {e}; showing opcodes only");
                ExeTables::default()
            }),
        None => ExeTables::default(),
    };
    let subs = rec.subrecords().map_err(|e| e.to_string())?;
    let scripts = EmbeddedScript::all_in(&subs).map_err(|e| e.to_string())?;
    if scripts.is_empty() {
        return Err(format!("{} {id} has no scripts", rec.sig));
    }
    for (i, sc) in scripts.iter().enumerate() {
        println!(
            "{} {id} script #{i} ({:?}, {} locals, {} refs)",
            rec.sig,
            sc.header.script_type,
            sc.locals.len(),
            sc.refs.len()
        );
        // With the command tables: source-like text, forms by EditorID.
        // Without them (no executable found): opcodes and sizes only.
        let editor_id = |f: fnv_esm::FormId| {
            let id = owner.resolve(f);
            if id == PLAYER_REF {
                return Some("Player".to_string());
            }
            let (_, r) = game.lo.get(id).ok()??;
            let subs = r.subrecords().ok()?;
            let edid = subs.iter().find(|s| &s.sig.0 == b"EDID")?;
            Some(edid.as_zstring())
        };
        let variable =
            |f: fnv_esm::FormId, index: u32| variable_name(game, owner.resolve(f), index);
        let names = fnv_script::disasm::Names {
            form: &editor_id,
            variable: &variable,
        };
        let text = if tables.script.is_empty() {
            script::disassemble(sc).map_err(|e| e.to_string())?
        } else {
            fnv_script::disasm::disassemble(&tables, sc, &names).map_err(|e| e.to_string())?
        };
        print!("{text}");
    }
    Ok(())
}

/// Count every command call in every script of the load order and list
/// the commands by use, marking those `fnv-game` does not implement.
fn cmd_commands(game: &Game, opts: &Opts) -> Result<(), String> {
    let exe = opts
        .exe
        .as_ref()
        .ok_or("the executable is needed (--exe)")?;
    let tables = std::fs::read(exe)
        .map_err(|e| e.to_string())
        .and_then(|b| ExeTables::from_exe(&b).map_err(|e| e.to_string()))?;
    let implemented: Vec<&str> = fnv_game::commands::implemented().collect();
    // Opcode to (calls, scripts using it).
    let mut uses: BTreeMap<u16, (u64, u64)> = BTreeMap::new();
    let (mut scripts, mut undecoded) = (0u64, 0u64);
    // Per plugin: scripts, those that do not decode, and calls to commands
    // the executable lacks (script extender commands).
    let mut by_plugin: BTreeMap<String, (u64, u64, u64)> = BTreeMap::new();
    // Error (positions left out) -> (scripts, the first of them).
    let mut failures: BTreeMap<String, (u64, String)> = BTreeMap::new();
    for id in game.lo.form_ids() {
        let Some((owner, rec)) = game.lo.get(id).map_err(|e| e.to_string())? else {
            continue;
        };
        let Ok(subs) = rec.subrecords() else { continue };
        let Ok(found) = EmbeddedScript::all_in(&subs) else {
            continue;
        };
        for script in found.iter().filter(|s| !s.bytecode.is_empty()) {
            scripts += 1;
            let tally = by_plugin.entry(owner.name.clone()).or_default();
            tally.0 += 1;
            let program = match Program::compile(&tables, script) {
                Ok(p) => p,
                Err(e) => {
                    undecoded += 1;
                    tally.1 += 1;
                    // Group by the error with positions left out, keeping
                    // the first script that shows it.
                    let detail = format!("{e:?}");
                    let name = detail.split([' ', '(']).next().unwrap_or("");
                    let fields: Vec<&str> = detail
                        .split(['{', ',', '}', '(', ')'])
                        .map(str::trim)
                        .filter(|f| f.contains(':') && !f.starts_with("at:"))
                        .collect();
                    let kind = format!("{name} {}", fields.join(", "));
                    let editor_id = rec
                        .subrecords()
                        .ok()
                        .and_then(|subs| {
                            subs.iter()
                                .find(|s| &s.sig.0 == b"EDID")
                                .map(|s| s.as_zstring())
                        })
                        .unwrap_or_default();
                    let entry = failures
                        .entry(kind)
                        .or_insert_with(|| (0, format!("{editor_id} ({id:?}): {detail}")));
                    entry.0 += 1;
                    continue;
                }
            };
            let mut seen = BTreeSet::new();
            program.for_each_call(&mut |opcode, _| {
                if tables.command(opcode).is_none() {
                    tally.2 += 1;
                }
                uses.entry(opcode).or_default().0 += 1;
                seen.insert(opcode);
            });
            for opcode in seen {
                uses.entry(opcode).or_default().1 += 1;
            }
        }
    }
    let name = |opcode: u16| {
        tables
            .command(opcode)
            .map_or("(script extender)", |c| c.name.as_str())
    };
    let has = |opcode: u16| {
        implemented
            .iter()
            .any(|n| n.eq_ignore_ascii_case(name(opcode)))
    };
    let total: u64 = uses.values().map(|u| u.0).sum();
    let covered: u64 = uses
        .iter()
        .filter(|(op, _)| has(**op))
        .map(|(_, u)| u.0)
        .sum();
    println!(
        "{scripts} scripts ({undecoded} do not decode), {} commands used in {total} calls",
        uses.len()
    );
    println!(
        "implemented: {} of them, covering {covered} calls ({:.1}%)",
        uses.keys().filter(|op| has(**op)).count(),
        100.0 * covered as f64 / total.max(1) as f64
    );
    println!("by plugin: scripts, not decoded, calls to script extender commands");
    for (plugin, (all, bad, extender)) in &by_plugin {
        println!("  {all:6} {bad:5} {extender:6} {plugin}");
    }
    println!("not decoded, by reason:");
    for (kind, (n, first)) in &failures {
        println!("  {n:5} {kind}\n        first: {first}");
    }
    let extender = uses
        .keys()
        .filter(|op| tables.command(**op).is_none())
        .count();
    println!("{extender} script extender commands used (named by opcode below)");
    let mut rows: Vec<_> = uses.into_iter().collect();
    rows.sort_by_key(|(opcode, (calls, _))| (std::cmp::Reverse(*calls), *opcode));
    // Written through a handle so a closed pipe (`| head`) ends the
    // listing instead of panicking.
    let mut out = std::io::stdout().lock();
    let _ = writeln!(out, "  calls scripts  command");
    for (opcode, (calls, in_scripts)) in rows {
        let mark = if has(opcode) { "+" } else { " " };
        let name = name(opcode);
        if writeln!(out, "{calls:7} {in_scripts:7} {mark} {name} ({opcode:04X})").is_err() {
            break;
        }
    }
    Ok(())
}

fn run(opts: &Opts) -> Result<(), String> {
    let cmd: Vec<&str> = opts.command.iter().map(String::as_str).collect();
    match cmd.as_slice() {
        ["info"] | [] => {
            let g = load(opts, true)?;
            println!("load order ({} plugins):", g.lo.plugins().len());
            for p in g.lo.plugins() {
                println!("  {:02X} {}", p.global_index(), p.name);
            }
            println!("archives ({}):", g.vfs.archives().len());
            for a in g.vfs.archives() {
                println!("  {} ({} files)", a.name, a.archive.len());
            }
            let loose = g
                .vfs
                .paths()
                .filter(|p| matches!(g.vfs.resolve(p), Some(Source::Loose(_))))
                .count();
            println!(
                "forms: {}   asset paths: {} ({loose} loose)",
                g.lo.form_count(),
                g.vfs.len()
            );
            println!(
                "exe: {}",
                opts.exe
                    .as_ref()
                    .map_or("not found".into(), |p| p.display().to_string())
            );
            Ok(())
        }
        ["record", key] => cmd_record(&load(opts, false)?, key),
        ["script", key] => cmd_script(&load(opts, false)?, opts, key),
        ["commands"] => cmd_commands(&load(opts, false)?, opts),
        ["sets"] => cmd_sets(opts),
        ["asset", path] | ["asset", path, _] => {
            let g = load(opts, true)?;
            let src = g.vfs.resolve(path).ok_or(format!("{path}: not found"))?;
            match src {
                Source::Loose(p) => println!("{path}: loose file {}", p.display()),
                Source::Archive(i) => println!("{path}: {}", g.vfs.archives()[*i].name),
            }
            let data = g
                .vfs
                .read(path)
                .map_err(|e| e.to_string())?
                .unwrap_or_default();
            println!("{} bytes", data.len());
            if let Some(out) = cmd.get(2) {
                std::fs::write(Path::new(out), &data).map_err(|e| e.to_string())?;
                println!("written to {out}");
            }
            Ok(())
        }
        ["find", text] => {
            let g = load(opts, true)?;
            let needle = text.to_ascii_lowercase();
            let mut hits: Vec<&str> = g.vfs.paths().filter(|p| p.contains(&needle)).collect();
            hits.sort_unstable();
            for h in &hits {
                println!("{h}");
            }
            eprintln!("{} matches", hits.len());
            Ok(())
        }
        _ => Err(
            "usage: fnvtool [--data DIR] [--exe FILE] [--plugins FILE] [--ini FILE] [--mo2 DIR [--profile NAME]] \
                  info | record <EDID|FORMID> | asset <PATH> [OUT] | find <TEXT> | script <EDID> | commands"
                .into(),
        ),
    }
}

fn main() -> ExitCode {
    let t0 = Instant::now();
    let result = parse_args().and_then(|o| run(&o));
    match result {
        Ok(()) => {
            eprintln!("({:.2?})", t0.elapsed());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("fnvtool: {e}");
            ExitCode::FAILURE
        }
    }
}
