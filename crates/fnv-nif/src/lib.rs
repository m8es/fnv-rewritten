//! Reader for Fallout: New Vegas NIF meshes: Gamebryo file version
//! 20.2.0.7, user version 11, Bethesda stream version 34.
//!
//! The header lists every block's type and byte size, so the reader decodes
//! the block types the renderer needs and keeps every other block as raw
//! bytes. Each decoded block must consume exactly its declared size, which
//! catches layout mistakes immediately.
//!
//! References between blocks are `i32` indices (`-1` = none); strings are
//! `i32` indices into the header's string table.

#![forbid(unsafe_code)]

use std::fmt;

pub mod anim;
mod blocks;
pub mod mesh;
pub mod skin;
pub mod spline;
pub use blocks::*;
pub use mesh::{flatten, split, Batch, MaterialInfo, MovingPart, Parts, Xf};

pub const VERSION_20_2_0_7: u32 = 0x1402_0007;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    NotNif,
    UnsupportedVersion {
        version: u32,
        user_version: u32,
    },
    Truncated {
        at: usize,
        what: &'static str,
    },
    /// A decoded block used a different number of bytes than declared.
    BlockSize {
        index: usize,
        kind: String,
        declared: usize,
        used: usize,
    },
    BadBlockType {
        index: usize,
        type_index: u16,
    },
    /// An animation key type that is not 1-5, or XYZ rotation where it
    /// cannot be.
    BadKeyType {
        kind: u32,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::NotNif => write!(f, "not a Gamebryo NIF file"),
            Error::UnsupportedVersion {
                version,
                user_version,
            } => {
                write!(
                    f,
                    "NIF version {version:#010X} user {user_version} is not supported"
                )
            }
            Error::Truncated { at, what } => write!(f, "file ends inside {what} at byte {at}"),
            Error::BlockSize {
                index,
                kind,
                declared,
                used,
            } => {
                write!(
                    f,
                    "block {index} ({kind}) declared {declared} bytes, decoded {used}"
                )
            }
            Error::BadBlockType { index, type_index } => {
                write!(f, "block {index} has invalid type index {type_index}")
            }
            Error::BadKeyType { kind } => write!(f, "invalid animation key type {kind}"),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

/// Little-endian reader over a byte slice.
#[derive(Clone)]
pub struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl<'a> Reader<'a> {
    pub fn new(d: &'a [u8]) -> Self {
        Self { d, p: 0 }
    }
    pub fn pos(&self) -> usize {
        self.p
    }
    pub fn take(&mut self, n: usize, what: &'static str) -> Result<&'a [u8]> {
        let s = self.d.get(
            self.p
                ..self
                    .p
                    .checked_add(n)
                    .ok_or(Error::Truncated { at: self.p, what })?,
        );
        let s = s.ok_or(Error::Truncated { at: self.p, what })?;
        self.p += n;
        Ok(s)
    }
    pub fn u8(&mut self) -> Result<u8> {
        Ok(self.take(1, "u8")?[0])
    }
    pub fn bool(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }
    pub fn u16(&mut self) -> Result<u16> {
        Ok(u16::from_le_bytes(self.take(2, "u16")?.try_into().unwrap()))
    }
    pub fn u32(&mut self) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4, "u32")?.try_into().unwrap()))
    }
    pub fn i32(&mut self) -> Result<i32> {
        Ok(self.u32()? as i32)
    }
    pub fn f32(&mut self) -> Result<f32> {
        Ok(f32::from_bits(self.u32()?))
    }
    pub fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }
    pub fn color4(&mut self) -> Result<[f32; 4]> {
        Ok([self.f32()?, self.f32()?, self.f32()?, self.f32()?])
    }
    /// 3×3 rotation matrix, row-major.
    pub fn mat3(&mut self) -> Result<[[f32; 3]; 3]> {
        Ok([self.vec3()?, self.vec3()?, self.vec3()?])
    }
    pub fn link(&mut self) -> Result<Option<u32>> {
        let v = self.i32()?;
        Ok((v >= 0).then_some(v as u32))
    }
    pub fn links(&mut self) -> Result<Vec<u32>> {
        let n = self.u32()? as usize;
        if n > self.d.len() {
            return Err(Error::Truncated {
                at: self.p,
                what: "link list",
            });
        }
        let mut v = Vec::with_capacity(n);
        for _ in 0..n {
            if let Some(l) = self.link()? {
                v.push(l);
            }
        }
        Ok(v)
    }
    /// String-table index.
    pub fn string(&mut self) -> Result<Option<u32>> {
        self.link()
    }
    /// `u32` length + bytes.
    pub fn sized_string(&mut self) -> Result<String> {
        let n = self.u32()? as usize;
        Ok(String::from_utf8_lossy(self.take(n, "string")?).into_owned())
    }
    /// `u8` length + bytes (header strings), NUL stripped.
    pub fn short_string(&mut self) -> Result<String> {
        let n = self.u8()? as usize;
        let b = self.take(n, "short string")?;
        Ok(String::from_utf8_lossy(b.strip_suffix(&[0]).unwrap_or(b)).into_owned())
    }
    pub fn vec_of<T>(
        &mut self,
        n: usize,
        mut f: impl FnMut(&mut Self) -> Result<T>,
    ) -> Result<Vec<T>> {
        // Each element is at least one byte, so this bounds allocations.
        if n > self.d.len().saturating_sub(self.p) + 1 {
            return Err(Error::Truncated {
                at: self.p,
                what: "array",
            });
        }
        (0..n).map(|_| f(self)).collect()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Header {
    pub version: u32,
    pub user_version: u32,
    pub bs_version: u32,
    pub author: String,
    pub process_script: String,
    pub export_script: String,
    pub block_types: Vec<String>,
    pub strings: Vec<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Nif {
    pub header: Header,
    pub blocks: Vec<Block>,
    /// Root block indices (from the footer).
    pub roots: Vec<u32>,
}

impl Nif {
    pub fn parse(data: &[u8]) -> Result<Self> {
        let nl = data
            .iter()
            .take(64)
            .position(|&b| b == b'\n')
            .ok_or(Error::NotNif)?;
        if !data[..nl].starts_with(b"Gamebryo File Format") {
            return Err(Error::NotNif);
        }
        let mut r = Reader::new(&data[nl + 1..]);
        let version = r.u32()?;
        let _endian = r.u8()?;
        let user_version = r.u32()?;
        if version != VERSION_20_2_0_7 || !(11..=12).contains(&user_version) {
            return Err(Error::UnsupportedVersion {
                version,
                user_version,
            });
        }
        let num_blocks = r.u32()? as usize;
        let bs_version = r.u32()?;
        let author = r.short_string()?;
        let process_script = r.short_string()?;
        let export_script = r.short_string()?;
        let num_types = r.u16()? as usize;
        let block_types = r.vec_of(num_types, |r| r.sized_string())?;
        let type_of = r.vec_of(num_blocks, |r| r.u16())?;
        let sizes = r.vec_of(num_blocks, |r| r.u32())?;
        let num_strings = r.u32()? as usize;
        let _max_len = r.u32()?;
        let strings = r.vec_of(num_strings, |r| r.sized_string())?;
        let num_groups = r.u32()? as usize;
        r.vec_of(num_groups, |r| r.u32())?;

        let header = Header {
            version,
            user_version,
            bs_version,
            author,
            process_script,
            export_script,
            block_types,
            strings,
        };
        let mut blocks = Vec::with_capacity(num_blocks);
        for i in 0..num_blocks {
            let t = type_of[i] & 0x7FFF;
            let kind = header
                .block_types
                .get(t as usize)
                .ok_or(Error::BadBlockType {
                    index: i,
                    type_index: t,
                })?;
            let bytes = r.take(sizes[i] as usize, "block")?;
            let block = Block::parse(kind, bytes, &header).map_err(|e| match e {
                Error::BlockSize { declared, used, .. } => Error::BlockSize {
                    index: i,
                    kind: kind.clone(),
                    declared,
                    used,
                },
                e => e,
            })?;
            blocks.push(block);
        }
        let num_roots = r.u32()? as usize;
        let roots = r
            .vec_of(num_roots, |r| r.link())?
            .into_iter()
            .flatten()
            .collect();
        Ok(Nif {
            header,
            blocks,
            roots,
        })
    }

    pub fn string(&self, index: Option<u32>) -> Option<&str> {
        self.header.strings.get(index? as usize).map(String::as_str)
    }

    pub fn block(&self, index: u32) -> Option<&Block> {
        self.blocks.get(index as usize)
    }

    /// The value of the `NiStringExtraData` named `name` (exactly) in the
    /// first root node's extra data list.
    pub fn root_string(&self, name: &str) -> Option<&str> {
        let Some(Block::Node(root)) = self.roots.first().and_then(|&r| self.block(r)) else {
            return None;
        };
        root.av
            .net
            .extra_data
            .iter()
            .find_map(|&i| match self.block(i)? {
                Block::StringExtra { name: n, value } if self.string(*n) == Some(name) => {
                    self.string(*value)
                }
                _ => None,
            })
    }
}

#[cfg(test)]
mod tests;
