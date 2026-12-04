//! What a character looks like: the meshes an `NPC_` is drawn from.
//!
//! A character stands on its skeleton (the `NPC_` `MODL`) and is made of
//! its race's body (upper body and both hands) and head parts (head,
//! ears, mouth, teeth, tongue, eyes), its own extra head parts (`PNAM`,
//! each an `HDPT` with a model: beards, brows), its hair (a `HAIR` with a
//! model) and what it wears. Men and women take the race's and the
//! armour's models for their sex.
//!
//! Worn armour covers biped slots (`ARMO` biped flags, one bit per slot:
//! 0 head, 1 hair, 2 upper body, 3 left hand, 4 right hand, 5 weapon,
//! 6 Pip-Boy, 7 backpack, 8 necklace, 9 headband, 10 hat, 11 glasses,
//! 12 nose ring, 13 earrings, 14 mask, 15 choker, 16 mouth, 17–19 body
//! add-ons). A covered body slot is not drawn from the race: the armour's
//! mesh brings its own skin. Covering the head hides the head parts and
//! the character's own head parts; covering the hair hides the hair.
//!
//! A character can take parts of itself from a template (`TPLT`), as its
//! `ACBS` template flags say: bit 0 "traits" (race, sex, hair, eyes, head
//! parts, height), bit 6 "model" (the skeleton), bit 8 "inventory". A
//! template is another `NPC_` (followed in turn) or a levelled list of
//! characters (`LVLN`: `LVLO` entries of 12 bytes, level (i16), 2
//! padding, form, count (i16), 2 padding). The game picks from a list by
//! the player's level when the character is made; until characters are
//! made that way, the list's first character stands in (characters made
//! from lists name `marker_creature.nif` as their own skeleton, so their
//! own values are no use).
//!
//! Head parts and hair that are not skinned hang from the head bone (`Bip01
//! Head`; the game attaches them under it through a FaceGen node with no
//! offset). Their geometry comes in one of two frames, told apart by the
//! model's root node: eyes, mouth, teeth and tongue have a root rotation
//! that undoes the head bone's rest rotation (exported under the bone),
//! hair, brows and beards have their geometry in the model's axes
//! (forward +Y, up +Z) with the root's rotation, if any, undone by their
//! shapes' own. Either way, at rest the geometry lands in the model's axes
//! with its origin at the head bone; this was measured over the game's
//! human head parts (every shape lies on the head), and is to be checked
//! against the original once characters move. A hair model has two
//! versions, `NoHat` and `Hat`; the second is drawn when something worn
//! covers the hat slot (10).
//!
//! What is worn here is the inventory's armour, the first item for each
//! slot in inventory order; the game equips the best armour it carries
//! and resolves levelled items, which comes with the inventory system.

use fnv_esm::{GlobalFormId, LoadOrder, RecordType};
use fnv_records::{Armor, BaseObject, Npc, Race};

/// Biped slot bits of worn armour.
pub mod slot {
    pub const HEAD: u32 = 1 << 0;
    pub const HAIR: u32 = 1 << 1;
    pub const UPPER_BODY: u32 = 1 << 2;
    pub const LEFT_HAND: u32 = 1 << 3;
    pub const RIGHT_HAND: u32 = 1 << 4;
    pub const HAT: u32 = 1 << 10;
    /// Head, hair, headband, hat, glasses, nose ring, earrings, mask and
    /// mouth: what is worn there hangs from the head bone where it is not
    /// skinned.
    pub const WORN_ON_HEAD: u32 =
        HEAD | HAIR | 1 << 9 | HAT | 1 << 11 | 1 << 12 | 1 << 13 | 1 << 14 | 1 << 16;
}

/// The standing idle every character is posed in for now: the game's
/// default animation when an actor has nothing else to do. (Which idle an
/// actor plays comes with AI packages and `IDLE` records.)
pub const IDLE: &str = "meshes\\characters\\_male\\locomotion\\mtidle.kf";

