//! DDS textures as Fallout: New Vegas uses them.
//!
//! ```text
//! "DDS "  magic
//! header  124 bytes: size, flags, height, width, pitch, depth, mip count,
//!         11 reserved, pixel format (32 bytes: size, flags, FourCC,
//!         bit count, R/G/B/A masks), caps 1-4, reserved
//! data    for each face (6 for cube maps): every mip level, largest first
//! ```
//!
//! Supported: BC1 (DXT1), BC2 (DXT3), BC3 (DXT5), BC4 (ATI1), BC5 (ATI2),
//! and uncompressed 8-bit-per-channel RGB(A)/BGR(A) and luminance via the
//! channel masks. The renderer uploads compressed blocks as they are; the
//! CPU decoder in [`decode`] is for tools, tests and fallbacks.

#![forbid(unsafe_code)]

use std::fmt;

pub mod decode;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Format {
    Bc1,
    Bc2,
    Bc3,
    Bc4,
    Bc5,
    /// Uncompressed: bytes per pixel and per-channel masks (R, G, B, A).
    Uncompressed {
        bytes_per_pixel: u8,
        masks: [u32; 4],
    },
}

impl Format {
    /// Bytes per 4×4 block for compressed formats.
    pub fn block_bytes(self) -> Option<usize> {
        match self {
            Format::Bc1 | Format::Bc4 => Some(8),
            Format::Bc2 | Format::Bc3 | Format::Bc5 => Some(16),
            Format::Uncompressed { .. } => None,
        }
    }

    /// Byte size of one surface of `w`×`h` pixels.
    pub fn surface_size(self, w: u32, h: u32) -> usize {
        let (w, h) = (w.max(1) as usize, h.max(1) as usize);
        match self {
            Format::Uncompressed {
                bytes_per_pixel, ..
            } => w * h * bytes_per_pixel as usize,
            f => w.div_ceil(4) * h.div_ceil(4) * f.block_bytes().unwrap_or(0),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotDds,
    UnsupportedFormat {
        fourcc: [u8; 4],
        flags: u32,
        bit_count: u32,
    },
    /// Width or height of zero, or absurdly large.
    BadDimensions {
        width: u32,
        height: u32,
    },
    /// The file holds fewer bytes than its declared surfaces need.
    Truncated {
        needed: usize,
        available: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotDds => write!(f, "not a DDS file"),
            Error::UnsupportedFormat {
                fourcc,
                flags,
                bit_count,
            } => write!(
                f,
                "unsupported pixel format (FourCC {:?}, flags {flags:#X}, {bit_count} bpp)",
                String::from_utf8_lossy(fourcc)
            ),
            Error::BadDimensions { width, height } => write!(f, "bad dimensions {width}x{height}"),
            Error::Truncated { needed, available } => {
                write!(f, "needs {needed} bytes of image data, has {available}")
            }
        }
    }
}

impl std::error::Error for Error {}

/// One mip level of one face.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Level {
    pub width: u32,
    pub height: u32,
    /// Offset into [`Dds::data`].
    pub offset: usize,
    pub len: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dds<'a> {
    pub format: Format,
    pub width: u32,
    pub height: u32,
    pub cube: bool,
    /// Mip levels per face, as available in the file.
    pub mip_count: u32,
    /// `faces × mip_count` levels, face-major.
    pub levels: Vec<Level>,
    /// Image data after the header.
    pub data: &'a [u8],
}

/// Largest texture dimension accepted (well above anything the game ships).
pub const MAX_DIMENSION: u32 = 16384;

fn u32_at(d: &[u8], o: usize) -> u32 {
    u32::from_le_bytes(d[o..o + 4].try_into().unwrap())
}

