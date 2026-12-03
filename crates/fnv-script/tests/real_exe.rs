//! Checks against the owner's FalloutNV.exe. Run with
//! `FNV_EXE="<FNV>/FalloutNV.exe" cargo test -p fnv-script -- --ignored`.

use fnv_script::ExeTables;

#[test]
#[ignore = "needs FNV_EXE pointing at FalloutNV.exe (Steam 1.4.0.525)"]
fn reads_command_tables_from_the_game() {
    let Some(path) = std::env::var_os("FNV_EXE") else {
        eprintln!("FNV_EXE not set; skipping");
        return;
    };
    let t = ExeTables::from_exe(&std::fs::read(path).unwrap()).unwrap();
    assert_eq!(
        (t.blocks.len(), t.console.len(), t.script.len()),
        (38, 206, 640)
    );

    // Spot checks that pin the layout: block 0 and the last script command.
    assert_eq!(t.block(0).unwrap().name, "GameMode");
    assert_eq!(t.command(0x127B).unwrap().name, "SystemSave");
    assert_eq!(t.command(0x127F).unwrap().name, "GetInCharGen");

    let named = t.script.iter().filter(|c| !c.name.is_empty()).count();
    let with_params = t.script.iter().filter(|c| !c.params.is_empty()).count();
    let conditions = t.script.iter().filter(|c| c.has_condition_eval).count();
    eprintln!("{named} named script commands, {with_params} take parameters, {conditions} usable as conditions");
    assert!(named > 600);
}

#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn decodes_every_statement_in_the_masters() {
    use fnv_esm::script::{EmbeddedScript, StatementOp};
    use fnv_esm::{Plugin, Sig};
    let (Some(exe), Some(data)) = (std::env::var_os("FNV_EXE"), std::env::var_os("FNV_DATA"))
    else {
        eprintln!("FNV_EXE / FNV_DATA not set; skipping");
        return;
    };
    let t = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let mut total = 0usize;
    let mut failures = Vec::new();
    let mut runtime_errors = 0usize;
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        let path = std::path::Path::new(&data).join(name);
        if !path.exists() {
            continue;
        }
        let plugin = Plugin::open(&path).unwrap().unwrap();
        plugin
            .for_each_record(|_, r| {
                let subs = r.subrecords()?;
                if !subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
                    return Ok(());
                }
                for sc in EmbeddedScript::all_in(&subs)? {
                    for st in sc.statements()? {
                        if StatementOp::from_opcode(st.opcode) == Some(StatementOp::RefPrefix) {
                            continue;
                        }
                        total += 1;
                        match fnv_script::decode_stmt(&t, st.opcode, st.ref_index, st.data) {
                            Ok(
                                fnv_script::Stmt::If { expr, .. }
                                | fnv_script::Stmt::ElseIf { expr, .. }
                                | fnv_script::Stmt::While { expr, .. }
                                | fnv_script::Stmt::Set { expr, .. },
                            ) => runtime_errors += expr.stack_error as usize,
                            Ok(_) => {}
                            Err(e) => failures.push(format!("{name} {} {}: {e}", r.sig, r.form_id)),
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
    }
    eprintln!(
        "{total} statements, {} failed, {runtime_errors} expressions that error at runtime",
        failures.len()
    );
    let mut groups: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for f in &failures {
        let key = f.split_once(": ").map_or("", |x| x.1).to_string();
        *groups.entry(key).or_default() += 1;
    }
    for (k, n) in &groups {
        eprintln!("  {n:>5}  {k}");
    }
    for f in failures.iter().take(10) {
        eprintln!("  {f}");
    }
    assert!(failures.is_empty());
    // Three dialogue result scripts in FalloutNV.esm have a stray extra
    // argument in an `if`; the original halts those script runs.
    assert!(runtime_errors <= 3, "{runtime_errors}");
}
