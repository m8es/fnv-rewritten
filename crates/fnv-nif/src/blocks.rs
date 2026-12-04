//! Typed blocks. Layouts are for file version 20.2.0.7 with Bethesda stream
//! version 34 (Fallout 3 / New Vegas).

use crate::{Error, Header, Reader, Result};

/// Name, extra data and controller shared by most blocks (`NiObjectNET`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct ObjectNet {
    pub name: Option<u32>,
    pub extra_data: Vec<u32>,
    pub controller: Option<u32>,
}

impl ObjectNet {
    fn parse(r: &mut Reader) -> Result<Self> {
        Ok(Self {
            name: r.string()?,
            extra_data: r.links()?,
            controller: r.link()?,
        })
    }
}

/// Transform in the parent's space.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Transform {
    pub translation: [f32; 3],
    /// Row-major 3×3 rotation.
    pub rotation: [[f32; 3]; 3],
    pub scale: f32,
}

impl Default for Transform {
    fn default() -> Self {
        Self {
            translation: [0.0; 3],
            rotation: [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]],
            scale: 1.0,
        }
    }
}

/// Scene-graph object fields (`NiAVObject`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct AvObject {
    pub net: ObjectNet,
    /// Stored as `u32` from Bethesda stream version 27 on, as `u16` before
    /// (a few older meshes the game still ships, such as trigger boxes).
    pub flags: u32,
    pub transform: Transform,
    pub properties: Vec<u32>,
    pub collision: Option<u32>,
}

impl AvObject {
    fn parse(r: &mut Reader, bs_version: u32) -> Result<Self> {
        let net = ObjectNet::parse(r)?;
        let flags = if bs_version > 26 {
            r.u32()?
        } else {
            u32::from(r.u16()?)
        };
        let transform = Transform {
            translation: r.vec3()?,
            rotation: r.mat3()?,
            scale: r.f32()?,
        };
        Ok(Self {
            net,
            flags,
            transform,
            properties: r.links()?,
            collision: r.link()?,
        })
    }

    /// Hidden flag (bit 0).
    pub fn hidden(&self) -> bool {
        self.flags & 1 != 0
    }
}

/// `NiNode` and its subclasses. Subclass-specific trailing fields are kept
/// in `extra`.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub kind: String,
    pub av: AvObject,
    pub children: Vec<u32>,
    pub effects: Vec<u32>,
    pub extra: Vec<u8>,
}

/// `NiTriShape` / `NiTriStrips`.
#[derive(Debug, Clone, PartialEq)]
pub struct Geometry {
    pub strips: bool,
    pub av: AvObject,
    pub data: Option<u32>,
    pub skin: Option<u32>,
}

/// Vertex data shared by triangle shapes and strips (`NiGeometryData`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct GeometryData {
    pub vertices: Vec<[f32; 3]>,
    pub normals: Vec<[f32; 3]>,
    pub tangents: Vec<[f32; 3]>,
    pub bitangents: Vec<[f32; 3]>,
    pub center: [f32; 3],
    pub radius: f32,
    pub colors: Vec<[f32; 4]>,
    /// One `Vec` per UV set.
    pub uv_sets: Vec<Vec<[f32; 2]>>,
    /// Indexed triangles (strips are converted on load).
    pub triangles: Vec<[u16; 3]>,
}