/// The bone unskinned head parts hang from.
pub const HEAD_BONE: &str = "Bip01 Head";

/// One mesh of a character.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Part {
    /// VFS path (`meshes\...`).
    pub path: String,
    /// A head part, hair or something worn on the head: its unskinned
    /// shapes hang from the head bone.
    pub on_head: bool,
}

/// `ACBS` template flag bits: which parts come from the template.
mod template {
    pub const TRAITS: u16 = 1 << 0;
    pub const MODEL: u16 = 1 << 6;
    pub const INVENTORY: u16 = 1 << 8;
}

/// How many templates are followed before giving up (the game's data
/// chains a few at most; a loop must not hang).
const MAX_TEMPLATES: usize = 8;

/// The skeleton every character uses when it names none.
pub const DEFAULT_SKELETON: &str = "meshes\\characters\\_male\\skeleton.nif";

/// The meshes a character is drawn from, as VFS paths (`meshes\...`).
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Appearance {
    pub skeleton: String,
    pub female: bool,
    /// Body, head, hair and worn meshes, in that order.
    pub parts: Vec<Part>,
    /// Hair colour, sRGB.
    pub hair_color: [u8; 3],
    /// The character's height (from its traits): a scale on top of the
    /// reference's own.
    pub height: f32,
    /// Biped slots its worn armour covers.
    pub covered: u32,
}

impl Appearance {
    /// Whether its hair is drawn in the version made to go under a hat.
    pub fn hat(&self) -> bool {
        self.covered & slot::HAT != 0
    }
}

/// Where a character takes each part of itself from.
struct Sources {
    traits: Npc,
    model: Npc,
    inventory: Npc,
}

/// The `NPC_` record `id`, or `None` if it is not one.
fn npc(lo: &LoadOrder, id: GlobalFormId) -> fnv_esm::Result<Option<Npc>> {
    match lo.get(id)? {
        Some((owner, rec)) if rec.record_type() == RecordType::Npc => {
            Ok(Some(Npc::parse(&rec, owner)?))
        }
        _ => Ok(None),
    }
}

/// The character a template stands for: the `NPC_` itself, or a
/// levelled list's first character (lists within lists followed).
fn template_npc(lo: &LoadOrder, id: GlobalFormId) -> fnv_esm::Result<Option<Npc>> {
    let mut at = id;
    for _ in 0..MAX_TEMPLATES {
        let Some((owner, rec)) = lo.get(at)? else {
            return Ok(None);
        };
        match rec.record_type() {
            RecordType::Npc => return Ok(Some(Npc::parse(&rec, owner)?)),
            RecordType::Lvln => {
                let first = rec
                    .subrecords()?
                    .into_iter()
                    .find(|s| &s.sig.0 == b"LVLO" && s.data.len() >= 8)
                    .and_then(|s| s.data.get(4..8).map(|b| [b[0], b[1], b[2], b[3]]));
                match first {
                    Some(b) => at = owner.resolve(fnv_esm::FormId(u32::from_le_bytes(b))),
                    None => return Ok(None),
                }
            }
            _ => return Ok(None),
        }
    }
    Ok(None)
}

/// Follows `start`'s templates for each template-flag bit.
fn sources(lo: &LoadOrder, start: Npc) -> fnv_esm::Result<Sources> {
    let follow = |bit: u16| -> fnv_esm::Result<Npc> {
        let mut at = start.clone();
        for _ in 0..MAX_TEMPLATES {
            if at.common.template_flags & bit == 0 {
                break;
            }
            match at
                .common
                .template
                .map(|t| template_npc(lo, t))
                .transpose()?
                .flatten()
            {
                Some(next) => at = next,
                None => break,
            }
        }
        Ok(at)
    };
    Ok(Sources {
        traits: follow(template::TRAITS)?,
        model: follow(template::MODEL)?,
        inventory: follow(template::INVENTORY)?,
    })
}

/// A model path as the VFS names it.
fn mesh(model: Option<&str>) -> Option<String> {
    BaseObject {
        model: model.map(str::to_string),
        ..Default::default()
    }
    .mesh_path()
}

