//! Parse every render-relevant record in the owner's masters. Run with
//! `FNV_DATA="<FNV>/Data" cargo test -p fnv-records --release -- --ignored`.

use fnv_esm::{LoadOrder, Plugin, RecordType};
use fnv_records::{BaseObject, Cell, Land, LandTexture, Placed, TextureSet, Worldspace};
use std::collections::BTreeMap;

const MASTERS: &[&str] = &[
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

#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn parses_all_render_records() {
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for n in MASTERS {
        let p = dir.join(n);
        if p.exists() {
            lo.add(*n, Plugin::open(&p).unwrap().unwrap()).unwrap();
        }
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    let (mut land_with_heights, mut min_h, mut max_h) = (0usize, f32::MAX, f32::MIN);
    let mut exterior_cells = 0usize;
    let mut templated_interiors = 0usize;
    let (mut lights, mut spot_lights) = (0usize, 0usize);
    let mut base_without_model = 0usize;
    let (mut locks, mut leveled_locks, mut keyed_locks) = (0usize, 0usize, 0usize);
    let mut action_flags: BTreeMap<u8, usize> = BTreeMap::new();
    for owner in lo.plugins() {
        owner
            .plugin
            .for_each_record(|_, r| {
                use RecordType::*;
                let t = r.record_type();
                macro_rules! ok {
                    ($e:expr) => {
                        match $e {
                            Ok(v) => v,
                            Err(e) => panic!(
                                "{} {} {} @0x{:X}: {e}",
                                owner.name, r.sig, r.form_id, r.offset
                            ),
                        }
                    };
                }
                if t == Ligh {
                    let l = ok!(fnv_records::Light::parse(r));
                    lights += 1;
                    assert!(l.radius <= 10_000, "{}: radius {}", r.form_id, l.radius);
                    assert!(l.fade.is_finite() && l.falloff_exponent.is_finite());
                    spot_lights += (l.flags & fnv_records::light_flags::SPOT != 0) as usize;
                }
                match t {
                    Stat | Mstt | Acti | Door | Furn | Tree | Ligh | Cont | Misc | Weap | Ammo
                    | Alch | Book | Keym | Note | Scol | Tact => {
                        let o = ok!(BaseObject::parse(r, owner));
                        base_without_model +=
                            (matches!(t, Stat | Mstt | Door) && o.model.is_none()) as usize;
                    }
                    Refr | Achr | Acre | Pgre => {
                        let p = ok!(Placed::parse(r, owner));
                        assert!(p.deleted || p.position.iter().all(|v| v.is_finite()));
                        locks += p.lock.is_some() as usize;
                        leveled_locks += p.lock.is_some_and(|l| l.leveled) as usize;
                        keyed_locks += p.lock.is_some_and(|l| l.key.is_some()) as usize;
                        *action_flags.entry(p.action_flags).or_insert(0usize) += 1;
                    }
                    Cell => {
                        let c = ok!(fnv_records::Cell::parse(r, owner));
                        exterior_cells += (!c.is_interior()) as usize;
                        if c.is_interior() {
                            // Every interior has lighting of its own; a
                            // template only replaces parts of it.
                            assert!(c.lighting.is_some(), "{} has no lighting", r.form_id);
                            assert!(c.lighting_inherit <= 0x1FF);
                            templated_interiors +=
                                (c.lighting_template.is_some() && c.lighting_inherit != 0) as usize;
                        }
                    }
                    Lgtm => {
                        ok!(fnv_records::LightingTemplate::parse(r));
                    }
                    Wrld => {
                        ok!(Worldspace::parse(r, owner));
                    }
                    Land => {
                        let l = ok!(fnv_records::Land::parse(r, owner));
                        if let Some(h) = &l.heights {
                            land_with_heights += 1;
                            for &v in h.iter() {
                                min_h = min_h.min(v);
                                max_h = max_h.max(v);
                            }
                        }
                    }
                    Ltex => {
                        ok!(LandTexture::parse(r, owner));
                    }
                    Txst => {
                        ok!(TextureSet::parse(r, owner));
                    }
                    _ => return Ok(()),
                }
                *counts.entry(r.sig.to_string()).or_default() += 1;
                Ok(())
            })
            .unwrap();
    }
    for (k, v) in &counts {
        eprintln!("{k} {v}");
    }
    eprintln!("{templated_interiors} interiors take part of their lighting from a template");
    eprintln!("{lights} lights, {spot_lights} of them spot lights");
    assert!(lights > 500);
    assert!(templated_interiors > 200);
    eprintln!("{exterior_cells} exterior cells, {land_with_heights} with terrain heights {min_h}..{max_h}; {base_without_model} STAT/MSTT/DOOR without a model");
    eprintln!("{locks} locked references, {keyed_locks} with a key, {leveled_locks} leveled");
    assert!(locks > 600 && leveled_locks > 20 && keyed_locks > 100 && keyed_locks < locks);
    eprintln!("XACT action flags (value: references): {action_flags:?}");
    assert!(
        action_flags.keys().all(|f| *f < 16),
        "only the four known flags"
    );
    assert!(land_with_heights > 20_000);
    assert!(min_h > -100_000.0 && max_h < 100_000.0);
    let _ = (Cell::default(), Land::default());
}

/// Weather colour tables must be in the expected order: most weathers have a
/// blue-leaning day sky, a darker night sky and brighter day sunlight;
/// climates have plausible sunrise/sunset hours.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn weather_and_climate_tables_are_ordered_as_expected() {
    use fnv_records::{Climate, SkyColor as C, TimeOfDay as T, Weather};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    lo.add(
        "FalloutNV.esm",
        Plugin::open(dir.join("FalloutNV.esm")).unwrap().unwrap(),
    )
    .unwrap();
    let p = lo.plugin(0).unwrap();
    let lum = |c: [u8; 3]| c.iter().map(|&v| v as u32).sum::<u32>();
    let (mut n, mut blue, mut darker, mut climates, mut clouded) = (0, 0, 0, 0, 0);
    p.plugin
        .for_each_record(|_, r| {
            match r.record_type() {
                RecordType::Wthr => {
                    let w = Weather::parse(r, p)?;
                    let d = w.color(C::SkyUpper, T::Day);
                    n += 1;
                    clouded += w.cloud_textures.iter().any(|t| t.is_some()) as usize;
                    blue += (d[2] >= d[0]) as usize;
                    darker += (lum(w.color(C::SkyUpper, T::Night)) < lum(d)) as usize;
                }
                RecordType::Clmt => {
                    let c = Climate::parse(r, p)?;
                    if c.sun_times != [0.0; 4] {
                        let [rb, re, sb, se] = c.sun_times;
                        assert!(
                            rb <= re && re <= sb && sb <= se && se <= 24.0,
                            "{:?}: {:?}",
                            c.editor_id,
                            c.sun_times
                        );
                        assert!((3.0..10.0).contains(&rb) && (15.0..22.0).contains(&se));
                    }
                    climates += 1;
                }
                _ => {}
            }
            Ok(())
        })
        .unwrap();
    eprintln!(
        "{n} weathers ({blue} blue day skies, {darker} darker nights, {clouded} with clouds), {climates} climates"
    );
    assert!(n > 50 && blue * 4 > n * 3 && darker * 5 > n * 4);
    assert!(
        clouded * 10 > n * 9,
        "nearly every weather names cloud textures"
    );
}