impl GeometryData {
    fn parse_common(r: &mut Reader) -> Result<(Self, u16)> {
        let _group_id = r.i32()?;
        let n = r.u16()? as usize;
        let _keep = r.u8()?;
        let _compress = r.u8()?;
        let mut g = GeometryData::default();
        if r.bool()? {
            g.vertices = r.vec_of(n, |r| r.vec3())?;
        }
        let bs_flags = r.u16()?;
        if r.bool()? {
            g.normals = r.vec_of(n, |r| r.vec3())?;
            if bs_flags & 0x1000 != 0 {
                g.tangents = r.vec_of(n, |r| r.vec3())?;
                g.bitangents = r.vec_of(n, |r| r.vec3())?;
            }
        }
        g.center = r.vec3()?;
        g.radius = r.f32()?;
        if r.bool()? {
            g.colors = r.vec_of(n, |r| r.color4())?;
        }
        let uv_sets = (bs_flags & 1) as usize;
        for _ in 0..uv_sets {
            g.uv_sets.push(r.vec_of(n, |r| Ok([r.f32()?, r.f32()?]))?);
        }
        let _consistency = r.u16()?;
        let _additional = r.link()?;
        let num_triangles = r.u16()?;
        Ok((g, num_triangles))
    }

    fn parse_shape(r: &mut Reader) -> Result<Self> {
        let (mut g, num_tris) = Self::parse_common(r)?;
        let _num_points = r.u32()?;
        if r.bool()? {
            g.triangles = r.vec_of(num_tris as usize, |r| Ok([r.u16()?, r.u16()?, r.u16()?]))?;
        }
        let groups = r.u16()? as usize;
        for _ in 0..groups {
            let k = r.u16()? as usize;
            r.vec_of(k, |r| r.u16())?;
        }
        Ok(g)
    }

    fn parse_strips(r: &mut Reader) -> Result<Self> {
        let (mut g, _num_tris) = Self::parse_common(r)?;
        let num_strips = r.u16()? as usize;
        let lengths = r.vec_of(num_strips, |r| r.u16())?;
        if r.bool()? {
            for len in lengths {
                let strip = r.vec_of(len as usize, |r| r.u16())?;
                g.triangles.extend(strip_to_triangles(&strip));
            }
        }
        Ok(g)
    }
}

/// Convert a triangle strip to triangles, keeping a consistent winding and
/// dropping degenerate triangles.
pub fn strip_to_triangles(strip: &[u16]) -> impl Iterator<Item = [u16; 3]> + '_ {
    strip.windows(3).enumerate().filter_map(|(i, w)| {
        let t = if i % 2 == 0 {
            [w[0], w[1], w[2]]
        } else {
            [w[0], w[2], w[1]]
        };
        (t[0] != t[1] && t[1] != t[2] && t[0] != t[2]).then_some(t)
    })
}

/// `BSShaderPPLightingProperty`: the standard lit material.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderPP {
    pub net: ObjectNet,
    pub flags: u16,
    pub shader_type: u32,
    pub shader_flags: u32,
    pub shader_flags2: u32,
    pub env_map_scale: f32,
    pub clamp_mode: u32,
    pub texture_set: Option<u32>,
    pub refraction_strength: f32,
    pub refraction_fire_period: i32,
    pub parallax_max_passes: f32,
    pub parallax_scale: f32,
}

/// Shader flag bits used by the renderer.
pub mod shader_flags {
    pub const SPECULAR: u32 = 1 << 0;
    pub const SKINNED: u32 = 1 << 1;
    pub const ALPHA_TEXTURE: u32 = 1 << 3;
    pub const ENVIRONMENT_MAP: u32 = 1 << 7;
    pub const EMPTY: u32 = 1 << 8;
    pub const PARALLAX: u32 = 1 << 11;
    pub const EYE_ENVIRONMENT_MAP: u32 = 1 << 17;
    pub const WINDOW_ENVIRONMENT_MAP: u32 = 1 << 21;
    pub const GLOW_MAP: u32 = 1 << 22;
    pub const VERTEX_COLORS2: u32 = 1 << 5;
}

/// `BSShaderNoLightingProperty`: unlit material (effects, glow cards) with
/// one texture named directly and a distance-based alpha falloff.
#[derive(Debug, Clone, PartialEq)]
pub struct ShaderNoLighting {
    pub net: ObjectNet,
    pub shader_flags: u32,
    pub shader_flags2: u32,
    pub clamp_mode: u32,
    pub texture: String,
    /// Falloff: start angle, stop angle, start opacity, stop opacity.
    pub falloff: [f32; 4],
}

