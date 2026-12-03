//! Weapons (`WEAP`).
//!
//! * `DATA` (15 bytes): value (i32), health (i32), weight (f32), base damage
//!   (i16), clip size (u8).
//! * `DNAM` (204 bytes in current records): the weapon's handling. Offsets
//!   used here: 0 animation type (u8), 4 animation speed, 8 reach, 12 flags
//!   (u8), 16 minimum spread, 20 spread, 28 sight FOV, 36 projectile (form),
//!   42 projectiles per shot (u8), 44/48 minimum/maximum range, 56 more flags
//!   (u32), 64 attack shots per second, 68 action point override, 92 reload
//!   time, 96 jam time, 100 aim arc, 104 skill (actor value), 116 limb damage
//!   multiplier, 120 resistance (actor value, -1 none), 168 strength
//!   requirement (u32), 200 skill requirement (u32).
//!
//!   Like the game, a shorter `DNAM` (older records) fills the rest with
//!   zeros except the semi-automatic fire delays (0.1 and 0.5 s), and on
//!   load a non-positive limb damage multiplier becomes 1, a skill that is
//!   not a skill becomes Unarmed (45), and a resistance that is not a
//!   resistance becomes none.
//! * `CRDT` (16 bytes): critical damage (u16), 2 padding, critical chance
//!   multiplier (f32), flags (u8, bit 0: effect only on death), 3 padding,
//!   critical effect (form).
//! * `NAM0`: ammunition (form, `AMMO` or a form list).

use super::{form, resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result, SubReader};

/// Size of the current `DNAM` layout.
const DNAM_LEN: usize = 204;

/// Actor values that count as skills (Barter 32 .. Unarmed 45).
const SKILLS: std::ops::RangeInclusive<i32> = 32..=45;
/// Actor values that count as resistances.
const RESISTANCES: [i32; 8] = [18, 19, 20, 52, 58, 59, 60, 61];

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weapon {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub model: Option<String>,
    pub ammo: Option<GlobalFormId>,
    pub value: i32,
    pub health: i32,
    pub weight: f32,
    pub damage: i16,
    pub clip_size: u8,
    pub animation_type: u8,
    pub animation_speed: f32,
    pub reach: f32,
    pub flags: u8,
    pub flags2: u32,
    pub min_spread: f32,
    pub spread: f32,
    pub sight_fov: f32,
    pub projectile: Option<GlobalFormId>,
    pub projectiles_per_shot: u8,
    pub min_range: f32,
    pub max_range: f32,
    pub shots_per_second: f32,
    pub action_points: f32,
    pub reload_time: f32,
    pub jam_time: f32,
    pub aim_arc: f32,
    /// Actor value index of the governing skill.
    pub skill: i32,
    pub limb_damage_multiplier: f32,
    /// Actor value index of the resistance that applies, if any.
    pub resistance: Option<i32>,
    pub strength_requirement: u32,
    pub skill_requirement: u32,
    pub critical: Critical,
}

/// Critical hit data (`CRDT`).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Critical {
    pub damage: u16,
    pub chance_multiplier: f32,
    pub effect_on_death_only: bool,
    pub effect: Option<GlobalFormId>,
}

impl Weapon {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut w = Weapon {
            limb_damage_multiplier: 1.0,
            skill: *SKILLS.end(),
            ..Default::default()
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => w.editor_id = Some(s.as_zstring()),
                b"FULL" => w.name = Some(s.as_zstring()),
                b"MODL" => w.model = Some(s.as_zstring()),
                b"NAM0" => w.ammo = form(owner, &s, "WEAP/NAM0")?,
                b"DATA" => {
                    let mut r = sized(&s, "WEAP/DATA", 15)?;
                    w.value = r.i32()?;
                    w.health = r.i32()?;
                    w.weight = r.f32()?;
                    w.damage = r.i16()?;
                    w.clip_size = r.u8()?;
                }
                b"DNAM" => w.read_dnam(owner, &s.data)?,
                b"CRDT" => {
                    let mut r = sized(&s, "WEAP/CRDT", 16)?;
                    w.critical.damage = r.u16()?;
                    r.skip(2)?;
                    w.critical.chance_multiplier = r.f32()?;
                    w.critical.effect_on_death_only = r.u8()? & 1 != 0;
                    r.skip(3)?;
                    w.critical.effect = resolve(owner, r.u32()?);
                }
                _ => {}
            }
        }
        Ok(w)
    }

    fn read_dnam(&mut self, owner: &LoadedPlugin, data: &[u8]) -> Result<()> {
        if data.len() > DNAM_LEN {
            return Err(Error::BadSize {
                offset: 0,
                what: "WEAP/DNAM",
            });
        }
        let mut full = [0u8; DNAM_LEN];
        full[128..132].copy_from_slice(&0.1f32.to_le_bytes());
        full[132..136].copy_from_slice(&0.5f32.to_le_bytes());
        full[..data.len()].copy_from_slice(data);
        let at = |o: usize| SubReader::new(&full[o..], "WEAP/DNAM");
        let f = |o: usize| at(o).f32();
        let u32_at = |o: usize| at(o).u32();
        self.animation_type = full[0];
        self.animation_speed = f(4)?;
        self.reach = f(8)?;
        self.flags = full[12];
        self.min_spread = f(16)?;
        self.spread = f(20)?;
        self.sight_fov = f(28)?;
        self.projectile = resolve(owner, u32_at(36)?);
        self.projectiles_per_shot = full[42];
        self.min_range = f(44)?;
        self.max_range = f(48)?;
        self.flags2 = u32_at(56)?;
        self.shots_per_second = f(64)?;
        self.action_points = f(68)?;
        self.reload_time = f(92)?;
        self.jam_time = f(96)?;
        self.aim_arc = f(100)?;
        let skill = at(104).i32()?;
        self.skill = if SKILLS.contains(&skill) {
            skill
        } else {
            *SKILLS.end()
        };
        let limb = f(116)?;
        self.limb_damage_multiplier = if limb <= 0.0 { 1.0 } else { limb };
        let resistance = at(120).i32()?;
        self.resistance = RESISTANCES.contains(&resistance).then_some(resistance);
        self.strength_requirement = u32_at(168)?;
        self.skill_requirement = u32_at(200)?;
        Ok(())
    }
}