/// Every game setting and global in the official masters parses, with the
/// types the game expects, and a few well-known ones have their values.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_game_setting_and_global_parses() {
    use fnv_records::{GameSetting, Global, SettingValue};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    lo.add(
        "FalloutNV.esm",
        Plugin::open(dir.join("FalloutNV.esm")).unwrap().unwrap(),
    )
    .unwrap();
    let p = lo.plugin(0).unwrap();
    let (mut settings, mut letters, mut globals) =
        (0, std::collections::BTreeMap::new(), Vec::new());
    let mut reputations = 0;
    p.plugin
        .for_each_record(|_, r| {
            match r.record_type() {
                RecordType::Gmst => {
                    let g = GameSetting::parse(r, p)?;
                    settings += 1;
                    *letters
                        .entry(g.editor_id.chars().next().unwrap())
                        .or_insert(0) += 1;
                    assert_eq!(
                        g.editor_id.starts_with('s'),
                        matches!(g.value, SettingValue::String(_))
                    );
                }
                RecordType::Glob => globals.push(Global::parse(r, p)?),
                RecordType::Repu => {
                    let rep = fnv_records::Reputation::parse(r, p)?;
                    assert!(rep.max > 0.0 && rep.name.is_some(), "{rep:?}");
                    reputations += 1;
                }
                _ => {}
            }
            Ok(())
        })
        .unwrap();
    eprintln!(
        "{settings} game settings by type letter {letters:?}, {} globals",
        globals.len()
    );
    assert_eq!(reputations, 13);
    // The ESM overrides 648 of the settings; the rest live in the executable.
    assert!(settings >= 600 && globals.len() >= 200);
    let hour = globals
        .iter()
        .find(|g| g.editor_id.as_deref() == Some("GameHour"))
        .unwrap();
    assert!((0.0..24.0).contains(&hour.value));
    let scale = globals
        .iter()
        .find(|g| g.editor_id.as_deref() == Some("TimeScale"))
        .unwrap();
    assert_eq!(scale.value, 30.0, "the game runs 30x real time");
}

