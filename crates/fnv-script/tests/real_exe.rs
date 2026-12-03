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
        (38, 206, 636)
    );

    // Spot checks that pin the layout: block 0 and the last script command.
    assert_eq!(t.block(0).unwrap().name, "GameMode");
    assert_eq!(t.command(0x127B).unwrap().name, "SystemSave");

    let named = t.script.iter().filter(|c| !c.name.is_empty()).count();
    let with_params = t.script.iter().filter(|c| !c.params.is_empty()).count();
    let conditions = t.script.iter().filter(|c| c.has_condition_eval).count();
    eprintln!("{named} named script commands, {with_params} take parameters, {conditions} usable as conditions");
    assert!(named > 600);
}

#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn decodes_every_command_call_in_the_masters() {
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
                        if StatementOp::from_opcode(st.opcode).is_some() {
                            continue;
                        }
                        total += 1;
                        if let Err(e) = fnv_script::decode_call(&t, st.opcode, st.data) {
                            failures.push(format!("{name} {} {}: {e}", r.sig, r.form_id));
                        }
                    }
                }
                Ok(())
            })
            .unwrap();
    }
    eprintln!("{total} command calls, {} failed", failures.len());
    let mut groups: std::collections::BTreeMap<String, usize> = std::collections::BTreeMap::new();
    for f in &failures {
        let key = f.split(": ").nth(1).unwrap_or("").to_string();
        *groups.entry(key).or_default() += 1;
    }
    for (k, n) in &groups {
        eprintln!("  {n:>5}  {k}");
    }
    for f in failures.iter().take(0) {
        eprintln!("  {f}");
    }
    assert!(failures.is_empty());
}
