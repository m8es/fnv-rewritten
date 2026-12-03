//! Game INI files (`Fallout.ini`, `Fallout_default.ini`).
//!
//! Plain `[Section]` headers and `key=value` lines. Section and key names
//! are case-insensitive; values keep their text with surrounding spaces
//! trimmed. Lines starting with `;` or `#`, and anything else that is not a
//! header or a key, are ignored. When a key appears twice in a section the
//! first one counts, as with Windows' profile-string lookup the game uses.

use std::collections::HashMap;

/// Settings from one INI file.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Ini {
    /// `(section, key)`, both lowercase, to the value.
    values: HashMap<(String, String), String>,
}

impl Ini {
    pub fn parse(text: &str) -> Self {
        let mut values = HashMap::new();
        let mut section = String::new();
        for line in text.lines() {
            let line = line.trim();
            if line.starts_with(';') || line.starts_with('#') {
                continue;
            }
            if let Some(s) = line.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
                section = s.trim().to_ascii_lowercase();
            } else if let Some((k, v)) = line.split_once('=') {
                values
                    .entry((section.clone(), k.trim().to_ascii_lowercase()))
                    .or_insert_with(|| v.trim().to_string());
            }
        }
        Self { values }
    }

    /// The raw value of `key` in `section`.
    pub fn get(&self, section: &str, key: &str) -> Option<&str> {
        self.values
            .get(&(section.to_ascii_lowercase(), key.to_ascii_lowercase()))
            .map(String::as_str)
    }

    /// A float setting; `None` when missing or not a finite number.
    pub fn float(&self, section: &str, key: &str) -> Option<f32> {
        self.get(section, key)?
            .parse::<f32>()
            .ok()
            .filter(|v| v.is_finite())
    }

    /// `[Archive] SArchiveList`: archive names, comma-separated.
    pub fn archive_list(&self) -> Option<Vec<String>> {
        Some(
            self.get("Archive", "SArchiveList")?
                .split(',')
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .collect(),
        )
    }

    /// Texture coordinates per terrain vertex: the game divides the 17
    /// vertices of a quadrant row by `4 / fLandTextureTilingMult` (and warns
    /// and uses 16 when the setting is 0). Default 2, as `Fallout_default.ini`
    /// ships, giving half a texture per 128-unit grid square.
    pub fn land_uv_per_vertex(&self) -> f32 {
        match self
            .float("Landscape", "fLandTextureTilingMult")
            .unwrap_or(2.0)
        {
            0.0 => 16.0 / 4.0,
            t => t / 4.0,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_sections_keys_and_values() {
        let ini = Ini::parse(
            "[General]\nsLanguage=ENGLISH\n; comment=1\n[Archive]\n\
             SArchiveList=A.bsa, B.bsa,,  C.bsa\nsarchivelist=Later.bsa\n\
             [Landscape]\nfLandTextureTilingMult = 4.0000\n[Bad]\nfX=nan\n",
        );
        assert_eq!(ini.get("general", "SLANGUAGE"), Some("ENGLISH"));
        assert_eq!(ini.get("General", "comment"), None);
        assert_eq!(
            ini.archive_list().unwrap(),
            vec!["A.bsa", "B.bsa", "C.bsa"],
            "first occurrence wins, empty names dropped"
        );
        assert_eq!(ini.land_uv_per_vertex(), 1.0);
        assert_eq!(ini.float("Bad", "fX"), None);
        assert!(Ini::parse("[Archive]\n").archive_list().is_none());
    }

    #[test]
    fn land_tiling_defaults_and_zero() {
        assert_eq!(Ini::default().land_uv_per_vertex(), 0.5);
        let zero = Ini::parse("[Landscape]\nfLandTextureTilingMult=0\n");
        assert_eq!(zero.land_uv_per_vertex(), 4.0);
    }

    #[test]
    fn fuzz_never_panics() {
        let base =
            b"[Archive]\nSArchiveList=A.bsa, B.bsa\n[Landscape]\nfLandTextureTilingMult=2.0\n"
                .to_vec();
        fnv_testkit::fuzz(0x1A1, 5_000, &[base], |d| {
            let ini = Ini::parse(&String::from_utf8_lossy(&d));
            let _ = (ini.archive_list(), ini.land_uv_per_vertex());
        });
    }
}
