use std::io;
use std::path::Path;

use imagebank_test_support::HostText;

use super::{BankError, FileAction, InvalidInput, Refusal};
use crate::error_path::ErrorPath;

const ELSEWHERE: &str = "/elsewhere/allowed";

fn path_errors(make: fn(&str) -> ErrorPath) -> Vec<BankError> {
    vec![
        BankError::Io {
            action: FileAction::Write,
            path: make("blobs/ab/hash.png"),
            source: io::Error::other(format!(
                "{}/blobs: Permission denied ({})",
                HostText::DIRECTORY,
                HostText::OS_TEXT
            )),
        },
        BankError::Integrity {
            path: make("blobs/ab/hash.png"),
        },
        BankError::Refused {
            path: make("allowed/casino.png"),
            refusal: Refusal::NotADirectory,
        },
        BankError::Input(InvalidInput::ExportTarget { path: make("out") }),
        BankError::Input(InvalidInput::ExportTargetUnnamed { path: make("..") }),
        BankError::Input(InvalidInput::NothingToImport { path: make("batch") }),
        BankError::Input(InvalidInput::NotARegularFile {
            path: make("allowed/fifo.png"),
        }),
        BankError::Input(InvalidInput::FileTooLarge {
            path: make("allowed/huge.png"),
            limit: 10,
        }),
    ]
}

fn assert_no_host_text(shape: &str, errors: Vec<BankError>) {
    for error in errors {
        let rendered = error.to_string();
        assert_eq!(HostText::leaked_in(&rendered), None, "{shape} leaks: {rendered}");
    }
}

fn typed(file: &str) -> ErrorPath {
    ErrorPath::as_typed(HostText::path(file))
}

fn named(file: &str) -> ErrorPath {
    ErrorPath::from(HostText::path(file))
}

fn named_relative(file: &str) -> ErrorPath {
    ErrorPath::from(HostText::relative_path(file))
}

fn named_relative_then_rebased(file: &str) -> ErrorPath {
    named_relative(file).rebased(Path::new(ELSEWHERE), Path::new("allowed"))
}

fn typed_then_rebased(file: &str) -> ErrorPath {
    typed(file).rebased(Path::new(ELSEWHERE), Path::new("."))
}

fn named_then_rebased(file: &str) -> ErrorPath {
    named(file).rebased(Path::new(ELSEWHERE), Path::new("allowed"))
}

#[test]
fn a_relative_host_path_renders_without_the_host_directory() {
    assert_no_host_text("from relative", path_errors(named_relative));
    assert_no_host_text(
        "from relative then rebased",
        path_errors(named_relative_then_rebased),
    );
}

#[test]
fn a_typed_host_path_renders_without_the_host_directory() {
    assert_no_host_text("as_typed", path_errors(typed));
}

#[test]
fn a_path_rebased_on_a_base_it_is_not_under_renders_without_the_host_directory() {
    assert_no_host_text("as_typed then rebased", path_errors(typed_then_rebased));
    assert_no_host_text("from then rebased", path_errors(named_then_rebased));
}

#[test]
fn an_error_rebased_on_a_base_it_is_not_under_renders_without_the_host_directory() {
    let makers: [fn(&str) -> ErrorPath; 3] = [typed, named, named_relative];
    for make in makers {
        let rebased = path_errors(make)
            .into_iter()
            .map(|error| error.rebased(Path::new(ELSEWHERE), Path::new(".")))
            .collect();
        assert_no_host_text("BankError::rebased", rebased);
    }
}
