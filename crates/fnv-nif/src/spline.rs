//! Compressed B-spline animation: how most of the game's character and
//! creature animations (`.kf` files) store their bone tracks.
//!
//! * `NiBSplineTransformInterpolator`: start and stop time (f32), the
//!   spline data and basis data (links), the node's resting translation
//!   (3 f32), rotation (quaternion, w x y z) and scale (f32), then a handle
//!   (u32) for each of translation, rotation and scale: the index of its
//!   first control value in the spline data, or `0xFFFF` (the game's
//!   files; `0xFFFF_FFFF` is treated the same) when that part is not
//!   animated (the resting value holds, unless it is unset,
//!   see [`crate::anim`]).
//! * `NiBSplineCompTransformInterpolator` adds, for translation, rotation
//!   and scale in turn, an offset and a half range (f32 each): its control
//!   values are stored as 16-bit integers `c`, standing for
//!   `offset + half_range * c / 32767`.
//! * `NiBSplineData`: a count and that many float control values, then a
//!   count and that many compact (i16) control values. A track's control
//!   points are consecutive groups of its width (translation 3, rotation 4,
//!   scale 1) starting at its handle.
//! * `NiBSplineBasisData`: the number of control points every track of the
//!   interpolator has.
//!
//! The curve is a clamped, uniform cubic B-spline over `n` control points:
//! time runs from start to stop over the parameter range `0..n-3`, with
//! knots `0,0,0,0,1,2,…,n-4,n-3,n-3,n-3,n-3`, so the curve starts at the
//! first control point and ends at the last. Rotations are evaluated
//! component by component and normalised.

use crate::{Reader, Result};

/// Width in floats of each animated part.
const WIDTHS: [usize; 3] = [3, 4, 1];

/// The handle of a part that is not animated.
const NO_HANDLE: u32 = 0xFFFF;

/// `NiBSplineTransformInterpolator` or its compressed form.
#[derive(Debug, Clone, PartialEq)]
pub struct SplineInterpolator {
    pub start: f32,
    pub stop: f32,
    pub data: Option<u32>,
    pub basis: Option<u32>,
    pub translation: Option<[f32; 3]>,
    /// (w, x, y, z).
    pub rotation: Option<[f32; 4]>,
    pub scale: Option<f32>,
    /// Translation, rotation and scale: first control value, if animated.
    pub handles: [Option<u32>; 3],
    /// Compressed form: (offset, half range) of translation, rotation and
    /// scale; `None` for control values stored as floats.
    pub compact: Option<[(f32, f32); 3]>,
}

impl SplineInterpolator {
    pub(crate) fn parse(r: &mut Reader, compressed: bool) -> Result<Self> {
        let unset = |v: f32| !v.is_finite() || v.abs() == f32::MAX;
        let (start, stop) = (r.f32()?, r.f32()?);
        let (data, basis) = (r.link()?, r.link()?);
        let t = r.vec3()?;
        let q = [r.f32()?, r.f32()?, r.f32()?, r.f32()?];
        let s = r.f32()?;
        let mut handles = [None; 3];
        for h in &mut handles {
            let v = r.u32()?;
            *h = (v != NO_HANDLE && v != u32::MAX).then_some(v);
        }
        let compact = if compressed {
            let mut c = [(0.0, 0.0); 3];
            for part in &mut c {
                *part = (r.f32()?, r.f32()?);
            }
            Some(c)
        } else {
            None
        };
        Ok(Self {
            start,
            stop,
            data,
            basis,
            translation: (!t.iter().any(|v| unset(*v))).then_some(t),
            rotation: (!q.iter().any(|v| unset(*v))).then_some(q),
            scale: (!unset(s)).then_some(s),
            handles,
            compact,
        })
    }

    /// The translation, rotation (w x y z, normalised) and scale at `time`
    /// from the spline data and its control point count, each `None` where
    /// neither the curve nor the resting value gives one.
    pub fn sample(
        &self,
        data: &SplineData,
        points: usize,
        time: f32,
    ) -> (Option<[f32; 3]>, Option<[f32; 4]>, Option<f32>) {
        let mut out = [[0.0f32; 4]; 3];
        let mut found = [false; 3];
        for part in 0..3 {
            let Some(handle) = self.handles[part] else {
                continue;
            };
            let width = WIDTHS[part];
            let value = |i: usize| -> Option<f32> {
                let at = (handle as usize).checked_add(i)?;
                match self.compact {
                    Some(c) => {
                        let (offset, half) = c[part];
                        let raw = *data.compact.get(at)?;
                        Some(offset + half * f32::from(raw) / 32767.0)
                    }
                    None => data.floats.get(at).copied(),
                }
            };
            if let Some(v) = evaluate(points, self.parameter(points, time), width, value) {
                out[part] = v;
                found[part] = true;
            }
        }
        let rotation = if found[1] {
            let q = out[1];
            let len = q.iter().map(|c| c * c).sum::<f32>().sqrt();
            (len > 0.0 && len.is_finite()).then(|| q.map(|c| c / len))
        } else {
            None
        };
        (
            if found[0] {
                Some([out[0][0], out[0][1], out[0][2]])
            } else {
                self.translation
            },
            rotation.or(self.rotation),
            if found[2] {
                Some(out[2][0])
            } else {
                self.scale
            },
        )
    }