/// One texture slot of `NiTexturingProperty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct TexSlot {
    /// `NiSourceTexture` block.
    pub source: Option<u32>,
    pub flags: u16,
    pub uv_set: u32,
}

/// `NiTexturingProperty`: the older multi-slot texturing used by some
/// meshes (mostly effects and a few statics).
#[derive(Debug, Clone, PartialEq)]
pub struct Texturing {
    pub net: ObjectNet,
    pub flags: u16,
    /// Base, dark, detail, gloss, glow, bump, normal, parallax, then decals.
    pub slots: Vec<(&'static str, TexSlot)>,
}

impl Texturing {
    pub fn slot(&self, name: &str) -> Option<TexSlot> {
        self.slots.iter().find(|(n, _)| *n == name).map(|(_, s)| *s)
    }
}

/// `NiSourceTexture`: an external texture file name (internal pixel data
/// is not used by the game's meshes).
#[derive(Debug, Clone, PartialEq)]
pub struct SourceTexture {
    pub net: ObjectNet,
    pub external: bool,
    pub file_name: Option<u32>,
}

/// `NiAlphaProperty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alpha {
    pub flags: u16,
    pub threshold: u8,
}

/// Blend factor in `NiAlphaProperty` flags (4 bits each for source and
/// destination; Gamebryo's numbering).
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BlendFactor {
    One,
    Zero,
    SrcColor,
    InvSrcColor,
    DstColor,
    InvDstColor,
    SrcAlpha,
    InvSrcAlpha,
    DstAlpha,
    InvDstAlpha,
    SrcAlphaSaturate,
}

impl BlendFactor {
    /// Values past the defined range read as `One`, as unknown modes do
    /// nothing useful either way.
    fn from_bits(v: u16) -> Self {
        use BlendFactor::*;
        [
            One,
            Zero,
            SrcColor,
            InvSrcColor,
            DstColor,
            InvDstColor,
            SrcAlpha,
            InvSrcAlpha,
            DstAlpha,
            InvDstAlpha,
            SrcAlphaSaturate,
        ]
        .get(v as usize)
        .copied()
        .unwrap_or(One)
    }
}

impl Alpha {
    pub fn blend(&self) -> bool {
        self.flags & 1 != 0
    }
    /// Source factor (flag bits 1–4).
    pub fn src(&self) -> BlendFactor {
        BlendFactor::from_bits((self.flags >> 1) & 0xF)
    }
    /// Destination factor (flag bits 5–8).
    pub fn dst(&self) -> BlendFactor {
        BlendFactor::from_bits((self.flags >> 5) & 0xF)
    }
    pub fn test(&self) -> bool {
        self.flags & (1 << 9) != 0
    }
}

/// `NiMaterialProperty` (Bethesda layout: no ambient/diffuse).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Material {
    pub specular: [f32; 3],
    pub emissive: [f32; 3],
    pub glossiness: f32,
    pub alpha: f32,
    pub emissive_multiplier: f32,
}

