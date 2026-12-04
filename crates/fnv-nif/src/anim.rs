//! Keyframe animation stored in meshes: what makes a door swing, a lever
//! drop or a fan turn.
//!
//! A mesh with animations has an `NiControllerManager` on its root node,
//! which lists named sequences (`NiControllerSequence`, e.g. a door's
//! `Open` and `Close`). Each sequence has *controlled blocks*: the name of
//! a node in the mesh and an interpolator (`NiTransformInterpolator`)
//! that gives that node's local translation, rotation and scale over time,
//! from keys in an `NiTransformData` block, or a compressed B-spline
//! interpolator (see [`crate::spline`]), as most character animations use. The sequence's start and stop
//! times bound the clip; its text keys (`NiTextKeyExtraData`) mark moments
//! such as `start` and `end`.
//!
//! Keys come in several kinds, numbered as in the file: linear (1),
//! quadratic (2: Hermite curves with stored in/out tangents; quaternions
//! store none), TBC (3: tension, continuity, bias), XYZ rotation (4:
//! rotation as three angle curves, X, Y and Z, applied X first, then Y,
//! then Z) and constant (5: holds each value until the next key).
//! Quadratic quaternion keys are sampled with spherical linear
//! interpolation, and TBC keys with Kochanek-Bartels tangents from their
//! neighbours, which can differ slightly from the original between keys.
//!
//! An interpolator's own translation, rotation and scale apply where its
//! keys have none; the largest float (positive or negative) marks a value
//! as unset, and the node then keeps its own.

use crate::{Error, Nif, Reader, Result};

/// Whether an interpolator field holds the "unset" marker: the largest
/// float, of either sign (both occur), or anything not finite.
fn unset(v: f32) -> bool {
    !v.is_finite() || v.abs() == f32::MAX
}

/// How the values between two keys are found.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyKind {
    Linear,
    Quadratic,
    Tbc,
    /// Rotation only: three float curves (X, Y, Z angles).
    XyzRotation,
    Constant,
}

impl KeyKind {
    fn from_u32(v: u32) -> Result<Self> {
        Ok(match v {
            1 => KeyKind::Linear,
            2 => KeyKind::Quadratic,
            3 => KeyKind::Tbc,
            4 => KeyKind::XyzRotation,
            5 => KeyKind::Constant,
            kind => return Err(Error::BadKeyType { kind }),
        })
    }
}

/// One key of a curve of `T` (a float or a 3-vector).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Key<T> {
    pub time: f32,
    pub value: T,
    /// Quadratic keys: tangent arriving at this key.
    pub in_tangent: T,
    /// Quadratic keys: tangent leaving this key.
    pub out_tangent: T,
    /// TBC keys: tension, continuity, bias.
    pub tbc: [f32; 3],
}

/// A curve: keys of one kind, in time order.
#[derive(Debug, Clone, PartialEq)]
pub struct Curve<T> {
    pub kind: KeyKind,
    pub keys: Vec<Key<T>>,
}

impl<T> Default for Curve<T> {
    fn default() -> Self {
        Self {
            kind: KeyKind::Linear,
            keys: Vec::new(),
        }
    }
}

/// A quaternion key: rotation as (w, x, y, z).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct QuatKey {
    pub time: f32,
    pub value: [f32; 4],
}

/// How a node's rotation is keyed.
#[derive(Debug, Clone, PartialEq)]
pub enum RotationKeys {
    None,
    Quaternion {
        kind: KeyKind,
        keys: Vec<QuatKey>,
    },
    /// X, Y and Z angle curves in radians.
    Xyz(Box<[Curve<f32>; 3]>),
}

/// `NiTransformData` / `NiKeyframeData`: a node's keys.
#[derive(Debug, Clone, PartialEq)]
pub struct Keyframes {
    pub rotation: RotationKeys,
    pub translation: Curve<[f32; 3]>,
    pub scale: Curve<f32>,
}

