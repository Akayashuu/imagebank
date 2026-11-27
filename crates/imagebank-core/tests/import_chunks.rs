//! Imports larger than one chunk, and exports larger than one listing page.

use std::fs;
use std::path::Path;

use imagebank_core::{Actor, Bank, ImportOptions, MAX_PAGE, SearchQuery, Slug};
use tempfile::TempDir;

const FILES_SPANNING_TWO_IMPORT_CHUNKS: u32 = 257;

#[cfg(test)]
fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    png_chunk(
        &mut bytes,
        *b"IHDR",
        &[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0],
    );
    png_chunk(&mut bytes, *b"tEXt", &[b's', b'a', b'l', b't', 0, salt]);
    png_chunk(&mut bytes, *b"IDAT", &[1]);
    png_chunk(&mut bytes, *b"IEND", &[]);
    bytes
}

#[cfg(test)]
fn png_chunk(bytes: &mut Vec<u8>, kind: [u8; 4], data: &[u8]) {
    bytes.extend_from_slice(&u32::try_from(data.len()).unwrap().to_be_bytes());
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&kind, data).to_be_bytes());
}

#[cfg(test)]
fn crc32(kind: &[u8], data: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in kind.iter().chain(data) {
        crc ^= u32::from(byte);
        for _ in 0..8 {
            crc = if crc & 1 == 1 {
                (crc >> 1) ^ 0xedb8_8320
            } else {
                crc >> 1
            };
        }
    }
    !crc
}

#[cfg(test)]
fn slug(text: &str) -> Slug {
    text.parse().unwrap()
}

#[cfg(test)]
fn owner() -> Actor {
    "owner".parse().unwrap()
}

#[cfg(test)]
fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}

#[cfg(test)]
fn import_options() -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    }
}

#[cfg(test)]
fn write_frames(incoming: &Path, count: u32) {
    let batch = incoming.join("many-frames");
    fs::create_dir_all(&batch).unwrap();
    for index in 0..count {
        let width = u8::try_from(index.rem_euclid(16).saturating_add(1)).unwrap();
        let height = u8::try_from(index.div_euclid(16).saturating_add(1)).unwrap();
        fs::write(batch.join(format!("frame_{index:03}.png")), png(width, height, 0)).unwrap();
    }
}

#[test]
fn an_import_spanning_several_chunks_stores_each_image_with_its_bytes() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    write_frames(&incoming, FILES_SPANNING_TWO_IMPORT_CHUNKS);
    let report = bank.import(&incoming, &import_options(), &owner()).unwrap();
    assert_eq!(report.added, u64::from(FILES_SPANNING_TWO_IMPORT_CHUNKS));
    let page = bank
        .search(&SearchQuery {
            limit: MAX_PAGE,
            ..SearchQuery::default()
        })
        .unwrap();
    assert_eq!(page.total, Some(u64::from(FILES_SPANNING_TWO_IMPORT_CHUNKS)));
    for entry in &page.entries {
        let expected = fs::read(incoming.join(entry.source_path.as_deref().unwrap())).unwrap();
        let (_, stored) = bank.image(&entry.image.hash).unwrap();
        assert_eq!(stored, expected);
    }
}

#[test]
fn an_export_of_more_entries_than_one_page_writes_every_entry() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let count = MAX_PAGE + 1;
    write_frames(&incoming, count);
    bank.import(&incoming, &import_options(), &owner()).unwrap();
    let target = directory.path().join("out");
    let report = bank
        .export(&slug("enderbot"), &slug("many-frames"), &target)
        .unwrap();
    assert_eq!(report.images, u64::from(count));
    let manifest = fs::read_to_string(target.join("manifest.json")).unwrap();
    assert_eq!(
        manifest.matches("\"name\"").count(),
        usize::try_from(count).unwrap()
    );
}
