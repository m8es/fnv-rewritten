//! Reader for Fallout: New Vegas plugin files (`.esm` / `.esp`).
//!
//! FNV uses the TES4-family record format (shared with Oblivion and Fallout 3):
//!
//! ```text
//! file    := TES4-record  group*
//! group   := "GRUP" u32 size(incl. 24-byte header) [u8;4] label  i32 type
//!            u16 stamp  u16 unknown  u16 version  u16 unknown   (group|record)*
//! record  := [u8;4] type  u32 data_size  u32 flags  u32 form_id  u32 vc_info
//!            u16 form_version  u16 unknown   data
//! data    := subrecord*            (zlib-compressed if flags & COMPRESSED:
//!                                   u32 uncompressed_size, then a zlib stream)
//! subrec  := [u8;4] type  u16 size  bytes      ("XXXX" carries a u32 size
//!                                               for the next subrecord)
//! ```
//!
//! Everything is read from a byte buffer without copying, except
//! compressed record bodies, which are inflated on demand.

#![forbid(unsafe_code)]

pub mod inflate;
pub mod load_order;
mod reader;
mod record_type;
pub mod script;

pub use load_order::{GlobalFormId, LoadOrder, LoadOrderError};
pub use reader::SubReader;
pub use record_type::RecordType;

use std::borrow::Cow;
use std::fmt;

pub const RECORD_HEADER_LEN: usize = 24;
pub const GROUP_HEADER_LEN: usize = 24;

/// Four-character record / subrecord / group-label code, e.g. `WEAP`, `EDID`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Sig(pub [u8; 4]);

impl Sig {
    pub const GRUP: Sig = Sig(*b"GRUP");
    pub const TES4: Sig = Sig(*b"TES4");
    pub const XXXX: Sig = Sig(*b"XXXX");

    pub fn as_str(&self) -> Cow<'_, str> {
        String::from_utf8_lossy(&self.0)
    }
}

impl fmt::Debug for Sig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

impl fmt::Display for Sig {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.as_str())
    }
}

/// A raw form ID as stored in a file. The top byte indexes the plugin's own
/// master list (masters first, then the plugin itself).
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord, Default)]
pub struct FormId(pub u32);

impl FormId {
    pub fn local_index(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn object_id(self) -> u32 {
        self.0 & 0x00FF_FFFF
    }
}

impl fmt::Debug for FormId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

impl fmt::Display for FormId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{:08X}", self.0)
    }
}

/// Record header flag bits that matter to the reader.
pub mod flags {
    /// On the TES4 record: the file is a master.
    pub const MASTER: u32 = 0x0000_0001;
    pub const DELETED: u32 = 0x0000_0020;
    pub const PERSISTENT: u32 = 0x0000_0400;
    pub const INITIALLY_DISABLED: u32 = 0x0000_0800;
    pub const IGNORED: u32 = 0x0000_1000;
    pub const COMPRESSED: u32 = 0x0004_0000;
    /// On a placed reference: its destructible object is destroyed.
    pub const DESTROYED: u32 = 0x0080_0000;
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Error {
    /// Not enough bytes at `offset` to read what was expected.
    Truncated { offset: usize, what: &'static str },
    /// The file does not start with a TES4 record.
    NotAPlugin,
    /// A size field points past the end of its container.
    BadSize { offset: usize, what: &'static str },
    Decompress {
        offset: usize,
        source: inflate::InflateError,
    },
    /// Inflated length differs from the length stored in the record.
    DecompressedSize {
        offset: usize,
        expected: usize,
        actual: usize,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Truncated { offset, what } => write!(f, "truncated {what} at 0x{offset:X}"),
            Error::NotAPlugin => write!(f, "file does not start with a TES4 header record"),
            Error::BadSize { offset, what } => write!(f, "invalid {what} size at 0x{offset:X}"),
            Error::Decompress { offset, source } => {
                write!(f, "record at 0x{offset:X} failed to decompress: {source}")
            }
            Error::DecompressedSize {
                offset,
                expected,
                actual,
            } => write!(
                f,
                "record at 0x{offset:X} inflated to {actual} bytes, header says {expected}"
            ),
        }
    }
}

impl std::error::Error for Error {}

pub type Result<T> = std::result::Result<T, Error>;

fn u16_at(b: &[u8], o: usize) -> u16 {
    u16::from_le_bytes([b[o], b[o + 1]])
}
fn u32_at(b: &[u8], o: usize) -> u32 {
    u32::from_le_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]])
}
fn sig_at(b: &[u8], o: usize) -> Sig {
    Sig([b[o], b[o + 1], b[o + 2], b[o + 3]])
}