/// `NiTransformInterpolator`: a node's resting values and its keys.
#[derive(Debug, Clone, PartialEq)]
pub struct TransformInterpolator {
    pub translation: Option<[f32; 3]>,
    /// (w, x, y, z).
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<f32>,
    pub data: Option<u32>,
}

/// What one sequence drives: a node (by name) through an interpolator.
#[derive(Debug, Clone, PartialEq)]
pub struct ControlledBlock {
    pub interpolator: Option<u32>,
    pub controller: Option<u32>,
    pub priority: u8,
    pub node_name: Option<u32>,
    pub property_type: Option<u32>,
    pub controller_type: Option<u32>,
    pub controller_id: Option<u32>,
    pub interpolator_id: Option<u32>,
}

/// `NiControllerSequence`: one named clip.
#[derive(Debug, Clone, PartialEq)]
pub struct ControllerSequence {
    pub name: Option<u32>,
    pub blocks: Vec<ControlledBlock>,
    pub weight: f32,
    pub text_keys: Option<u32>,
    /// 0 loop, 1 reverse (back and forth), 2 clamp (play once and hold).
    pub cycle: u32,
    pub frequency: f32,
    pub start: f32,
    pub stop: f32,
    pub manager: Option<u32>,
    pub accum_root: Option<u32>,
    /// Bethesda's animation note links (kept for completeness; streams
    /// from 29 on).
    pub notes: Vec<u32>,
}

/// `NiTextKeyExtraData`: named moments of a clip.
#[derive(Debug, Clone, PartialEq)]
pub struct TextKeys {
    pub name: Option<u32>,
    /// (time, string index).
    pub keys: Vec<(f32, Option<u32>)>,
}

/// A node's local transform at one moment; `None` keeps the node's own.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Pose {
    pub translation: Option<[f32; 3]>,
    /// Row-major, as node rotations are stored.
    pub rotation: Option<[[f32; 3]; 3]>,
    pub scale: Option<f32>,
}

fn unset_or<T>(v: T, unset: bool) -> Option<T> {
    (!unset).then_some(v)
}

impl TransformInterpolator {
    pub(crate) fn parse(r: &mut Reader) -> Result<Self> {
        let t = r.vec3()?;
        let q = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let s = r.f32()?;
        Ok(Self {
            translation: unset_or(t, t.iter().any(|v| unset(*v))),
            rotation: unset_or(q, q.iter().any(|v| unset(*v))),
            scale: unset_or(s, unset(s)),
            data: r.link()?,
        })
    }
}

/// Floats per key, by kind, for each value width (1 float, 3 floats).
fn float_key<T>(
    r: &mut Reader,
    kind: KeyKind,
    value: impl Fn(&mut Reader) -> Result<T>,
    zero: T,
) -> Result<Key<T>>
where
    T: Copy,
{
    let time = r.f32()?;
    let v = value(r)?;
    let mut key = Key {
        time,
        value: v,
        in_tangent: zero,
        out_tangent: zero,
        tbc: [0.0; 3],
    };
    match kind {
        KeyKind::Quadratic => {
            key.in_tangent = value(r)?;
            key.out_tangent = value(r)?;
        }
        KeyKind::Tbc => key.tbc = [r.f32()?, r.f32()?, r.f32()?],
        _ => {}
    }
    Ok(key)
}

fn curve<T: Copy>(
    r: &mut Reader,
    value: impl Fn(&mut Reader) -> Result<T> + Copy,
    zero: T,
) -> Result<Curve<T>> {
    let n = r.u32()? as usize;
    if n == 0 {
        return Ok(Curve::default());
    }
    let kind = KeyKind::from_u32(r.u32()?)?;
    if kind == KeyKind::XyzRotation {
        return Err(Error::BadKeyType { kind: 4 });
    }
    let keys = r.vec_of(n, |r| float_key(r, kind, value, zero))?;
    Ok(Curve { kind, keys })
}

