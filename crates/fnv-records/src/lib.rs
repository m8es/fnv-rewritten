//! Typed views of the records the world renderer and simulation need first.
//!
//! Each type has `parse(record, owner)`, where `owner` is the plugin the
//! record came from, so form IDs resolve into the global load-order space.
//! Unknown subrecords are ignored; known ones with the wrong size are
//! errors, which keeps layout mistakes from passing silently.

#![forbid(unsafe_code)]

use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, FormId, GlobalFormId, Record, RecordType, Result, SubReader, Subrecord};

pub mod actors;
pub mod condition;
pub mod containers;
pub mod dialogue;
pub mod items;
pub mod land;
pub mod quest;
pub mod reputation;
pub mod settings;
pub mod weapon;
pub mod weather;
pub use actors::{
    ActorCommon, AiData, Class, Creature, Faction, FactionRelation, Npc, Race, Rank, Special,
};
pub use condition::{Comparison, Condition, Operand};
pub use containers::FormList;
pub use dialogue::{
    ActorValueInfo, Perk, PerkEffect, PerkEffectKind, Response, ResponseLine, Topic,
};
pub use items::{Ammo, Armor, Effect, Ingestible};
pub use land::{Land, LandLayer, LAND_GRID};
pub use quest::{LogEntry, Objective, Quest, Stage};
pub use reputation::Reputation;
pub use settings::{GameSetting, Global, GlobalKind, SettingValue};
pub use weapon::{Critical, Weapon};
pub use weather::{Climate, ClimateWeather, SkyColor, TimeOfDay, Weather};

fn sized<'a>(s: &'a Subrecord<'_>, what: &'static str, len: usize) -> Result<SubReader<'a>> {
    if s.data.len() != len {
        return Err(Error::BadSize { offset: 0, what });
    }
    Ok(SubReader::new(&s.data, what))
}

fn resolve(owner: &LoadedPlugin, raw: u32) -> Option<GlobalFormId> {
    (raw != 0).then(|| owner.resolve(FormId(raw)))
}

fn form(
    owner: &LoadedPlugin,
    s: &Subrecord<'_>,
    what: &'static str,
) -> Result<Option<GlobalFormId>> {
    Ok(resolve(owner, sized(s, what, 4)?.u32()?))
}

/// Axis-aligned bounds in local units (`OBND`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Bounds {
    pub min: [i16; 3],
    pub max: [i16; 3],
}

impl Bounds {
    fn parse(s: &Subrecord<'_>) -> Result<Self> {
        let mut r = sized(s, "OBND", 12)?;
        Ok(Self {
            min: [r.i16()?, r.i16()?, r.i16()?],
            max: [r.i16()?, r.i16()?, r.i16()?],
        })
    }
}

/// Any record that is placed in the world with a model: statics, movable
/// statics, activators, doors, furniture, trees, lights, containers, items.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct BaseObject {
    pub kind: Option<RecordType>,
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub bounds: Option<Bounds>,
    /// Path relative to `meshes\`, as stored (`MODL`).
    pub model: Option<String>,
    pub script: Option<GlobalFormId>,
}

impl BaseObject {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut o = BaseObject {
            kind: Some(rec.record_type()),
            ..Default::default()
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => o.editor_id = Some(s.as_zstring()),
                b"FULL" => o.name = Some(s.as_zstring()),
                b"OBND" => o.bounds = Some(Bounds::parse(&s)?),
                // Only the first MODL is the object's own model; later ones
                // in some types belong to other slots.
                b"MODL" if o.model.is_none() => o.model = Some(s.as_zstring()),
                b"SCRI" => o.script = form(owner, &s, "SCRI")?,
                _ => {}
            }
        }
        Ok(o)
    }

    /// Model path as the VFS expects it (`meshes\...`).
    pub fn mesh_path(&self) -> Option<String> {
        let m = self.model.as_deref()?.trim();
        (!m.is_empty()).then(|| {
            let lower = m.to_ascii_lowercase();
            if lower.starts_with("meshes\\") || lower.starts_with("meshes/") {
                m.to_string()
            } else {
                format!("meshes\\{m}")
            }
        })
    }
}

