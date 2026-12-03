//! Checks against the real game (`FNV_DATA` and `FNV_EXE`):
//! `cargo test -p fnv-game --release -- --ignored --nocapture`.

use fnv_esm::{LoadOrder, Plugin};
use fnv_game::Game;
use fnv_script::ExeTables;

/// The game starts from FalloutNV.esm, and setting every stage of every
/// quest runs every stage result script without a panic. The commands the
/// scripts call that are not implemented yet are listed by use.
#[test]
#[ignore = "needs FNV_EXE and FNV_DATA"]
fn every_stage_of_every_quest_can_be_set() {
    let (Some(exe), Some(data)) = (std::env::var_os("FNV_EXE"), std::env::var_os("FNV_DATA"))
    else {
        eprintln!("FNV_EXE / FNV_DATA not set; skipping");
        return;
    };
    let tables = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let mut lo = LoadOrder::new();
    let path = std::path::Path::new(&data).join("FalloutNV.esm");
    lo.add("FalloutNV.esm", Plugin::open(path).unwrap().unwrap())
        .unwrap();
    let ids = lo.editor_id_index().unwrap();
    let mut game = Game::new(&lo, &tables).unwrap();
    eprintln!(
        "{} quests, {} commands implemented",
        game.quest_count(),
        game.command_count()
    );
    assert!(game.quest_count() > 400);
    assert_eq!(
        game.command_count(),
        73,
        "every implemented command is in the table"
    );

    // The tutorial quest: start enabled, and its first stage's result
    // stops the quest before it.
    let (vcg00, vcg01) = (ids["vcg00"], ids["vcg01"]);
    let first = game.quest(vcg01).unwrap().def.stages[0].index as u8;
    assert!(game.set_stage(vcg01, first));
    let q = game.quest(vcg01).unwrap();
    assert!(q.running && q.stage_done(first) && q.stage == first);
    eprintln!(
        "VCG01 stage {first}: VCG00 running {}, VCG01 variables {:?}",
        game.quest(vcg00).unwrap().running,
        q.locals
    );
    assert!(!game.quest(vcg00).unwrap().running, "StopQuest VCG00 ran");

    // Locations: Doc Mitchell stands in his house, an interior, which is
    // not where Sunny Smiles (in the Goodsprings saloon) is.
    let (doc, sunny) = (ids["docmitchellref"], ids["sunnyref"]);
    let doc_cell = game.cell_of(doc).expect("Doc Mitchell is placed in a cell");
    assert_eq!(game.worldspace_of(doc_cell), None);
    assert!(game.in_cell(doc, doc_cell) && !game.in_same_cell(doc, sunny));
    assert_eq!(game.distance(doc, sunny), Some(f32::MAX));
    assert_eq!(game.distance(doc, doc), Some(0.0));

    // Activation, in a fresh game: the player activates every placed
    // object once. Each either does its default activation, or its script
    // decides (and may still ask for the default), or it is locked or
    // disabled. Nothing may stop a script with an error.
    let mut game = Game::new(&lo, &tables).unwrap();
    let mut placed = Vec::new();
    for owner in lo.plugins() {
        owner
            .plugin
            .for_each_record(|_, r| {
                if r.record_type() == fnv_esm::RecordType::Refr {
                    placed.push(owner.resolve(r.form_id));
                }
                Ok(())
            })
            .unwrap();
    }
    let start = std::time::Instant::now();
    let (mut default, mut scripted) = (0usize, 0usize);
    for reference in &placed {
        let before = game.pending_events().len();
        let happened = game.activate(*reference, fnv_game::PLAYER_REF);
        if game.action_ref(*reference).is_some() {
            if happened {
                default += 1;
            } else {
                scripted += 1;
            }
        }
        assert!(game.pending_events().len() >= before);
        game.drain_events();
    }
    eprintln!(
        "activated {} references in {:?}: {default} by default, {scripted} left to their script; halts {:?}",
        placed.len(),
        start.elapsed(),
        game.halts
    );
    assert!(default > 100_000 && scripted > 500);
    assert!(game.halts.is_empty(), "{:?}", game.halts);

    // Reference scripts: with the Prospector Saloon and Doc Mitchell's
    // house loaded, their scripted references run every frame.
    let mut game = Game::new(&lo, &tables).unwrap();
    let cells = [ids["gsprospectorsalooninterior"], doc_cell];
    game.set_loaded_cells(&cells);
    let active = game.active_reference_count();
    let start = std::time::Instant::now();
    let mut runs = 0;
    for _ in 0..600 {
        runs += game.tick(1.0 / 60.0);
    }
    eprintln!(
        "two interiors loaded: {active} scripted references, {runs} script runs; 600 frames took {:?} each; halts {:?}",
        start.elapsed() / 600,
        game.halts
    );
    assert!(active > 0 && runs >= 600, "{active} scripted, {runs} runs");

    // The same with every cell of the game loaded at once (far more than
    // the game ever has): every reference script that has a GameMode
    // block runs ten frames without an error stopping one.
    let mut game = Game::new(&lo, &tables).unwrap();
    let mut every_cell = std::collections::BTreeSet::new();
    for reference in &placed {
        every_cell.extend(game.cell_of(*reference));
    }
    let every_cell: Vec<_> = every_cell.into_iter().collect();
    game.set_loaded_cells(&every_cell);
    let active = game.active_reference_count();
    let start = std::time::Instant::now();
    for _ in 0..10 {
        game.tick(1.0 / 60.0);
    }
    let unimplemented: u64 = game.missing.values().sum();
    eprintln!(
        "{} cells loaded: {active} scripted references, {:?} per frame, {unimplemented} calls to commands not implemented yet; halts {:?}",
        every_cell.len(),
        start.elapsed() / 10,
        game.halts
    );
    assert!(active > 1_000);
    assert!(game.halts.is_empty(), "{:?}", game.halts);

    // Life: nobody is dead when the game is read (no placed actor carries
    // a "dead" record flag); then everyone who can die is killed by the
    // player, and the scripts that
    // hear of it (OnDeath blocks) run without an error.
    let mut game = Game::new(&lo, &tables).unwrap();
    let mut actors = Vec::new();
    for owner in lo.plugins() {
        owner
            .plugin
            .for_each_record(|_, r| {
                if matches!(
                    r.record_type(),
                    fnv_esm::RecordType::Achr | fnv_esm::RecordType::Acre
                ) {
                    actors.push(owner.resolve(r.form_id));
                }
                Ok(())
            })
            .unwrap();
    }
    let corpses = actors.iter().filter(|a| game.is_dead(**a)).count();
    game.set_loaded_cells(&every_cell);
    game.tick(1.0 / 60.0);
    let killed = actors
        .iter()
        .filter(|a| game.kill(**a, Some(fnv_game::PLAYER_REF)))
        .count();
    game.drain_events();
    game.tick(1.0 / 60.0);
    eprintln!(
        "{} placed actors: {corpses} start dead, {killed} killed, {} cannot be; halts {:?}",
        actors.len(),
        actors.len() - corpses - killed,
        game.halts
    );
    assert_eq!(corpses, 0);
    assert!(killed > actors.len() / 2);
    assert!(game.halts.is_empty(), "{:?}", game.halts);

    // Actor values from the base records: the player starts with 5 in
    // each S.P.E.C.I.A.L. attribute, and most placed actors have health.
    // As written in the records, attributes and skills are not always
    // inside the range the original keeps them in when it uses them
    // (which is not modelled yet): the counts are reported.
    let mut game = Game::new(&lo, &tables).unwrap();
    let player: Vec<f32> = (5..12)
        .map(|v| game.actor_value(fnv_game::PLAYER_REF, v).unwrap())
        .collect();
    assert_eq!(player, [5.0; 7]);
    let (mut healthy, mut attributes_over, mut skills_over) = (0, 0, 0);
    for actor in &actors {
        for v in 5..12 {
            attributes_over += (game.actor_value(*actor, v).unwrap() > 10.0) as usize;
        }
        for v in 32..46 {
            skills_over += (game.actor_value(*actor, v).unwrap() > 100.0) as usize;
        }
        healthy += (game.actor_value(*actor, 16).unwrap() > 0.0) as usize;
    }
    eprintln!(
        "{healthy} of {} placed actors have a base health above 0; as written, {attributes_over} attributes are above 10 and {skills_over} skills above 100",
        actors.len()
    );
    assert!(healthy > actors.len() / 2);

    // A minute of 60 fps frames in a fresh game: quest scripts take their
    // turns, spread over frames by their starting countdowns.
    let mut game = Game::new(&lo, &tables).unwrap();
    let (mut runs, mut busiest) = (0usize, 0usize);
    let start = std::time::Instant::now();
    for _ in 0..3600 {
        let ran = game.tick(1.0 / 60.0);
        runs += ran;
        busiest = busiest.max(ran);
    }
    eprintln!(
        "60 s of frames: {runs} quest script runs, at most {busiest} in one frame, {:?} per frame; halts {:?}",
        start.elapsed() / 3600,
        game.halts
    );
    assert!(runs > 100 && busiest < runs / 4);

    // Every stage of every quest, in a fresh game.
    let mut game = Game::new(&lo, &tables).unwrap();
    let mut all: Vec<_> = ids
        .values()
        .copied()
        .filter(|id| game.quest(*id).is_some())
        .collect();
    all.sort_unstable();
    let mut set = 0usize;
    for id in all {
        let stages: Vec<u8> = game
            .quest(id)
            .unwrap()
            .def
            .stages
            .iter()
            .map(|s| s.index as u8)
            .collect();
        for stage in stages {
            assert!(game.set_stage(id, stage));
            assert!(game.quest(id).unwrap().stage_done(stage));
            set += 1;
        }
    }
    let name = |op: u16| {
        tables
            .command(op)
            .map_or("?", |c| c.name.as_str())
            .to_string()
    };
    let mut missing: Vec<_> = game.missing.iter().collect();
    missing.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    let calls: u64 = game.missing.values().sum();
    eprintln!(
        "{set} stages set; {} unimplemented commands called {calls} times; most used: {:?}",
        missing.len(),
        missing
            .iter()
            .take(12)
            .map(|(op, n)| format!("{} {n}", name(**op)))
            .collect::<Vec<_>>()
    );
    let mut conditions: Vec<_> = game.missing_conditions.iter().collect();
    conditions.sort_by_key(|(_, n)| std::cmp::Reverse(**n));
    eprintln!(
        "{} unimplemented condition functions; most used: {:?}",
        conditions.len(),
        conditions
            .iter()
            .take(8)
            .map(|(f, n)| format!("{} {n}", name(**f as u16 + 0x1000)))
            .collect::<Vec<_>>()
    );
    assert!(set > 1000);
    eprintln!(
        "{} references touched; halted scripts: {:?}",
        game.reference_count(),
        game.halts
    );
    assert!(game.reference_count() > 100);
    assert!(game.halts.is_empty(), "no stage result stops early");
    // Stage results asked for messages, with their duration where given.
    let messages = game
        .pending_events()
        .iter()
        .filter(|e| matches!(e, fnv_game::events::Event::Message { .. }))
        .count();
    eprintln!(
        "{} presentation events pending ({messages} messages), {} dropped",
        game.pending_events().len(),
        game.dropped_events()
    );
    assert!(messages >= 20);
    assert!(game.missing_conditions.is_empty());
    // The player is a holder; quest rewards paid caps into its inventory.
    let caps = game.item_count(fnv_game::PLAYER_REF, ids["caps001"]);
    eprintln!("the player holds {caps:?} caps");
    assert!(caps.is_some_and(|c| c > 0));
    // The stage scripts moved objectives: many quests end with some shown
    // or completed.
    let touched = ids
        .values()
        .filter_map(|id| game.quest(*id))
        .filter(|q| {
            q.def
                .objectives
                .iter()
                .any(|o| q.objective(o.index) != Some(fnv_game::ObjectiveState::Dormant))
        })
        .count();
    eprintln!("{touched} quests have objectives shown or completed");
    assert!(touched > 50);
}

