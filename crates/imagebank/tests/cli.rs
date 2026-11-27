//! The command line run as a process: the exit code a failed command leaves.

use std::fs;
use std::io::Write;
use std::process::{Command, Output, Stdio};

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

#[cfg(test)]
fn png(salt: u8) -> Vec<u8> {
    let mut bytes = b"\x89PNG\r\n\x1a\n".to_vec();
    bytes.extend(chunk(*b"IHDR", &[0, 0, 0, 16, 0, 0, 0, 16, 8, 6, 0, 0, 0]));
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

#[test]
fn a_search_prints_its_next_cursor_and_a_malformed_one_exits_65() {
    let data = TempDir::new().unwrap();
    let images = TempDir::new().unwrap();
    for salt in [1, 2] {
        let file = images.path().join(format!("casino_{salt}.png"));
        fs::write(&file, png(salt)).unwrap();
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
    fs::write(&file, png(1)).unwrap();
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