/// A placed object: `REFR`, `ACHR`, `ACRE`, `PGRE`, `PMIS`.
#[derive(Debug, Clone, PartialEq)]
pub struct Placed {
    pub base: Option<GlobalFormId>,
    /// World position in game units.
    pub position: [f32; 3],
    /// Rotation in radians around X, Y, Z.
    pub rotation: [f32; 3],
    pub scale: f32,
    /// Enable parent and whether this reference is the opposite of it.
    pub enable_parent: Option<(GlobalFormId, bool)>,
    pub persistent: bool,
    pub initially_disabled: bool,
    pub destroyed: bool,
    pub deleted: bool,
    pub lock: Option<PlacedLock>,
    /// The reference this one is linked to (`XLKR`).
    pub linked: Option<GlobalFormId>,
    /// Where this door leads (`XTEL`).
    pub teleport: Option<Teleport>,
    /// Action flags (`XACT`, a 32-bit field of which the game keeps the
    /// low byte): 1 use default, 2 activate, 4 open, 8 open by default.
    pub action_flags: u8,
    pub editor_id: Option<String>,
}

/// A door's destination (`XTEL`, 32 bytes: the door on the other side,
/// then where and facing which way the traveller arrives, then flags).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Teleport {
    /// The door reference on the other side; its cell is the destination.
    pub door: GlobalFormId,
    /// Arrival position in the destination's space.
    pub position: [f32; 3],
    /// Arrival rotation in radians around X, Y, Z.
    pub rotation: [f32; 3],
    /// Using the door raises no alarm (flag bit 0).
    pub no_alarm: bool,
}

/// A reference's lock (`XLOC`, 20 bytes: level, key, flags, 8 bytes of
/// run-time state; or just the first 12). A reference that has one starts
/// locked: the "locked" flag bit is never set in files, the game sets it
/// on load.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PlacedLock {
    pub level: u8,
    pub key: Option<GlobalFormId>,
    /// The level rises with the level of the reference's owner
    /// (flag bit 2).
    pub leveled: bool,
}

impl Placed {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut p = Placed {
            base: None,
            position: [0.0; 3],
            rotation: [0.0; 3],
            scale: 1.0,
            enable_parent: None,
            persistent: rec.flags & fnv_esm::flags::PERSISTENT != 0,
            initially_disabled: rec.flags & fnv_esm::flags::INITIALLY_DISABLED != 0,
            destroyed: rec.flags & fnv_esm::flags::DESTROYED != 0,
            lock: None,
            linked: None,
            teleport: None,
            action_flags: 0,
            deleted: rec.is_deleted(),
            editor_id: None,
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => p.editor_id = Some(s.as_zstring()),
                b"NAME" => p.base = form(owner, &s, "NAME")?,
                b"DATA" => {
                    let mut r = sized(&s, "REFR/DATA", 24)?;
                    p.position = r.vec3()?;
                    p.rotation = r.vec3()?;
                }
                b"XSCL" => p.scale = sized(&s, "XSCL", 4)?.f32()?,
                b"XLKR" => p.linked = form(owner, &s, "XLKR")?,
                b"XACT" => p.action_flags = sized(&s, "XACT", 4)?.u8()?,
                b"XTEL" => {
                    let mut r = sized(&s, "XTEL", 32)?;
                    let door = resolve(owner, r.u32()?);
                    let (position, rotation) = (r.vec3()?, r.vec3()?);
                    let no_alarm = r.u32()? & 1 != 0;
                    // A destination of zero is a door that leads nowhere.
                    p.teleport = door.map(|door| Teleport {
                        door,
                        position,
                        rotation,
                        no_alarm,
                    });
                }
                b"XLOC" => {
                    // A few shipped references have the older form
                    // without the run-time state.
                    let len = if s.data.len() == 12 { 12 } else { 20 };
                    let mut r = sized(&s, "XLOC", len)?;
                    let level = r.u8()?;
                    r.skip(3)?;
                    let key = resolve(owner, r.u32()?);
                    let leveled = r.u8()? & 4 != 0;
                    p.lock = Some(PlacedLock {
                        level,
                        key,
                        leveled,
                    });
                }
                b"XESP" => {
                    let mut r = sized(&s, "XESP", 8)?;
                    let parent = r.u32()?;
                    let flags = r.u8()?;
                    p.enable_parent = resolve(owner, parent).map(|g| (g, flags & 1 != 0));
                }
                _ => {}
            }
        }
        Ok(p)
    }
}