impl Keyframes {
    pub(crate) fn parse(r: &mut Reader) -> Result<Self> {
        let n = r.u32()? as usize;
        let rotation = if n == 0 {
            RotationKeys::None
        } else {
            match KeyKind::from_u32(r.u32()?)? {
                // The key count is not used: each axis has its own.
                KeyKind::XyzRotation => RotationKeys::Xyz(Box::new([
                    curve(r, |r| r.f32(), 0.0)?,
                    curve(r, |r| r.f32(), 0.0)?,
                    curve(r, |r| r.f32(), 0.0)?,
                ])),
                kind => {
                    let keys = r.vec_of(n, |r| {
                        let time = r.f32()?;
                        let value = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
                        if kind == KeyKind::Tbc {
                            r.take(12, "TBC")?;
                        }
                        Ok(QuatKey { time, value })
                    })?;
                    RotationKeys::Quaternion { kind, keys }
                }
            }
        };
        Ok(Self {
            rotation,
            translation: curve(r, |r| r.vec3(), [0.0; 3])?,
            scale: curve(r, |r| r.f32(), 0.0)?,
        })
    }

    /// The keyed values at `time`; channels without keys are `None`.
    pub fn sample(&self, time: f32) -> Pose {
        let rotation = match &self.rotation {
            RotationKeys::None => None,
            RotationKeys::Quaternion { kind, keys } => {
                sample_quat(*kind, keys, time).map(quat_to_matrix)
            }
            RotationKeys::Xyz(axes) => {
                if axes.iter().all(|c| c.keys.is_empty()) {
                    None
                } else {
                    let [x, y, z] = [0, 1, 2].map(|i| sample_curve(&axes[i], time).unwrap_or(0.0));
                    Some(quat_to_matrix(euler_xyz(x, y, z)))
                }
            }
        };
        Pose {
            translation: sample_curve(&self.translation, time),
            rotation,
            scale: sample_curve(&self.scale, time),
        }
    }
}

/// Values a curve can hold.
trait Value: Copy {
    fn add(self, o: Self) -> Self;
    fn sub(self, o: Self) -> Self;
    fn mul(self, s: f32) -> Self;
}

impl Value for f32 {
    fn add(self, o: Self) -> Self {
        self + o
    }
    fn sub(self, o: Self) -> Self {
        self - o
    }
    fn mul(self, s: f32) -> Self {
        self * s
    }
}

impl Value for [f32; 3] {
    fn add(self, o: Self) -> Self {
        [self[0] + o[0], self[1] + o[1], self[2] + o[2]]
    }
    fn sub(self, o: Self) -> Self {
        [self[0] - o[0], self[1] - o[1], self[2] - o[2]]
    }
    fn mul(self, s: f32) -> Self {
        [self[0] * s, self[1] * s, self[2] * s]
    }
}

/// The key before `time` and the fraction of the way to the next one;
/// `None` for the fraction at or beyond the ends.
fn segment<K>(keys: &[K], time_of: impl Fn(&K) -> f32, time: f32) -> (usize, Option<f32>) {
    let Some(next) = keys.iter().position(|k| time < time_of(k)) else {
        return (keys.len().saturating_sub(1), None);
    };
    if next == 0 {
        return (0, None);
    }
    let (t0, t1) = (time_of(&keys[next - 1]), time_of(&keys[next]));
    let span = t1 - t0;
    let f = if span > 0.0 { (time - t0) / span } else { 0.0 };
    (next - 1, Some(f))
}

/// Hermite curve from `p0` (leaving with `out0`) to `p1` (arriving with
/// `in1`) at fraction `t`.
fn hermite<T: Value>(t: f32, p0: T, out0: T, p1: T, in1: T) -> T {
    let d = p1.sub(p0);
    let c2 = d.mul(3.0).sub(out0.mul(2.0)).sub(in1);
    let c3 = out0.add(in1).sub(d.mul(2.0));
    p0.add(out0.add(c2.add(c3.mul(t)).mul(t)).mul(t))
}

