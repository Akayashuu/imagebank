//! A `--json` document never carries a host path.

use std::fs;
use std::process::{Command, Output};

use serde_json::Value;
use tempfile::TempDir;

#[cfg(test)]
fn png() -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 16, 0, 0, 0, 16, 8, 6, 0, 0, 0]));
    bytes.extend(chunk(*b"IDAT", &[1]));
    bytes.extend(chunk(*b"IEND", &[]));
    bytes
}

#[cfg(test)]
fn chunk(kind: [u8; 4], data: &[u8]) -> Vec<u8> {
    let mut bytes = u32::try_from(data.len()).unwrap().to_be_bytes().to_vec();
    bytes.extend_from_slice(&kind);
    bytes.extend_from_slice(data);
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
    bytes.extend_from_slice(&(!crc).to_be_bytes());
    bytes
}

#[cfg(test)]
fn imagebank_json(data: &TempDir, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(data.path().join("bank"))
        .arg("--json")
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn an_export_to_an_absolute_directory_names_only_its_folder() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("casino.png");
    fs::write(&image, png()).unwrap();
    let image = image.to_str().unwrap();
    let added = imagebank_json(
        &data,
        &["add", image, "--project", "pets", "--collection", "dice"],
    );
    assert_eq!(added.status.code(), Some(0));
    let target = data.path().join("out");
    let exported = imagebank_json(&data, &["export", "pets", "dice", target.to_str().unwrap()]);
    assert_eq!(exported.status.code(), Some(0));
    let stdout = String::from_utf8(exported.stdout).unwrap();
    let report: Value = serde_json::from_str(&stdout).unwrap();
    assert_eq!(report["directory"], "out");
    assert!(!stdout.contains(&*data.path().to_string_lossy()), "{stdout}");
}