#[derive(Debug, Clone, PartialEq)]
pub enum Block {
    Node(Node),
    Geometry(Geometry),
    GeometryData(GeometryData),
    ShaderPP(ShaderPP),
    /// `BSShaderTextureSet`: diffuse, normal, glow, parallax, cube map, env mask.
    TextureSet(Vec<String>),
    Alpha(Alpha),
    Material(Material),
    ShaderNoLighting(ShaderNoLighting),
    Texturing(Texturing),
    SourceTexture(SourceTexture),
    ControllerSequence(crate::anim::ControllerSequence),
    TransformInterpolator(crate::anim::TransformInterpolator),
    /// `NiBSplineTransformInterpolator` / `NiBSplineCompTransformInterpolator`.
    SplineInterpolator(crate::spline::SplineInterpolator),
    /// `NiBSplineData`.
    SplineData(crate::spline::SplineData),
    /// `NiBSplineBasisData`: the number of control points.
    SplineBasis(u32),
    /// `NiTransformData` / `NiKeyframeData`.
    Keyframes(crate::anim::Keyframes),
    TextKeys(crate::anim::TextKeys),
    /// `NiStringExtraData`: a named string (string table indices), e.g.
    /// a mesh's link to its physics file.
    StringExtra {
        name: Option<u32>,
        value: Option<u32>,
    },
    /// `NiSkinInstance` / `BSDismemberSkinInstance`.
    SkinInstance(crate::skin::SkinInstance),
    SkinData(crate::skin::SkinData),
    /// `NiSkinPartition`.
    SkinPartition(Vec<crate::skin::Partition>),
    Raw {
        kind: String,
        bytes: Vec<u8>,
    },
}

/// Block types decoded as `NiNode` with extra trailing fields kept raw.
const NODE_TYPES: &[&str] = &[
    "NiNode",
    "BSFadeNode",
    "BSOrderedNode",
    "BSValueNode",
    "NiBillboardNode",
    "NiSwitchNode",
    "NiLODNode",
    "BSMultiBoundNode",
    "BSBlastNode",
    "BSDamageStage",
    "BSDebrisNode",
    "BSMasterParticleSystem",
    "NiBSParticleNode",
    "BSTreeNode",
];

impl Block {
    pub fn kind(&self) -> &str {
        match self {
            Block::Node(n) => &n.kind,
            Block::Geometry(g) => {
                if g.strips {
                    "NiTriStrips"
                } else {
                    "NiTriShape"
                }
            }
            Block::GeometryData(_) => "NiGeometryData",
            Block::ShaderPP(_) => "BSShaderPPLightingProperty",
            Block::TextureSet(_) => "BSShaderTextureSet",
            Block::Alpha(_) => "NiAlphaProperty",
            Block::Material(_) => "NiMaterialProperty",
            Block::ShaderNoLighting(_) => "BSShaderNoLightingProperty",
            Block::Texturing(_) => "NiTexturingProperty",
            Block::SourceTexture(_) => "NiSourceTexture",
            Block::ControllerSequence(_) => "NiControllerSequence",
            Block::TransformInterpolator(_) => "NiTransformInterpolator",
            Block::SplineInterpolator(i) if i.compact.is_some() => {
                "NiBSplineCompTransformInterpolator"
            }
            Block::SplineInterpolator(_) => "NiBSplineTransformInterpolator",
            Block::SplineData(_) => "NiBSplineData",
            Block::SplineBasis(_) => "NiBSplineBasisData",
            Block::Keyframes(_) => "NiTransformData",
            Block::TextKeys(_) => "NiTextKeyExtraData",
            Block::StringExtra { .. } => "NiStringExtraData",
            Block::SkinInstance(s) if !s.body_parts.is_empty() => "BSDismemberSkinInstance",
            Block::SkinInstance(_) => "NiSkinInstance",
            Block::SkinData(_) => "NiSkinData",
            Block::SkinPartition(_) => "NiSkinPartition",
            Block::Raw { kind, .. } => kind,
        }
    }

