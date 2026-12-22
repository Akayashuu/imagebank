//! The command line run as a process: the exit code a failed command leaves.

use std::fs;
use std::io::Write;
use std::path::Path;
use std::process::{Command, Output, Stdio};

use imagebank_core::{MAX_OPTIONS_BYTES, MAX_OPTIONS_DEPTH};
use imagebank_test_support::TestPng;
use serde_json::{Map, Value};
use tempfile::TempDir;

#[cfg(test)]
fn png() -> Vec<u8> {
    TestPng::new(16, 16).finish()
}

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

#[test]
fn an_mcp_client_that_leaves_before_the_reply_is_a_clean_exit() {
    let data = TempDir::new().unwrap();
    let mut child = Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(data.path())
        .arg("mcp")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .unwrap();
    drop(child.stdout.take());
    let mut stdin = child.stdin.take().unwrap();
    stdin
        .write_all(b"{\"jsonrpc\":\"2.0\",\"id\":1,\"method\":\"tools/list\"}\n")
        .unwrap();
    drop(stdin);
    assert_eq!(child.wait().unwrap().code(), Some(0));
}

#[test]
fn a_terminal_escape_in_a_path_reaches_stderr_as_text() {
    let data = TempDir::new().unwrap();
    let missing = data.path().join("missing\u{1b}[2J.png");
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
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(!stderr.contains('\u{1b}'), "raw escape on stderr: {stderr}");
    assert!(stderr.contains("missing\\u{1b}[2J.png"), "{stderr}");
}

#[test]
fn an_allow_root_that_is_not_a_folder_exits_78() {
    let data = TempDir::new().unwrap();
    let missing = data.path().join("absent");
    let output = imagebank(&data, &["mcp", "--allow-root", missing.to_str().unwrap()]);
    assert_eq!(output.status.code(), Some(78));
}

const OPTIONS_FILE_LIMIT: usize = 1 << 20;

#[cfg(test)]
fn padded_options(length: usize) -> Vec<u8> {
    let mut text = vec![b' '; length.saturating_sub(2)];
    text.extend_from_slice(b"{}");
    text
}

#[test]
fn an_options_file_at_the_read_limit_is_read() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let options = data.path().join("options.json");
    fs::write(&options, padded_options(OPTIONS_FILE_LIMIT)).unwrap();
    let added = add_with(&data, &image, &["--options-file", options.to_str().unwrap()], b"");
    assert_eq!(
        added.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&added.stderr)
    );
}

#[test]
fn an_options_file_past_the_read_limit_exits_65_and_says_why() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let options = data.path().join("options.json");
    fs::write(&options, padded_options(OPTIONS_FILE_LIMIT + 1)).unwrap();
    let added = add_with(&data, &image, &["--options-file", options.to_str().unwrap()], b"");
    assert_eq!(added.status.code(), Some(65));
    assert!(String::from_utf8_lossy(&added.stderr).contains("1048576 byte limit"));
}

#[test]
fn options_on_stdin_past_the_read_limit_exit_65() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let added = add_with(
        &data,
        &image,
        &["--options-file", "-"],
        &padded_options(OPTIONS_FILE_LIMIT + 1),
    );
    assert_eq!(added.status.code(), Some(65));
}

#[cfg(test)]
fn add_with(data: &TempDir, image: &Path, extra: &[&str], stdin: &[u8]) -> Output {
    let mut child = Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .arg("--data")
        .arg(data.path())
        .arg("add")
        .arg(image)
        .args([
            "--project",
            "enderbot",
            "--collection",
            "pets",
            "--generator",
            "pixellab",
        ])
        .args(extra)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child.stdin.take().unwrap().write_all(stdin).unwrap();
    child.wait_with_output().unwrap()
}

#[test]
fn a_secret_in_the_options_never_reaches_the_stored_entry() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let options = r#"{"api_key":"sk-LEAKKEY123456789","steps":20,"style":"sk-LEAKTOKEN123456789"}"#;
    let added = add_with(&data, &image, &["--options", options], b"");
    assert_eq!(added.status.code(), Some(0));
    let shown = imagebank(&data, &["--json", "show", "1"]);
    let stored = String::from_utf8_lossy(&shown.stdout);
    assert!(!stored.contains("LEAK"), "{stored}");
    assert!(!stored.contains("api_key"), "{stored}");
    assert!(stored.contains("steps"), "{stored}");
}

