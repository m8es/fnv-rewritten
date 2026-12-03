//! Minimal zlib / DEFLATE (RFC 1950 / 1951) decoder.
//!
//! FNV compresses large records (NAVM, LAND, NPC_ and friends) with zlib. This
//! decoder uses the standard library only, so the crate builds with no
//! third-party dependencies. It favours clarity over speed; swap in `flate2`
//! or `miniz_oxide` later if profiling shows it matters.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InflateError {
    UnexpectedEof,
    BadZlibHeader,
    PresetDictionary,
    BadBlockType,
    StoredLengthMismatch,
    BadHuffmanCode,
    BadDistance,
}

impl fmt::Display for InflateError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::UnexpectedEof => "compressed stream ended early",
            Self::BadZlibHeader => "invalid zlib header",
            Self::PresetDictionary => "zlib preset dictionaries are not supported",
            Self::BadBlockType => "invalid DEFLATE block type",
            Self::StoredLengthMismatch => "stored block length check failed",
            Self::BadHuffmanCode => "invalid Huffman code",
            Self::BadDistance => "back-reference distance is out of range",
        };
        f.write_str(s)
    }
}

impl std::error::Error for InflateError {}

/// Decompress a zlib stream (2-byte header, DEFLATE data, Adler-32 trailer,
/// which is ignored to match the game).
/// `size_hint` is the expected output length, used to pre-allocate.
pub fn zlib_decompress(input: &[u8], size_hint: usize) -> Result<Vec<u8>, InflateError> {
    if input.len() < 2 {
        return Err(InflateError::UnexpectedEof);
    }
    let (cmf, flg) = (input[0], input[1]);
    if cmf & 0x0f != 8 || !((cmf as u16) << 8 | flg as u16).is_multiple_of(31) {
        return Err(InflateError::BadZlibHeader);
    }
    if flg & 0x20 != 0 {
        return Err(InflateError::PresetDictionary);
    }
    let mut br = BitReader::new(&input[2..]);
    // The hint comes from file data; never trust it for more than a
    // generous bound (deflate expands at most ~1032:1).
    let cap = size_hint
        .min(input.len().saturating_mul(1032))
        .min(256 << 20);
    let mut out = Vec::with_capacity(cap);
    inflate(&mut br, &mut out)?;
    // The Adler-32 trailer is deliberately not checked. The game's zlib 1.2.1
    // is patched to skip it (see fnv_decomp patches/zlib-1.2.1-fnv-inflate.patch),
    // and shipped data relies on that: FalloutNV.esm has at least one LAND
    // record (0x00150FC0) whose stored checksum is wrong but whose data is
    // fine. Callers check the inflated length against the record header.
    Ok(out)
}

pub fn adler32(data: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for chunk in data.chunks(5552) {
        for &x in chunk {
            a += x as u32;
            b += a;
        }
        a %= 65521;
        b %= 65521;
    }
    (b << 16) | a
}

struct BitReader<'a> {
    data: &'a [u8],
    pos: usize,
    bitbuf: u32,
    bitcnt: u32,
}

impl<'a> BitReader<'a> {
    fn new(data: &'a [u8]) -> Self {
        Self {
            data,
            pos: 0,
            bitbuf: 0,
            bitcnt: 0,
        }
    }

    fn bits(&mut self, need: u32) -> Result<u32, InflateError> {
        while self.bitcnt < need {
            let byte = *self.data.get(self.pos).ok_or(InflateError::UnexpectedEof)?;
            self.pos += 1;
            self.bitbuf |= (byte as u32) << self.bitcnt;
            self.bitcnt += 8;
        }
        let v = self.bitbuf & ((1u64 << need) - 1) as u32;
        self.bitbuf >>= need;
        self.bitcnt -= need;
        Ok(v)
    }

    fn align(&mut self) {
        self.bitbuf = 0;
        self.bitcnt = 0;
    }
}

/// Canonical Huffman table: count of codes per length, symbols sorted by code.
struct Huffman {
    counts: [u16; 16],
    symbols: Vec<u16>,
}

impl Huffman {
    fn new(lengths: &[u8]) -> Result<Self, InflateError> {
        let mut counts = [0u16; 16];
        for &l in lengths {
            counts[l as usize] += 1;
        }
        counts[0] = 0;
        // Reject over-subscribed code sets (incomplete sets are allowed).
        let mut left: i32 = 1;
        for &count in &counts[1..] {
            left <<= 1;
            left -= count as i32;
            if left < 0 {
                return Err(InflateError::BadHuffmanCode);
            }
        }
        let mut offs = [0u16; 16];
        for len in 1..15 {
            offs[len + 1] = offs[len] + counts[len];
        }
        let mut symbols = vec![0u16; lengths.len()];
        for (sym, &l) in lengths.iter().enumerate() {
            if l != 0 {
                symbols[offs[l as usize] as usize] = sym as u16;
                offs[l as usize] += 1;
            }
        }
        Ok(Self { counts, symbols })
    }

    fn decode(&self, br: &mut BitReader) -> Result<u16, InflateError> {
        let (mut code, mut first, mut index) = (0i32, 0i32, 0i32);
        for len in 1..16 {
            code |= br.bits(1)? as i32;
            let count = self.counts[len] as i32;
            if code - count < first {
                return Ok(self.symbols[(index + (code - first)) as usize]);
            }
            index += count;
            first += count;
            first <<= 1;
            code <<= 1;
        }
        Err(InflateError::BadHuffmanCode)
    }
}