/// Kochanek-Bartels tangents (arriving, leaving) at key `i`.
fn tbc_tangents<T: Value>(keys: &[Key<T>], i: usize) -> (T, T) {
    let k = &keys[i];
    let [tension, continuity, bias] = k.tbc;
    let before = if i > 0 {
        k.value.sub(keys[i - 1].value)
    } else {
        keys.get(i + 1)
            .map_or(k.value.mul(0.0), |n| n.value.sub(k.value))
    };
    let after = keys.get(i + 1).map_or(before, |n| n.value.sub(k.value));
    let a = (1.0 - tension) * 0.5;
    let in_t = before
        .mul(a * (1.0 - continuity) * (1.0 + bias))
        .add(after.mul(a * (1.0 + continuity) * (1.0 - bias)));
    let out_t = before
        .mul(a * (1.0 + continuity) * (1.0 + bias))
        .add(after.mul(a * (1.0 - continuity) * (1.0 - bias)));
    (in_t, out_t)
}

fn sample_curve<T: Value>(c: &Curve<T>, time: f32) -> Option<T> {
    let first = c.keys.first()?;
    if c.keys.len() == 1 {
        return Some(first.value);
    }
    let (i, f) = segment(&c.keys, |k| k.time, time);
    let Some(t) = f else {
        return Some(c.keys[i].value);
    };
    let (k0, k1) = (&c.keys[i], &c.keys[i + 1]);
    Some(match c.kind {
        KeyKind::Constant => k0.value,
        KeyKind::Quadratic => hermite(t, k0.value, k0.out_tangent, k1.value, k1.in_tangent),
        KeyKind::Tbc => {
            let (_, out0) = tbc_tangents(&c.keys, i);
            let (in1, _) = tbc_tangents(&c.keys, i + 1);
            hermite(t, k0.value, out0, k1.value, in1)
        }
        KeyKind::Linear | KeyKind::XyzRotation => k0.value.add(k1.value.sub(k0.value).mul(t)),
    })
}

fn sample_quat(kind: KeyKind, keys: &[QuatKey], time: f32) -> Option<[f32; 4]> {
    let first = keys.first()?;
    if keys.len() == 1 {
        return Some(first.value);
    }
    let (i, f) = segment(keys, |k| k.time, time);
    let Some(t) = f else {
        return Some(keys[i].value);
    };
    Some(match kind {
        KeyKind::Constant => keys[i].value,
        _ => slerp(keys[i].value, keys[i + 1].value, t),
    })
}

/// Spherical linear interpolation along the shorter arc.
fn slerp(a: [f32; 4], b: [f32; 4], t: f32) -> [f32; 4] {
    let mut dot: f32 = (0..4).map(|i| a[i] * b[i]).sum();
    let mut b = b;
    if dot < 0.0 {
        dot = -dot;
        b = b.map(|v| -v);
    }
    let (wa, wb) = if dot > 0.9995 {
        (1.0 - t, t)
    } else {
        let angle = dot.clamp(-1.0, 1.0).acos();
        let s = angle.sin();
        (((1.0 - t) * angle).sin() / s, (t * angle).sin() / s)
    };
    let q: [f32; 4] = std::array::from_fn(|i| a[i] * wa + b[i] * wb);
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    if len > 0.0 {
        q.map(|v| v / len)
    } else {
        [1.0, 0.0, 0.0, 0.0]
    }
}

/// The rotation of X, Y and Z angle keys: about X first, then Y, then Z.
fn euler_xyz(x: f32, y: f32, z: f32) -> [f32; 4] {
    let (sx, cx) = (0.5 * x).sin_cos();
    let (sy, cy) = (0.5 * y).sin_cos();
    let (sz, cz) = (0.5 * z).sin_cos();
    [
        cx * cy * cz + sx * sy * sz,
        sx * cy * cz - cx * sy * sz,
        cx * sy * cz + sx * cy * sz,
        cx * cy * sz - sx * sy * cz,
    ]
}