#[test]
fn options_read_from_stdin_are_stored_and_the_report_counts_them() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let options = br#"{"api_key":"sk-LEAKKEY123456789","steps":20,"style":"sk-LEAKTOKEN123456789"}"#;
    let added = add_with(&data, &image, &["--options-file", "-"], options);
    assert_eq!(added.status.code(), Some(0));
    let reported = String::from_utf8_lossy(&added.stdout);
    assert!(
        reported.contains("dropped 1 keys, redacted 1 values"),
        "{reported}"
    );
    assert!(!reported.contains("LEAK"), "{reported}");
    let shown = imagebank(&data, &["--json", "show", "1"]);
    assert!(!String::from_utf8_lossy(&shown.stdout).contains("LEAK"));
}

#[test]
fn an_options_file_that_is_missing_exits_74() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("fox.png");
    fs::write(&image, png()).unwrap();
    let missing = data.path().join("absent.json");
    let added = add_with(&data, &image, &["--options-file", missing.to_str().unwrap()], b"");
    assert_eq!(added.status.code(), Some(74));
}

fn search_with_tags(data: &TempDir, count: usize) -> Output {
    let tags: Vec<String> = (0..count).map(|index| format!("tag-{index}")).collect();
    let mut arguments = vec!["search", "--limit", "1"];
    for tag in &tags {
        arguments.push("--tag");
        arguments.push(tag);
    }
    imagebank(data, &arguments)
}

#[test]
fn a_search_with_tags_at_the_cap_runs() {
    let data = tempfile::tempdir().unwrap();
    let output = search_with_tags(&data, 64);
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn a_search_with_one_tag_over_the_cap_exits_65_and_says_why() {
    let data = tempfile::tempdir().unwrap();
    let output = search_with_tags(&data, 65);
    assert_eq!(output.status.code(), Some(65));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("at most 64 tags"), "{stderr}");
}

#[cfg(test)]
fn png_file(data: &TempDir) -> String {
    let path = data.path().join("pet.png");
    fs::write(&path, png()).unwrap();
    path.to_str().unwrap().to_owned()
}

#[cfg(test)]
fn add_with_options(data: &TempDir, options: &Map<String, Value>) -> Output {
    let image = png_file(data);
    let options = serde_json::to_string(options).unwrap();
    imagebank(
        data,
        &[
            "add",
            &image,
            "--project",
            "enderbot",
            "--collection",
            "pets",
            "--generator",
            "pixellab",
            "--options",
            &options,
        ],
    )
}

#[cfg(test)]
fn options_of_bytes(bytes: usize) -> Map<String, Value> {
    const OVERHEAD: usize = r#"{"description":""}"#.len();
    Map::from_iter([(
        "description".to_owned(),
        Value::from(
            "o ".repeat(bytes)
                .chars()
                .take(bytes.saturating_sub(OVERHEAD))
                .collect::<String>(),
        ),
    )])
}

#[cfg(test)]
fn nested(levels: usize) -> Value {
    (1..levels).fold(Value::Array(Vec::new()), |inner, _| Value::Array(vec![inner]))
}

#[test]
fn options_at_the_byte_cap_are_added() {
    let data = TempDir::new().unwrap();
    let output = add_with_options(&data, &options_of_bytes(MAX_OPTIONS_BYTES));
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn options_one_byte_over_the_byte_cap_exit_65() {
    let data = TempDir::new().unwrap();
    let output = add_with_options(&data, &options_of_bytes(MAX_OPTIONS_BYTES + 1));
    assert_eq!(output.status.code(), Some(65));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(stderr.contains("options holds at most 16384 bytes"), "{stderr}");
}

#[test]
fn options_nested_at_the_depth_cap_are_added() {
    let data = TempDir::new().unwrap();
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH - 1))]);
    let output = add_with_options(&data, &options);
    assert_eq!(
        output.status.code(),
        Some(0),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[test]
fn options_nested_one_level_past_the_depth_cap_exit_65() {
    let data = TempDir::new().unwrap();
    let options = Map::from_iter([("description".to_owned(), nested(MAX_OPTIONS_DEPTH))]);
    let output = add_with_options(&data, &options);
    assert_eq!(output.status.code(), Some(65));
    let stderr = String::from_utf8_lossy(&output.stderr);
    assert!(
        stderr.contains("generation options nest at most 8 levels deep"),
        "{stderr}"
    );
}

#[test]
fn a_search_page_over_the_maximum_exits_65() {
    let data = TempDir::new().unwrap();
    assert_eq!(
        imagebank(&data, &["search", "--limit", "500"]).status.code(),
        Some(0)
    );
    assert_eq!(
        imagebank(&data, &["search", "--limit", "501"]).status.code(),
        Some(65)
    );
}

#[test]
fn an_added_absolute_path_is_stored_as_its_file_name() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("photo.png");
    fs::write(&image, png()).unwrap();
    let output = imagebank(
        &data,
        &[
            "--json",
            "add",
            image.to_str().unwrap(),
            "--project",
            "enderbot",
            "--collection",
            "pets",
        ],
    );
    assert!(output.status.success());
    let added: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(added["source_path"], "photo.png");
}

