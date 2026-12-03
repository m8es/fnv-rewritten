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

/// Listings line up with the shipped source text: for every script with
/// source, the statements' first words match the source lines' first words
/// (command short names allowed), statement for statement.
#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn listings_match_the_source_text_line_for_line() {
    use fnv_esm::script::EmbeddedScript;
    use fnv_esm::{Plugin, Sig};
    use fnv_script::disasm::{listing, source_lines, Names};
    let (Some(exe), Some(data)) = (std::env::var_os("FNV_EXE"), std::env::var_os("FNV_DATA"))
    else {
        eprintln!("FNV_EXE / FNV_DATA not set; skipping");
        return;
    };
    let t = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let short: std::collections::HashMap<String, String> = t
        .script
        .iter()
        .chain(&t.console)
        .chain(&t.blocks)
        .filter(|c| !c.short_name.is_empty())
        .map(|c| {
            (
                c.name.to_ascii_lowercase(),
                c.short_name.to_ascii_lowercase(),
            )
        })
        .collect();
    let plugin = Plugin::open(std::path::Path::new(&data).join("FalloutNV.esm"))
        .unwrap()
        .unwrap();
    let (mut scripts, mut exact, mut lines, mut shown) = (0usize, 0usize, 0usize, 0);
    let mut mismatches: std::collections::BTreeMap<(String, String), usize> = Default::default();
    plugin
        .for_each_record(|_, r| {
            let subs = r.subrecords()?;
            if !subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
                return Ok(());
            }
            for sc in EmbeddedScript::all_in(&subs)? {
                let Some(src) = sc.source.as_deref().filter(|_| !sc.bytecode.is_empty()) else {
                    continue;
                };
                let Ok(list) = listing(&t, &sc, &Names::NONE) else {
                    continue; // the three scripts with a broken expression
                };
                let want = source_lines(src);
                scripts += 1;
                lines += list.len();
                let same = |got: &str, want: &str| {
                    got == want || short.get(got).is_some_and(|s| s == want)
                };
                if list.len() == want.len() && list.iter().zip(&want).all(|(l, w)| same(&l.head, w))
                {
                    exact += 1;
                } else {
                    let first = list
                        .iter()
                        .map(|l| l.head.as_str())
                        .zip(want.iter().map(String::as_str))
                        .find(|(g, w)| !same(g, w))
                        .unwrap_or(("<end>", "<end>"));
                    *mismatches
                        .entry((first.0.to_string(), first.1.to_string()))
                        .or_default() += 1;
                    if shown < 3 {
                        shown += 1;
                        eprintln!(
                            "{} {}: {} statements vs {} source lines, first difference {first:?}",
                            r.sig,
                            r.form_id,
                            list.len(),
                            want.len()
                        );
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    eprintln!("{exact} of {scripts} scripts match line for line ({lines} statements)");
    let mut top: Vec<_> = mismatches.into_iter().collect();
    top.sort_by_key(|(_, n)| std::cmp::Reverse(*n));
    for ((got, want), n) in top.iter().take(15) {
        eprintln!("  {n:>5}  listing {got:?} vs source {want:?}");
    }
    assert!(scripts > 10_000);
    // What is left are stray junk lines the compiler tolerated (rows of
    // `=` or `-` outside comments).
    assert!(exact * 1000 >= scripts * 999, "{exact}/{scripts}");
}

/// Every shipped script runs through the VM against a do-nothing world
/// (commands, globals and other scripts' variables all read 0): no panics,
/// and the only halts are the ones such a world must cause.
#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn every_script_runs_in_an_empty_world() {
    use fnv_esm::script::EmbeddedScript;
    use fnv_esm::{FormId, Plugin, Sig};
    use fnv_script::vm::{CallSite, Host, Locals, Machine, Outcome};
    struct Empty(Locals);
    impl Host for Empty {
        fn local(&mut self, index: u32) -> Option<f64> {
            self.0.get(index)
        }
        fn set_local(&mut self, index: u32, value: f64) -> bool {
            self.0.set(index, value)
        }
        fn global(&mut self, _: FormId) -> Option<f64> {
            Some(0.0)
        }
        fn set_global(&mut self, _: FormId, _: f32) -> bool {
            true
        }
        fn variable(&mut self, _: FormId, _: u16) -> Option<f64> {
            Some(0.0)
        }
        fn set_variable(&mut self, _: FormId, _: u16, _: f64) -> bool {
            true
        }
        fn form_value(&mut self, f: FormId) -> f64 {
            f.0 as f64
        }
        fn call(&mut self, _: &CallSite<'_>) -> Option<f64> {
            Some(0.0)
        }
    }
    let (Some(exe), Some(data)) = (std::env::var_os("FNV_EXE"), std::env::var_os("FNV_DATA"))
    else {
        eprintln!("FNV_EXE / FNV_DATA not set; skipping");
        return;
    };
    let t = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let plugin = Plugin::open(std::path::Path::new(&data).join("FalloutNV.esm"))
        .unwrap()
        .unwrap();
    let (mut runs, mut finished, mut returned) = (0usize, 0usize, 0usize);
    let mut halts: std::collections::BTreeMap<String, usize> = Default::default();
    plugin
        .for_each_record(|_, r| {
            let subs = r.subrecords()?;
            if !subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
                return Ok(());
            }
            for sc in EmbeddedScript::all_in(&subs)? {
                let stmts: Option<Vec<_>> = sc
                    .statements()?
                    .iter()
                    .map(|st| fnv_script::decode_stmt(&t, st.opcode, st.ref_index, st.data).ok())
                    .collect();
                let Some(stmts) = stmts else { continue };
                // Each block on its own (from its `begin`), or the whole
                // script when it has none (result scripts).
                let mut starts: Vec<usize> = stmts
                    .iter()
                    .enumerate()
                    .filter(|(_, s)| matches!(s, fnv_script::Stmt::Begin { .. }))
                    .map(|(i, _)| i)
                    .collect();
                if starts.is_empty() {
                    starts.push(0);
                }
                for start in starts {
                    let outcome = Machine {
                        script: &sc,
                        host: &mut Empty(Locals::for_script(&sc)),
                        this: None,
                    }
                    .run(&stmts[start..]);
                    runs += 1;
                    match outcome {
                        Outcome::Finished => finished += 1,
                        Outcome::Returned => returned += 1,
                        Outcome::Halted { error, .. } => {
                            *halts.entry(error.to_string()).or_default() += 1
                        }
                    }
                }
            }
            Ok(())
        })
        .unwrap();
    eprintln!("{runs} runs: {finished} finished, {returned} returned, halts {halts:?}");
    assert!(runs > 15_000);
    // With every value 0, the only possible errors are divisions by a
    // variable or command result, and the three scripts with a broken `if`.
    let allowed = [
        "division by zero",
        "expression does not reduce to one value",
    ];
    assert!(
        halts.keys().all(|k| allowed.contains(&k.as_str())),
        "{halts:?}"
    );
}

/// Every shipped script compiles into a program; block types are the ones
/// the executable names.
#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn every_script_compiles_into_blocks() {
    use fnv_esm::script::EmbeddedScript;
    use fnv_esm::{Plugin, Sig};
    use fnv_script::program::{block_type, Program};
    let (Some(exe), Some(data)) = (std::env::var_os("FNV_EXE"), std::env::var_os("FNV_DATA"))
    else {
        eprintln!("FNV_EXE / FNV_DATA not set; skipping");
        return;
    };
    let t = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let plugin = Plugin::open(std::path::Path::new(&data).join("FalloutNV.esm"))
        .unwrap()
        .unwrap();
    let (mut programs, mut failed, mut blockless) = (0usize, 0usize, 0usize);
    let mut kinds: std::collections::BTreeMap<u16, usize> = Default::default();
    plugin
        .for_each_record(|_, r| {
            let subs = r.subrecords()?;
            if !subs.iter().any(|s| s.sig == Sig(*b"SCHR")) {
                return Ok(());
            }
            for sc in EmbeddedScript::all_in(&subs)? {
                match Program::compile(&t, &sc) {
                    Ok(p) => {
                        programs += 1;
                        blockless += p.blocks.is_empty() as usize;
                        for b in &p.blocks {
                            *kinds.entry(b.kind).or_default() += 1;
                        }
                    }
                    Err(_) => failed += 1,
                }
            }
            Ok(())
        })
        .unwrap();
    let mut top: Vec<_> = kinds.iter().collect();
    top.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let names: Vec<String> = top
        .iter()
        .take(8)
        .map(|(k, n)| format!("{} {n}", t.block(**k).map_or("?", |b| b.name.as_str())))
        .collect();
    eprintln!(
        "{programs} programs ({blockless} without blocks), {failed} failed; blocks: {names:?}"
    );
    assert_eq!(failed, 0);
    assert!(kinds.keys().all(|k| t.block(*k).is_some()));
    // OnTriggerEnter (706) narrowly beats GameMode (663) in FalloutNV.esm.
    let game_mode = block_type(&t, "GameMode").unwrap();
    assert!(top.iter().take(3).any(|(k, _)| **k == game_mode));
}
