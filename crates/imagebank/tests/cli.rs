//! The command line run as a process: the exit code a failed command leaves.

use std::process::{Command, Output};

use tempfile::TempDir;

#[cfg(test)]
fn imagebank(data: &TempDir, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(data.path())
        .args(arguments)
        .output()
        .unwrap()
}

#[test]
fn a_missing_image_file_exits_66_no_input() {
    let data = TempDir::new().unwrap();
    let missing = data.path().join("absent.png");
    let output = imagebank(
        &data,
        &[
            "add",
            missing.to_str().unwrap(),
            "--project",
            "enderbot",
            "--collection",
            "pets",
        ],
    );
    assert_eq!(output.status.code(), Some(66));
}
