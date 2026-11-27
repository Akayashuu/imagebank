//! A file the import cannot read or decode is one failure, and the rest of its batch is imported.

use std::fs;
use std::path::PathBuf;

use imagebank_core::{ImportOptions, ImportReport, SearchQuery};

mod support;

use support::{bank, owner, png, slug};

const ONE_BYTE_OVER_THE_LIMIT: u64 = 32 * 1024 * 1024 + 1;

fn options(dry_run: bool) -> ImportOptions {
    ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run,
    }
}

#[test]
fn an_oversized_file_is_a_failure_and_the_rest_of_its_batch_goes_on() {
    let (directory, bank) = bank();
    let import = directory.path().join("import");
    let batch = import.join("batch");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("good.png"), png(4, 4, 13)).unwrap();
    let sparse = fs::File::create(batch.join("huge.png")).unwrap();
    sparse.set_len(ONE_BYTE_OVER_THE_LIMIT).unwrap();
    drop(sparse);

    let dry: ImportReport = bank.import(&import, &options(true), &owner()).unwrap();
    assert_eq!(dry.added, 1);
    assert_eq!(failure_paths(&dry), [PathBuf::from("batch/huge.png")]);

    let report = bank.import(&import, &options(false), &owner()).unwrap();
    assert_eq!(report.added, 1);
    assert_eq!(failure_paths(&report), [PathBuf::from("batch/huge.png")]);
    let stored: Vec<Option<String>> = bank
        .search(&SearchQuery::default())
        .unwrap()
        .entries
        .into_iter()
        .map(|entry| entry.source_path)
        .collect();
    assert_eq!(stored, [Some("batch/good.png".to_owned())]);
}

fn failure_paths(report: &ImportReport) -> Vec<PathBuf> {
    report
        .failures()
        .iter()
        .map(|failure| failure.path.clone())
        .collect()
}