/// Every weapon in the official masters parses, with sane handling values.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_weapon_parses() {
    use fnv_records::Weapon;
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        if let Ok(Ok(p)) = Plugin::open(dir.join(name)) {
            lo.add(name, p).unwrap();
        }
    }
    let mut weapons = Vec::new();
    for p in lo.plugins() {
        p.plugin
            .for_each_record(|_, r| {
                if r.record_type() == RecordType::Weap {
                    weapons.push(Weapon::parse(r, p)?);
                }
                Ok(())
            })
            .unwrap();
    }
    let find = |id: &str| {
        weapons
            .iter()
            .rev()
            .find(|w| w.editor_id.as_deref() == Some(id))
    };
    for id in ["WeapNV9mmPistol", "WeapNVVarmintRifle", "WeapNVMachete"] {
        if let Some(w) = find(id) {
            eprintln!(
                "{id}: dmg {} clip {} min spread {} spread {} rate {} reload {} ap {} sight {} range {}..{}",
                w.damage, w.clip_size, w.min_spread, w.spread, w.shots_per_second,
                w.reload_time, w.action_points, w.sight_fov, w.min_range, w.max_range
            );
        }
    }
    eprintln!("{} weapons", weapons.len());
    assert!(weapons.len() > 300);
    for w in &weapons {
        assert!((32..=45).contains(&w.skill), "{:?}", w.editor_id);
        assert!(w.limb_damage_multiplier.is_finite() && w.limb_damage_multiplier > 0.0);
        assert!(w.weight >= 0.0 && w.damage >= 0, "{:?}", w.editor_id);
    }
    let pistol = find("WeapNV9mmPistol").unwrap();
    assert_eq!(
        (pistol.clip_size, pistol.skill),
        (13, 41),
        "13 rounds, Guns"
    );
    let varmint = find("WeapNVVarmintRifle").unwrap();
    assert_eq!(varmint.clip_size, 5);
}

