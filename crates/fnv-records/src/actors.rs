//! Characters and what defines them: non-player characters (`NPC_`),
//! creatures (`CREA`), classes (`CLAS`), factions (`FACT`) and races
//! (`RACE`).
//!
//! * `NPC_` and `CREA` `ACBS` (24 bytes): flags (u32), fatigue (u16), barter gold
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
use fnv_esm::{Error, GlobalFormId, Record, Result, Subrecord};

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

/// What characters and creatures share: `ACBS`, `AIDT`, factions,
/// inventory, packages, script and template.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ActorCommon {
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
    pub ai: AiData,
    pub factions: Vec<(GlobalFormId, u8)>,
    pub inventory: Vec<(GlobalFormId, i32)>,
    pub packages: Vec<GlobalFormId>,
    pub template: Option<GlobalFormId>,
    pub script: Option<GlobalFormId>,
    pub death_item: Option<GlobalFormId>,
    pub combat_style: Option<GlobalFormId>,
}

/// `ACBS` flag: the level is a multiplier of the player's level.
pub const ACTOR_PC_LEVEL_MULT: u32 = 0x80;

/// `ACBS` flag: the actor's statistics are worked out from its class
/// and level instead of being taken from the record as written.
pub const ACTOR_AUTO_CALC: u32 = 0x10;

/// `ACBS` flag: the actor cannot be killed, only knocked out.
pub const ACTOR_ESSENTIAL: u32 = 0x2;

impl ActorCommon {
    /// Whether the actor's statistics are calculated automatically.
    pub fn auto_calculated(&self) -> bool {
        self.flags & ACTOR_AUTO_CALC != 0
    }

    /// Whether the actor cannot be killed.
    pub fn essential(&self) -> bool {
        self.flags & ACTOR_ESSENTIAL != 0
    }

    /// Whether `level` is a multiplier of the player's level.
    pub fn levels_with_player(&self) -> bool {
        self.flags & ACTOR_PC_LEVEL_MULT != 0
    }

