//! Carried items: ammunition (`AMMO`), armour and clothing (`ARMO`) and
//! consumables (`ALCH`), with their magic effects.
//!
//! * `AMMO` `DATA` (13 bytes): projectile speed (f32), flags (u8, then 3
//!   padding), value (i32), rounds per clip (u8). `DAT2` (20 bytes):
//!   projectiles per shot (u32), projectile (form), weight (f32), consumed
//!   ammunition (form), consumed percentage (f32). Some records stop after
//!   the weight (12 bytes); the game reads what is there and leaves the rest
//!   empty. `ONAM` short name, `QNAM`
//!   abbreviation, `RCIL` ammunition effects (forms, repeated).
//! * `ARMO` `BMDT` (8 bytes): biped slots (u32 bits), general flags (u8, then
//!   3 padding). `DATA` (12 bytes): value (i32), health (i32), weight (f32).
//!   `DNAM` (12 bytes; 4 in older records): damage resistance (i16), flags
//!   (u16), damage threshold (f32), 4 unused bytes.
//! * `ALCH` `DATA` (4 bytes): weight (f32). `ENIT` (20 bytes): value (i32),
//!   flags (u8, then 3 padding), withdrawal effect (form), addiction chance
//!   (f32), consume sound (form).
//! * Effects, in order: `EFID` (the magic effect form) followed by `EFIT`
//!   (20 bytes: magnitude, area, duration, range type as u32, actor value
//!   as i32, -1 for none). Conditions (`CTDA`) are not read yet.

use super::{form, resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result};

/// One effect of a consumable (or, later, a spell or enchantment).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Effect {
    pub base: Option<GlobalFormId>,
    pub magnitude: u32,
    pub area: u32,
    pub duration: u32,
    pub range: u32,
    pub actor_value: Option<i32>,
}

/// Collect `EFID`/`EFIT` pairs; an `EFIT` without an `EFID` before it is an
/// error, as the game ties each data block to the effect named before it.
fn read_effect(
    owner: &LoadedPlugin,
    sig: &[u8; 4],
    s: &fnv_esm::Subrecord<'_>,
    effects: &mut Vec<Effect>,
    what: &'static str,
) -> Result<()> {
    match sig {
        b"EFID" => effects.push(Effect {
            base: form(owner, s, what)?,
            magnitude: 0,
            area: 0,
            duration: 0,
            range: 0,
            actor_value: None,
        }),
        b"EFIT" => {
            let e = effects
                .last_mut()
                .ok_or(Error::BadSize { offset: 0, what })?;
            let mut r = sized(s, what, 20)?;
            e.magnitude = r.u32()?;
            e.area = r.u32()?;
            e.duration = r.u32()?;
            e.range = r.u32()?;
            let av = r.i32()?;
            e.actor_value = (av >= 0).then_some(av);
        }
        _ => {}
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ammo {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub short_name: Option<String>,
    pub abbreviation: Option<String>,
    pub speed: f32,
    pub flags: u8,
    pub value: i32,
    pub clip_rounds: u8,
    pub projectiles_per_shot: u32,
    pub projectile: Option<GlobalFormId>,
    pub weight: f32,
    pub consumed_ammo: Option<GlobalFormId>,
    pub consumed_percentage: f32,
    pub effects: Vec<GlobalFormId>,
}

impl Ammo {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut a = Ammo::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => a.editor_id = Some(s.as_zstring()),
                b"FULL" => a.name = Some(s.as_zstring()),
                b"ONAM" => a.short_name = Some(s.as_zstring()),
                b"QNAM" => a.abbreviation = Some(s.as_zstring()),
                b"DATA" => {
                    let mut r = sized(&s, "AMMO/DATA", 13)?;
                    a.speed = r.f32()?;
                    a.flags = r.u8()?;
                    r.skip(3)?;
                    a.value = r.i32()?;
                    a.clip_rounds = r.u8()?;
                }
                b"DAT2" => {
                    if s.data.len() > 20 {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "AMMO/DAT2",
                        });
                    }
                    let mut full = [0u8; 20];
                    full[..s.data.len()].copy_from_slice(&s.data);
                    let mut r = fnv_esm::SubReader::new(&full, "AMMO/DAT2");
                    a.projectiles_per_shot = r.u32()?;
                    a.projectile = resolve(owner, r.u32()?);
                    a.weight = r.f32()?;
                    a.consumed_ammo = resolve(owner, r.u32()?);
                    a.consumed_percentage = r.f32()?;
                }
                b"RCIL" => a.effects.extend(form(owner, &s, "AMMO/RCIL")?),
                _ => {}
            }
        }
        Ok(a)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Armor {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// Biped slots covered, one bit per slot.
    pub biped_slots: u32,
    pub general_flags: u8,
    pub value: i32,
    pub health: i32,
    pub weight: f32,
    pub damage_resistance: i16,
    pub damage_threshold: f32,
    pub flags: u16,
    /// What a man wears (`MODL`: the biped model, skinned to the skeleton).
    pub model: Option<String>,
    /// The male world model (`MOD2`), lying on the ground.
    pub world_model: Option<String>,
    /// What a woman wears (`MOD3`); without one, the male model.
    pub female_model: Option<String>,
    /// The female world model (`MOD4`).
    pub female_world_model: Option<String>,
}