const LEN_BASE: [u16; 29] = [
    3, 4, 5, 6, 7, 8, 9, 10, 11, 13, 15, 17, 19, 23, 27, 31, 35, 43, 51, 59, 67, 83, 99, 115, 131,
    163, 195, 227, 258,
];
const LEN_EXTRA: [u8; 29] = [
    0, 0, 0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 2, 2, 2, 2, 3, 3, 3, 3, 4, 4, 4, 4, 5, 5, 5, 5, 0,
];
const DIST_BASE: [u16; 30] = [
    1, 2, 3, 4, 5, 7, 9, 13, 17, 25, 33, 49, 65, 97, 129, 193, 257, 385, 513, 769, 1025, 1537,
    2049, 3073, 4097, 6145, 8193, 12289, 16385, 24577,
];
const DIST_EXTRA: [u8; 30] = [
    0, 0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 5, 5, 6, 6, 7, 7, 8, 8, 9, 9, 10, 10, 11, 11, 12, 12, 13,
    13,
];

fn inflate(br: &mut BitReader, out: &mut Vec<u8>) -> Result<(), InflateError> {
    loop {
        let last = br.bits(1)? == 1;
        match br.bits(2)? {
            0 => stored(br, out)?,
            1 => {
                let (lit, dist) = fixed_tables()?;
                codes(br, out, &lit, &dist)?;
            }
            2 => {
                let (lit, dist) = dynamic_tables(br)?;
                codes(br, out, &lit, &dist)?;
            }
            _ => return Err(InflateError::BadBlockType),
        }
        if last {
            return Ok(());
        }
    }
}

fn stored(br: &mut BitReader, out: &mut Vec<u8>) -> Result<(), InflateError> {
    br.align();
    let p = br.pos;
    let hdr = br.data.get(p..p + 4).ok_or(InflateError::UnexpectedEof)?;
    let len = u16::from_le_bytes([hdr[0], hdr[1]]);
    let nlen = u16::from_le_bytes([hdr[2], hdr[3]]);
    if len != !nlen {
        return Err(InflateError::StoredLengthMismatch);
    }
    let start = p + 4;
    let end = start + len as usize;
    out.extend_from_slice(br.data.get(start..end).ok_or(InflateError::UnexpectedEof)?);
    br.pos = end;
    Ok(())
}

fn fixed_tables() -> Result<(Huffman, Huffman), InflateError> {
    let mut l = [0u8; 288];
    l[..144].fill(8);
    l[144..256].fill(9);
    l[256..280].fill(7);
    l[280..].fill(8);
    Ok((Huffman::new(&l)?, Huffman::new(&[5u8; 30])?))
}

fn dynamic_tables(br: &mut BitReader) -> Result<(Huffman, Huffman), InflateError> {
    const ORDER: [usize; 19] = [
        16, 17, 18, 0, 8, 7, 9, 6, 10, 5, 11, 4, 12, 3, 13, 2, 14, 1, 15,
    ];
    let nlen = br.bits(5)? as usize + 257;
    let ndist = br.bits(5)? as usize + 1;
    let ncode = br.bits(4)? as usize + 4;
    if nlen > 286 || ndist > 30 {
        return Err(InflateError::BadHuffmanCode);
    }
    let mut cl = [0u8; 19];
    for &i in ORDER.iter().take(ncode) {
        cl[i] = br.bits(3)? as u8;
    }
    let clh = Huffman::new(&cl)?;
    let mut lengths = vec![0u8; nlen + ndist];
    let mut i = 0;
    while i < nlen + ndist {
        let sym = clh.decode(br)?;
        let (val, rep) = match sym {
            0..=15 => (sym as u8, 1),
            16 => {
                let prev = *lengths
                    .get(i.wrapping_sub(1))
                    .ok_or(InflateError::BadHuffmanCode)?;
                (prev, 3 + br.bits(2)? as usize)
            }
            17 => (0, 3 + br.bits(3)? as usize),
            _ => (0, 11 + br.bits(7)? as usize),
        };
        if i + rep > nlen + ndist {
            return Err(InflateError::BadHuffmanCode);
        }
        lengths[i..i + rep].fill(val);
        i += rep;
    }
    if lengths[256] == 0 {
        return Err(InflateError::BadHuffmanCode); // no end-of-block code
    }
    Ok((
        Huffman::new(&lengths[..nlen])?,
        Huffman::new(&lengths[nlen..])?,
    ))
}

fn codes(
    br: &mut BitReader,
    out: &mut Vec<u8>,
    lit: &Huffman,
    dist: &Huffman,
) -> Result<(), InflateError> {
    loop {
        let sym = lit.decode(br)? as usize;
        match sym {
            0..=255 => out.push(sym as u8),
            256 => return Ok(()),
            257..=285 => {
                let i = sym - 257;
                let len = LEN_BASE[i] as usize + br.bits(LEN_EXTRA[i] as u32)? as usize;
                let d = dist.decode(br)? as usize;
                if d >= 30 {
                    return Err(InflateError::BadDistance);
                }
                let distance = DIST_BASE[d] as usize + br.bits(DIST_EXTRA[d] as u32)? as usize;
                if distance > out.len() {
                    return Err(InflateError::BadDistance);
                }
                let start = out.len() - distance;
                for k in 0..len {
                    out.push(out[start + k]); // byte-wise: copies may overlap
                }
            }
            _ => return Err(InflateError::BadHuffmanCode),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adler_known_value() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E6_0398);
    }

    #[test]
    fn stored_block_roundtrip() {
        // zlib header 78 01, final stored block "hello", adler32.
        let mut z = vec![0x78, 0x01, 0x01, 0x05, 0x00, 0xFA, 0xFF];
        z.extend_from_slice(b"hello");
        z.extend_from_slice(&adler32(b"hello").to_be_bytes());
        assert_eq!(zlib_decompress(&z, 5).unwrap(), b"hello");
    }
}