/// A quaternion (w, x, y, z) as a row-major rotation matrix that turns
/// vectors (`m * v`). Stored keys are not always of unit length, so it is
/// normalised first; a zero quaternion is no rotation.
pub fn quat_to_matrix(q: [f32; 4]) -> [[f32; 3]; 3] {
    let len = q.iter().map(|v| v * v).sum::<f32>().sqrt();
    let [w, x, y, z] = if len > 0.0 && len.is_finite() {
        q.map(|v| v / len)
    } else {
        [1.0, 0.0, 0.0, 0.0]
    };
    [
        [
            1.0 - 2.0 * (y * y + z * z),
            2.0 * (x * y - w * z),
            2.0 * (x * z + w * y),
        ],
        [
            2.0 * (x * y + w * z),
            1.0 - 2.0 * (x * x + z * z),
            2.0 * (y * z - w * x),
        ],
        [
            2.0 * (x * z - w * y),
            2.0 * (y * z + w * x),
            1.0 - 2.0 * (x * x + y * y),
        ],
    ]
}

impl ControllerSequence {
    pub(crate) fn parse(r: &mut Reader, bs_version: u32) -> Result<Self> {
        let name = r.string()?;
        let n = r.u32()? as usize;
        let _grow_by = r.u32()?;
        let blocks = r.vec_of(n, |r| {
            Ok(ControlledBlock {
                interpolator: r.link()?,
                controller: r.link()?,
                priority: r.u8()?,
                node_name: r.string()?,
                property_type: r.string()?,
                controller_type: r.string()?,
                controller_id: r.string()?,
                interpolator_id: r.string()?,
            })
        })?;
        let weight = r.f32()?;
        let text_keys = r.link()?;
        let cycle = r.u32()?;
        let frequency = r.f32()?;
        let start = r.f32()?;
        let stop = r.f32()?;
        let manager = r.link()?;
        let accum_root = r.string()?;
        // Animation notes: a list from stream 29 on, a single link in
        // streams 24 to 28 (some of the game's own animations, e.g. Dead
        // Money's hologram idles), none before.
        let notes = match bs_version {
            29.. => {
                let n = r.u16()? as usize;
                r.vec_of(n, |r| r.link())?.into_iter().flatten().collect()
            }
            24..=28 => r.link()?.into_iter().collect(),
            _ => Vec::new(),
        };
        Ok(Self {
            name,
            blocks,
            weight,
            text_keys,
            cycle,
            frequency,
            start,
            stop,
            manager,
            accum_root,
            notes,
        })
    }
}

impl TextKeys {
    pub(crate) fn parse(r: &mut Reader) -> Result<Self> {
        let name = r.string()?;
        let n = r.u32()? as usize;
        let keys = r.vec_of(n, |r| Ok((r.f32()?, r.string()?)))?;
        Ok(Self { name, keys })
    }
}

/// What drives one node of a clip.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Interpolator<'a> {
    Keyed(&'a TransformInterpolator),
    Spline(&'a crate::spline::SplineInterpolator),
}

impl<'a> From<&'a TransformInterpolator> for Interpolator<'a> {
    fn from(i: &'a TransformInterpolator) -> Self {
        Interpolator::Keyed(i)
    }
}

/// A sequence's tracks by block: (node name, interpolator block index).
#[derive(Debug, Clone, PartialEq)]
pub struct SequenceTracks<'a> {
    pub tracks: Vec<(&'a str, u32)>,
    pub start: f32,
    pub stop: f32,
    pub accum_root: Option<&'a str>,
}

