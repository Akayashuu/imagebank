use std::fs;
use std::path::Path;

use imagebank_core::{Actor, Bank, ImportOptions, Slug};
use tempfile::TempDir;

#[cfg(test)]
pub(crate) fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n\x00\x00\x00\x0dIHDR".to_vec();
    bytes.extend_from_slice(&[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]);
    bytes.extend_from_slice(&[0, 0, 0, 0, salt]);
    bytes
}

#[cfg(test)]
pub(crate) fn slug(text: &str) -> Slug {
    text.parse().unwrap()
}

#[cfg(test)]
pub(crate) fn owner() -> Actor {
    "owner".parse().unwrap()
}

#[cfg(test)]
pub(crate) fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}

#[cfg(test)]
pub(crate) fn write_batch(root: &Path) {
    let batch = root.join("2026-11-21-octopus-pet");
    fs::create_dir_all(batch.join("sources/anim/north")).unwrap();
    fs::write(batch.join("sources/concept.png"), png(64, 64, 10)).unwrap();
    fs::write(batch.join("sources/anim/north/frame_0.png"), png(32, 32, 11)).unwrap();
    fs::write(batch.join("sources/anim/frame_0.png"), png(32, 32, 12)).unwrap();
    fs::write(batch.join("sources/broken.png"), b"not a png").unwrap();
    fs::write(
        batch.join("manifest.json"),
        r#"{"purpose":"octopus pet","api_key":"hidden","jobs":[
            {"name":"concept","description":"purple octopus","seed":11,"output":"sources/concept.png"},
            {"name":"walk","description":"north walk","output":"sources/anim/north"}]}"#,
    )
    .unwrap();
}

#[cfg(test)]
pub(crate) fn import_options(dry_run: bool) -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run,
    }
}