/// The model of a record that has one (`HAIR`, `HDPT`).
fn model_of(lo: &LoadOrder, id: GlobalFormId) -> fnv_esm::Result<Option<String>> {
    let Some((owner, rec)) = lo.get(id)? else {
        return Ok(None);
    };
    Ok(BaseObject::parse(&rec, owner)?.mesh_path())
}

/// A model's root node rotation (the flattened geometry leaves it out).
pub fn root_rotation(nif: &fnv_nif::Nif) -> fnv_nif::Xf {
    match nif.roots.first().and_then(|&r| nif.block(r)) {
        Some(fnv_nif::Block::Node(n)) => fnv_nif::Xf {
            m: fnv_nif::Xf::of(&n.av.transform).m,
            t: [0.0; 3],
        },
        _ => fnv_nif::Xf::IDENTITY,
    }
}

/// Where a head part's flattened, unskinned geometry goes, given the
/// head bone's rest and current transforms and the part's root rotation
/// (see the module notes): at rest, at the bone's position in the model's
/// axes; posed, turned further by the bone's turn from rest. Geometry
/// exported under the bone (its root undoes the bone's rotation) is
/// already in the model's axes once flattened; other geometry still needs
/// its root's rotation.
pub fn head_frame(rest: &fnv_nif::Xf, now: &fnv_nif::Xf, root: &fnv_nif::Xf) -> fnv_nif::Xf {
    let under_bone = root.then(rest);
    let identity = under_bone
        .m
        .iter()
        .flatten()
        .zip(fnv_nif::Xf::IDENTITY.m.iter().flatten())
        .all(|(a, b)| (a - b).abs() < 0.01);
    let own = fnv_nif::Xf {
        m: if identity {
            fnv_nif::Xf::IDENTITY.m
        } else {
            root.m
        },
        t: [0.0; 3],
    };
    // The bone's turn since rest: now ∘ rest⁻¹ (rotation only).
    let turn = fnv_nif::Xf {
        t: [0.0; 3],
        ..now.then(&rest.inverse())
    };
    let mut frame = turn.then(&own);
    frame.t = now.t;
    frame
}

/// An animation bound to a skeleton: for each of the skeleton's nodes,
/// the interpolator that moves it, worked out once so that posing every
/// frame needs no name lookups and no allocation.
#[derive(Debug, Clone)]
pub struct BoundClip {
    pub animation: std::sync::Arc<fnv_nif::Nif>,
    /// Per skeleton node: its interpolator block, if the clip moves it.
    tracks: Vec<Option<u32>>,
    /// The clip's accumulation root (see
    /// [`fnv_nif::anim::Clip::accum_root`]): kept at the identity.
    accum: Option<usize>,
    start: f32,
    /// The clip's length in seconds.
    pub length: f32,
}

impl BoundClip {
    /// The first clip of `animation` on `skeleton`; `None` if the file
    /// has no clip.
    pub fn new(
        skeleton: &fnv_nif::skin::Skeleton,
        animation: std::sync::Arc<fnv_nif::Nif>,
    ) -> Option<Self> {
        let seq = animation.first_sequence()?;
        let (start, stop, accum) = (seq.start, seq.stop, seq.accum_root);
        let mut by_name: Vec<(String, u32)> = seq
            .tracks
            .iter()
            .map(|(n, i)| (n.to_ascii_lowercase(), *i))
            .collect();
        by_name.sort();
        let find = |name: &str| {
            let key = name.to_ascii_lowercase();
            by_name
                .binary_search_by(|(n, _)| n.as_str().cmp(&key))
                .ok()
                .map(|k| by_name[k].1)
        };
        let names: Vec<&str> = skeleton.node_names().collect();
        let node_tracks = names.iter().map(|n| find(n)).collect();
        let accum = accum.and_then(|a| names.iter().position(|n| n.eq_ignore_ascii_case(a)));
        Some(Self {
            tracks: node_tracks,
            accum,
            start,
            length: stop - start,
            animation,
        })
    }

