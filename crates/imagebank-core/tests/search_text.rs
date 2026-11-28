//! Text search reads its casefolded columns, and a page and its total come from one snapshot.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::any::Any;
use std::cmp::Reverse;
use std::panic::resume_unwind;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use std::{env, fs, process, thread};

use imagebank_core::{AnnotationChange, BankError, SearchQuery};
use rusqlite::{Connection, Row};

use entries::new_entry;
use support::{bank, owner, png};

const BANK_ROOT: &str = "data";
const INDEX_FILE: &str = "imagebank.db";
const EVIDENCE_KEEP: usize = 5;
const CAPTURE_MARK: &str = "imagebank-evidence.mark";
const CAPTURE_MARK_TEXT: &str = "written by search_text on a failed search";

#[test]
fn a_note_written_after_the_add_is_found_by_text_ignoring_case() {
    let (_directory, bank) = bank();
    let added = bank.add(png(8, 8, 1), &new_entry("octopus"), &owner()).unwrap();
    let change = AnnotationChange {
        note: Some("Blue CAT".to_owned()),
        ..AnnotationChange::default()
    };
    bank.annotate(added.id, &change, &owner()).unwrap();
    let query = SearchQuery {
        text: Some("blue cat".to_owned()),
        ..SearchQuery::default()
    };
    assert_eq!(bank.search(&query).unwrap().total, Some(1));
}

#[test]
fn a_page_holds_as_many_entries_as_its_total_under_a_concurrent_writer() {
    let (directory, bank) = bank();
    let bank = Arc::new(bank);
    let writer = Arc::clone(&bank);
    let writing = thread::spawn(move || {
        for index in 0..200 {
            let name = format!("entry-{index}");
            writer.add(png(8, 8, 1), &new_entry(&name), &owner()).unwrap();
        }
    });
    let query = SearchQuery {
        limit: 500,
        ..SearchQuery::default()
    };
    let mut failure = None;
    for _ in 0..300 {
        match bank.search(&query) {
            Ok(page) => assert_eq!(Some(u64::try_from(page.entries.len()).unwrap()), page.total),
            Err(error) => {
                failure = Some(error);
                break;
            }
        }
    }
    let writer_outcome = writing.join();
    match (failure, writer_outcome) {
        (None, Ok(())) => {}
        (None, Err(payload)) => resume_unwind(payload),
        (Some(error), Ok(())) => panic!("{}", keep_evidence(directory.path(), &error)),
        (Some(error), Err(payload)) => panic!(
            "{}\nthe writer also panicked: {}",
            keep_evidence(directory.path(), &error),
            panic_text(payload.as_ref())
        ),
    }
}

fn panic_text(payload: &(dyn Any + Send)) -> String {
    payload
        .downcast_ref::<&str>()
        .map(|text| (*text).to_owned())
        .or_else(|| payload.downcast_ref::<String>().cloned())
        .unwrap_or_else(|| "a panic without a message".to_owned())
}

fn keep_evidence(bank_directory: &Path, error: &BankError) -> String {
    let root = env::var_os("IMAGEBANK_EVIDENCE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("imagebank-evidence"),
        PathBuf::from,
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let kept = root.join(format!("{stamp}-{}", process::id()));
    let report = match copy_bank(bank_directory, &kept)
        .and_then(|()| mark_capture(&kept))
        .and_then(|()| inspect(&kept.join(BANK_ROOT).join(INDEX_FILE)))
    {
        Ok(report) => report,
        Err(reason) => format!("evidence capture failed: {reason}"),
    };
    let pruned = match prune(&root) {
        Ok(()) => String::new(),
        Err(reason) => format!("\nprune failed: {reason}"),
    };
    format!(
        "search failed: {error:?}\nkept bank directory: {}\n{report}{pruned}",
        kept.display()
    )
}

fn mark_capture(kept: &Path) -> Result<(), String> {
    fs::write(kept.join(CAPTURE_MARK), CAPTURE_MARK_TEXT).map_err(|error| error.to_string())
}

fn prune(root: &Path) -> Result<(), String> {
    let entries = fs::read_dir(root).map_err(|error| error.to_string())?;
    let mut captures: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| is_capture(path))
        .filter_map(|path| Some((fs::metadata(&path).ok()?.modified().ok()?, path)))
        .collect();
    captures.sort_by_key(|(modified, _)| Reverse(*modified));
    for (_, path) in captures.into_iter().skip(EVIDENCE_KEEP) {
        fs::remove_dir_all(path).map_err(|error| error.to_string())?;
    }
    Ok(())
}

