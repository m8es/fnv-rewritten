//! esmdump: summarise an FNV plugin, or list its records.
//!
//! ```text
//! esmdump <plugin.esm>                 header + record counts per type
//! esmdump <plugin.esm> --list [SIG]    one line per record (optionally one type)
//! esmdump <plugin.esm> --verify        inflate + parse every record, report errors
//! esmdump <plugin.esm> --scripts [EDID] split every script into statements; opcode stats
//!                                       (with an EditorID: disassemble that record's scripts)
//!
//! Set FNV_EXE to the game's FalloutNV.exe to show command names in listings.
//! ```

#![forbid(unsafe_code)]

use fnv_esm::script::{self, EmbeddedScript, OpcodeRange};
use fnv_esm::{Plugin, Sig};
use fnv_script::ExeTables;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        eprintln!("usage: esmdump <plugin> [--list [SIG] | --verify]");
        return ExitCode::from(2);
    };
    let mode = args.get(1).map(String::as_str);
    let filter = args.get(2).map(|s| {
        let mut b = [b' '; 4];
        for (d, c) in b.iter_mut().zip(s.bytes()) {
            *d = c;
        }
        Sig(b)
    });

    let t0 = Instant::now();
    let plugin = match Plugin::open(path) {
        Ok(Ok(p)) => p,
        Ok(Err(e)) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };

    let h = plugin.header();
    println!("file:        {path}");
    println!(
        "type:        {}",
        if h.is_master {
            "master (ESM)"
        } else {
            "plugin (ESP)"
        }
    );
    println!("version:     {:.2}", h.version);
    println!("records:     {} (header count)", h.num_records);
    if let Some(a) = &h.author {
        println!("author:      {a}");
    }
    for (i, m) in h.masters.iter().enumerate() {
        println!("master {i:02X}:   {m}");
    }

    let result = match mode {
        Some("--list") => plugin.for_each_record(|stack, r| {
            if filter.is_none_or(|f| f == r.sig) {
                let edid = r.editor_id()?.unwrap_or_default();
                println!(
                    "{}{} {} {:<40} @0x{:X}{}",
                    "  ".repeat(stack.len()),
                    r.sig,
                    r.form_id,
                    edid,
                    r.offset,
                    if r.is_compressed() { " [z]" } else { "" }
                );
            }
            Ok(())
        }),
        Some("--scripts") => scripts(&plugin, args.get(2).map(String::as_str)),
        Some("--verify") => {
            let (mut n, mut subs, mut z) = (0usize, 0usize, 0usize);
            let r = plugin.for_each_record(|_, r| {
                n += 1;
                z += r.is_compressed() as usize;
                subs += r.subrecords()?.len();
                Ok(())
            });
            if r.is_ok() {
                println!("verified:    {n} records, {subs} subrecords, {z} compressed");
            }
            r
        }
        _ => {
            let mut counts: BTreeMap<Sig, (usize, usize)> = BTreeMap::new();
            let r = plugin.for_each_record(|_, r| {
                let c = counts.entry(r.sig).or_default();
                c.0 += 1;
                c.1 += r.is_compressed() as usize;
                Ok(())
            });
            let total: usize = counts.values().map(|c| c.0).sum();
            println!("found:       {total} records in {} types\n", counts.len());
            println!("type    count  compressed");
            for (sig, (n, z)) in &counts {
                println!("{sig}  {n:>7}  {z:>10}");
            }
            r
        }
    };

    match result {
        Ok(()) => {
            eprintln!("\ndone in {:.2?}", t0.elapsed());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}

fn scripts(plugin: &Plugin, only: Option<&str>) -> fnv_esm::Result<()> {
    let names = match std::env::var_os("FNV_EXE") {
        Some(p) => match std::fs::read(&p).map(|b| ExeTables::from_exe(&b)) {
            Ok(Ok(t)) => t,
            Ok(Err(e)) => {
                eprintln!("FNV_EXE: {e}");
                ExeTables::default()
            }
            Err(e) => {
                eprintln!("FNV_EXE: {e}");
                ExeTables::default()
            }
        },
        None => ExeTables::default(),
    };
    let (mut n_scripts, mut n_empty, mut n_statements, mut n_bad_size) =
        (0usize, 0usize, 0usize, 0usize);
    let mut ranges: BTreeMap<OpcodeRange, usize> = BTreeMap::new();
    let mut distinct: BTreeMap<OpcodeRange, std::collections::BTreeSet<u16>> = BTreeMap::new();
    plugin.for_each_record(|_, r| {
        let subs = r.subrecords()?;
        if !subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
            return Ok(());
        }
        let edid = subs
            .iter()
            .find(|s| s.sig == Sig(*b"EDID"))
            .map(|s| s.as_zstring())
            .unwrap_or_default();
        for (i, sc) in EmbeddedScript::all_in(&subs)?.iter().enumerate() {
            if let Some(want) = only {
                if want.eq_ignore_ascii_case(&edid) {
                    println!(
                        "\n{} {} {} script #{i} ({:?})",
                        r.sig, r.form_id, edid, sc.header.script_type
                    );
                    print!(
                        "{}",
                        script::disassemble_with(sc, &|op| names
                            .command(op)
                            .map(|c| c.name.clone()))?
                    );
                }
                continue;
            }
            if sc.bytecode.is_empty() {
                n_empty += 1;
                continue;
            }
            n_scripts += 1;
            if sc.header.compiled_size as usize != sc.bytecode.len() {
                n_bad_size += 1;
            }
            for st in sc.statements().map_err(|e| {
                eprintln!("{} {} {edid} script #{i}: {e}", r.sig, r.form_id);
                e
            })? {
                n_statements += 1;
                *ranges.entry(st.range()).or_default() += 1;
                distinct.entry(st.range()).or_default().insert(st.opcode);
            }
        }
        Ok(())
    })?;
    if only.is_none() {
        println!(
            "scripts:     {n_scripts} with bytecode, {n_empty} empty, {n_statements} statements"
        );
        println!("size checks: {n_bad_size} scripts where SCHR compiled size != SCDA length\n");
        println!("range        statements  distinct opcodes");
        for (range, n) in &ranges {
            println!(
                "{:<12} {n:>10}  {:>16}",
                format!("{range:?}"),
                distinct[range].len()
            );
        }
    }
    Ok(())
}