/// A clip resolved by name: what to sample for each node it moves.
#[derive(Debug, Clone, PartialEq)]
pub struct Clip<'a> {
    pub name: &'a str,
    pub start: f32,
    pub stop: f32,
    pub cycle: u32,
    /// The node whose motion moves the whole object (a character's
    /// `Bip01`): its own transform is left out of a pose, as that motion
    /// is taken out and applied to the object instead; its `NonAccum`
    /// child carries the rest.
    pub accum_root: Option<&'a str>,
    /// (node name, interpolator) for each moved node.
    pub tracks: Vec<(&'a str, Interpolator<'a>)>,
}

impl Nif {
    /// The animation clips in the file, by name (e.g. `Open`, `Close`).
    pub fn clips(&self) -> Vec<Clip<'_>> {
        self.blocks
            .iter()
            .filter_map(|b| match b {
                crate::Block::ControllerSequence(s) => Some(s),
                _ => None,
            })
            .map(|s| Clip {
                name: self.string(s.name).unwrap_or(""),
                start: s.start,
                stop: s.stop,
                cycle: s.cycle,
                accum_root: self.string(s.accum_root).filter(|n| !n.is_empty()),
                tracks: s
                    .blocks
                    .iter()
                    .filter_map(|c| {
                        let node = self.string(c.node_name)?;
                        match self.block(c.interpolator?)? {
                            crate::Block::TransformInterpolator(i) => {
                                Some((node, Interpolator::Keyed(i)))
                            }
                            crate::Block::SplineInterpolator(i) => {
                                Some((node, Interpolator::Spline(i)))
                            }
                            _ => None,
                        }
                    })
                    .collect(),
            })
            .collect()
    }

    /// The interpolator block `index`, if it is one this reader samples.
    pub fn interpolator(&self, index: u32) -> Option<Interpolator<'_>> {
        match self.block(index)? {
            crate::Block::TransformInterpolator(i) => Some(Interpolator::Keyed(i)),
            crate::Block::SplineInterpolator(i) => Some(Interpolator::Spline(i)),
            _ => None,
        }
    }

    /// The first sequence's tracks by interpolator block, with its times
    /// and accumulation root.
    pub fn first_sequence(&self) -> Option<SequenceTracks<'_>> {
        let s = self.blocks.iter().find_map(|b| match b {
            crate::Block::ControllerSequence(s) => Some(s),
            _ => None,
        })?;
        let tracks = s
            .blocks
            .iter()
            .filter_map(|c| Some((self.string(c.node_name)?, c.interpolator?)))
            .filter(|(_, i)| self.interpolator(*i).is_some())
            .collect();
        let accum_root = self.string(s.accum_root).filter(|n| !n.is_empty());
        Some(SequenceTracks {
            tracks,
            start: s.start,
            stop: s.stop,
            accum_root,
        })
    }

    /// A node's local transform from `interpolator` at `time`.
    pub fn sample<'a>(&'a self, interpolator: impl Into<Interpolator<'a>>, time: f32) -> Pose {
        let interpolator = match interpolator.into() {
            Interpolator::Keyed(i) => i,
            Interpolator::Spline(i) => {
                let (data, points) = match (
                    i.data.and_then(|d| self.block(d)),
                    i.basis.and_then(|b| self.block(b)),
                ) {
                    (Some(crate::Block::SplineData(d)), Some(crate::Block::SplineBasis(n))) => {
                        (Some(d), *n as usize)
                    }
                    _ => (None, 0),
                };
                let (translation, rotation, scale) = match data {
                    Some(d) => i.sample(d, points, time),
                    None => (i.translation, i.rotation, i.scale),
                };
                return Pose {
                    translation,
                    rotation: rotation.map(quat_to_matrix),
                    scale,
                };
            }
        };
        let keyed = match interpolator.data.and_then(|d| self.block(d)) {
            Some(crate::Block::Keyframes(k)) => k.sample(time),
            _ => Pose::default(),
        };
        Pose {
            translation: keyed.translation.or(interpolator.translation),
            rotation: keyed.rotation.or(interpolator.rotation.map(quat_to_matrix)),
            scale: keyed.scale.or(interpolator.scale),
        }
    }
}