    /// Where `time` falls on the curve's parameter range `0..points-3`.
    fn parameter(&self, points: usize, time: f32) -> f32 {
        let span = self.stop - self.start;
        let last = points.saturating_sub(3) as f32;
        if span.is_nan() || span <= 0.0 {
            return 0.0;
        }
        ((time - self.start) / span).clamp(0.0, 1.0) * last
    }
}

/// `NiBSplineData`.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct SplineData {
    pub floats: Vec<f32>,
    pub compact: Vec<i16>,
}

impl SplineData {
    pub(crate) fn parse(r: &mut Reader) -> Result<Self> {
        let n = r.u32()? as usize;
        let floats = r.vec_of(n, |r| r.f32())?;
        let n = r.u32()? as usize;
        let compact = r.vec_of(n, |r| Ok(r.u16()? as i16))?;
        Ok(Self { floats, compact })
    }
}

/// The value at parameter `u` of a clamped uniform cubic B-spline over
/// `points` control points of `width` floats, read through `value(i)` (the
/// i-th float of the track); `None` if a control value is missing or there
/// are fewer than 4 points.
fn evaluate(
    points: usize,
    u: f32,
    width: usize,
    value: impl Fn(usize) -> Option<f32>,
) -> Option<[f32; 4]> {
    const DEGREE: usize = 3;
    if points <= DEGREE {
        return None;
    }
    let last = (points - DEGREE) as f32;
    // Knot i: clamped at both ends.
    let knot = |i: usize| (i.saturating_sub(DEGREE) as f32).min(last);
    // The knot span holding u: control points span..span+3 shape it.
    let span = (u.floor().max(0.0) as usize).min(points - DEGREE - 1);
    // De Boor's algorithm on the 4 control points of the span.
    let mut d = [[0.0f32; 4]; DEGREE + 1];
    for (j, point) in d.iter_mut().enumerate() {
        for (c, out) in point.iter_mut().take(width).enumerate() {
            *out = value((span + j) * width + c)?;
        }
    }
    for r in 1..=DEGREE {
        for j in (r..=DEGREE).rev() {
            let i = span + j;
            let (lo, hi) = (knot(i), knot(i + DEGREE + 1 - r));
            let alpha = if hi > lo { (u - lo) / (hi - lo) } else { 0.0 };
            let prev = d[j - 1];
            for c in 0..width {
                d[j][c] = (1.0 - alpha) * prev[c] + alpha * d[j][c];
            }
        }
    }
    Some(d[DEGREE])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clamped_curves_start_and_end_at_their_end_points() {
        // A scalar track of 5 points: 0, 10, 20, 30, 40.
        let value = |i: usize| Some(i as f32 * 10.0);
        let at = |u| evaluate(5, u, 1, value).unwrap()[0];
        assert!((at(0.0) - 0.0).abs() < 1e-4);
        assert!((at(2.0) - 40.0).abs() < 1e-4);
        // Evenly spaced points on a line: the curve follows the line,
        // linear in the parameter on the middle span? Monotonic at least.
        let samples: Vec<f32> = (0..=20).map(|k| at(k as f32 / 10.0)).collect();
        assert!(samples.windows(2).all(|w| w[1] >= w[0] - 1e-4));
        // A constant track stays constant.
        let flat = |_| Some(7.0);
        assert!((evaluate(6, 1.3, 1, flat).unwrap()[0] - 7.0).abs() < 1e-5);
        // Too few points or a missing value.
        assert!(evaluate(3, 0.0, 1, value).is_none());
        assert!(evaluate(5, 1.0, 1, |i| (i < 2).then_some(1.0)).is_none());
    }

    #[test]
    fn compressed_tracks_decode_and_fall_back_to_rest() {
        let interp = SplineInterpolator {
            start: 0.0,
            stop: 2.0,
            data: Some(1),
            basis: Some(2),
            translation: Some([1.0, 2.0, 3.0]),
            rotation: None,
            scale: Some(1.0),
            handles: [None, Some(0), None],
            compact: Some([(0.0, 0.0), (0.0, 1.0), (0.0, 0.0)]),
        };
        // Four rotation control points, all the identity (w = 1).
        let data = SplineData {
            floats: vec![],
            compact: [32767i16, 0, 0, 0].repeat(4),
        };
        let (t, q, s) = interp.sample(&data, 4, 1.0);
        assert_eq!(t, Some([1.0, 2.0, 3.0]));
        assert_eq!(s, Some(1.0));
        let q = q.unwrap();
        assert!((q[0] - 1.0).abs() < 1e-5 && q[1].abs() < 1e-6);
        // Data too short for the handle: the rest value (unset here).
        let short = SplineData {
            floats: vec![],
            compact: vec![1, 2],
        };
        assert_eq!(interp.sample(&short, 4, 1.0).1, None);
    }
}