/// What a group contains, decoded from its type field and label.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GroupKind {
    /// Type 0: all records of one type, e.g. every `WEAP`.
    Top(Sig),
    /// Type 1: children of a worldspace.
    WorldChildren(FormId),
    /// Type 2: interior cell block (block number).
    InteriorBlock(i32),
    /// Type 3: interior cell sub-block.
    InteriorSubBlock(i32),
    /// Type 4: exterior cell block (packed Y, X grid coords).
    ExteriorBlock {
        x: i16,
        y: i16,
    },
    /// Type 5: exterior cell sub-block.
    ExteriorSubBlock {
        x: i16,
        y: i16,
    },
    /// Type 6: children of a cell.
    CellChildren(FormId),
    /// Type 7: children of a dialogue topic.
    TopicChildren(FormId),
    /// Type 8: persistent references of a cell.
    CellPersistent(FormId),
    /// Type 9: temporary references of a cell.
    CellTemporary(FormId),
    /// Type 10: visible-when-distant references of a cell.
    CellVisibleDistant(FormId),
    Unknown {
        group_type: i32,
        label: [u8; 4],
    },
}

impl GroupKind {
    fn decode(group_type: i32, label: [u8; 4]) -> Self {
        let id = FormId(u32::from_le_bytes(label));
        let n = i32::from_le_bytes(label);
        let grid = || {
            let y = i16::from_le_bytes([label[0], label[1]]);
            let x = i16::from_le_bytes([label[2], label[3]]);
            (x, y)
        };
        match group_type {
            0 => GroupKind::Top(Sig(label)),
            1 => GroupKind::WorldChildren(id),
            2 => GroupKind::InteriorBlock(n),
            3 => GroupKind::InteriorSubBlock(n),
            4 => {
                let (x, y) = grid();
                GroupKind::ExteriorBlock { x, y }
            }
            5 => {
                let (x, y) = grid();
                GroupKind::ExteriorSubBlock { x, y }
            }
            6 => GroupKind::CellChildren(id),
            7 => GroupKind::TopicChildren(id),
            8 => GroupKind::CellPersistent(id),
            9 => GroupKind::CellTemporary(id),
            10 => GroupKind::CellVisibleDistant(id),
            _ => GroupKind::Unknown { group_type, label },
        }
    }
}

#[derive(Clone, Copy)]
pub struct Group<'a> {
    pub kind: GroupKind,
    /// Absolute file offset of the group header.
    pub offset: usize,
    body: &'a [u8],
}

impl<'a> Group<'a> {
    /// The records and groups directly inside this group.
    pub fn entries(&self) -> Entries<'a> {
        Entries {
            buf: self.body,
            base: self.offset + GROUP_HEADER_LEN,
            pos: 0,
        }
    }
}

impl fmt::Debug for Group<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Group")
            .field("kind", &self.kind)
            .field("offset", &self.offset)
            .field("len", &self.body.len())
            .finish()
    }
}

#[derive(Clone, Copy)]
pub struct Record<'a> {
    pub sig: Sig,
    pub flags: u32,
    pub form_id: FormId,
    pub vc_info: u32,
    pub form_version: u16,
    /// Absolute file offset of the record header.
    pub offset: usize,
    raw: &'a [u8],
}

impl<'a> Record<'a> {
    pub fn record_type(&self) -> RecordType {
        RecordType::from_sig(self.sig)
    }

    pub fn is_compressed(&self) -> bool {
        self.flags & flags::COMPRESSED != 0
    }
    pub fn is_deleted(&self) -> bool {
        self.flags & flags::DELETED != 0
    }