impl Armor {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut a = Armor::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => a.editor_id = Some(s.as_zstring()),
                b"FULL" => a.name = Some(s.as_zstring()),
                b"MODL" if a.model.is_none() => a.model = Some(s.as_zstring()),
                b"MOD2" => a.world_model = Some(s.as_zstring()),
                b"MOD3" => a.female_model = Some(s.as_zstring()),
                b"MOD4" => a.female_world_model = Some(s.as_zstring()),
                b"BMDT" => {
                    let mut r = sized(&s, "ARMO/BMDT", 8)?;
                    a.biped_slots = r.u32()?;
                    a.general_flags = r.u8()?;
                }
                b"DATA" => {
                    let mut r = sized(&s, "ARMO/DATA", 12)?;
                    a.value = r.i32()?;
                    a.health = r.i32()?;
                    a.weight = r.f32()?;
                }
                b"DNAM" => {
                    let mut r = match s.data.len() {
                        12 | 4 => fnv_esm::SubReader::new(&s.data, "ARMO/DNAM"),
                        _ => {
                            return Err(Error::BadSize {
                                offset: 0,
                                what: "ARMO/DNAM",
                            })
                        }
                    };
                    a.damage_resistance = r.i16()?;
                    a.flags = r.u16()?;
                    if s.data.len() == 12 {
                        a.damage_threshold = r.f32()?;
                    }
                }
                _ => {}
            }
        }
        Ok(a)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Ingestible {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub weight: f32,
    pub value: i32,
    pub flags: u8,
    pub withdrawal_effect: Option<GlobalFormId>,
    pub addiction_chance: f32,
    pub consume_sound: Option<GlobalFormId>,
    pub effects: Vec<Effect>,
}

impl Ingestible {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut a = Ingestible::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => a.editor_id = Some(s.as_zstring()),
                b"FULL" => a.name = Some(s.as_zstring()),
                b"MODL" => a.model = Some(s.as_zstring()),
                b"DATA" => a.weight = sized(&s, "ALCH/DATA", 4)?.f32()?,
                b"ENIT" => {
                    let mut r = sized(&s, "ALCH/ENIT", 20)?;
                    a.value = r.i32()?;
                    a.flags = r.u8()?;
                    r.skip(3)?;
                    a.withdrawal_effect = resolve(owner, r.u32()?);
                    a.addiction_chance = r.f32()?;
                    a.consume_sound = resolve(owner, r.u32()?);
                }
                sig @ (b"EFID" | b"EFIT") => {
                    read_effect(owner, sig, &s, &mut a.effects, "ALCH/effect")?
                }
                _ => {}
            }
        }
        Ok(a)
    }
}
