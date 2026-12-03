//! Reader for Fallout: New Vegas BSA archives (format version 104, shared
//! with Fallout 3).
//!
//! ```text
//! header        36 bytes: "BSA\0", version 104, folder-records offset (36),
//!               archive flags, folder count, file count,
//!               total folder-name length, total file-name length, file flags
//! folder record 16 bytes each: u64 name hash, u32 file count, u32 offset
//! file block    per folder: [u8 length, folder name, NUL] if flag 0x1,
//!               then 16 bytes per file: u64 name hash, u32 size, u32 offset
//! name block    NUL-terminated file names, in file order (flag 0x2)
//! file data     [u8 length, full path] if flag 0x100 (embedded names),
//!               then raw bytes, or u32 original size + zlib stream if
//!               compressed
//! ```
//!
//! A file is compressed when the archive's "compressed by default" flag
//! (0x4) and bit 30 of its size field differ.
//!
//! The index is read once; file data is read on demand with positioned
//! reads, so archives of any size use little memory and can be read from
//! many threads at once without locking.

#![forbid(unsafe_code)]

use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io;
use std::path::Path;

pub const VERSION: u32 = 104;

pub mod flags {
    pub const DIRECTORY_NAMES: u32 = 0x1;
    pub const FILE_NAMES: u32 = 0x2;
    pub const COMPRESSED: u32 = 0x4;
    pub const EMBEDDED_NAMES: u32 = 0x100;
}

const SIZE_COMPRESSION_TOGGLE: u32 = 0x4000_0000;

#[derive(Debug)]
pub enum Error {
    Io(io::Error),
    NotBsa,
    UnsupportedVersion(u32),
    /// The archive has no stored names, so files can't be found by path.
    NoNames,
    Corrupt(&'static str),
    Decompress {
        path: String,
        source: fnv_esm::inflate::InflateError,
    },
}

impl fmt::Display for Error {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Error::Io(e) => write!(f, "{e}"),
            Error::NotBsa => write!(f, "not a BSA archive"),
            Error::UnsupportedVersion(v) => {
                write!(f, "BSA version {v} is not supported (expected 104)")
            }
            Error::NoNames => write!(f, "archive stores no file names"),
            Error::Corrupt(what) => write!(f, "corrupt archive: {what}"),
            Error::Decompress { path, source } => write!(f, "{path}: {source}"),
        }
    }
}

impl std::error::Error for Error {}

impl From<io::Error> for Error {
    fn from(e: io::Error) -> Self {
        Error::Io(e)
    }
}

pub type Result<T> = std::result::Result<T, Error>;

/// One file in the archive's index.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Entry {
    /// Lower-case path with backslashes, as the game looks files up.
    pub path: String,
    pub hash: u64,
    /// Offset of the file's data block in the archive.
    pub offset: u64,
    /// Bytes stored in the archive (including any embedded name and the
    /// 4-byte original-size prefix of compressed files).
    pub stored_size: u32,
    pub compressed: bool,
}

/// Normalise a path the way the game compares them: lower case,
/// backslashes, no leading separator.
pub fn normalize(path: &str) -> String {
    let mut s: String = path
        .chars()
        .map(|c| {
            if c == '/' {
                '\\'
            } else {
                c.to_ascii_lowercase()
            }
        })
        .collect();
    while s.starts_with('\\') {
        s.remove(0);
    }
    s
}

pub struct Archive {
    file: File,
    flags: u32,
    entries: Vec<Entry>,
    by_path: HashMap<String, usize>,
}

impl fmt::Debug for Archive {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Archive")
            .field("flags", &format_args!("{:#X}", self.flags))
            .field("files", &self.entries.len())
            .finish()
    }
}

/// Positioned read that doesn't move a shared cursor.
fn read_exact_at(file: &File, buf: &mut [u8], offset: u64) -> io::Result<()> {
    #[cfg(unix)]
    {
        std::os::unix::fs::FileExt::read_exact_at(file, buf, offset)
    }
    #[cfg(windows)]
    {
        let mut done = 0;
        while done < buf.len() {
            let n = std::os::windows::fs::FileExt::seek_read(
                file,
                &mut buf[done..],
                offset + done as u64,
            )?;
            if n == 0 {
                return Err(io::ErrorKind::UnexpectedEof.into());
            }
            done += n;
        }
        Ok(())
    }
}

struct Reader<'a> {
    d: &'a [u8],
    p: usize,
}

impl Reader<'_> {
    fn take(&mut self, n: usize, what: &'static str) -> Result<&[u8]> {
        let s = self.d.get(self.p..self.p + n).ok_or(Error::Corrupt(what))?;
        self.p += n;
        Ok(s)
    }
    fn u8(&mut self, what: &'static str) -> Result<u8> {
        Ok(self.take(1, what)?[0])
    }
    fn u32(&mut self, what: &'static str) -> Result<u32> {
        Ok(u32::from_le_bytes(self.take(4, what)?.try_into().unwrap()))
    }
    fn u64(&mut self, what: &'static str) -> Result<u64> {
        Ok(u64::from_le_bytes(self.take(8, what)?.try_into().unwrap()))
    }
}

impl Archive {
    pub fn open(path: impl AsRef<Path>) -> Result<Self> {
        Self::from_file(File::open(path)?)
    }