    /// The record body as stored (possibly compressed).
    pub fn raw_data(&self) -> &'a [u8] {
        self.raw
    }

    /// The record body, inflated if necessary.
    pub fn data(&self) -> Result<Cow<'a, [u8]>> {
        if !self.is_compressed() {
            return Ok(Cow::Borrowed(self.raw));
        }
        let at = self.offset + RECORD_HEADER_LEN;
        if self.raw.len() < 4 {
            return Err(Error::Truncated {
                offset: at,
                what: "compressed record size",
            });
        }
        let expected = u32_at(self.raw, 0) as usize;
        let out = inflate::zlib_decompress(&self.raw[4..], expected).map_err(|source| {
            Error::Decompress {
                offset: self.offset,
                source,
            }
        })?;
        if out.len() != expected {
            return Err(Error::DecompressedSize {
                offset: self.offset,
                expected,
                actual: out.len(),
            });
        }
        Ok(Cow::Owned(out))
    }

    /// Parse the body into subrecords. Compressed bodies are inflated first,
    /// so the returned subrecords own or borrow accordingly.
    pub fn subrecords(&self) -> Result<Vec<Subrecord<'_>>> {
        match self.data()? {
            Cow::Borrowed(b) => parse_subrecords(b, self.offset + RECORD_HEADER_LEN),
            Cow::Owned(v) => {
                let subs = parse_subrecords(&v, self.offset + RECORD_HEADER_LEN)?;
                Ok(subs.into_iter().map(Subrecord::into_owned).collect())
            }
        }
    }

    /// Editor ID (`EDID`), if the record has one.
    pub fn editor_id(&self) -> Result<Option<String>> {
        Ok(self
            .subrecords()?
            .iter()
            .find(|s| s.sig == Sig(*b"EDID"))
            .map(|s| s.as_zstring()))
    }
}

impl fmt::Debug for Record<'_> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Record")
            .field("sig", &self.sig)
            .field("form_id", &self.form_id)
            .field("flags", &format_args!("{:08X}", self.flags))
            .field("offset", &self.offset)
            .field("len", &self.raw.len())
            .finish()
    }
}

#[derive(Clone, Debug)]
pub struct Subrecord<'a> {
    pub sig: Sig,
    pub data: Cow<'a, [u8]>,
}

impl<'a> Subrecord<'a> {
    fn into_owned(self) -> Subrecord<'static> {
        Subrecord {
            sig: self.sig,
            data: Cow::Owned(self.data.into_owned()),
        }
    }

    /// Read a null-terminated string (Windows-1252 in practice; non-ASCII
    /// bytes are mapped lossily for now).
    pub fn as_zstring(&self) -> String {
        let end = self
            .data
            .iter()
            .position(|&b| b == 0)
            .unwrap_or(self.data.len());
        decode_cp1252(&self.data[..end])
    }

    /// A cursor over this subrecord's payload.
    pub fn reader(&self) -> SubReader<'_> {
        SubReader::new(&self.data, "subrecord")
    }

    pub fn as_u32(&self) -> Option<u32> {
        (self.data.len() >= 4).then(|| u32_at(&self.data, 0))
    }

    pub fn as_form_id(&self) -> Option<FormId> {
        self.as_u32().map(FormId)
    }

    pub fn as_f32(&self) -> Option<f32> {
        self.as_u32().map(f32::from_bits)
    }
}

/// Decode Windows-1252 bytes (the encoding FNV's English data uses).
pub fn decode_cp1252(bytes: &[u8]) -> String {
    bytes.iter().map(|&b| cp1252(b)).collect()
}

/// Windows-1252 byte to char (the encoding FNV's English data uses).
fn cp1252(b: u8) -> char {
    const HIGH: [char; 32] = [
        '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž',
        '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9D}',
        'ž', 'Ÿ',
    ];
    match b {
        0x80..=0x9F => HIGH[(b - 0x80) as usize],
        _ => b as char,
    }
}