    /// `skeleton` (the one this was bound to) at `seconds` into the clip,
    /// looping, into `out`.
    pub fn pose_into(
        &self,
        skeleton: &fnv_nif::skin::Skeleton,
        seconds: f32,
        out: &mut fnv_nif::skin::SkeletonPose,
    ) {
        let time = if self.length > 0.0 && seconds.is_finite() {
            self.start + seconds.rem_euclid(self.length)
        } else {
            self.start
        };
        let nif = &self.animation;
        skeleton.pose_into(
            &mut |node| {
                if self.accum == Some(node) {
                    // Its motion moves the character, not the body.
                    return Some(fnv_nif::anim::Pose {
                        translation: Some([0.0; 3]),
                        rotation: Some(fnv_nif::Xf::IDENTITY.m),
                        scale: Some(1.0),
                    });
                }
                let block = (*self.tracks.get(node)?)?;
                Some(nif.sample(nif.interpolator(block)?, time))
            },
            out,
        );
    }
}

/// A skeleton posed by the first clip of an animation file at `seconds`
/// into it (looping over the clip's length), the clip's accumulation root
/// at the identity; nodes the clip does not move stay at rest. For one
/// pose; characters posed every frame keep a [`BoundClip`].
pub fn pose_at(
    skeleton: &fnv_nif::skin::Skeleton,
    animation: &std::sync::Arc<fnv_nif::Nif>,
    seconds: f32,
) -> fnv_nif::skin::SkeletonPose {
    let mut out = fnv_nif::skin::SkeletonPose::default();
    match BoundClip::new(skeleton, animation.clone()) {
        Some(clip) => clip.pose_into(skeleton, seconds, &mut out),
        None => skeleton.pose_into(&mut |_| None, &mut out),
    }
    out
}

/// The name of the `NiStringExtraData` on a mesh's root that links it to
/// its skinned-mesh physics file.
pub const PHYSICS_NOTE: &str = "HDT Skinned Mesh Physics Object";

/// A bone transform as the physics solver's pose (its scale left out:
/// bones are not scaled for physics).
pub fn to_physics(xf: &fnv_nif::Xf) -> fnv_physics::sim::Pose {
    let s = xf.m[0].iter().map(|v| v * v).sum::<f32>().sqrt();
    let s = if s > 0.0 && s.is_finite() { s } else { 1.0 };
    let m: [[f32; 3]; 3] = xf.m.map(|row| row.map(|v| v / s));
    fnv_physics::sim::Pose {
        position: xf.t,
        rotation: matrix_to_quaternion(&m),
    }
}

/// A physics pose as a bone transform with scale `scale`.
pub fn from_physics(pose: &fnv_physics::sim::Pose, scale: f32) -> fnv_nif::Xf {
    let m = fnv_nif::anim::quat_to_matrix([
        pose.rotation[3],
        pose.rotation[0],
        pose.rotation[1],
        pose.rotation[2],
    ]);
    fnv_nif::Xf {
        m: m.map(|row| row.map(|v| v * scale)),
        t: pose.position,
    }
}

