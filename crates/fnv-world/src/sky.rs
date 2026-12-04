//! Sky and lighting state for a moment in time.
//!
//! Exteriors take their colours from the current weather, blended across
//! the climate's sunrise and sunset windows: night until sunrise begins,
//! night → sunrise → day through the sunrise window, day until sunset,
//! then day → sunset → night. The sun rises in the east (+X), passes
//! through the southern sky (-Y) and sets in the west.
//! Interiors use the cell's own lighting record instead.

use fnv_esm::{GlobalFormId, LoadOrder, RecordType};
use fnv_records::{Cell, CellLighting, LightingTemplate, SkyColor, TimeOfDay, Weather};

/// The lighting of an interior cell: its own values, with the parts its
/// record marks as inherited taken from its lighting template. `None` if
/// `cell` is not a cell with lighting.
pub fn interior_lighting(
    lo: &LoadOrder,
    cell: GlobalFormId,
) -> fnv_esm::Result<Option<CellLighting>> {
    let Some((owner, record)) = lo.get(cell)? else {
        return Ok(None);
    };
    if record.record_type() != RecordType::Cell {
        return Ok(None);
    }
    let cell = Cell::parse(&record, owner)?;
    let Some(own) = cell.lighting else {
        return Ok(None);
    };
    let template = match cell.lighting_template {
        Some(id) if cell.lighting_inherit != 0 => lo.get(id)?,
        _ => None,
    };
    Ok(Some(match template {
        Some((_, record)) if record.record_type() == RecordType::Lgtm => {
            let template = LightingTemplate::parse(&record)?;
            own.inheriting(&template.lighting, cell.lighting_inherit)
        }
        _ => own,
    }))
}

/// Linear RGB in 0..1 unless noted.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkyState {
    pub sky_upper: [f32; 3],
    pub sky_lower: [f32; 3],
    pub horizon: [f32; 3],
    /// Sun disc colour, faded to black at night.
    pub sun: [f32; 3],
    /// Unit vector towards the sun along its daily arc (below the horizon
    /// at night).
    pub to_sun: [f32; 3],
    /// Linear colours of the four cloud layers.
    pub clouds: [[f32; 3]; 4],
    /// Cloud layer speeds as stored in the weather (0–255).
    pub cloud_speeds: [f32; 4],
    /// Wind speed, 0 to 1 (the weather's, blended through transitions as
    /// the game does; none indoors).
    pub wind: f32,
    pub fog_color: [f32; 3],
    pub ambient: [f32; 3],
    pub sunlight: [f32; 3],
    /// Unit vector the sunlight travels along (from the sun downwards).
    pub light_direction: [f32; 3],
    pub fog_near: f32,
    pub fog_far: f32,
    /// Exponent of the fog curve between the two distances (see the
    /// renderer's fog); 1 is a straight line.
    pub fog_power: f32,
}

pub(crate) fn srgb_to_linear(c: [u8; 3]) -> [f32; 3] {
    c.map(|v| {
        let x = v as f32 / 255.0;
        if x <= 0.04045 {
            x / 12.92
        } else {
            ((x + 0.055) / 1.055).powf(2.4)
        }
    })
}