fn parse_subrecords(buf: &[u8], base: usize) -> Result<Vec<Subrecord<'_>>> {
    let mut out = Vec::new();
    let mut pos = 0;
    let mut big_size: Option<usize> = None;
    while pos < buf.len() {
        if pos + 6 > buf.len() {
            return Err(Error::Truncated {
                offset: base + pos,
                what: "subrecord header",
            });
        }
        let sig = sig_at(buf, pos);
        let mut size = u16_at(buf, pos + 4) as usize;
        pos += 6;
        if let Some(s) = big_size.take() {
            size = s;
        }
        let end = pos
            .checked_add(size)
            .filter(|&e| e <= buf.len())
            .ok_or(Error::BadSize {
                offset: base + pos - 6,
                what: "subrecord",
            })?;
        if sig == Sig::XXXX {
            if size < 4 {
                return Err(Error::BadSize {
                    offset: base + pos - 6,
                    what: "XXXX",
                });
            }
            big_size = Some(u32_at(buf, pos) as usize);
        } else {
            out.push(Subrecord {
                sig,
                data: Cow::Borrowed(&buf[pos..end]),
            });
        }
        pos = end;
    }
    Ok(out)
}

pub enum Entry<'a> {
    Record(Record<'a>),
    Group(Group<'a>),
}

/// Iterator over the records and groups at one level of nesting.
pub struct Entries<'a> {
    buf: &'a [u8],
    base: usize,
    pos: usize,
}

impl<'a> Iterator for Entries<'a> {
    type Item = Result<Entry<'a>>;

    fn next(&mut self) -> Option<Self::Item> {
        if self.pos >= self.buf.len() {
            return None;
        }
        let r = read_entry(self.buf, self.pos, self.base);
        match &r {
            Ok((_, next)) => self.pos = *next,
            Err(_) => self.pos = self.buf.len(), // stop after an error
        }
        Some(r.map(|(e, _)| e))
    }
}

/// Read one record or group at `pos`; returns it and the position after it.
fn read_entry(buf: &[u8], pos: usize, base: usize) -> Result<(Entry<'_>, usize)> {
    let offset = base + pos;
    if pos + 24 > buf.len() {
        return Err(Error::Truncated {
            offset,
            what: "record/group header",
        });
    }
    let sig = sig_at(buf, pos);
    let size = u32_at(buf, pos + 4) as usize;
    if sig == Sig::GRUP {
        let end = pos
            .checked_add(size)
            .filter(|&e| size >= GROUP_HEADER_LEN && e <= buf.len())
            .ok_or(Error::BadSize {
                offset,
                what: "group",
            })?;
        let label = [buf[pos + 8], buf[pos + 9], buf[pos + 10], buf[pos + 11]];
        let group_type = u32_at(buf, pos + 12) as i32;
        let g = Group {
            kind: GroupKind::decode(group_type, label),
            offset,
            body: &buf[pos + GROUP_HEADER_LEN..end],
        };
        Ok((Entry::Group(g), end))
    } else {
        let start = pos + RECORD_HEADER_LEN;
        let end = start
            .checked_add(size)
            .filter(|&e| e <= buf.len())
            .ok_or(Error::BadSize {
                offset,
                what: "record",
            })?;
        let r = Record {
            sig,
            flags: u32_at(buf, pos + 8),
            form_id: FormId(u32_at(buf, pos + 12)),
            vc_info: u32_at(buf, pos + 16),
            form_version: u16_at(buf, pos + 20),
            offset,
            raw: &buf[start..end],
        };
        Ok((Entry::Record(r), end))
    }
}

/// Fields from the TES4 header record.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub is_master: bool,
    /// `HEDR` version (1.34 for FalloutNV.esm).
    pub version: f32,
    pub num_records: i32,
    pub next_object_id: u32,
    pub author: Option<String>,
    pub description: Option<String>,
    /// Master file names, in order. A form ID's top byte indexes this list;
    /// an index equal to `masters.len()` means the plugin itself.
    pub masters: Vec<String>,
}

/// A plugin file loaded into memory.
pub struct Plugin {
    bytes: Vec<u8>,
    header: Header,
    body_start: usize,
}

