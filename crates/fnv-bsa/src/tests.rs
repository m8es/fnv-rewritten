//! Tests against small archives built in memory.

use super::*;
use std::io::Write;

/// zlib stream using one stored (uncompressed) block, valid for any input.
fn zlib_stored(data: &[u8]) -> Vec<u8> {
    let mut z = vec![0x78, 0x01, 0x01];
    z.extend_from_slice(&(data.len() as u16).to_le_bytes());
    z.extend_from_slice(&(!(data.len() as u16)).to_le_bytes());
    z.extend_from_slice(data);
    z.extend_from_slice(&fnv_esm::inflate::adler32(data).to_be_bytes());
    z
}

struct File_ {
    folder: &'static str,
    name: &'static str,
    data: &'static [u8],
    /// Flip this file's compression relative to the archive default.
    toggle: bool,
}

fn build(flags: u32, files: &[File_]) -> Vec<u8> {
    let mut folders: Vec<&str> = files.iter().map(|f| f.folder).collect();
    folders.dedup();
    let folder_names_len: usize = folders.iter().map(|f| f.len() + 1).sum();
    let file_names_len: usize = files.iter().map(|f| f.name.len() + 1).sum();

    let mut out = Vec::new();
    out.extend_from_slice(b"BSA\0");
    for v in [
        VERSION,
        36,
        flags,
        folders.len() as u32,
        files.len() as u32,
        folder_names_len as u32,
        file_names_len as u32,
        0,
    ] {
        out.extend_from_slice(&v.to_le_bytes());
    }
    for f in &folders {
        let n = files.iter().filter(|x| x.folder == *f).count() as u32;
        out.extend_from_slice(&0u64.to_le_bytes());
        out.extend_from_slice(&n.to_le_bytes());
        out.extend_from_slice(&0u32.to_le_bytes());
    }
    let index_end =
        out.len() + folders.len() + folder_names_len + files.len() * 16 + file_names_len;

    // Lay out file data after the index and remember where each one goes.
    let mut blobs = Vec::new();
    let mut offset = index_end;
    for f in files {
        let compressed = (flags & flags::COMPRESSED != 0) != f.toggle;
        let mut blob = Vec::new();
        if flags & flags::EMBEDDED_NAMES != 0 {
            let full = format!("{}\\{}", f.folder, f.name);
            blob.push(full.len() as u8);
            blob.extend_from_slice(full.as_bytes());
        }
        if compressed {
            blob.extend_from_slice(&(f.data.len() as u32).to_le_bytes());
            // The game stores empty files as just a zero size.
            if !f.data.is_empty() {
                blob.extend(zlib_stored(f.data));
            }
        } else {
            blob.extend_from_slice(f.data);
        }
        blobs.push((offset, blob));
        offset += blobs.last().unwrap().1.len();
    }

    let mut i = 0;
    for folder in &folders {
        out.push((folder.len() + 1) as u8);
        out.extend_from_slice(folder.as_bytes());
        out.push(0);
        for f in files.iter().filter(|x| x.folder == *folder) {
            let (off, blob) = &blobs[i];
            let size = blob.len() as u32 | if f.toggle { SIZE_COMPRESSION_TOGGLE } else { 0 };
            out.extend_from_slice(&0u64.to_le_bytes());
            out.extend_from_slice(&size.to_le_bytes());
            out.extend_from_slice(&(*off as u32).to_le_bytes());
            i += 1;
        }
    }
    for f in files {
        out.extend_from_slice(f.name.as_bytes());
        out.push(0);
    }
    assert_eq!(out.len(), index_end);
    for (_, blob) in blobs {
        out.extend(blob);
    }
    out
}

fn open(bytes: &[u8]) -> Archive {
    let dir = std::env::temp_dir().join(format!(
        "fnv-bsa-test-{}-{}",
        std::process::id(),
        rand_suffix()
    ));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("t.bsa");
    std::fs::File::create(&path)
        .unwrap()
        .write_all(bytes)
        .unwrap();
    Archive::open(&path).unwrap()
}

fn rand_suffix() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    N.fetch_add(1, Ordering::Relaxed)
}

fn sample(flags: u32) -> Archive {
    open(&build(
        flags,
        &[
            File_ {
                folder: "meshes\\clutter",
                name: "Cup01.NIF",
                data: b"cup mesh",
                toggle: false,
            },
            File_ {
                folder: "meshes\\clutter",
                name: "plate.nif",
                data: b"plate",
                toggle: true,
            },
            File_ {
                folder: "textures",
                name: "sky.dds",
                data: b"DDS sky texture data",
                toggle: false,
            },
        ],
    ))
}

