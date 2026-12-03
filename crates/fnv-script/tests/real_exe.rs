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