impl Plugin {
    pub fn open(path: impl AsRef<std::path::Path>) -> std::io::Result<Result<Self>> {
        Ok(Self::from_bytes(std::fs::read(path)?))
    }

    pub fn from_bytes(bytes: Vec<u8>) -> Result<Self> {
        if bytes.len() < RECORD_HEADER_LEN || sig_at(&bytes, 0) != Sig::TES4 {
            return Err(Error::NotAPlugin);
        }
        let (entry, body_start) = read_entry(&bytes, 0, 0)?;
        let Entry::Record(rec) = entry else {
            return Err(Error::NotAPlugin);
        };
        let mut h = Header {
            is_master: rec.flags & flags::MASTER != 0,
            ..Default::default()
        };
        for s in rec.subrecords()? {
            match &s.sig.0 {
                b"HEDR" if s.data.len() >= 12 => {
                    h.version = f32::from_bits(u32_at(&s.data, 0));
                    h.num_records = u32_at(&s.data, 4) as i32;
                    h.next_object_id = u32_at(&s.data, 8);
                }
                b"CNAM" => h.author = Some(s.as_zstring()),
                b"SNAM" => h.description = Some(s.as_zstring()),
                b"MAST" => h.masters.push(s.as_zstring()),
                _ => {}
            }
        }
        Ok(Self {
            bytes,
            header: h,
            body_start,
        })
    }

    pub fn header(&self) -> &Header {
        &self.header
    }

    /// Read only a plugin file's header record (masters, author, flags),
    /// without the rest of the file: a few kilobytes instead of the whole
    /// plugin. The record's stated size must fit in the file.
    pub fn read_header(path: impl AsRef<std::path::Path>) -> std::io::Result<Result<Header>> {
        use std::io::Read;
        let mut file = std::fs::File::open(path)?;
        let len = file.metadata()?.len();
        let mut head = [0u8; RECORD_HEADER_LEN];
        if len < RECORD_HEADER_LEN as u64 {
            return Ok(Err(Error::NotAPlugin));
        }
        file.read_exact(&mut head)?;
        if sig_at(&head, 0) != Sig::TES4 {
            return Ok(Err(Error::NotAPlugin));
        }
        let size = u64::from(u32_at(&head, 4));
        if size > len - RECORD_HEADER_LEN as u64 {
            return Ok(Err(Error::BadSize {
                offset: 4,
                what: "header record",
            }));
        }
        let mut bytes = head.to_vec();
        file.take(size).read_to_end(&mut bytes)?;
        Ok(Self::from_bytes(bytes).map(|p| p.header))
    }

    /// Top-level groups (and any stray top-level records) after the header.
    pub fn entries(&self) -> Entries<'_> {
        Entries {
            buf: &self.bytes[self.body_start..],
            base: self.body_start,
            pos: 0,
        }
    }

    /// The record whose header starts at absolute file offset `offset`.
    pub fn record_at(&self, offset: usize) -> Result<Record<'_>> {
        match read_entry(&self.bytes, offset, 0)?.0 {
            Entry::Record(r) => Ok(r),
            Entry::Group(_) => Err(Error::BadSize {
                offset,
                what: "record (found a group)",
            }),
        }
    }

    /// Visit every record in the file, depth-first, in file order.
    /// The callback gets the stack of enclosing groups and the record.
    pub fn for_each_record<F>(&self, mut f: F) -> Result<()>
    where
        F: FnMut(&[GroupKind], &Record<'_>) -> Result<()>,
    {
        fn walk<'a, F>(it: Entries<'a>, stack: &mut Vec<GroupKind>, f: &mut F) -> Result<()>
        where
            F: FnMut(&[GroupKind], &Record<'_>) -> Result<()>,
        {
            for e in it {
                match e? {
                    Entry::Record(r) => f(stack, &r)?,
                    Entry::Group(g) => {
                        stack.push(g.kind);
                        walk(g.entries(), stack, f)?;
                        stack.pop();
                    }
                }
            }
            Ok(())
        }
        walk(self.entries(), &mut Vec::new(), &mut f)
    }
}

#[cfg(test)]
mod fuzz;
#[cfg(test)]
mod tests;
