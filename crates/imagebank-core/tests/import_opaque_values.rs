//! Opaque tokens and bearer values never reach the stored bank, whatever key carries them.

use std::fs;

use imagebank_core::{Actor, Bank, ImportOptions, SearchQuery};

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut header = 4u32.to_be_bytes().to_vec();
    header.extend_from_slice(&4u32.to_be_bytes());
    header.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(png_chunk(*b"IHDR", &header));
    bytes.extend(png_chunk(*b"tEXt", &[b's', 0, salt]));
    bytes.extend(png_chunk(*b"IDAT", &[1]));
    bytes.extend(png_chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn png_chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
    let mut checked = kind.to_vec();
    checked.extend_from_slice(data);
    bytes.extend_from_slice(&crc32(&checked).to_be_bytes());
    bytes
}

#[cfg(test)]
fn crc32(bytes: &[u8]) -> u32 {
    let mut crc = u32::MAX;
    for &byte in bytes {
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
fn stored_text(bank: &Bank) -> String {
    let mut text = String::new();
    for entry in bank.search(&SearchQuery::default()).unwrap().entries {
        text.push_str(entry.name.as_str());
        if let Some(generation) = &entry.generation {
            text.push_str(&serde_json::Value::Object((*generation.options).clone()).to_string());
            text.push_str(generation.prompt.as_deref().unwrap_or_default());
            text.push_str(generation.negative.as_deref().unwrap_or_default());
        }
    }
    text
}

#[test]
fn an_opaque_digest_and_base64_blob_under_innocent_keys_leave_no_trace() {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    let batch = import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("photo.png"), png(3)).unwrap();
    let manifest = r#"{"purpose":"pets","jobs":[{"name":"photo",
        "config":"9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        "setting":"wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "header":"Bearer LEAK-NODIGITabcdefghijk"}]}"#;
    fs::write(batch.join("manifest.json"), manifest).unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "sec-proj".parse().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "sec".parse().unwrap();
    let report = bank.import(&import, &options, &actor).unwrap();
    assert_eq!(report.added, 1);
    let text = stored_text(&bank);
    for marker in [
        "9f86d081884c7d659a2feaa0c55ad015a3bf4f1b2b0b822cd15d6c15b0f00a08",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
        "LEAK-NODIGIT",
    ] {
        assert!(!text.contains(marker), "{marker} leaked into the bank");
    }
}
