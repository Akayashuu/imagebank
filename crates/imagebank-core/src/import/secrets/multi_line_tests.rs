use super::{Redaction, scrub_text};

const IMPORT_DOC: &str = include_str!("../../../../../docs/import.md");

const DOCUMENTED_MULTI_LINE_CASES: [(&str, &str, &str); 6] = [
    (
        "`password: hunter2` then `  tail-of-the-secret` on the next line",
        "password: hunter2\n  tail-of-the-secret",
        "password: [redacted]\n  tail-of-the-secret",
    ),
    (
        "`password:` then `hunter2` on the next line",
        "password:\nhunter2\nnext",
        "password:\n[redacted]\nnext",
    ),
    (
        "`token = \"abc` then `def\" tail` on the next line",
        "token = \"abc\ndef\" tail\nnext",
        "token = [redacted]\nnext",
    ),
    (
        "`token = \"abc` then `def` with no closing quote",
        "token = \"abc\ndef\nnext",
        "token = [redacted]",
    ),
    (
        "a base64 blob wrapped over two lines",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\nwJalrXUtnFEMI/K7MDENG/bPx",
        "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\nwJalrXUtnFEMI/K7MDENG/bPx",
    ),
    (
        "`AccountKey=` then a 40 character base64 line then its second half on the next line then `the image shows a lake`",
        "AccountKey=wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY\nwJalrXUtnFEMI/K7MDENG/bPxRfi==\nthe image shows a lake",
        "AccountKey=[redacted]\nthe image shows a lake",
    ),
];

#[test]
fn each_documented_multi_line_case_behaves_as_written() {
    for (_, text, expected) in DOCUMENTED_MULTI_LINE_CASES {
        let mut findings = Redaction::default();
        assert_eq!(scrub_text(text, &mut findings), expected, "{text:?}");
    }
}

#[test]
fn the_import_doc_states_each_multi_line_case() {
    let missing: Vec<&str> = DOCUMENTED_MULTI_LINE_CASES
        .into_iter()
        .map(|(wording, _, _)| wording)
        .filter(|wording| !IMPORT_DOC.replace('\n', " ").contains(wording))
        .collect();
    assert!(missing.is_empty(), "docs/import.md does not state: {missing:?}");
}
