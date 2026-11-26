//! Helpers shared by the integration tests of the bank.

use imagebank_core::{Actor, AnnotationChange, Bank, Generation, NewEntry, Origin, Slug};
use tempfile::TempDir;

#[cfg(test)]
pub(crate) fn png(width: u8, height: u8, salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, width, 0, 0, 0, height, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"tEXt", &[b's', b'a', b'l', b't', 0, salt]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    bytes.extend_from_slice(&[0; 4]);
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
pub(crate) fn new_entry(name: &str) -> NewEntry {
    NewEntry {
        project: slug("enderbot"),
        collection: slug("pets"),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: Some(Generation {
            prompt: Some(format!("a purple {name}")),
            seed: Some(7),
            ..Generation::by(slug("pixellab"))
        }),
        annotation: AnnotationChange::default(),
    }
}

#[cfg(test)]
pub(crate) fn bank() -> (TempDir, Bank) {
    let directory = tempfile::tempdir().unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    (directory, bank)
}