/// Every ammunition, armour and consumable in the large masters parses.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_item_parses() {
    use fnv_records::{Ammo, Armor, Ingestible};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        if let Ok(Ok(p)) = Plugin::open(dir.join(name)) {
            lo.add(name, p).unwrap();
        }
    }
    let (mut ammo, mut armor, mut aid) = (Vec::new(), Vec::new(), Vec::new());
    for p in lo.plugins() {
        p.plugin
            .for_each_record(|_, r| {
                match r.record_type() {
                    RecordType::Ammo => ammo.push(Ammo::parse(r, p)?),
                    RecordType::Armo => armor.push(Armor::parse(r, p)?),
                    RecordType::Alch => aid.push(Ingestible::parse(r, p)?),
                    _ => {}
                }
                Ok(())
            })
            .unwrap();
    }
    eprintln!(
        "{} ammo, {} armour, {} consumables",
        ammo.len(),
        armor.len(),
        aid.len()
    );
    let id = |x: &Option<String>, want: &str| x.as_deref() == Some(want);
    let stim = aid
        .iter()
        .rev()
        .find(|a| id(&a.editor_id, "Stimpak"))
        .unwrap();
    eprintln!(
        "Stimpak: value {} weight {} effects {:?}",
        stim.value, stim.weight, stim.effects
    );
    let mm9 = ammo
        .iter()
        .rev()
        .find(|a| id(&a.editor_id, "Ammo9mm"))
        .unwrap();
    eprintln!(
        "9mm: {:?} value {} weight {} proj {:?}",
        mm9.name, mm9.value, mm9.weight, mm9.projectile
    );
    let leather = armor
        .iter()
        .rev()
        .find(|a| id(&a.editor_id, "ArmorLeather"))
        .unwrap();
    eprintln!(
        "Leather: DT {} DR {} weight {} slots {:#x}",
        leather.damage_threshold, leather.damage_resistance, leather.weight, leather.biped_slots
    );
    assert!(ammo.len() > 100 && armor.len() > 300 && aid.len() > 200);
    // Worn (biped) and ground models.
    let count = |f: &dyn Fn(&Armor) -> bool| armor.iter().filter(|a| f(a)).count();
    eprintln!(
        "armour: worn {}, on the ground {}, worn by women {}",
        count(&|a| a.model.is_some()),
        count(&|a| a.world_model.is_some()),
        count(&|a| a.female_model.is_some())
    );
    assert!(leather.model.is_some() && leather.world_model.is_some());
    assert!(!stim.effects.is_empty() && stim.effects.iter().all(|e| e.base.is_some()));
    assert_eq!(stim.value, 75);
    assert!(leather.damage_threshold > 0.0);
}

