//! Characters and what defines them: non-player characters (`NPC_`),
//! classes (`CLAS`), factions (`FACT`) and races (`RACE`).
//!
//! * `NPC_` `ACBS` (24 bytes): flags (u32), fatigue (u16), barter gold
//!   (u16), level or level multiplier (i16), calculated level minimum and
//!   maximum (u16 each), speed multiplier (u16), karma (f32), disposition
//!   base (i16), template flags (u16). `DATA` (11 bytes): base health (i32),
//!   then S.P.E.C.I.A.L. (7 bytes). `DNAM` (28 bytes): 14 skill values, then
//!   14 skill offsets. `AIDT` (20 bytes): aggression, confidence, energy,
//!   responsibility, mood (u8 each), 3 padding, services (u32), teaches
//!   (i8), maximum training level (u8), assistance (u8), aggro radius
//!   behaviour (u8), aggro radius (i32). `SNAM` (8 bytes): faction (form),
//!   rank (u8), 3 padding. `CNTO` (8 bytes): item (form), count (i32).
//!   `RNAM` race, `CNAM` class, `TPLT` template, `VTCK` voice, `SCRI`
//!   script, `PKID` packages (repeated), `NAM6`/`NAM7` height and weight.
//! * `CLAS` `DATA` (28 bytes): four tag skills (actor values, i32 each),
//!   flags (u32), services (u32), teaches (i8), maximum training level (u8),
//!   2 padding. `ATTR` (7 bytes): S.P.E.C.I.A.L. weights.
//! * `FACT` `DATA` (4 bytes, 1 in a few records): flags (u8, u8). `XNAM`
//!   (12 bytes, repeated): other faction (form), modifier (i32), combat
//!   reaction (u32). `RNAM` (i32) starts a rank, followed by its `MNAM` and
//!   `FNAM` male and female titles.
//! * `RACE` `DATA` (36 bytes): seven skill boosts (actor value i8, boost
//!   i8), 2 padding, male and female height, male and female weight (f32
//!   each), flags (u32).

use super::{form, resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result};

/// S.P.E.C.I.A.L., in the game's order.
pub type Special = [u8; 7];

/// AI settings (`AIDT`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct AiData {
    pub aggression: u8,
    pub confidence: u8,
    pub energy: u8,
    pub responsibility: u8,
    pub mood: u8,
    pub services: u32,
    /// Actor value of the skill taught, if any.
    pub teaches: Option<i8>,
    pub max_training_level: u8,
    pub assistance: u8,
    pub aggro_radius_behavior: u8,
    pub aggro_radius: i32,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Npc {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub flags: u32,
    pub fatigue: u16,
    pub barter_gold: u16,
    /// Level, or level multiplier (thousandths) when levelled to the player.
    pub level: i16,
    pub calc_level: (u16, u16),
    pub speed_multiplier: u16,
    pub karma: f32,
    pub disposition_base: i16,
    pub template_flags: u16,
    pub base_health: i32,
    pub special: Special,
    pub skill_values: [u8; 14],
    pub skill_offsets: [u8; 14],
    pub ai: AiData,
    pub factions: Vec<(GlobalFormId, u8)>,
    pub inventory: Vec<(GlobalFormId, i32)>,
    pub packages: Vec<GlobalFormId>,
    pub race: Option<GlobalFormId>,
    pub class: Option<GlobalFormId>,
    pub template: Option<GlobalFormId>,
    pub voice: Option<GlobalFormId>,
    pub script: Option<GlobalFormId>,
    pub height: f32,
    pub weight: f32,
}

/// `ACBS` flag: the level is a multiplier of the player's level.
pub const NPC_PC_LEVEL_MULT: u32 = 0x80;