#[test]
fn a_relative_path_with_a_parent_step_is_stored_as_its_file_name() {
    let data = TempDir::new().unwrap();
    let image = data.path().join("photo.png");
    fs::write(&image, png()).unwrap();
    let sub = data.path().join("sub");
    fs::create_dir(&sub).unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_imagebank"))
        .current_dir(&sub)
        .arg("--data")
        .arg(data.path())
        .args([
            "--json",
            "add",
            "../photo.png",
            "--project",
            "enderbot",
            "--collection",
            "pets",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let added: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(added["source_path"], "photo.png");
}

#[cfg(test)]
fn png_salted(salt: u8) -> Vec<u8> {
    TestPng::new(16, 16).salted(salt).finish()
}

#[test]
fn a_search_prints_its_next_cursor_and_a_malformed_one_exits_65() {
    let data = TempDir::new().unwrap();
    let images = TempDir::new().unwrap();
    for salt in [1, 2] {
        let file = images.path().join(format!("casino_{salt}.png"));
        fs::write(&file, png_salted(salt)).unwrap();
        let file = file.to_str().unwrap();
        let added = imagebank(
            &data,
            &["add", file, "--project", "enderbot", "--collection", "pets"],
        );
        assert_eq!(added.status.code(), Some(0));
    }
    let page = imagebank(&data, &["search", "--limit", "1"]);
    assert_eq!(page.status.code(), Some(0));
    let stdout = String::from_utf8(page.stdout).unwrap();
    let next = stdout
        .lines()
        .find_map(|line| line.strip_prefix("next\t"))
        .expect("a page with a second entry names its next cursor");
    let after = imagebank(&data, &["search", "--limit", "1", "--after", next]);
    assert_eq!(after.status.code(), Some(0));
    assert_eq!(
        imagebank(&data, &["search", "--after", "nonsense"]).status.code(),
        Some(65)
    );
    assert_eq!(
        imagebank(&data, &["search", "--after", "1.1"]).status.code(),
        Some(0)
    );
}

#[test]
fn a_malformed_cursor_is_named_without_echoing_it() {
    let data = TempDir::new().unwrap();
    let echoed = "9".repeat(10_240);
    let refused = imagebank(&data, &["search", "--after", &echoed]);
    assert_eq!(refused.status.code(), Some(65));
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(
        stderr.contains("`after` is not a search cursor, pass the `next` of a previous page"),
        "{stderr}"
    );
    assert!(!stderr.contains(&echoed));
}

#[test]
fn malformed_options_are_named_without_the_json_parser_position() {
    let data = TempDir::new().unwrap();
    let file = data.path().join("frame.png");
    fs::write(&file, png_salted(1)).unwrap();
    let refused = imagebank(
        &data,
        &[
            "add",
            file.to_str().unwrap(),
            "--project",
            "enderbot",
            "--collection",
            "pets",
            "--generator",
            "pixellab",
            "--options",
            "markervalue",
        ],
    );
    assert_eq!(refused.status.code(), Some(65));
    let stderr = String::from_utf8(refused.stderr).unwrap();
    assert!(stderr.contains("--options must be a JSON object"), "{stderr}");
    assert!(!stderr.contains("at line"), "{stderr}");
    assert!(!stderr.contains("markervalue"), "{stderr}");
}

#[test]
fn a_note_if_empty_keeps_the_note_already_there_and_the_history_names_the_command_line() {
    let data = TempDir::new().unwrap();
    let file = png_file(&data);
    assert_eq!(add_with(&data, Path::new(&file), &[], &[]).status.code(), Some(0));
    for note in ["first", "second"] {
        let annotated = imagebank(&data, &["annotate", "1", "--note-if-empty", note]);
        assert_eq!(annotated.status.code(), Some(0));
    }
    let history = imagebank(&data, &["--json", "history", "1"]);
    let rows: Value = serde_json::from_slice(&history.stdout).unwrap();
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
