//! bsadump: inspect FNV BSA archives.
//!
//! ```text
//! bsadump <archive.bsa>                    summary: file count, flags, types
//! bsadump <archive.bsa> --list [FILTER]    one line per file (substring filter)
//! bsadump <archive.bsa> --verify           read and decompress every file
//! bsadump <archive.bsa> --extract PATH OUT write one file to OUT
//! ```

#![forbid(unsafe_code)]

use fnv_bsa::Archive;
use std::collections::BTreeMap;
use std::process::ExitCode;
use std::time::Instant;

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let Some(path) = args.first() else {
        eprintln!("usage: bsadump <archive.bsa> [--list [FILTER] | --verify | --extract PATH OUT]");
        return ExitCode::from(2);
    };
    let t0 = Instant::now();
    let archive = match Archive::open(path) {
        Ok(a) => a,
        Err(e) => {
            eprintln!("{path}: {e}");
            return ExitCode::FAILURE;
        }
    };
    let result = match args.get(1).map(String::as_str) {
        Some("--list") => {
            let filter = args.get(2).map(|f| f.to_ascii_lowercase());
            for e in archive.entries() {
                if filter.as_deref().is_none_or(|f| e.path.contains(f)) {
                    println!(
                        "{:>10}  {}  {}",
                        e.stored_size,
                        if e.compressed { "z" } else { " " },
                        e.path
                    );
                }
            }
            Ok(())
        }
        Some("--verify") => {
            let (mut stored, mut unpacked) = (0u64, 0u64);
            let r = archive.entries().iter().try_for_each(|e| {
                let data = archive.read(e)?;
                stored += e.stored_size as u64;
                unpacked += data.len() as u64;
                Ok::<_, fnv_bsa::Error>(())
            });
            if r.is_ok() {
                println!(
                    "verified: {} files, {:.1} MB stored, {:.1} MB unpacked",
                    archive.len(),
                    stored as f64 / 1e6,
                    unpacked as f64 / 1e6
                );
            }
            r
        }
        Some("--extract") => match (args.get(2), args.get(3)) {
            (Some(p), Some(out)) => match archive.read_path(p) {
                Ok(Some(data)) => std::fs::write(out, data).map_err(fnv_bsa::Error::Io),
                Ok(None) => {
                    eprintln!("{p}: not in archive");
                    return ExitCode::FAILURE;
                }
                Err(e) => Err(e),
            },
            _ => {
                eprintln!("usage: bsadump <archive.bsa> --extract PATH OUT");
                return ExitCode::from(2);
            }
        },
        _ => {
            let mut by_ext: BTreeMap<String, (usize, u64)> = BTreeMap::new();
            for e in archive.entries() {
                let ext = e.path.rsplit_once('.').map_or("", |(_, x)| x).to_string();
                let s = by_ext.entry(ext).or_default();
                s.0 += 1;
                s.1 += e.stored_size as u64;
            }
            println!("files: {}  flags: {:#X}", archive.len(), archive.flags());
            for (ext, (n, size)) in by_ext {
                println!("  .{ext:<6} {n:>7} files  {:>9.1} MB", size as f64 / 1e6);
            }
            Ok(())
        }
    };
    match result {
        Ok(()) => {
            eprintln!("done in {:.2?}", t0.elapsed());
            ExitCode::SUCCESS
        }
        Err(e) => {
            eprintln!("error: {e}");
            ExitCode::FAILURE
        }
    }
}