/// Every character, class, faction and race in the large masters parses.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_actor_record_parses() {
    use fnv_records::{Class, Creature, Faction, Npc, Race};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        if let Ok(Ok(p)) = Plugin::open(dir.join(name)) {
            lo.add(name, p).unwrap();
        }
    }
    let (mut npcs, mut classes, mut factions, mut races) = (Vec::new(), 0, Vec::new(), Vec::new());
    let mut creatures = Vec::new();
    for p in lo.plugins() {
        p.plugin
            .for_each_record(|_, r| {
                match r.record_type() {
                    RecordType::Npc => npcs.push(Npc::parse(r, p)?),
                    RecordType::Clas => {
                        Class::parse(r, p)?;
                        classes += 1;
                    }
                    RecordType::Fact => factions.push(Faction::parse(r, p)?),
                    RecordType::Race => races.push(Race::parse(r, p)?),
                    RecordType::Crea => creatures.push(Creature::parse(r, p)?),
                    _ => {}
                }
                Ok(())
            })
            .unwrap();
    }
    eprintln!(
        "{} NPCs, {classes} classes, {} factions, {} races",
        npcs.len(),
        factions.len(),
        races.len()
    );
    let named = |id: &str| {
        npcs.iter()
            .rev()
            .find(|n| n.common.editor_id.as_deref() == Some(id))
    };
    if let Some(doc) = named("DocMitchell") {
        eprintln!(
            "Doc Mitchell: {:?} level {} health {} SPECIAL {:?} karma {}",
            doc.common.name, doc.common.level, doc.base_health, doc.special, doc.common.karma
        );
    }
    let ncr = factions
        .iter()
        .find(|f| f.editor_id.as_deref() == Some("NCRFactionNV"))
        .unwrap();
    eprintln!(
        "NCR: {} ranks, {} relations, first {:?}",
        ncr.ranks.len(),
        ncr.relations.len(),
        ncr.ranks.first()
    );
    let gecko = creatures
        .iter()
        .find(|c| c.common.editor_id.as_deref() == Some("VCrGecko"));
    if let Some(g) = gecko {
        eprintln!(
            "VCrGecko: hp {} dmg {} parts {:?} model {:?}",
            g.health, g.damage, g.body_parts, g.model
        );
    }
    eprintln!("{} creatures", creatures.len());
    assert!(creatures.len() > 2000);
    // Creatures without a template mostly have a model, body parts and health.
    let own: Vec<_> = creatures
        .iter()
        .filter(|c| c.common.template.is_none())
        .collect();
    let bad: Vec<_> = own
        .iter()
        .filter(|c| c.model.is_none() || c.body_parts.is_empty() || c.health <= 0)
        // Sound-only templates have no body by design.
        .filter(|c| {
            !c.common
                .editor_id
                .as_deref()
                .is_some_and(|e| e.starts_with("AudioTemplate"))
        })
        .map(|c| c.common.editor_id.clone())
        .collect();
    eprintln!(
        "{} of {} untemplated creatures lack a model, parts or health: {:?}",
        bad.len(),
        own.len(),
        &bad[..bad.len().min(8)]
    );
    // The rest are dead or disabled stand-ins (CrLakelurkBaseDEAD, ...).
    assert!(bad.len() * 10 < own.len());
    assert!(npcs.len() > 3000 && factions.len() > 500 && races.len() > 20);
    // Without a template supplying them, S.P.E.C.I.A.L. values are 1..=10,
    // except Charisma, which holds stray values in about 8% of records
    // (e.g. VESMojaveDwellerFMb has 43): an authoring quirk kept as read.
    let plain: Vec<_> = npcs
        .iter()
        .filter(|n| n.common.template.is_none() && n.special != [0; 7])
        .collect();
    for n in &plain {
        let mut others = n.special;
        others[3] = 5;
        assert!(
            others.iter().all(|v| (1..=10).contains(v)),
            "{:?} {:?}",
            n.common.editor_id,
            n.special
        );
    }
    // Unused boost slots are -1 (dropped), so every kept boost is a skill.
    for r in &races {
        assert!(
            r.skill_boosts
                .iter()
                .all(|&(av, _)| (32..=45).contains(&av)),
            "{:?} {:?}",
            r.editor_id,
            r.skill_boosts
        );
    }
    assert!(races
        .iter()
        .any(|r| r.editor_id.as_deref() == Some("Caucasian") && r.height[0] > 0.9));
    // What people are made of: every playable-looking race names its
    // heads and bodies; characters name their skeleton, most their hair.
    let caucasian = races
        .iter()
        .find(|r| r.editor_id.as_deref() == Some("Caucasian"))
        .unwrap();
    eprintln!(
        "Caucasian head {:?} body {:?}",
        caucasian.head[0][0], caucasian.body[0][0]
    );
    assert!(caucasian.body[0][0]
        .as_deref()
        .is_some_and(|m| m.eq_ignore_ascii_case("characters\\_Male\\UpperBody.nif")));
    assert!(caucasian.body[1][1].is_some() && caucasian.head[1][0].is_some());
    assert!(!caucasian.hair.is_empty() && !caucasian.eyes.is_empty());
    let with = |f: &dyn Fn(&Npc) -> bool| npcs.iter().filter(|n| f(n)).count();
    eprintln!(
        "NPCs with a skeleton {}, hair {}, eyes {}, head parts {}, women {}",
        with(&|n| n.skeleton.is_some()),
        with(&|n| n.hair.is_some()),
        with(&|n| n.eyes.is_some()),
        with(&|n| !n.head_parts.is_empty()),
        with(&|n| n.is_female())
    );
    assert!(with(&|n| n.skeleton.is_some()) > 3000);
}

/// Every quest in the large masters parses with its stages and objectives.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_quest_parses() {
    use fnv_records::Quest;
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        if let Ok(Ok(p)) = Plugin::open(dir.join(name)) {
            lo.add(name, p).unwrap();
        }
    }
    let mut quests = Vec::new();
    for p in lo.plugins() {
        p.plugin
            .for_each_record(|_, r| {
                if r.record_type() == RecordType::Qust {
                    quests.push(Quest::parse(r, p)?);
                }
                Ok(())
            })
            .unwrap();
    }
    let stages: usize = quests.iter().map(|q| q.stages.len()).sum();
    let entries: usize = quests
        .iter()
        .flat_map(|q| &q.stages)
        .map(|s| s.entries.len())
        .sum();
    let objectives: usize = quests.iter().map(|q| q.objectives.len()).sum();
    let scripts = quests
        .iter()
        .flat_map(|q| &q.stages)
        .flat_map(|s| &s.entries)
        .filter(|e| e.result.as_ref().is_some_and(|s| !s.bytecode.is_empty()))
        .count();
    eprintln!("{} quests, {stages} stages, {entries} log entries ({scripts} with result scripts), {objectives} objectives", quests.len());
    let q = quests
        .iter()
        .find(|q| q.editor_id.as_deref() == Some("VMS01"))
        .unwrap();
    eprintln!(
        "VMS01 {:?}: {} stages, objectives {:?}",
        q.name,
        q.stages.len(),
        q.objectives
            .iter()
            .map(|o| (o.index, o.text.clone()))
            .take(3)
            .collect::<Vec<_>>()
    );
    assert!(quests.len() > 600 && stages > 1000 && objectives > 1000);
    // Stage and objective indices are unique within a quest.
    for q in &quests {
        let mut s: Vec<_> = q.stages.iter().map(|s| s.index).collect();
        s.sort_unstable();
        s.dedup();
        assert_eq!(s.len(), q.stages.len(), "{:?}", q.editor_id);
    }
}