impl<'a> Dds<'a> {
    pub fn parse(file: &'a [u8]) -> Result<Self, Error> {
        if file.len() < 128 || &file[..4] != b"DDS " || u32_at(file, 4) != 124 {
            return Err(Error::NotDds);
        }
        let height = u32_at(file, 12);
        let width = u32_at(file, 16);
        if width == 0 || height == 0 || width > MAX_DIMENSION || height > MAX_DIMENSION {
            return Err(Error::BadDimensions { width, height });
        }
        let declared_mips = u32_at(file, 28).max(1);
        let pf_flags = u32_at(file, 80);
        let fourcc: [u8; 4] = file[84..88].try_into().unwrap();
        let bit_count = u32_at(file, 88);
        let masks = [
            u32_at(file, 92),
            u32_at(file, 96),
            u32_at(file, 100),
            u32_at(file, 104),
        ];
        let caps2 = u32_at(file, 112);

        const FOURCC: u32 = 0x4;
        const RGB: u32 = 0x40;
        const LUMINANCE: u32 = 0x2_0000;
        const ALPHA_PIXELS: u32 = 0x1;
        let format = if pf_flags & FOURCC != 0 {
            match &fourcc {
                b"DXT1" => Format::Bc1,
                b"DXT2" | b"DXT3" => Format::Bc2,
                b"DXT4" | b"DXT5" => Format::Bc3,
                b"ATI1" | b"BC4U" => Format::Bc4,
                b"ATI2" | b"BC5U" => Format::Bc5,
                _ => {
                    return Err(Error::UnsupportedFormat {
                        fourcc,
                        flags: pf_flags,
                        bit_count,
                    })
                }
            }
        } else if pf_flags & (RGB | LUMINANCE | ALPHA_PIXELS) != 0
            && matches!(bit_count, 8 | 16 | 24 | 32)
        {
            let mut m = masks;
            if pf_flags & ALPHA_PIXELS == 0 {
                m[3] = 0;
            }
            Format::Uncompressed {
                bytes_per_pixel: (bit_count / 8) as u8,
                masks: m,
            }
        } else {
            return Err(Error::UnsupportedFormat {
                fourcc,
                flags: pf_flags,
                bit_count,
            });
        };

        let cube = caps2 & 0x200 != 0;
        let faces = if cube { 6 } else { 1 };
        let data = &file[128..];

        // Some shipped textures declare more mips than they store; keep the
        // largest count that fits for every face, as the game's loader does.
        let max_chain = 32 - width.max(height).leading_zeros();
        let mut mips = declared_mips.min(max_chain);
        let face_size = |mips: u32| -> usize {
            (0..mips)
                .map(|m| format.surface_size(width >> m, height >> m))
                .sum()
        };
        while mips > 1 && face_size(mips) * faces > data.len() {
            mips -= 1;
        }
        let needed = face_size(mips) * faces;
        if needed > data.len() {
            return Err(Error::Truncated {
                needed,
                available: data.len(),
            });
        }
        let mut levels = Vec::with_capacity(faces * mips as usize);
        let mut offset = 0;
        for _ in 0..faces {
            for m in 0..mips {
                let (w, h) = ((width >> m).max(1), (height >> m).max(1));
                let len = format.surface_size(w, h);
                levels.push(Level {
                    width: w,
                    height: h,
                    offset,
                    len,
                });
                offset += len;
            }
            // Faces are stored with the declared mip count; skip any we dropped.
            for m in mips..declared_mips.min(max_chain) {
                offset += format.surface_size(width >> m, height >> m);
            }
        }
        Ok(Dds {
            format,
            width,
            height,
            cube,
            mip_count: mips,
            levels,
            data,
        })
    }

    pub fn level_data(&self, level: &Level) -> &'a [u8] {
        self.data
            .get(level.offset..level.offset + level.len)
            .unwrap_or(&[])
    }

    /// Decode the top mip of the first face to RGBA8.
    pub fn decode_rgba(&self) -> Vec<u8> {
        let l = self.levels[0];
        decode::to_rgba8(self.format, l.width, l.height, self.level_data(&l))
    }
}

#[cfg(test)]
mod tests;