/// The actor value table against the game's own scripts: wherever a
/// script calls an actor value command, the name the table gives the
/// compiled code is the name written in the script's source text.
#[test]
#[ignore = "needs FNV_DATA and FNV_EXE"]
fn actor_value_codes_match_the_scripts_source_text() {
    let (Ok(data), Ok(exe)) = (std::env::var("FNV_DATA"), std::env::var("FNV_EXE")) else {
        eprintln!("FNV_DATA or FNV_EXE not set; skipping");
        return;
    };
    let tables = ExeTables::from_exe(&std::fs::read(exe).unwrap()).unwrap();
    let mut lo = LoadOrder::new();
    let path = std::path::Path::new(&data).join("FalloutNV.esm");
    lo.add("FalloutNV.esm", Plugin::open(path).unwrap().unwrap())
        .unwrap();
    let takes_actor_value: std::collections::HashSet<u16> = tables
        .script
        .iter()
        .filter(|c| c.name.to_ascii_lowercase().ends_with("actorvalue"))
        .map(|c| c.opcode)
        .collect();
    assert!(takes_actor_value.len() >= 8);
    let (mut calls, mut used) = (0usize, std::collections::BTreeSet::new());
    for id in lo.form_ids() {
        let Some((_, rec)) = lo.get(id).unwrap() else {
            continue;
        };
        let Ok(subs) = rec.subrecords() else { continue };
        let Ok(scripts) = fnv_esm::script::EmbeddedScript::all_in(&subs) else {
            continue;
        };
        for script in &scripts {
            let (Some(source), Ok(program)) = (
                script.source.as_ref().map(|s| s.to_ascii_lowercase()),
                fnv_script::program::Program::compile(&tables, script),
            ) else {
                continue;
            };
            program.for_each_call(&mut |opcode, args| {
                if !takes_actor_value.contains(&opcode) {
                    return;
                }
                let Some(fnv_script::Arg::Code(code)) = args.first() else {
                    return;
                };
                let value = fnv_game::actor_values::get(*code)
                    .unwrap_or_else(|| panic!("{id}: actor value {code} is not in the table"));
                assert!(
                    source.contains(&value.name.to_ascii_lowercase()),
                    "{id}: code {code} is {} in the table, which the source never names",
                    value.name
                );
                calls += 1;
                used.insert(*code);
            });
        }
    }
    eprintln!(
        "{calls} actor value calls checked against their source; {} of 77 values used",
        used.len()
    );
    assert!(calls > 1_000 && used.len() > 30);
}