    pub(crate) fn parse(kind: &str, bytes: &[u8], header: &Header) -> Result<Block> {
        let mut r = Reader::new(bytes);
        let block = match kind {
            k if NODE_TYPES.contains(&k) => {
                let av = AvObject::parse(&mut r, header.bs_version)?;
                let children = r.links()?;
                let effects = r.links()?;
                let extra = bytes[r.pos()..].to_vec();
                r.take(extra.len(), "node extra")?;
                Block::Node(Node {
                    kind: k.to_string(),
                    av,
                    children,
                    effects,
                    extra,
                })
            }
            "NiTriShape" | "NiTriStrips" => {
                let av = AvObject::parse(&mut r, header.bs_version)?;
                let data = r.link()?;
                let skin = r.link()?;
                let n = r.u32()? as usize;
                r.vec_of(n, |r| r.string())?;
                r.vec_of(n, |r| r.i32())?;
                let _active = r.i32()?;
                let _dirty = r.u8()?;
                Block::Geometry(Geometry {
                    strips: kind == "NiTriStrips",
                    av,
                    data,
                    skin,
                })
            }
            "NiControllerSequence" => Block::ControllerSequence(
                crate::anim::ControllerSequence::parse(&mut r, header.bs_version)?,
            ),
            "NiTransformInterpolator" => {
                Block::TransformInterpolator(crate::anim::TransformInterpolator::parse(&mut r)?)
            }
            "NiBSplineTransformInterpolator" => {
                Block::SplineInterpolator(crate::spline::SplineInterpolator::parse(&mut r, false)?)
            }
            "NiBSplineCompTransformInterpolator" => {
                Block::SplineInterpolator(crate::spline::SplineInterpolator::parse(&mut r, true)?)
            }
            "NiBSplineData" => Block::SplineData(crate::spline::SplineData::parse(&mut r)?),
            "NiBSplineBasisData" => Block::SplineBasis(r.u32()?),
            "NiTransformData" | "NiKeyframeData" => {
                Block::Keyframes(crate::anim::Keyframes::parse(&mut r)?)
            }
            "NiTextKeyExtraData" => Block::TextKeys(crate::anim::TextKeys::parse(&mut r)?),
            "NiStringExtraData" => Block::StringExtra {
                name: r.string()?,
                value: r.string()?,
            },
            "NiSkinInstance" => {
                Block::SkinInstance(crate::skin::SkinInstance::parse(&mut r, false)?)
            }
            "BSDismemberSkinInstance" => {
                Block::SkinInstance(crate::skin::SkinInstance::parse(&mut r, true)?)
            }
            "NiSkinData" => Block::SkinData(crate::skin::SkinData::parse(&mut r)?),
            "NiSkinPartition" => Block::SkinPartition(crate::skin::parse_partitions(&mut r)?),
            "NiTriShapeData" => Block::GeometryData(GeometryData::parse_shape(&mut r)?),
            "NiTriStripsData" => Block::GeometryData(GeometryData::parse_strips(&mut r)?),
            "BSShaderPPLightingProperty" => {
                let net = ObjectNet::parse(&mut r)?;
                Block::ShaderPP(ShaderPP {
                    net,
                    flags: r.u16()?,
                    shader_type: r.u32()?,
                    shader_flags: r.u32()?,
                    shader_flags2: r.u32()?,
                    env_map_scale: r.f32()?,
                    clamp_mode: r.u32()?,
                    texture_set: r.link()?,
                    // Refraction from stream 15 on, parallax from 25 on.
                    refraction_strength: if header.bs_version > 14 {
                        r.f32()?
                    } else {
                        0.0
                    },
                    refraction_fire_period: if header.bs_version > 14 { r.i32()? } else { 0 },
                    parallax_max_passes: if header.bs_version > 24 {
                        r.f32()?
                    } else {
                        4.0
                    },
                    parallax_scale: if header.bs_version > 24 {
                        r.f32()?
                    } else {
                        1.0
                    },
                })
            }
            "BSShaderTextureSet" => {
                let n = r.i32()?.max(0) as usize;
                Block::TextureSet(r.vec_of(n, |r| r.sized_string())?)
            }
            "NiAlphaProperty" => {
                ObjectNet::parse(&mut r)?;
                Block::Alpha(Alpha {
                    flags: r.u16()?,
                    threshold: r.u8()?,
                })
            }
            "BSShaderNoLightingProperty" => {
                let net = ObjectNet::parse(&mut r)?;
                let _flags = r.u16()?;
                let _shader_type = r.u32()?;
                let shader_flags = r.u32()?;
                let shader_flags2 = r.u32()?;
                let _env_map_scale = r.f32()?;
                let clamp_mode = r.u32()?;
                let texture = r.sized_string()?;
                // Older streams have no falloff: full opacity everywhere.
                let falloff = if header.bs_version > 26 {
                    [r.f32()?, r.f32()?, r.f32()?, r.f32()?]
                } else {
                    [0.0, 0.0, 1.0, 1.0]
                };
                Block::ShaderNoLighting(ShaderNoLighting {
                    net,
                    shader_flags,
                    shader_flags2,
                    clamp_mode,
                    texture,
                    falloff,
                })
            }
            "NiTexturingProperty" => {
                let net = ObjectNet::parse(&mut r)?;
                let flags = r.u16()?;
                let count = r.u32()?;
                let mut slots = Vec::new();
                let read_slot = |r: &mut Reader| -> Result<TexSlot> {
                    let source = r.link()?;
                    let flags = r.u16()?;
                    if r.bool()? {
                        // Texture transform: translation, scale, rotation, method, centre.
                        r.take(8 + 8 + 4 + 4 + 8, "texture transform")?;
                    }
                    // UV set index lives in the low bits of the flags in this version.
                    Ok(TexSlot {
                        source,
                        flags,
                        uv_set: (flags & 0xFF) as u32,
                    })
                };
                for name in ["base", "dark", "detail", "gloss", "glow"] {
                    if r.bool()? {
                        slots.push((name, read_slot(&mut r)?));
                    }
                }
                if r.bool()? {
                    slots.push(("bump", read_slot(&mut r)?));
                    r.take(4 + 4 + 16, "bump settings")?; // luma scale, offset, 2x2 matrix
                }
                if r.bool()? {
                    slots.push(("normal", read_slot(&mut r)?));
                }
                if r.bool()? {
                    slots.push(("parallax", read_slot(&mut r)?));
                    r.f32()?; // parallax offset
                }
                // Decals: one presence flag per slot beyond the fixed eight.
                for _ in 8..count.min(16) {
                    if r.bool()? {
                        slots.push(("decal", read_slot(&mut r)?));
                    }
                }
                let shader_textures = r.u32()? as usize;
                for _ in 0..shader_textures.min(64) {
                    if r.bool()? {
                        read_slot(&mut r)?;
                        r.u32()?; // map id
                    }
                }
                Block::Texturing(Texturing { net, flags, slots })
            }
            "NiSourceTexture" => {
                let net = ObjectNet::parse(&mut r)?;
                let external = r.bool()?;
                let file_name = r.string()?;
                let _pixel_data_or_unknown = r.link()?;
                let _pixel_layout = r.u32()?;
                let _mipmaps = r.u32()?;
                let _alpha_format = r.u32()?;
                let _is_static = r.u8()?;
                let _direct_render = r.bool()?;
                let _persist = r.bool()?;
                Block::SourceTexture(SourceTexture {
                    net,
                    external,
                    file_name,
                })
            }
            "NiMaterialProperty" => {
                ObjectNet::parse(&mut r)?;
                // Streams up to 21 still store ambient and diffuse colours
                // first, and no emissive multiplier.
                let old = header.bs_version <= 21;
                if old {
                    r.take(24, "ambient and diffuse")?;
                }
                Block::Material(Material {
                    specular: r.vec3()?,
                    emissive: r.vec3()?,
                    glossiness: r.f32()?,
                    alpha: r.f32()?,
                    emissive_multiplier: if old { 1.0 } else { r.f32()? },
                })
            }
            _ => {
                return Ok(Block::Raw {
                    kind: kind.to_string(),
                    bytes: bytes.to_vec(),
                })
            }
        };
        if r.pos() != bytes.len() {
            return Err(Error::BlockSize {
                index: 0,
                kind: kind.to_string(),
                declared: bytes.len(),
                used: r.pos(),
            });
        }
        Ok(block)
    }
}