    /// Read one subrecord if it is a shared one; `Ok(false)` otherwise.
    /// `what` prefixes error names with the record type.
    fn read(&mut self, owner: &LoadedPlugin, s: &Subrecord<'_>, what: Names) -> Result<bool> {
        match &s.sig.0 {
            b"EDID" => self.editor_id = Some(s.as_zstring()),
            b"FULL" => self.name = Some(s.as_zstring()),
            b"ACBS" => {
                let mut r = sized(s, what.acbs, 24)?;
                self.flags = r.u32()?;
                self.fatigue = r.u16()?;
                self.barter_gold = r.u16()?;
                self.level = r.i16()?;
                self.calc_level = (r.u16()?, r.u16()?);
                self.speed_multiplier = r.u16()?;
                self.karma = r.f32()?;
                self.disposition_base = r.i16()?;
                self.template_flags = r.u16()?;
            }
            b"AIDT" => {
                let mut r = sized(s, what.aidt, 20)?;
                let [aggression, confidence, energy, responsibility, mood] = r.array::<5>()?;
                r.skip(3)?;
                let services = r.u32()?;
                let teaches = r.i8()?;
                let [max_training_level, assistance, aggro_radius_behavior] = r.array::<3>()?;
                self.ai = AiData {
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
                let mut r = sized(s, what.snam, 8)?;
                let faction = resolve(owner, r.u32()?);
                let rank = r.u8()?;
                self.factions.extend(faction.map(|f| (f, rank)));
            }
            b"CNTO" => {
                let mut r = sized(s, what.cnto, 8)?;
                let item = resolve(owner, r.u32()?);
                let count = r.i32()?;
                self.inventory.extend(item.map(|i| (i, count)));
            }
            b"PKID" => self.packages.extend(form(owner, s, what.form)?),
            b"TPLT" => self.template = form(owner, s, what.form)?,
            b"SCRI" => self.script = form(owner, s, what.form)?,
            b"INAM" => self.death_item = form(owner, s, what.form)?,
            b"ZNAM" => self.combat_style = form(owner, s, what.form)?,
            _ => return Ok(false),
        }
        Ok(true)
    }
}

/// Error names for the shared subrecords of one record type.
#[derive(Clone, Copy)]
struct Names {
    acbs: &'static str,
    aidt: &'static str,
    snam: &'static str,
    cnto: &'static str,
    form: &'static str,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Npc {
    pub common: ActorCommon,
    pub base_health: i32,
    pub special: Special,
    pub skill_values: [u8; 14],
    pub skill_offsets: [u8; 14],
    pub race: Option<GlobalFormId>,
    pub class: Option<GlobalFormId>,
    pub voice: Option<GlobalFormId>,
    pub height: f32,
    pub weight: f32,
    /// The skeleton (`MODL`), e.g. `Characters\_Male\Skeleton.nif`.
    pub skeleton: Option<String>,
    /// Hair (`HNAM`, a `HAIR`), its length (`LNAM`) and colour (`HCLR`,
    /// RGB bytes).
    pub hair: Option<GlobalFormId>,
    pub hair_length: f32,
    pub hair_color: [u8; 3],
    /// Eyes (`ENAM`, an `EYES`).
    pub eyes: Option<GlobalFormId>,
    /// Extra head parts (`PNAM`, `HDPT`s: beards and the like).
    pub head_parts: Vec<GlobalFormId>,
}

/// `ACBS` flag: female.
pub const ACTOR_FEMALE: u32 = 0x1;

impl Npc {
    /// Whether the character is a woman (`ACBS` flag 0x1).
    pub fn is_female(&self) -> bool {
        self.common.flags & ACTOR_FEMALE != 0
    }

    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        const NAMES: Names = Names {
            acbs: "NPC_/ACBS",
            aidt: "NPC_/AIDT",
            snam: "NPC_/SNAM",
            cnto: "NPC_/CNTO",
            form: "NPC_ form link",
        };
        let mut n = Npc {
            height: 1.0,
            ..Default::default()
        };
        for s in rec.subrecords()? {
            if n.common.read(owner, &s, NAMES)? {
                continue;
            }
            match &s.sig.0 {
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
                b"RNAM" => n.race = form(owner, &s, "NPC_/RNAM")?,
                b"CNAM" => n.class = form(owner, &s, "NPC_/CNAM")?,
                b"VTCK" => n.voice = form(owner, &s, "NPC_/VTCK")?,
                b"NAM6" => n.height = sized(&s, "NPC_/NAM6", 4)?.f32()?,
                b"NAM7" => n.weight = sized(&s, "NPC_/NAM7", 4)?.f32()?,
                b"MODL" => n.skeleton = Some(s.as_zstring()),
                b"HNAM" => n.hair = form(owner, &s, "NPC_/HNAM")?,
                b"LNAM" => n.hair_length = sized(&s, "NPC_/LNAM", 4)?.f32()?,
                b"HCLR" => {
                    let mut r = sized(&s, "NPC_/HCLR", 4)?;
                    n.hair_color = [r.u8()?, r.u8()?, r.u8()?];
                }
                b"ENAM" => n.eyes = form(owner, &s, "NPC_/ENAM")?,
                b"PNAM" => n.head_parts.extend(form(owner, &s, "NPC_/PNAM")?),
                _ => {}
            }
        }
        Ok(n)
    }
}

/// A creature (`CREA`): `DATA` (17 bytes) is type (u8), combat, magic and
/// stealth skill (u8 each), health (i16), 2 padding, damage (i16), then
/// S.P.E.C.I.A.L.; `RNAM` attack reach (u8); `TNAM` turning speed, `BNAM`
/// base scale and `WNAM` foot weight (f32 each); `NIFZ` the body part
/// meshes (zero-separated paths).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Creature {
    pub common: ActorCommon,
    pub kind: u8,
    pub combat_skill: u8,
    pub magic_skill: u8,
    pub stealth_skill: u8,
    pub health: i16,
    pub damage: i16,
    pub special: Special,
    pub attack_reach: u8,
    pub turning_speed: f32,
    pub base_scale: f32,
    pub foot_weight: f32,
    pub model: Option<String>,
    pub body_parts: Vec<String>,
}