impl Npc {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut n = Npc {
            height: 1.0,
            ..Default::default()
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => n.editor_id = Some(s.as_zstring()),
                b"FULL" => n.name = Some(s.as_zstring()),
                b"ACBS" => {
                    let mut r = sized(&s, "NPC_/ACBS", 24)?;
                    n.flags = r.u32()?;
                    n.fatigue = r.u16()?;
                    n.barter_gold = r.u16()?;
                    n.level = r.i16()?;
                    n.calc_level = (r.u16()?, r.u16()?);
                    n.speed_multiplier = r.u16()?;
                    n.karma = r.f32()?;
                    n.disposition_base = r.i16()?;
                    n.template_flags = r.u16()?;
                }
                b"DATA" => {
                    let mut r = sized(&s, "NPC_/DATA", 11)?;
                    n.base_health = r.i32()?;
                    n.special = r.array::<7>()?;
                }
                b"DNAM" => {
                    let mut r = sized(&s, "NPC_/DNAM", 28)?;
                    n.skill_values = r.array::<14>()?;
                    n.skill_offsets = r.array::<14>()?;
                }
                b"AIDT" => {
                    let mut r = sized(&s, "NPC_/AIDT", 20)?;
                    let [aggression, confidence, energy, responsibility, mood] = r.array::<5>()?;
                    r.skip(3)?;
                    let services = r.u32()?;
                    let teaches = r.i8()?;
                    let [max_training_level, assistance, aggro_radius_behavior] = r.array::<3>()?;
                    n.ai = AiData {
                        aggression,
                        confidence,
                        energy,
                        responsibility,
                        mood,
                        services,
                        teaches: (teaches >= 0).then_some(teaches),
                        max_training_level,
                        assistance,
                        aggro_radius_behavior,
                        aggro_radius: r.i32()?,
                    };
                }
                b"SNAM" => {
                    let mut r = sized(&s, "NPC_/SNAM", 8)?;
                    let faction = resolve(owner, r.u32()?);
                    let rank = r.u8()?;
                    n.factions.extend(faction.map(|f| (f, rank)));
                }
                b"CNTO" => {
                    let mut r = sized(&s, "NPC_/CNTO", 8)?;
                    let item = resolve(owner, r.u32()?);
                    let count = r.i32()?;
                    n.inventory.extend(item.map(|i| (i, count)));
                }
                b"PKID" => n.packages.extend(form(owner, &s, "NPC_/PKID")?),
                b"RNAM" => n.race = form(owner, &s, "NPC_/RNAM")?,
                b"CNAM" => n.class = form(owner, &s, "NPC_/CNAM")?,
                b"TPLT" => n.template = form(owner, &s, "NPC_/TPLT")?,
                b"VTCK" => n.voice = form(owner, &s, "NPC_/VTCK")?,
                b"SCRI" => n.script = form(owner, &s, "NPC_/SCRI")?,
                b"NAM6" => n.height = sized(&s, "NPC_/NAM6", 4)?.f32()?,
                b"NAM7" => n.weight = sized(&s, "NPC_/NAM7", 4)?.f32()?,
                _ => {}
            }
        }
        Ok(n)
    }

    /// Whether `level` is a multiplier of the player's level.
    pub fn levels_with_player(&self) -> bool {
        self.flags & NPC_PC_LEVEL_MULT != 0
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Class {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// Actor values of the tag skills; -1 entries are dropped.
    pub tag_skills: Vec<i32>,
    pub flags: u32,
    pub services: u32,
    pub teaches: Option<i8>,
    pub max_training_level: u8,
    pub attribute_weights: Special,
}

impl Class {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut c = Class::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => c.editor_id = Some(s.as_zstring()),
                b"FULL" => c.name = Some(s.as_zstring()),
                b"DATA" => {
                    let mut r = sized(&s, "CLAS/DATA", 28)?;
                    c.tag_skills.clear();
                    for _ in 0..4 {
                        let av = r.i32()?;
                        if av >= 0 {
                            c.tag_skills.push(av);
                        }
                    }
                    c.flags = r.u32()?;
                    c.services = r.u32()?;
                    let teaches = r.i8()?;
                    c.teaches = (teaches >= 0).then_some(teaches);
                    c.max_training_level = r.u8()?;
                }
                b"ATTR" => c.attribute_weights = sized(&s, "CLAS/ATTR", 7)?.array::<7>()?,
                _ => {}
            }
        }
        Ok(c)
    }
}

/// How one faction regards another (`XNAM`).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct FactionRelation {
    pub faction: GlobalFormId,
    pub modifier: i32,
    pub combat_reaction: u32,
}

/// One rank of a faction.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Rank {
    pub number: i32,
    pub male_title: Option<String>,
    pub female_title: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Faction {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub flags: [u8; 2],
    pub relations: Vec<FactionRelation>,
    pub ranks: Vec<Rank>,
}

impl Faction {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut f = Faction::default();
        let no_rank = || Error::BadSize {
            offset: 0,
            what: "FACT rank title without RNAM",
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => f.editor_id = Some(s.as_zstring()),
                b"FULL" => f.name = Some(s.as_zstring()),
                b"DATA" => match s.data.len() {
                    1 => f.flags = [s.data[0], 0],
                    4 => f.flags = [s.data[0], s.data[1]],
                    _ => {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "FACT/DATA",
                        })
                    }
                },
                b"XNAM" => {
                    let mut r = sized(&s, "FACT/XNAM", 12)?;
                    let faction = resolve(owner, r.u32()?);
                    let modifier = r.i32()?;
                    let combat_reaction = r.u32()?;
                    f.relations.extend(faction.map(|faction| FactionRelation {
                        faction,
                        modifier,
                        combat_reaction,
                    }));
                }
                b"RNAM" => f.ranks.push(Rank {
                    number: sized(&s, "FACT/RNAM", 4)?.i32()?,
                    ..Default::default()
                }),
                b"MNAM" => {
                    f.ranks.last_mut().ok_or_else(no_rank)?.male_title = Some(s.as_zstring())
                }
                b"FNAM" => {
                    f.ranks.last_mut().ok_or_else(no_rank)?.female_title = Some(s.as_zstring())
                }
                _ => {}
            }
        }
        Ok(f)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Race {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// (actor value, boost) pairs; unused slots (actor value -1) dropped.
    pub skill_boosts: Vec<(i8, i8)>,
    /// Male, female.
    pub height: [f32; 2],
    pub weight: [f32; 2],
    pub flags: u32,
}

impl Race {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut race = Race::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => race.editor_id = Some(s.as_zstring()),
                b"FULL" => race.name = Some(s.as_zstring()),
                b"DATA" => {
                    let mut r = sized(&s, "RACE/DATA", 36)?;
                    race.skill_boosts.clear();
                    for _ in 0..7 {
                        let (av, boost) = (r.i8()?, r.i8()?);
                        if av >= 0 {
                            race.skill_boosts.push((av, boost));
                        }
                    }
                    r.skip(2)?;
                    race.height = [r.f32()?, r.f32()?];
                    race.weight = [r.f32()?, r.f32()?];
                    race.flags = r.u32()?;
                }
                _ => {}
            }
        }
        Ok(race)
    }
}
