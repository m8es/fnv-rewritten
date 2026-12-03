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
    /// Bethesda stream version > 26 stores these as `u32`.
    pub flags: u32,
    pub transform: Transform,
    pub properties: Vec<u32>,
    pub collision: Option<u32>,
}

impl AvObject {
    fn parse(r: &mut Reader) -> Result<Self> {
        let net = ObjectNet::parse(r)?;
        let flags = r.u32()?;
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

/// `NiAlphaProperty`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Alpha {
    pub flags: u16,
    pub threshold: u8,
}

impl Alpha {
    pub fn blend(&self) -> bool {
        self.flags & 1 != 0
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
            Block::Raw { kind, .. } => kind,
        }
    }

    pub(crate) fn parse(kind: &str, bytes: &[u8], _header: &Header) -> Result<Block> {
        let mut r = Reader::new(bytes);
        let block = match kind {
            k if NODE_TYPES.contains(&k) => {
                let av = AvObject::parse(&mut r)?;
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
                let av = AvObject::parse(&mut r)?;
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
                    refraction_strength: r.f32()?,
                    refraction_fire_period: r.i32()?,
                    parallax_max_passes: r.f32()?,
                    parallax_scale: r.f32()?,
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
            "NiMaterialProperty" => {
                ObjectNet::parse(&mut r)?;
                Block::Material(Material {
                    specular: r.vec3()?,
                    emissive: r.vec3()?,
                    glossiness: r.f32()?,
                    alpha: r.f32()?,
                    emissive_multiplier: r.f32()?,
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
