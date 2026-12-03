//! esmdump: summarise an FNV plugin, or list its records.
//!
//! ```text
//! esmdump <plugin.esm>                 header + record counts per type
//! esmdump <plugin.esm> --list [SIG]    one line per record (optionally one type)
//! esmdump <plugin.esm> --verify        inflate + parse every record, report errors
//! ```

use fnv_esm::{Plugin, Sig};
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