/// Interior lighting (`XCLL`, 40 bytes).
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct CellLighting {
    pub ambient: [u8; 3],
    pub directional: [u8; 3],
    pub fog_color: [u8; 3],
    pub fog_near: f32,
    pub fog_far: f32,
    /// Directional light rotation in degrees.
    pub directional_rotation_xy: i32,
    pub directional_rotation_z: i32,
    pub directional_fade: f32,
    pub fog_clip_distance: f32,
    pub fog_power: f32,
}

/// A light (`LIGH`): a lamp, a fire, or a bare light source placed in the
/// world. `DATA` is 32 bytes: time (i32, for carried lights), radius
/// (u32), colour (red, green, blue, unused), flags (u32), falloff
/// exponent (f32), field of view in degrees (f32, for spot lights), value
/// (u32) and weight (f32). `FNAM` is the fade value (f32).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Light {
    pub editor_id: Option<String>,
    /// The lamp's mesh, if it has one (many lights are sources only).
    pub model: Option<String>,
    /// How far the light reaches, in game units.
    pub radius: u32,
    pub color: [u8; 3],
    /// See [`light_flags`].
    pub flags: u32,
    pub falloff_exponent: f32,
    pub fov: f32,
    /// Brightness multiplier (`FNAM`); 1 when the record has none.
    pub fade: f32,
}

/// Flag bits of a [`Light`].
pub mod light_flags {
    pub const DYNAMIC: u32 = 0x1;
    pub const CAN_BE_CARRIED: u32 = 0x2;
    pub const NEGATIVE: u32 = 0x4;
    pub const FLICKER: u32 = 0x8;
    pub const OFF_BY_DEFAULT: u32 = 0x20;
    pub const FLICKER_SLOW: u32 = 0x40;
    pub const PULSE: u32 = 0x80;
    pub const PULSE_SLOW: u32 = 0x100;
    pub const SPOT: u32 = 0x200;
    pub const SPOT_SHADOW: u32 = 0x400;
}

impl Light {
    pub fn parse(rec: &Record<'_>) -> Result<Self> {
        let mut l = Light {
            fade: 1.0,
            ..Default::default()
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => l.editor_id = Some(s.as_zstring()),
                b"MODL" => l.model = Some(s.as_zstring()),
                b"DATA" => {
                    let mut r = sized(&s, "LIGH/DATA", 32)?;
                    r.skip(4)?;
                    l.radius = r.u32()?;
                    let c = r.array::<4>()?;
                    l.color = [c[0], c[1], c[2]];
                    l.flags = r.u32()?;
                    l.falloff_exponent = r.f32()?;
                    l.fov = r.f32()?;
                }
                b"FNAM" => l.fade = sized(&s, "LIGH/FNAM", 4)?.f32()?,
                _ => {}
            }
        }
        Ok(l)
    }
}

/// Which parts of an interior's lighting come from its lighting template
/// instead of its own values (`LNAM` bits).
pub mod inherit {
    pub const AMBIENT: u32 = 0x1;
    pub const DIRECTIONAL: u32 = 0x2;
    pub const FOG_COLOR: u32 = 0x4;
    pub const FOG_NEAR: u32 = 0x8;
    pub const FOG_FAR: u32 = 0x10;
    pub const DIRECTIONAL_ROTATION: u32 = 0x20;
    pub const DIRECTIONAL_FADE: u32 = 0x40;
    pub const FOG_CLIP_DISTANCE: u32 = 0x80;
    pub const FOG_POWER: u32 = 0x100;
}