impl Creature {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        const NAMES: Names = Names {
            acbs: "CREA/ACBS",
            aidt: "CREA/AIDT",
            snam: "CREA/SNAM",
            cnto: "CREA/CNTO",
            form: "CREA form link",
        };
        let mut c = Creature {
            base_scale: 1.0,
            ..Default::default()
        };
        for s in rec.subrecords()? {
            if c.common.read(owner, &s, NAMES)? {
                continue;
            }
            match &s.sig.0 {
                b"DATA" => {
                    let mut r = sized(&s, "CREA/DATA", 17)?;
                    [c.kind, c.combat_skill, c.magic_skill, c.stealth_skill] = r.array::<4>()?;
                    c.health = r.i16()?;
                    r.skip(2)?;
                    c.damage = r.i16()?;
                    c.special = r.array::<7>()?;
                }
                b"RNAM" => c.attack_reach = sized(&s, "CREA/RNAM", 1)?.u8()?,
                b"TNAM" => c.turning_speed = sized(&s, "CREA/TNAM", 4)?.f32()?,
                b"BNAM" => c.base_scale = sized(&s, "CREA/BNAM", 4)?.f32()?,
                b"WNAM" => c.foot_weight = sized(&s, "CREA/WNAM", 4)?.f32()?,
                b"MODL" => c.model = Some(s.as_zstring()),
                b"NIFZ" => {
                    c.body_parts = s
                        .data
                        .split(|&b| b == 0)
                        .filter(|p| !p.is_empty())
                        .map(|p| String::from_utf8_lossy(p).into_owned())
                        .collect()
                }
                _ => {}
            }
        }
        Ok(c)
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

/// A race (`RACE`): the models its people are made of. After the `NAM0`
/// marker come the head parts, after `NAM1` the body parts, each for men
/// (after `MNAM`) then women (after `FNAM`), as `INDX` numbers each
/// followed by that part's `MODL` (and `ICON` texture). Head parts: 0
/// head, 1 ears, 2 mouth, 3 lower teeth, 4 upper teeth, 5 tongue, 6 left
/// eye, 7 right eye. Body parts: 0 upper body, 1 left hand, 2 right hand,
/// 3 the body's FaceGen tint file. `HNAM` and `ENAM` list the hair and
/// eyes its people may have.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Race {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// Head part models, men then women (see the type's notes).
    pub head: [[Option<String>; 8]; 2],
    /// Body part models, men then women.
    pub body: [[Option<String>; 4]; 2],
    /// Hair and eyes its people may have.
    pub hair: Vec<GlobalFormId>,
    pub eyes: Vec<GlobalFormId>,
    /// (actor value, boost) pairs; unused slots (actor value -1) dropped.
    pub skill_boosts: Vec<(i8, i8)>,
    /// Male, female.
    pub height: [f32; 2],
    pub weight: [f32; 2],
    pub flags: u32,
}

impl Race {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut race = Race::default();
        // Which list (head or body), whose (men 0, women 1), which part.
        let (mut body, mut sex, mut part) = (false, 0usize, None::<usize>);
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"NAM0" => (body, part) = (false, None),
                b"NAM1" => (body, part) = (true, None),
                b"MNAM" => (sex, part) = (0, None),
                b"FNAM" => (sex, part) = (1, None),
                b"INDX" => part = Some(sized(&s, "RACE/INDX", 4)?.u32()? as usize),
                b"MODL" => {
                    let slot = match (body, part) {
                        (false, Some(i)) => race.head[sex].get_mut(i),
                        (true, Some(i)) => race.body[sex].get_mut(i),
                        _ => None,
                    };
                    if let Some(slot) = slot {
                        *slot = Some(s.as_zstring());
                    }
                }
                b"HNAM" => race.hair = forms(owner, &s, "RACE/HNAM")?,
                b"ENAM" => race.eyes = forms(owner, &s, "RACE/ENAM")?,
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

/// A list of form IDs filling a subrecord.
fn forms(
    owner: &LoadedPlugin,
    s: &fnv_esm::Subrecord<'_>,
    what: &'static str,
) -> Result<Vec<GlobalFormId>> {
    if !s.data.len().is_multiple_of(4) {
        return Err(Error::BadSize { offset: 0, what });
    }
    Ok(s.data
        .chunks_exact(4)
        .map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]]))
        .filter(|&id| id != 0)
        .map(|id| owner.resolve(fnv_esm::FormId(id)))
        .collect())
}