#[test]
fn lists_and_reads_uncompressed_archive() {
    let a = sample(flags::DIRECTORY_NAMES | flags::FILE_NAMES);
    assert_eq!(a.len(), 3);
    let paths: Vec<&str> = a.entries().iter().map(|e| e.path.as_str()).collect();
    assert_eq!(
        paths,
        [
            "meshes\\clutter\\cup01.nif",
            "meshes\\clutter\\plate.nif",
            "textures\\sky.dds"
        ]
    );
    assert_eq!(
        a.read_path("Meshes/Clutter/CUP01.nif").unwrap().unwrap(),
        b"cup mesh"
    );
    // The toggle makes this one compressed even though the default is off.
    assert!(a.get("meshes\\clutter\\plate.nif").unwrap().compressed);
    assert_eq!(
        a.read_path("meshes\\clutter\\plate.nif").unwrap().unwrap(),
        b"plate"
    );
    assert!(a.read_path("missing.nif").unwrap().is_none());
}

#[test]
fn reads_compressed_archive_with_embedded_names() {
    let a = sample(
        flags::DIRECTORY_NAMES | flags::FILE_NAMES | flags::COMPRESSED | flags::EMBEDDED_NAMES,
    );
    assert!(a.get("textures\\sky.dds").unwrap().compressed);
    assert!(!a.get("meshes\\clutter\\plate.nif").unwrap().compressed);
    assert_eq!(
        a.read_path("/textures/sky.dds").unwrap().unwrap(),
        b"DDS sky texture data"
    );
    assert_eq!(
        a.read_path("meshes\\clutter\\plate.nif").unwrap().unwrap(),
        b"plate"
    );
    assert_eq!(
        a.read_path("meshes\\clutter\\cup01.nif").unwrap().unwrap(),
        b"cup mesh"
    );
}

#[test]
fn reads_from_many_threads_at_once() {
    let a = std::sync::Arc::new(sample(
        flags::DIRECTORY_NAMES | flags::FILE_NAMES | flags::COMPRESSED,
    ));
    let handles: Vec<_> = (0..8)
        .map(|_| {
            let a = a.clone();
            std::thread::spawn(move || {
                for _ in 0..100 {
                    assert_eq!(
                        a.read_path("textures\\sky.dds").unwrap().unwrap(),
                        b"DDS sky texture data"
                    );
                }
            })
        })
        .collect();
    for h in handles {
        h.join().unwrap();
    }
}

#[test]
fn rejects_bad_headers() {
    let mut bytes = build(flags::DIRECTORY_NAMES | flags::FILE_NAMES, &[]);
    bytes[4] = 105;
    let dir = std::env::temp_dir().join(format!("fnv-bsa-bad-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let p = dir.join("v105.bsa");
    std::fs::write(&p, &bytes).unwrap();
    assert!(matches!(
        Archive::open(&p),
        Err(Error::UnsupportedVersion(105))
    ));
    std::fs::write(
        &p,
        b"not an archive at all, but long enough to read a header",
    )
    .unwrap();
    assert!(matches!(Archive::open(&p), Err(Error::NotBsa)));
}

#[test]
fn normalizes_paths_like_the_game() {
    assert_eq!(
        normalize("/Meshes/Armor\\Power.NIF"),
        "meshes\\armor\\power.nif"
    );
}

#[test]
fn empty_compressed_file_has_no_zlib_stream() {
    let a = open(&build(
        flags::DIRECTORY_NAMES | flags::FILE_NAMES | flags::COMPRESSED,
        &[
            File_ {
                folder: "menus",
                name: "empty.txt",
                data: b"",
                toggle: false,
            },
            File_ {
                folder: "menus",
                name: "after.txt",
                data: b"after",
                toggle: false,
            },
        ],
    ));
    assert_eq!(a.get("menus\\empty.txt").unwrap().stored_size, 4);
    assert_eq!(a.read_path("menus\\empty.txt").unwrap().unwrap(), b"");
    assert_eq!(a.read_path("menus\\after.txt").unwrap().unwrap(), b"after");
}

#[test]
fn corrupted_archives_never_panic() {
    let bases = vec![
        build(
            flags::DIRECTORY_NAMES | flags::FILE_NAMES | flags::COMPRESSED | flags::EMBEDDED_NAMES,
            &[
                File_ {
                    folder: "a",
                    name: "x.nif",
                    data: b"hello",
                    toggle: false,
                },
                File_ {
                    folder: "b",
                    name: "y.dds",
                    data: b"",
                    toggle: true,
                },
            ],
        ),
        build(
            flags::DIRECTORY_NAMES | flags::FILE_NAMES,
            &[File_ {
                folder: "c",
                name: "z.txt",
                data: b"zz",
                toggle: false,
            }],
        ),
    ];
    let dir = std::env::temp_dir().join(format!("fnv-bsa-fuzz-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    let path = dir.join("f.bsa");
    fnv_testkit::fuzz(0xB5A, 5_000, &bases, |d| {
        std::fs::write(&path, &d).unwrap();
        if let Ok(a) = Archive::open(&path) {
            for e in a.entries() {
                let _ = a.read(e);
            }
        }
    });
}