/// A lighting template (`LGTM`): lighting shared by many interiors. Its
/// `DATA` has the layout of a cell's `XCLL`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LightingTemplate {
    pub editor_id: Option<String>,
    pub lighting: CellLighting,
}

impl LightingTemplate {
    pub fn parse(rec: &Record<'_>) -> Result<Self> {
        let mut t = LightingTemplate::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => t.editor_id = Some(s.as_zstring()),
                b"DATA" => t.lighting = CellLighting::parse(&s)?,
                _ => {}
            }
        }
        Ok(t)
    }
}

impl CellLighting {
    /// These values with the parts named in `flags` (see [`inherit`])
    /// taken from `template`.
    pub fn inheriting(&self, template: &CellLighting, flags: u32) -> CellLighting {
        let pick = |bit: u32| if flags & bit != 0 { template } else { self };
        CellLighting {
            ambient: pick(inherit::AMBIENT).ambient,
            directional: pick(inherit::DIRECTIONAL).directional,
            fog_color: pick(inherit::FOG_COLOR).fog_color,
            fog_near: pick(inherit::FOG_NEAR).fog_near,
            fog_far: pick(inherit::FOG_FAR).fog_far,
            directional_rotation_xy: pick(inherit::DIRECTIONAL_ROTATION).directional_rotation_xy,
            directional_rotation_z: pick(inherit::DIRECTIONAL_ROTATION).directional_rotation_z,
            directional_fade: pick(inherit::DIRECTIONAL_FADE).directional_fade,
            fog_clip_distance: pick(inherit::FOG_CLIP_DISTANCE).fog_clip_distance,
            fog_power: pick(inherit::FOG_POWER).fog_power,
        }
    }

    fn parse(s: &Subrecord<'_>) -> Result<Self> {
        let mut r = sized(s, "lighting data", 40)?;
        let rgb = |r: &mut SubReader| -> Result<[u8; 3]> {
            let c = r.array::<4>()?;
            Ok([c[0], c[1], c[2]])
        };
        Ok(Self {
            ambient: rgb(&mut r)?,
            directional: rgb(&mut r)?,
            fog_color: rgb(&mut r)?,
            fog_near: r.f32()?,
            fog_far: r.f32()?,
            directional_rotation_xy: r.i32()?,
            directional_rotation_z: r.i32()?,
            directional_fade: r.f32()?,
            fog_clip_distance: r.f32()?,
            fog_power: r.f32()?,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Cell {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    /// `DATA` flags: 0x01 interior, 0x02 has water, ...
    pub flags: u8,
    /// Exterior grid coordinates (`XCLC`); each cell is 4096 units square.
    pub grid: Option<(i32, i32)>,
    pub lighting: Option<CellLighting>,
    pub lighting_template: Option<GlobalFormId>,
    /// Which parts of the lighting the template provides (`LNAM`, see
    /// [`inherit`]).
    pub lighting_inherit: u32,
    pub water_height: Option<f32>,
    pub image_space: Option<GlobalFormId>,
    pub climate: Option<GlobalFormId>,
    pub water: Option<GlobalFormId>,
}

impl Cell {
    pub const CELL_SIZE: f32 = 4096.0;

    pub fn is_interior(&self) -> bool {
        self.flags & 1 != 0
    }

    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut c = Cell::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => c.editor_id = Some(s.as_zstring()),
                b"FULL" => c.name = Some(s.as_zstring()),
                b"DATA" => c.flags = sized(&s, "CELL/DATA", 1)?.u8()?,
                b"XCLC" => {
                    // 12 bytes (x, y, land-hide flags); 11 cells in
                    // FalloutNV.esm have the older 8-byte form.
                    if s.data.len() != 12 && s.data.len() != 8 {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "XCLC",
                        });
                    }
                    let mut r = SubReader::new(&s.data, "XCLC");
                    c.grid = Some((r.i32()?, r.i32()?));
                }
                b"XCLL" => c.lighting = Some(CellLighting::parse(&s)?),
                b"LTMP" => c.lighting_template = form(owner, &s, "LTMP")?,
                b"LNAM" => c.lighting_inherit = sized(&s, "CELL/LNAM", 4)?.u32()?,
                b"XCLW" => c.water_height = Some(sized(&s, "XCLW", 4)?.f32()?),
                b"XCIM" => c.image_space = form(owner, &s, "XCIM")?,
                b"XCCM" => c.climate = form(owner, &s, "XCCM")?,
                b"XCWT" => c.water = form(owner, &s, "XCWT")?,
                _ => {}
            }
        }
        Ok(c)
    }
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Worldspace {
    pub editor_id: Option<String>,
    pub name: Option<String>,
    pub parent: Option<GlobalFormId>,
    pub climate: Option<GlobalFormId>,
    pub water: Option<GlobalFormId>,
    pub image_space: Option<GlobalFormId>,
    /// Default land and water heights (`DNAM`).
    pub default_land_height: f32,
    pub default_water_height: f32,
    /// Object bounds of the world in game units (`NAM0` min, `NAM9` max).
    pub bounds_min: [f32; 2],
    pub bounds_max: [f32; 2],
    pub flags: u8,
}