/// Every topic, response, perk and actor value text in the large masters parses.
#[test]
#[ignore = "needs FNV_DATA pointing at the game's Data folder"]
fn every_dialogue_and_perk_parses() {
    use fnv_records::{ActorValueInfo, Perk, PerkEffectKind, Response, Topic};
    let Some(dir) = std::env::var_os("FNV_DATA").map(std::path::PathBuf::from) else {
        eprintln!("FNV_DATA not set; skipping");
        return;
    };
    let mut lo = LoadOrder::new();
    for name in [
        "FalloutNV.esm",
        "DeadMoney.esm",
        "HonestHearts.esm",
        "OldWorldBlues.esm",
        "LonesomeRoad.esm",
        "GunRunnersArsenal.esm",
    ] {
        if let Ok(Ok(p)) = Plugin::open(dir.join(name)) {
            lo.add(name, p).unwrap();
        }
    }
    let (mut topics, mut infos, mut lines, mut conditions, mut scripts) = (0, 0, 0, 0, 0);
    let (mut perks, mut avs) = (Vec::new(), 0);
    for p in lo.plugins() {
        p.plugin
            .for_each_record(|_, r| {
                match r.record_type() {
                    RecordType::Dial => {
                        Topic::parse(r, p)?;
                        topics += 1;
                    }
                    RecordType::Info => {
                        let i = Response::parse(r, p)?;
                        infos += 1;
                        lines += i.lines.len();
                        conditions += i.conditions.len();
                        scripts += [&i.begin, &i.end]
                            .iter()
                            .filter(|s| s.as_ref().is_some_and(|s| !s.bytecode.is_empty()))
                            .count();
                        assert!(i.quest.is_some());
                    }
                    RecordType::Perk => perks.push(Perk::parse(r, p)?),
                    RecordType::Avif => {
                        ActorValueInfo::parse(r, p)?;
                        avs += 1;
                    }
                    _ => {}
                }
                Ok(())
            })
            .unwrap();
    }
    let effects: usize = perks.iter().map(|p| p.effects.len()).sum();
    eprintln!("{topics} topics, {infos} responses with {lines} lines, {conditions} conditions, {scripts} result scripts; {} perks with {effects} effects; {avs} actor values", perks.len());
    assert!(topics > 20_000 && infos > 25_000 && lines > 35_000 && perks.len() > 200);
    // Nearly every effect has its data; a few ability effects were left
    // empty in the editor (PRKE directly followed by PRKF).
    let empty = perks
        .iter()
        .flat_map(|p| &p.effects)
        .filter(|e| e.kind.is_none())
        .count();
    eprintln!("{empty} empty effects");
    assert!(empty * 20 < effects);
    let rapid = perks
        .iter()
        .find(|p| p.editor_id.as_deref() == Some("RapidReload"))
        .unwrap();
    eprintln!(
        "Rapid Reload: level {} ranks {} effects {:?}",
        rapid.min_level, rapid.ranks, rapid.effects
    );
    assert_eq!((rapid.min_level, rapid.ranks, rapid.playable), (2, 1, true));
    assert!(matches!(
        rapid.effects[0].kind,
        Some(PerkEffectKind::EntryPoint { .. })
    ));
}