    pub fn from_file(file: File) -> Result<Self> {
        let mut header = [0u8; 36];
        read_exact_at(&file, &mut header, 0).map_err(|_| Error::NotBsa)?;
        let mut h = Reader { d: &header, p: 0 };
        if h.take(4, "magic")? != b"BSA\0" {
            return Err(Error::NotBsa);
        }
        let version = h.u32("version")?;
        if version != VERSION {
            return Err(Error::UnsupportedVersion(version));
        }
        let folders_offset = h.u32("folder offset")? as u64;
        let flags = h.u32("flags")?;
        let folder_count = h.u32("folder count")? as usize;
        let file_count = h.u32("file count")? as usize;
        let folder_names_len = h.u32("folder names length")? as usize;
        let file_names_len = h.u32("file names length")? as usize;
        if flags & flags::DIRECTORY_NAMES == 0 || flags & flags::FILE_NAMES == 0 {
            return Err(Error::NoNames);
        }

        // Folder records, file blocks and the name block are contiguous, and
        // must fit in the file (checked before allocating anything).
        let file_len = file.metadata()?.len();
        let index_len = folder_count
            .checked_mul(17)
            .and_then(|n| n.checked_add(folder_names_len))
            .and_then(|n| n.checked_add(file_count.checked_mul(16)?))
            .and_then(|n| n.checked_add(file_names_len))
            .filter(|&n| (n as u64).saturating_add(folders_offset) <= file_len)
            .ok_or(Error::Corrupt("index larger than the file"))?;
        let mut index = vec![0u8; index_len];
        read_exact_at(&file, &mut index, folders_offset)
            .map_err(|_| Error::Corrupt("index runs past end of file"))?;
        let mut r = Reader { d: &index, p: 0 };

        let mut folder_counts = Vec::with_capacity(folder_count);
        for _ in 0..folder_count {
            r.u64("folder hash")?;
            folder_counts.push(r.u32("folder file count")? as usize);
            r.u32("folder offset")?;
        }
        if folder_counts.iter().sum::<usize>() != file_count {
            return Err(Error::Corrupt("folder file counts don't add up"));
        }

        let mut pending = Vec::with_capacity(file_count); // (folder, hash, size, offset)
        for &n in &folder_counts {
            let len = r.u8("folder name length")? as usize;
            let name = r.take(len, "folder name")?;
            let folder = fnv_esm::decode_cp1252(name.strip_suffix(&[0]).unwrap_or(name));
            for _ in 0..n {
                let hash = r.u64("file hash")?;
                let size = r.u32("file size")?;
                let offset = r.u32("file offset")?;
                pending.push((folder.clone(), hash, size, offset));
            }
        }

        let names = r.take(file_names_len, "file names")?;
        let mut names = names.split(|&b| b == 0);
        let default_compressed = flags & flags::COMPRESSED != 0;
        let mut entries = Vec::with_capacity(file_count);
        let mut by_path = HashMap::with_capacity(file_count);
        for (folder, hash, size, offset) in pending {
            let name = names
                .next()
                .ok_or(Error::Corrupt("fewer file names than files"))?;
            let name = fnv_esm::decode_cp1252(name);
            let path = normalize(&if folder.is_empty() {
                name
            } else {
                format!("{folder}\\{name}")
            });
            let stored_size = size & !SIZE_COMPRESSION_TOGGLE;
            if offset as u64 + stored_size as u64 > file_len {
                return Err(Error::Corrupt("file data runs past the end of the archive"));
            }
            by_path.insert(path.clone(), entries.len());
            entries.push(Entry {
                path,
                hash,
                offset: offset as u64,
                stored_size,
                compressed: default_compressed != (size & SIZE_COMPRESSION_TOGGLE != 0),
            });
        }
        Ok(Self {
            file,
            flags,
            entries,
            by_path,
        })
    }

    pub fn flags(&self) -> u32 {
        self.flags
    }

    pub fn entries(&self) -> &[Entry] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    /// Find a file by path (any case, either slash).
    pub fn get(&self, path: &str) -> Option<&Entry> {
        self.by_path
            .get(&normalize(path))
            .map(|&i| &self.entries[i])
    }

    pub fn contains(&self, path: &str) -> bool {
        self.get(path).is_some()
    }

    /// Read and, if needed, decompress a file's contents.
    pub fn read(&self, entry: &Entry) -> Result<Vec<u8>> {
        let mut raw = vec![0u8; entry.stored_size as usize];
        read_exact_at(&self.file, &mut raw, entry.offset)?;
        let mut data = &raw[..];
        if self.flags & flags::EMBEDDED_NAMES != 0 {
            let n = *data
                .first()
                .ok_or(Error::Corrupt("missing embedded name"))? as usize;
            data = data
                .get(1 + n..)
                .ok_or(Error::Corrupt("embedded name too long"))?;
        }
        if !entry.compressed {
            return Ok(if data.len() == raw.len() {
                raw
            } else {
                data.to_vec()
            });
        }
        if data.len() < 4 {
            return Err(Error::Corrupt("compressed file too short"));
        }
        let original = u32::from_le_bytes(data[..4].try_into().unwrap()) as usize;
        if original == 0 {
            // Empty files are stored as a zero size with no zlib stream
            // (e.g. menus\do_not_delete.txt in Fallout - Misc.bsa).
            return Ok(Vec::new());
        }
        let out = fnv_esm::inflate::zlib_decompress(&data[4..], original).map_err(|source| {
            Error::Decompress {
                path: entry.path.clone(),
                source,
            }
        })?;
        if out.len() != original {
            return Err(Error::Corrupt("decompressed size mismatch"));
        }
        Ok(out)
    }

    /// Read a file by path.
    pub fn read_path(&self, path: &str) -> Result<Option<Vec<u8>>> {
        self.get(path).map(|e| self.read(e)).transpose()
    }
}

#[cfg(test)]
mod tests;