impl Worldspace {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut w = Worldspace::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => w.editor_id = Some(s.as_zstring()),
                b"FULL" => w.name = Some(s.as_zstring()),
                b"WNAM" => w.parent = form(owner, &s, "WNAM")?,
                b"CNAM" => w.climate = form(owner, &s, "CNAM")?,
                b"NAM2" => w.water = form(owner, &s, "NAM2")?,
                b"INAM" => w.image_space = form(owner, &s, "INAM")?,
                b"DNAM" => {
                    let mut r = sized(&s, "DNAM", 8)?;
                    w.default_land_height = r.f32()?;
                    w.default_water_height = r.f32()?;
                }
                b"NAM0" => {
                    let mut r = sized(&s, "NAM0", 8)?;
                    w.bounds_min = [r.f32()?, r.f32()?];
                }
                b"NAM9" => {
                    let mut r = sized(&s, "NAM9", 8)?;
                    w.bounds_max = [r.f32()?, r.f32()?];
                }
                b"DATA" => w.flags = sized(&s, "WRLD/DATA", 1)?.u8()?,
                _ => {}
            }
        }
        Ok(w)
    }
}

/// Landscape texture (`LTEX`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct LandTexture {
    pub editor_id: Option<String>,
    pub texture_set: Option<GlobalFormId>,
    /// Havok material type and friction / restitution (`HNAM`).
    pub material: [u8; 3],
    pub specular_exponent: u8,
    pub grasses: Vec<GlobalFormId>,
}

impl LandTexture {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut t = LandTexture::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => t.editor_id = Some(s.as_zstring()),
                b"TNAM" => t.texture_set = form(owner, &s, "TNAM")?,
                b"HNAM" => t.material = sized(&s, "HNAM", 3)?.array::<3>()?,
                b"SNAM" => t.specular_exponent = sized(&s, "LTEX/SNAM", 1)?.u8()?,
                b"GNAM" => t.grasses.extend(form(owner, &s, "GNAM")?),
                _ => {}
            }
        }
        Ok(t)
    }
}

/// Texture set (`TXST`): up to six maps, paths relative to `textures\`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct TextureSet {
    pub editor_id: Option<String>,
    /// 0 diffuse, 1 normal/gloss, 2 environment mask, 3 glow, 4 parallax, 5 environment.
    pub maps: [Option<String>; 6],
    pub flags: u16,
}

impl TextureSet {
    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut t = TextureSet::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => t.editor_id = Some(s.as_zstring()),
                [b'T', b'X', b'0', n @ b'0'..=b'5'] => {
                    t.maps[(n - b'0') as usize] = Some(s.as_zstring())
                }
                b"DNAM" => t.flags = sized(&s, "TXST/DNAM", 2)?.u16()?,
                _ => {}
            }
        }
        Ok(t)
    }
}

#[cfg(test)]
mod tests;