/// A fog exponent as the renderer wants it: records without one (zero)
/// get the straight line.
fn positive_or_one(power: f32) -> f32 {
    if power > 0.0 {
        power
    } else {
        1.0
    }
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

/// Weights of (night, sunrise, day, sunset) for `hour`, given sunrise
/// begin/end and sunset begin/end hours.
pub fn time_weights(hour: f32, sun: [f32; 4]) -> [f32; 4] {
    let h = hour.rem_euclid(24.0);
    let [rb, re, sb, se] = sun;
    let ramp = |a: f32, b: f32| ((h - a) / (b - a).max(1e-3)).clamp(0.0, 1.0);
    let (rm, sm) = ((rb + re) * 0.5, (sb + se) * 0.5);
    if h < rb || h >= se {
        [1.0, 0.0, 0.0, 0.0]
    } else if h < rm {
        let t = ramp(rb, rm);
        [1.0 - t, t, 0.0, 0.0]
    } else if h < re {
        let t = ramp(rm, re);
        [0.0, 1.0 - t, t, 0.0]
    } else if h < sb {
        [0.0, 0.0, 1.0, 0.0]
    } else if h < sm {
        let t = ramp(sb, sm);
        [0.0, 0.0, 1.0 - t, t]
    } else {
        let t = ramp(sm, se);
        [t, 0.0, 0.0, 1.0 - t]
    }
}

impl SkyState {
    pub fn from_weather(w: &Weather, sun: [f32; 4], hour: f32) -> Self {
        let wt = time_weights(hour, sun);
        let times = [
            TimeOfDay::Night,
            TimeOfDay::Sunrise,
            TimeOfDay::Day,
            TimeOfDay::Sunset,
        ];
        let blend_table = |table: &[[u8; 3]; 6]| -> [f32; 3] {
            let mut out = [0.0; 3];
            for (t, k) in times.iter().zip(wt) {
                let v = srgb_to_linear(table[*t as usize]);
                for i in 0..3 {
                    out[i] += v[i] * k;
                }
            }
            out
        };
        let blend = |c: SkyColor| blend_table(&w.colors[c as usize]);
        // Sun position: up between mid-sunrise and mid-sunset, east to west
        // through the south; below the horizon at night (moonlight then
        // comes from the night sunlight colour, from above).
        let (rise, set) = ((sun[0] + sun[1]) * 0.5, (sun[2] + sun[3]) * 0.5);
        let day_t = ((hour.rem_euclid(24.0) - rise) / (set - rise).max(1e-3)).clamp(0.0, 1.0);
        let angle = day_t * std::f32::consts::PI; // 0 east, π/2 noon, π west
        let elevation = angle.sin() * 70f32.to_radians();
        let arc = |e: f32| {
            let (se, ce) = e.sin_cos();
            let v = [angle.cos() * ce, -angle.sin().abs() * ce * 0.5, se];
            let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
            v.map(|c| c / len)
        };
        let to_light = if wt[0] >= 0.999 {
            let v = [0.3f32, -0.3, 0.9]; // moon-ish fill from above at night
            let len = v.iter().map(|c| c * c).sum::<f32>().sqrt();
            v.map(|c| c / len)
        } else {
            arc(elevation.max(0.05))
        };
        // Outside the day the disc sits below the horizon.
        let disc_elevation = if (rise..=set).contains(&hour.rem_euclid(24.0)) {
            elevation
        } else {
            -0.3
        };
        let night = wt[0];
        let fog_near = w.fog[0] + (w.fog[2] - w.fog[0]) * night;
        let fog_far = w.fog[1] + (w.fog[3] - w.fog[1]) * night;
        let fog_power = w.fog[4] + (w.fog[5] - w.fog[4]) * night;
        Self {
            sky_upper: blend(SkyColor::SkyUpper),
            sky_lower: blend(SkyColor::SkyLower),
            horizon: blend(SkyColor::Horizon),
            sun: blend(SkyColor::Sun).map(|c| c * (1.0 - night)),
            to_sun: arc(disc_elevation),
            clouds: w.cloud_colors.each_ref().map(blend_table),
            cloud_speeds: w.cloud_speeds.map(f32::from),
            wind: f32::from(w.wind_speed) / 255.0,
            fog_color: blend(SkyColor::Fog),
            ambient: blend(SkyColor::Ambient),
            sunlight: blend(SkyColor::Sunlight),
            light_direction: to_light.map(|v| -v),
            fog_near,
            fog_far: fog_far.max(fog_near + 1.0),
            fog_power: positive_or_one(fog_power),
        }
    }

    pub fn from_cell(l: &CellLighting) -> Self {
        let (rxy, rz) = (
            (l.directional_rotation_xy as f32).to_radians(),
            (l.directional_rotation_z as f32).to_radians(),
        );
        let dir = [
            rz.cos() * rxy.cos(),
            rz.sin() * rxy.cos(),
            -rxy.sin().abs().max(0.3),
        ];
        let len = dir.iter().map(|v| v * v).sum::<f32>().sqrt();
        let fog = srgb_to_linear(l.fog_color);
        Self {
            sky_upper: fog,
            sky_lower: fog,
            horizon: fog,
            sun: [0.0; 3],
            to_sun: [0.0, 0.0, 1.0],
            clouds: [[0.0; 3]; 4],
            cloud_speeds: [0.0; 4],
            wind: 0.0,
            fog_color: fog,
            ambient: srgb_to_linear(l.ambient),
            sunlight: srgb_to_linear(l.directional),
            light_direction: dir.map(|v| v / len),
            fog_near: l.fog_near,
            fog_far: l.fog_far.max(l.fog_near + 1.0),
            fog_power: positive_or_one(l.fog_power),
        }
    }

    /// Blend towards `mix` for transitions between weathers (0..1).
    pub fn lerp(&self, other: &SkyState, t: f32) -> SkyState {
        SkyState {
            sky_upper: mix(self.sky_upper, other.sky_upper, t),
            sky_lower: mix(self.sky_lower, other.sky_lower, t),
            horizon: mix(self.horizon, other.horizon, t),
            sun: mix(self.sun, other.sun, t),
            to_sun: other.to_sun,
            clouds: std::array::from_fn(|i| mix(self.clouds[i], other.clouds[i], t)),
            cloud_speeds: other.cloud_speeds,
            wind: self.wind + (other.wind - self.wind) * t,
            fog_color: mix(self.fog_color, other.fog_color, t),
            ambient: mix(self.ambient, other.ambient, t),
            sunlight: mix(self.sunlight, other.sunlight, t),
            light_direction: other.light_direction,
            fog_near: self.fog_near + (other.fog_near - self.fog_near) * t,
            fog_far: self.fog_far + (other.fog_far - self.fog_far) * t,
            fog_power: self.fog_power + (other.fog_power - self.fog_power) * t,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUN: [f32; 4] = [6.0, 8.0, 18.0, 20.0];

    #[test]
    fn weights_follow_the_day_and_always_sum_to_one() {
        assert_eq!(time_weights(2.0, SUN), [1.0, 0.0, 0.0, 0.0]);
        assert_eq!(time_weights(7.0, SUN), [0.0, 1.0, 0.0, 0.0]);
        assert_eq!(time_weights(12.0, SUN), [0.0, 0.0, 1.0, 0.0]);
        assert_eq!(time_weights(19.0, SUN), [0.0, 0.0, 0.0, 1.0]);
        assert_eq!(time_weights(23.5, SUN), [1.0, 0.0, 0.0, 0.0]);
        for i in 0..240 {
            let w = time_weights(i as f32 / 10.0, SUN);
            assert!(
                (w.iter().sum::<f32>() - 1.0).abs() < 1e-5,
                "{w:?} at {}",
                i as f32 / 10.0
            );
        }
    }

    fn weather() -> Weather {
        let mut w = Weather::default();
        for t in 0..6 {
            w.colors[SkyColor::SkyUpper as usize][t] = [40, 60, 200];
            w.colors[SkyColor::Sunlight as usize][t] = [255, 240, 200];
        }
        w.colors[SkyColor::SkyUpper as usize][TimeOfDay::Night as usize] = [5, 5, 20];
        w.fog = [500.0, 20_000.0, 200.0, 8_000.0, 0.6, 0.5];
        w
    }

    #[test]
    fn sun_is_high_at_noon_east_in_the_morning_and_night_is_dark() {
        let noon = SkyState::from_weather(&weather(), SUN, 13.0);
        assert!(
            noon.light_direction[2] < -0.8,
            "light comes from high above: {:?}",
            noon.light_direction
        );
        let morning = SkyState::from_weather(&weather(), SUN, 8.5);
        assert!(
            morning.light_direction[0] < 0.0,
            "morning light travels west (sun in the east)"
        );
        let night = SkyState::from_weather(&weather(), SUN, 1.0);
        assert!(night.sky_upper.iter().sum::<f32>() < noon.sky_upper.iter().sum::<f32>());
        assert_eq!((night.fog_near, night.fog_far), (200.0, 8_000.0));
        assert_eq!((noon.fog_power, night.fog_power), (0.6, 0.5));
        let len = noon
            .light_direction
            .iter()
            .map(|v| v * v)
            .sum::<f32>()
            .sqrt();
        assert!((len - 1.0).abs() < 1e-5);
    }

    #[test]
    fn sun_disc_crosses_the_sky_by_day_and_hides_at_night() {
        let mut w = weather();
        for t in 0..6 {
            w.colors[SkyColor::Sun as usize][t] = [255, 255, 255];
        }
        let noon = SkyState::from_weather(&w, SUN, 13.0);
        assert!(noon.to_sun[2] > 0.9 && noon.sun[0] > 0.9);
        let morning = SkyState::from_weather(&w, SUN, 8.0);
        assert!(
            morning.to_sun[0] > 0.0 && morning.to_sun[2] > 0.0,
            "east and up"
        );
        let night = SkyState::from_weather(&w, SUN, 2.0);
        assert!(night.to_sun[2] < 0.0, "below the horizon");
        assert_eq!(night.sun, [0.0; 3]);
    }

    #[test]
    fn cloud_layers_take_their_time_of_day_colour() {
        let mut w = weather();
        w.cloud_colors[2][TimeOfDay::Day as usize] = [255, 0, 0];
        w.cloud_colors[2][TimeOfDay::Night as usize] = [0, 0, 255];
        w.cloud_speeds = [0, 0, 51, 0];
        w.wind_speed = 255;
        let noon = SkyState::from_weather(&w, SUN, 13.0);
        assert_eq!(noon.clouds[2], [1.0, 0.0, 0.0]);
        assert_eq!(noon.cloud_speeds[2], 51.0);
        assert_eq!(noon.wind, 1.0);
        assert_eq!(
            noon.lerp(&SkyState::from_cell(&Default::default()), 0.5)
                .wind,
            0.5
        );
        let night = SkyState::from_weather(&w, SUN, 2.0);
        assert_eq!(night.clouds[2], [0.0, 0.0, 1.0]);
    }
}