/// A rotation matrix (row-major, applied to column vectors) as a
/// quaternion (x, y, z, w).
fn matrix_to_quaternion(m: &[[f32; 3]; 3]) -> [f32; 4] {
    let trace = m[0][0] + m[1][1] + m[2][2];
    let q = if trace > 0.0 {
        let s = (trace + 1.0).sqrt() * 2.0;
        [
            (m[2][1] - m[1][2]) / s,
            (m[0][2] - m[2][0]) / s,
            (m[1][0] - m[0][1]) / s,
            0.25 * s,
        ]
    } else if m[0][0] > m[1][1] && m[0][0] > m[2][2] {
        let s = (1.0 + m[0][0] - m[1][1] - m[2][2]).max(0.0).sqrt() * 2.0;
        [
            0.25 * s,
            (m[0][1] + m[1][0]) / s,
            (m[0][2] + m[2][0]) / s,
            (m[2][1] - m[1][2]) / s,
        ]
    } else if m[1][1] > m[2][2] {
        let s = (1.0 + m[1][1] - m[0][0] - m[2][2]).max(0.0).sqrt() * 2.0;
        [
            (m[0][1] + m[1][0]) / s,
            0.25 * s,
            (m[1][2] + m[2][1]) / s,
            (m[0][2] - m[2][0]) / s,
        ]
    } else {
        let s = (1.0 + m[2][2] - m[0][0] - m[1][1]).max(0.0).sqrt() * 2.0;
        [
            (m[0][2] + m[2][0]) / s,
            (m[1][2] + m[2][1]) / s,
            0.25 * s,
            (m[1][0] - m[0][1]) / s,
        ]
    };
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len > 0.0 && len.is_finite() {
        q.map(|v| v / len)
    } else {
        [0.0, 0.0, 0.0, 1.0]
    }
}

fn head(path: String) -> Part {
    Part {
        path,
        on_head: true,
    }
}

/// What the character `id` (an `NPC_`) looks like; `None` for any other
/// record or a missing one.
pub fn appearance(lo: &LoadOrder, id: GlobalFormId) -> fnv_esm::Result<Option<Appearance>> {
    let Some(start) = npc(lo, id)? else {
        return Ok(None);
    };
    let Sources {
        traits,
        model,
        inventory,
    } = sources(lo, start)?;
    let female = traits.is_female();
    let sex = usize::from(female);

    // Worn armour: the first per slot.
    let mut covered = 0u32;
    let mut worn = Vec::new();
    for &(item, count) in &inventory.common.inventory {
        if count <= 0 {
            continue;
        }
        let Some((owner, rec)) = lo.get(item)? else {
            continue;
        };
        if rec.record_type() != RecordType::Armo {
            continue;
        }
        let armor = Armor::parse(&rec, owner)?;
        let slots = armor.biped_slots;
        if slots == 0 || slots & covered != 0 {
            continue;
        }
        let model = if female {
            armor.female_model.as_deref().or(armor.model.as_deref())
        } else {
            armor.model.as_deref()
        };
        if let Some(path) = mesh(model) {
            covered |= slots;
            worn.push(Part {
                path,
                on_head: slots & slot::WORN_ON_HEAD != 0,
            });
        }
    }

    let race = match traits.race {
        Some(r) => match lo.get(r)? {
            Some((owner, rec)) if rec.record_type() == RecordType::Race => {
                Some(Race::parse(&rec, owner)?)
            }
            _ => None,
        },
        None => None,
    };
    let mut parts = Vec::new();
    if let Some(race) = &race {
        let body = &race.body[sex];
        for (i, bit) in [slot::UPPER_BODY, slot::LEFT_HAND, slot::RIGHT_HAND]
            .into_iter()
            .enumerate()
        {
            if covered & bit == 0 {
                parts.extend(mesh(body[i].as_deref()).map(|path| Part {
                    path,
                    on_head: false,
                }));
            }
        }
        if covered & slot::HEAD == 0 {
            parts.extend(
                race.head[sex]
                    .iter()
                    .filter_map(|m| mesh(m.as_deref()))
                    .map(head),
            );
        }
    }
    if covered & slot::HEAD == 0 {
        for &part in &traits.head_parts {
            parts.extend(model_of(lo, part)?.map(head));
        }
    }
    if covered & (slot::HEAD | slot::HAIR) == 0 {
        if let Some(hair) = traits.hair {
            parts.extend(model_of(lo, hair)?.map(head));
        }
    }
    parts.extend(worn);

    let skeleton = mesh(model.skeleton.as_deref()).unwrap_or_else(|| DEFAULT_SKELETON.into());
    let height = if traits.height > 0.0 && traits.height.is_finite() {
        traits.height
    } else {
        1.0
    };
    Ok(Some(Appearance {
        skeleton,
        female,
        parts,
        hair_color: traits.hair_color,
        height,
        covered,
    }))
}
