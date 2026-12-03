//! fnvtool: look inside a complete Fallout: New Vegas install.
//!
//! ```text
//! fnvtool [options] info                 load order, archives, counts
//! fnvtool [options] record <EDID|FORMID> winning record, overrides, subrecords
//! fnvtool [options] asset <PATH> [OUT]   where an asset comes from; extract to OUT
//! fnvtool [options] find <TEXT>          assets whose path contains TEXT
//! fnvtool [options] script <EDID>        disassemble a record's scripts
//!
//! options:
//!   --data DIR      the game's Data folder (default: $FNV_DATA)
//!   --exe FILE      FalloutNV.exe for command names (default: $FNV_EXE, or ../FalloutNV.exe)
//!   --plugins FILE  plugins.txt (default: %LOCALAPPDATA%\FalloutNV\plugins.txt)
//!   --ini FILE      Fallout.ini (default: Documents\My Games\FalloutNV\Fallout.ini,
//!                   then Fallout_default.ini next to Data)
//! ```

#![forbid(unsafe_code)]

use fnv_esm::script::{self, EmbeddedScript};
use fnv_esm::{GlobalFormId, LoadOrder, Plugin};
use fnv_script::ExeTables;
use fnv_vfs::{archive_list_from_ini, Source, Vfs};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::time::Instant;

/// Official masters in their required order; used when there's no plugins.txt.
const OFFICIAL: &[&str] = &[
    "FalloutNV.esm",
    "DeadMoney.esm",
    "HonestHearts.esm",
    "OldWorldBlues.esm",
    "LonesomeRoad.esm",
    "GunRunnersArsenal.esm",
    "ClassicPack.esm",
    "MercenaryPack.esm",
    "TribalPack.esm",
    "CaravanPack.esm",
];

struct Opts {
    data: PathBuf,
    exe: Option<PathBuf>,
    plugins_txt: Option<PathBuf>,
    ini: Option<PathBuf>,
    command: Vec<String>,
}

fn parse_args() -> Result<Opts, String> {
    let mut args = std::env::args().skip(1);
    let mut data = std::env::var_os("FNV_DATA").map(PathBuf::from);
    let mut exe = std::env::var_os("FNV_EXE").map(PathBuf::from);
    let (mut plugins_txt, mut ini, mut command) = (None, None, Vec::new());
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
        command,
    })
}

fn user_dir(var: &str, rest: &[&str]) -> Option<PathBuf> {
    let mut p = PathBuf::from(std::env::var_os(var)?);
    p.extend(rest);
    p.exists().then_some(p)
}

/// Active plugins in load order: masters first, then the rest, as the game does.
fn load_order_names(opts: &Opts) -> Vec<String> {
    let txt = opts
        .plugins_txt
        .clone()
        .or_else(|| user_dir("LOCALAPPDATA", &["FalloutNV", "plugins.txt"]))
        .and_then(|p| std::fs::read_to_string(p).ok());
    let mut names: Vec<String> = match txt {
        Some(t) => t
            .lines()
            .map(|l| l.trim().trim_start_matches('*'))
            .filter(|l| !l.is_empty() && !l.starts_with('#'))
            .map(String::from)
            .collect(),
        None => OFFICIAL.iter().map(|s| s.to_string()).collect(),
    };
    if !names
        .iter()
        .any(|n| n.eq_ignore_ascii_case("FalloutNV.esm"))
    {
        names.insert(0, "FalloutNV.esm".into());
    }
    names.retain(|n| opts.data.join(n).exists());
    names.sort_by_key(|n| !n.to_ascii_lowercase().ends_with(".esm")); // stable: masters first
    names
}

fn archive_list(opts: &Opts) -> Vec<String> {
    let candidates = [
        opts.ini.clone(),
        user_dir(
            "USERPROFILE",
            &["Documents", "My Games", "FalloutNV", "Fallout.ini"],
        ),
        opts.data.parent().map(|p| p.join("Fallout_default.ini")),
    ];
    for p in candidates.into_iter().flatten() {
        if let Ok(text) = std::fs::read_to_string(&p) {
            if let Some(list) = archive_list_from_ini(&text) {
                return list;
            }
        }
    }
    Vec::new()
}

struct Game {
    lo: LoadOrder,
    vfs: Vfs,
}

fn load(opts: &Opts, with_vfs: bool) -> Result<Game, String> {
    let names = load_order_names(opts);
    let mut lo = LoadOrder::new();
    for n in &names {
        let plugin = Plugin::open(opts.data.join(n))
            .map_err(|e| format!("{n}: {e}"))?
            .map_err(|e| format!("{n}: {e}"))?;
        lo.add(n.clone(), plugin).map_err(|e| e.to_string())?;
    }
    let vfs = if with_vfs {
        Vfs::for_game(&opts.data, &archive_list(opts), &names).map_err(|e| e.to_string())?
    } else {
        Vfs::new()
    };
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

fn cmd_script(game: &Game, opts: &Opts, key: &str) -> Result<(), String> {
    let id = find_form(game, key)?.ok_or(format!("{key}: not found"))?;
    let (_, rec) = game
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
        let text = script::disassemble_with(sc, &|op| tables.command(op).map(|c| c.name.clone()))
            .map_err(|e| e.to_string())?;
        print!("{text}");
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
            "usage: fnvtool [--data DIR] [--exe FILE] [--plugins FILE] [--ini FILE] \
                  info | record <EDID|FORMID> | asset <PATH> [OUT] | find <TEXT> | script <EDID>"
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
