//! The history of an entry names the door each change came through.

use std::fs;
use std::process::{Command, Output};

use imagebank_test_support::TestPng;
use serde_json::Value;
use tempfile::TempDir;

#[cfg(test)]
fn imagebank(data: &TempDir, arguments: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(data.path().join("bank"))
        .args(arguments)
        .output()
        .unwrap()
}

#[cfg(test)]
fn printed(data: &TempDir, arguments: &[&str]) -> String {
    let output = imagebank(data, arguments);
    assert_eq!(output.status.code(), Some(0), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

#[cfg(test)]
fn import_one(data: &TempDir) {
    let batch = data.path().join("import").join("casino");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("dice.png"), TestPng::new(16, 16).finish()).unwrap();
    let import = data.path().join("import");
    printed(data, &["import", import.to_str().unwrap(), "--project", "pets"]);
}

#[cfg(test)]
fn doors(data: &TempDir) -> Vec<String> {
    printed(data, &["history", "1"])
        .lines()
        .map(|line| line.split('\t').nth(2).unwrap().to_owned())
        .collect()
}

#[test]
fn a_history_line_names_the_command_line_of_an_import() {
    let data = TempDir::new().unwrap();
    import_one(&data);
    assert_eq!(doors(&data), ["cli"]);
}

#[test]
fn a_history_line_names_the_command_line_of_an_added_file() {
    let data = TempDir::new().unwrap();
    let file = data.path().join("dice.png");
    fs::write(&file, TestPng::new(16, 16).finish()).unwrap();
    let path = file.to_str().unwrap();
    let place = ["--project", "pets", "--collection", "dice"];
    printed(&data, &[&["add", path], &place[..]].concat());
    assert_eq!(doors(&data), ["cli"]);
}

#[test]
fn a_note_if_empty_keeps_the_note_already_there() {
    let data = TempDir::new().unwrap();
    import_one(&data);
    for note in ["first", "second"] {
        printed(&data, &["annotate", "1", "--note-if-empty", note]);
    }
    let history = printed(&data, &["--json", "history", "1"]);
    let rows: Value = serde_json::from_str(&history).unwrap();
    let written: Vec<(&str, &str)> = rows
        .as_array()
        .unwrap()
        .iter()
        .map(|row| (row["via"].as_str().unwrap(), row["field"].as_str().unwrap()))
        .collect();
    assert_eq!(written, [("cli", "added"), ("cli", "note")]);
    assert_eq!(rows[1]["after"], "first");
    let both = ["annotate", "1", "--note", "one", "--note-if-empty", "two"];
    assert_eq!(imagebank(&data, &both).status.code(), Some(2));
}
