//! Little-endian cursor for decoding subrecord payloads into typed fields.

use crate::{Error, FormId, Result};

/// Reads fixed-layout fields from a subrecord's bytes, front to back.
///
/// Reads past the end return [`Error::Truncated`]; [`SubReader::finish`]
/// optionally checks that nothing was left over, which catches layout
/// mistakes early.
#[derive(Clone)]
pub struct SubReader<'a> {
    buf: &'a [u8],
    pos: usize,
    what: &'static str,
}

macro_rules! prim {
    ($($name:ident -> $t:ty),* $(,)?) => {$(
        pub fn $name(&mut self) -> Result<$t> {
            const N: usize = std::mem::size_of::<$t>();
            let b = self.take(N)?;
            let mut a = [0u8; N];
            a.copy_from_slice(b);
            Ok(<$t>::from_le_bytes(a))
        }
    )*};
}

impl<'a> SubReader<'a> {
    /// `what` names the subrecord in error messages (e.g. `"WEAP/DATA"`).
    pub fn new(buf: &'a [u8], what: &'static str) -> Self {
        Self { buf, pos: 0, what }
    }

    pub fn position(&self) -> usize {
        self.pos
    }

    pub fn remaining(&self) -> usize {
        self.buf.len() - self.pos
    }

    pub fn is_empty(&self) -> bool {
        self.remaining() == 0
    }

    pub fn take(&mut self, n: usize) -> Result<&'a [u8]> {
        let end = self
            .pos
            .checked_add(n)
            .filter(|&e| e <= self.buf.len())
            .ok_or(Error::Truncated {
                offset: self.pos,
                what: self.what,
            })?;
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Ok(s)
    }

    pub fn skip(&mut self, n: usize) -> Result<()> {
        self.take(n).map(|_| ())
    }

    pub fn array<const N: usize>(&mut self) -> Result<[u8; N]> {
        let mut a = [0u8; N];
        a.copy_from_slice(self.take(N)?);
        Ok(a)
    }

    prim!(u8 -> u8, i8 -> i8, u16 -> u16, i16 -> i16, u32 -> u32, i32 -> i32, u64 -> u64, f32 -> f32);

    pub fn bool8(&mut self) -> Result<bool> {
        Ok(self.u8()? != 0)
    }

    pub fn form_id(&mut self) -> Result<FormId> {
        self.u32().map(FormId)
    }

    /// Reads the rest of the payload as a packed array of form IDs.
    pub fn form_ids(&mut self) -> Result<Vec<FormId>> {
        if !self.remaining().is_multiple_of(4) {
            return Err(Error::BadSize {
                offset: self.pos,
                what: self.what,
            });
        }
        let mut v = Vec::with_capacity(self.remaining() / 4);
        while !self.is_empty() {
            v.push(self.form_id()?);
        }
        Ok(v)
    }

    /// `[f32; 3]`, used for positions, rotations and colours.
    pub fn vec3(&mut self) -> Result<[f32; 3]> {
        Ok([self.f32()?, self.f32()?, self.f32()?])
    }

    /// A null-terminated string, or the rest of the payload if there is no
    /// terminator. Decoded as Windows-1252.
    pub fn zstring(&mut self) -> Result<String> {
        let rest = &self.buf[self.pos..];
        let len = rest.iter().position(|&b| b == 0);
        let s = crate::decode_cp1252(&rest[..len.unwrap_or(rest.len())]);
        self.pos += len.map_or(rest.len(), |l| l + 1);
        Ok(s)
    }

    /// A string prefixed by a `u16` length (used by some script-extender data).
    pub fn bstring16(&mut self) -> Result<String> {
        let n = self.u16()? as usize;
        Ok(crate::decode_cp1252(self.take(n)?))
    }

    /// The unread bytes, consuming them.
    pub fn rest(&mut self) -> &'a [u8] {
        let s = &self.buf[self.pos..];
        self.pos = self.buf.len();
        s
    }

    /// Fails if any bytes are left unread.
    pub fn finish(self) -> Result<()> {
        if self.is_empty() {
            Ok(())
        } else {
            Err(Error::BadSize {
                offset: self.pos,
                what: self.what,
            })
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_mixed_fields() {
        let mut b = Vec::new();
        b.extend_from_slice(&7u16.to_le_bytes());
        b.extend_from_slice(&(-3i32).to_le_bytes());
        b.extend_from_slice(&1.5f32.to_le_bytes());
        b.extend_from_slice(&0x0001_5038u32.to_le_bytes());
        b.extend_from_slice(b"Caf\xE9\0tail");
        let mut r = SubReader::new(&b, "TEST");
        assert_eq!(r.u16().unwrap(), 7);
        assert_eq!(r.i32().unwrap(), -3);
        assert_eq!(r.f32().unwrap(), 1.5);
        assert_eq!(r.form_id().unwrap(), FormId(0x15038));
        assert_eq!(r.zstring().unwrap(), "Café");
        assert_eq!(r.rest(), b"tail");
        r.finish().unwrap();
    }

    #[test]
    fn truncation_and_leftovers_are_errors() {
        let mut r = SubReader::new(&[1, 2, 3], "TEST");
        assert!(matches!(
            r.u32(),
            Err(Error::Truncated { what: "TEST", .. })
        ));
        let mut r = SubReader::new(&[1, 2, 3], "TEST");
        r.u16().unwrap();
        assert!(r.finish().is_err());
    }

    #[test]
    fn form_id_arrays_need_whole_ids() {
        let mut r = SubReader::new(&[1, 0, 0, 0, 2, 0, 0, 0], "LNAM");
        assert_eq!(r.form_ids().unwrap(), vec![FormId(1), FormId(2)]);
        let mut r = SubReader::new(&[1, 0, 0], "LNAM");
        assert!(r.form_ids().is_err());
    }

    #[test]
    fn zstring_without_terminator_takes_rest() {
        let mut r = SubReader::new(b"abc", "EDID");
        assert_eq!(r.zstring().unwrap(), "abc");
        assert!(r.is_empty());
    }
}
