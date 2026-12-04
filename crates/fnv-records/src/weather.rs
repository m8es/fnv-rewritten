//! Weather (`WTHR`) and climate (`CLMT`).
//!
//! * `NAM0`: colour table, 10 colour types × N times of day × RGBA bytes.
//!   N is 6 in current records (sunrise, day, sunset, night, high noon,
//!   midnight) and 4 in a few older ones (the first four).
//! * `FNAM`: fog distances: day near, day far, night near, night far, day
//!   power, night power.
//! * `DNAM`, `CNAM`, `ANAM`, `BNAM`: cloud layer textures 0–3, in that
//!   order (`ENAM`, a legacy fifth layer, is unused).
//! * `ONAM`: cloud layer speeds, one byte per layer.
//! * `DATA` (15 bytes): wind speed, two cloud speeds, transition delta,
//!   sun glare, sun damage, precipitation and thunder fades and frequency,
//!   classification flags, lightning colour; one byte each but the colour
//!   (3). The game reads the wind speed as a fraction of 255 and blends it
//!   between the weather and the one it is turning into.
//! * `PNAM`: cloud layer colours, 4 layers × 6 times × RGBA bytes (4 times
//!   in older records).
//! * `TNAM` (climate): sunrise begin/end and sunset begin/end in units of
//!   10 minutes, then volatility and moon phase length.
//! * `WLST` (climate): weathers with chance (percent) and an optional global.

use super::{resolve, sized};
use fnv_esm::load_order::LoadedPlugin;
use fnv_esm::{Error, GlobalFormId, Record, Result, SubReader};

/// Colour types in `NAM0` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkyColor {
    SkyUpper = 0,
    Fog = 1,
    CloudsLower = 2,
    Ambient = 3,
    Sunlight = 4,
    Sun = 5,
    Stars = 6,
    SkyLower = 7,
    Horizon = 8,
    CloudsUpper = 9,
}

/// Times of day in `NAM0` order.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TimeOfDay {
    Sunrise = 0,
    Day = 1,
    Sunset = 2,
    Night = 3,
    HighNoon = 4,
    Midnight = 5,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Weather {
    pub editor_id: Option<String>,
    /// `colors[type][time]`, always 6 times (older 4-time records repeat
    /// day for high noon and night for midnight).
    pub colors: [[[u8; 3]; 6]; 10],
    pub fog: [f32; 6],
    /// Cloud layer textures (paths relative to `textures\`), lowest first.
    pub cloud_textures: [Option<String>; 4],
    /// Cloud layer scroll speeds as stored (0–255).
    pub cloud_speeds: [u8; 4],
    /// `cloud_colors[layer][time]`, always 6 times (older 4-time records
    /// repeat day and night as for `colors`).
    pub cloud_colors: [[[u8; 3]; 6]; 4],
    /// Wind speed as stored (0–255; `DATA` byte 0).
    pub wind_speed: u8,
}

impl Weather {
    pub fn color(&self, c: SkyColor, t: TimeOfDay) -> [u8; 3] {
        self.colors[c as usize][t as usize]
    }

    pub fn parse(rec: &Record<'_>, _owner: &LoadedPlugin) -> Result<Self> {
        let mut w = Weather::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => w.editor_id = Some(s.as_zstring()),
                b"NAM0" => read_color_table(&s.data, "WTHR/NAM0", &mut w.colors)?,
                b"DATA" => {
                    w.wind_speed = *s.data.first().ok_or(Error::BadSize {
                        offset: 0,
                        what: "WTHR/DATA",
                    })?
                }
                b"PNAM" => read_color_table(&s.data, "WTHR/PNAM", &mut w.cloud_colors)?,
                b"DNAM" | b"CNAM" | b"ANAM" | b"BNAM" => {
                    let layer = match &s.sig.0 {
                        b"DNAM" => 0,
                        b"CNAM" => 1,
                        b"ANAM" => 2,
                        _ => 3,
                    };
                    let path = s.as_zstring();
                    w.cloud_textures[layer] = (!path.trim().is_empty()).then_some(path);
                }
                b"ONAM" => w.cloud_speeds = sized(&s, "WTHR/ONAM", 4)?.array::<4>()?,
                b"FNAM" => {
                    let mut r = sized(&s, "WTHR/FNAM", 24)?;
                    for f in &mut w.fog {
                        *f = r.f32()?;
                    }
                }
                _ => {}
            }
        }
        Ok(w)
    }
}

/// Read a table of `N` colours × 6 (or, in older records, 4) times of day
/// × RGBA bytes. For 4-time tables high noon repeats day and midnight
/// repeats night.
fn read_color_table<const N: usize>(
    data: &[u8],
    what: &'static str,
    out: &mut [[[u8; 3]; 6]; N],
) -> Result<()> {
    let times = match data.len() {
        n if n == N * 6 * 4 => 6,
        n if n == N * 4 * 4 => 4,
        _ => return Err(Error::BadSize { offset: 0, what }),
    };
    let mut r = SubReader::new(data, what);
    for colour in out.iter_mut() {
        for slot in colour.iter_mut().take(times) {
            let c = r.array::<4>()?;
            *slot = [c[0], c[1], c[2]];
        }
        if times == 4 {
            colour[TimeOfDay::HighNoon as usize] = colour[TimeOfDay::Day as usize];
            colour[TimeOfDay::Midnight as usize] = colour[TimeOfDay::Night as usize];
        }
    }
    Ok(())
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ClimateWeather {
    pub weather: Option<GlobalFormId>,
    /// Relative chance, in percent.
    pub chance: i32,
    pub global: Option<GlobalFormId>,
}

#[derive(Debug, Clone, PartialEq, Default)]
pub struct Climate {
    pub editor_id: Option<String>,
    pub weathers: Vec<ClimateWeather>,
    /// Hours (0..24): sunrise begin, sunrise end, sunset begin, sunset end.
    pub sun_times: [f32; 4],
    pub volatility: u8,
}

impl Climate {
    pub fn parse(rec: &Record<'_>, owner: &LoadedPlugin) -> Result<Self> {
        let mut c = Climate::default();
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"EDID" => c.editor_id = Some(s.as_zstring()),
                b"WLST" => {
                    if s.data.len() % 12 != 0 {
                        return Err(Error::BadSize {
                            offset: 0,
                            what: "CLMT/WLST",
                        });
                    }
                    let mut r = SubReader::new(&s.data, "CLMT/WLST");
                    while !r.is_empty() {
                        let weather = resolve(owner, r.u32()?);
                        let chance = r.i32()?;
                        let global = resolve(owner, r.u32()?);
                        c.weathers.push(ClimateWeather {
                            weather,
                            chance,
                            global,
                        });
                    }
                }
                b"TNAM" => {
                    let mut r = sized(&s, "CLMT/TNAM", 6)?;
                    for t in &mut c.sun_times {
                        *t = r.u8()? as f32 / 6.0;
                    }
                    c.volatility = r.u8()?;
                }
                _ => {}
            }
        }
        Ok(c)
    }
}