fn is_capture(path: &Path) -> bool {
    path.file_name()
        .and_then(|name| name.to_str())
        .is_some_and(is_capture_name)
        && fs::symlink_metadata(path).is_ok_and(|meta| meta.is_dir())
        && path.join(BANK_ROOT).join(INDEX_FILE).is_file()
        && fs::read_to_string(path.join(CAPTURE_MARK)).is_ok_and(|text| text == CAPTURE_MARK_TEXT)
}

fn is_capture_name(name: &str) -> bool {
    name.split_once('-')
        .is_some_and(|(stamp, process)| is_digits(stamp) && is_digits(process))
}

fn is_digits(text: &str) -> bool {
    !text.is_empty() && text.bytes().all(|byte| byte.is_ascii_digit())
}

#[test]
fn a_shared_directory_keeps_its_foreign_entries_when_pruned() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path();
    let oldest = SystemTime::now() - Duration::from_secs(3600);
    let notes = root.join("notes");
    fs::create_dir(&notes).unwrap();
    fs::write(notes.join("todo.txt"), "keep").unwrap();
    fs::File::open(&notes)
        .unwrap()
        .set_modified(oldest - Duration::from_secs(10))
        .unwrap();
    let captures: Vec<PathBuf> = (0..7u64)
        .map(|index| root.join(format!("{}-{}", 1_000_000 + index, 4_000 + index)))
        .collect();
    for (index, capture) in captures.iter().enumerate() {
        fs::create_dir_all(capture.join(BANK_ROOT)).unwrap();
        fs::write(capture.join(BANK_ROOT).join(INDEX_FILE), b"").unwrap();
        fs::write(capture.join(CAPTURE_MARK), CAPTURE_MARK_TEXT).unwrap();
        let when = oldest + Duration::from_secs(u64::try_from(index).unwrap() * 10);
        fs::File::open(capture).unwrap().set_modified(when).unwrap();
    }
    prune(root).unwrap();
    assert!(notes.join("todo.txt").is_file());
    for capture in &captures[..2] {
        assert!(!capture.exists());
    }
    for capture in &captures[2..] {
        assert!(capture.exists());
    }
}

fn copy_bank(source: &Path, kept: &Path) -> Result<(), String> {
    fs::create_dir_all(kept).map_err(|error| error.to_string())?;
    for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let name = entry.file_name();
        if name.to_string_lossy().ends_with("-shm") {
            continue;
        }
        let target = kept.join(&name);
        if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
            copy_bank(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

fn inspect(database: &Path) -> Result<String, String> {
    let connection = Connection::open(database).map_err(|error| error.to_string())?;
    let integrity = query_rows(&connection, "PRAGMA integrity_check", |row| {
        row.get::<_, String>(0)
    })?;
    let odd_origins = query_rows(
        &connection,
        "SELECT id, typeof(origin), length(origin), hex(origin) FROM entry \
         WHERE origin IS NULL OR origin NOT IN ('captured', 'uploaded', 'imported')",
        |row| {
            Ok(format!(
                "id={} type={} length={} hex={}",
                row.get::<_, i64>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, i64>(2)?,
                row.get::<_, String>(3)?,
            ))
        },
    )?;
    Ok(format!(
        "integrity_check: {}\nrows with an unknown origin: {}",
        integrity.join("; "),
        if odd_origins.is_empty() {
            "none".to_owned()
        } else {
            odd_origins.join(" | ")
        }
    ))
}

fn query_rows<T>(
    connection: &Connection,
    sql: &str,
    map: impl FnMut(&Row<'_>) -> rusqlite::Result<T>,
) -> Result<Vec<T>, String> {
    let mut statement = connection.prepare(sql).map_err(|error| error.to_string())?;
    let rows = statement.query_map([], map).map_err(|error| error.to_string())?;
    rows.collect::<Result<_, _>>().map_err(|error| error.to_string())
}
