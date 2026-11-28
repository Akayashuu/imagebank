use std::ffi::OsString;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use tempfile::TempDir;

use super::{Bank, GARBAGE_BATCH_FILES, data_base};
use crate::annotation::AnnotationChange;
use crate::catalog::Catalog;
use crate::entry::{NewEntry, Origin};
use crate::error::{BankError, IndexAction, Refusal};
use crate::image::{ImageFormat, ImageHash, fixture};
use crate::lock::{lock_exclusive_within, lock_shared_within};
use crate::name::{Actor, Slug};
use serde_json::Value;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};

fn lock_is_free(bank: &Bank) {
    lock_exclusive_within(&bank.anchor, Duration::ZERO).unwrap();
}

fn age(path: &Path) {
    let past = SystemTime::now().checked_sub(Duration::from_secs(7200)).unwrap();
    fs::File::open(path).unwrap().set_modified(past).unwrap();
}

fn old_file(path: &Path, bytes: &[u8]) {
    fs::create_dir_all(path.parent().unwrap()).unwrap();
    fs::write(path, bytes).unwrap();
    age(path);
}

#[test]
fn the_sweep_frees_the_lock_before_every_batch() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    bank.between_batches = Some(lock_is_free);
    let shard = directory.path().join("data").join("blobs").join("00");
    for index in 0..=GARBAGE_BATCH_FILES {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let report = bank.collect_garbage().unwrap();
    assert_eq!(
        report.blobs_removed,
        u64::try_from(GARBAGE_BATCH_FILES + 1).unwrap()
    );
}

fn add_before_its_batch(bank: &Bank) {
    let bytes = fixture::png(8, 8, 3);
    let hash = ImageHash::of(&bytes);
    if bank
        .catalog
        .stored_among(&[&hash])
        .unwrap()
        .contains(hash.as_str())
    {
        return;
    }
    let entry = NewEntry {
        project: "enderbot".parse::<Slug>().unwrap(),
        collection: "pets".parse::<Slug>().unwrap(),
        name: "late".parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    };
    bank.add(bytes, &entry, &"owner".parse::<Actor>().unwrap())
        .unwrap();
    age(&bank.blobs.path(&hash, ImageFormat::Png));
}

#[test]
fn a_blob_referenced_after_the_walk_and_before_its_batch_is_kept() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    bank.between_batches = Some(add_before_its_batch);
    let bytes = fixture::png(8, 8, 3);
    let protected = bank.blobs.path(&ImageHash::of(&bytes), ImageFormat::Png);
    old_file(&protected, &bytes);
    let shard = directory.path().join("data").join("blobs").join("00");
    for index in 0..GARBAGE_BATCH_FILES {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let report = bank.collect_garbage().unwrap();
    assert_eq!(report.blobs_removed, u64::try_from(GARBAGE_BATCH_FILES).unwrap());
    assert!(protected.exists());
}

fn os(text: &str) -> OsString {
    OsString::from(text)
}

#[test]
fn an_absolute_home_gives_the_local_share_folder() {
    assert_eq!(
        data_base(None, Some(os("/home/someone"))),
        Some(PathBuf::from("/home/someone/.local/share"))
    );
}

#[test]
fn a_relative_home_gives_no_data_folder() {
    assert_eq!(data_base(None, Some(os("relative/home"))), None);
}

#[test]
fn an_absolute_xdg_data_home_wins_over_home() {
    assert_eq!(
        data_base(Some(os("/srv/data")), Some(os("/home/someone"))),
        Some(PathBuf::from("/srv/data"))
    );
}

#[test]
fn a_relative_xdg_data_home_falls_back_to_an_absolute_home() {
    assert_eq!(
        data_base(Some(os("relative/data")), Some(os("/home/someone"))),
        Some(PathBuf::from("/home/someone/.local/share"))
    );
}

static BATCHES_RUN: AtomicUsize = AtomicUsize::new(0);
static BATCHES_BEFORE_WRITE: AtomicUsize = AtomicUsize::new(usize::MAX);
static WRITER_GO: AtomicBool = AtomicBool::new(false);

fn queue_a_writer_behind_the_first_batch(bank: &Bank) {
    if BATCHES_RUN.fetch_add(1, Ordering::SeqCst) != 0 {
        return;
    }
    let holding = lock_exclusive_within(&bank.anchor, Duration::from_secs(5)).unwrap();
    WRITER_GO.store(true, Ordering::SeqCst);
    let started = Instant::now();
    while !bank.anchor.writers_waiting().unwrap() {
        assert!(started.elapsed() < Duration::from_secs(5), "no writer queued");
        thread::sleep(Duration::from_millis(1));
    }
    drop(holding);
}

#[test]
fn a_write_queued_behind_a_sweep_passes_within_two_batches() {
    BATCHES_RUN.store(0, Ordering::SeqCst);
    BATCHES_BEFORE_WRITE.store(usize::MAX, Ordering::SeqCst);
    WRITER_GO.store(false, Ordering::SeqCst);
    let directory = TempDir::new().unwrap();
    let data = directory.path().join("data");
    let mut bank = Bank::open(&data).unwrap();
    bank.between_batches = Some(queue_a_writer_behind_the_first_batch);
    let shard = data.join("blobs").join("00");
    let orphans = GARBAGE_BATCH_FILES * 100;
    for index in 0..orphans {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let writer_data = data.clone();
    let writer = thread::spawn(move || {
        while !WRITER_GO.load(Ordering::SeqCst) {
            thread::sleep(Duration::from_millis(1));
        }
        let writer = Bank::open(&writer_data).unwrap();
        writer
            .add(
                fixture::png(8, 8, 9),
                &entry_named("handover"),
                &"owner".parse::<Actor>().unwrap(),
            )
            .unwrap();
        BATCHES_BEFORE_WRITE.store(BATCHES_RUN.load(Ordering::SeqCst), Ordering::SeqCst);
    });
    let report = bank.collect_garbage().unwrap();
    writer.join().unwrap();
    assert_eq!(report.blobs_removed, u64::try_from(orphans).unwrap());
    let waited = BATCHES_BEFORE_WRITE.load(Ordering::SeqCst);
    assert!(waited <= 2, "the write waited through {waited} batches");
}

static LATE_ENTRIES: AtomicUsize = AtomicUsize::new(0);

fn entry_named(name: &str) -> NewEntry {
    NewEntry {
        project: "enderbot".parse::<Slug>().unwrap(),
        collection: "pets".parse::<Slug>().unwrap(),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: None,
        annotation: AnnotationChange::default(),
    }
}

fn add_during_export(bank: &Bank) {
    let late = LATE_ENTRIES.fetch_add(1, Ordering::SeqCst);
    bank.add(
        fixture::png(8, 8, 3),
        &entry_named(&format!("late-{late}")),
        &"owner".parse::<Actor>().unwrap(),
    )
    .unwrap();
}

#[test]
fn an_add_during_export_is_not_exported_and_skips_no_entry() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    let bytes = fixture::png(8, 8, 3);
    for index in 0..600 {
        bank.add(bytes.clone(), &entry_named(&format!("entry-{index:03}")), &owner)
            .unwrap();
    }
    bank.between_export_pages = Some(add_during_export);
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    let target = directory.path().join("out");
    let report = bank.export(&project, &collection, &target).unwrap();
    assert_eq!(report.images, 600);
    let manifest: Value = serde_json::from_slice(&fs::read(target.join("manifest.json")).unwrap()).unwrap();
    let mut names: Vec<&str> = manifest["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    let expected: Vec<String> = (0..600).map(|index| format!("entry-{index:03}")).collect();
    assert_eq!(names, expected);
}

fn swap_staging_for_link_to_outside(staging: &Path) {
    let outside = staging.with_file_name("outside");
    fs::remove_dir(staging).unwrap();
    fs::create_dir(&outside).unwrap();
    symlink(&outside, staging).unwrap();
}

#[test]
fn a_staging_folder_swapped_for_a_link_writes_nothing_outside() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    bank.add(fixture::png(8, 8, 3), &entry_named("octopus"), &owner)
        .unwrap();
    bank.after_staging_created = Some(swap_staging_for_link_to_outside);
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    let target = directory.path().join("out");
    let outcome = bank.export(&project, &collection, &target);
    assert!(outcome.is_err(), "export reported {outcome:?}");
    assert_eq!(fs::read_dir(directory.path().join("outside")).unwrap().count(), 0);
    assert!(!target.exists());
}

#[test]
fn a_root_replaced_between_its_check_and_its_open_takes_no_write() {
    let directory = TempDir::new().unwrap();
    let root = directory.path().join("data");
    let moved = directory.path().join("moved");
    let opened = Bank::open_checked(&root, |path| {
        fs::rename(path, &moved).unwrap();
        fs::create_dir(path).unwrap();
    });
    assert!(matches!(
        opened,
        Err(BankError::Refused {
            refusal: Refusal::Replaced,
            ..
        })
    ));
    assert!(!root.join("imagebank.db").exists());
    assert!(!root.join("blobs").exists());
}

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_export_paging_with_a_writer() {
    let directory = TempDir::new().unwrap();
    let data = directory.path().join("data");
    let bank = Bank::open(&data).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    let bytes = fixture::png(8, 8, 3);
    let seeding = Instant::now();
    for index in 0..100_000 {
        bank.add(bytes.clone(), &entry_named(&format!("entry-{index:06}")), &owner)
            .unwrap();
    }
    let seeded = seeding.elapsed();
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    let stop = Arc::new(AtomicBool::new(false));
    let writer_data = data.clone();
    let writer_stop = Arc::clone(&stop);
    let writer = thread::spawn(move || {
        let writer = Bank::open(&writer_data).unwrap();
        let mut written = 0_usize;
        while !writer_stop.load(Ordering::SeqCst) {
            writer
                .add(
                    fixture::png(8, 8, 5),
                    &entry_named(&format!("live-{written}")),
                    &"owner".parse::<Actor>().unwrap(),
                )
                .unwrap();
            written += 1;
        }
        written
    });
    let wal = data.join("imagebank.db-wal");
    let sampling_stop = Arc::new(AtomicBool::new(false));
    let sampler_stop = Arc::clone(&sampling_stop);
    let sampler = thread::spawn(move || {
        let mut peak = 0_u64;
        while !sampler_stop.load(Ordering::SeqCst) {
            if let Ok(metadata) = fs::metadata(&wal) {
                peak = peak.max(metadata.len());
            }
            thread::sleep(Duration::from_millis(1));
        }
        peak
    });
    let paging = Instant::now();
    let mut read = 0_usize;
    bank.catalog
        .snapshot(IndexAction::Read, |connection| {
            Catalog::for_each_collection_entry(connection, &project, &collection, |_| {
                read += 1;
                Ok(())
            })
        })
        .unwrap();
    let paged = paging.elapsed();
    stop.store(true, Ordering::SeqCst);
    let written = writer.join().unwrap();
    sampling_stop.store(true, Ordering::SeqCst);
    let wal_peak = sampler.join().unwrap();
    writeln!(
        io::stdout().lock(),
        "seeded 100000 in {seeded:?}, paged {read} rows in {paged:?}, writer added {written}, wal peak {wal_peak} bytes"
    )
    .unwrap();
}

fn plant_link_at_target(target: &Path) {
    let outside = target.with_file_name("outside.txt");
    fs::write(&outside, b"kept").unwrap();
    symlink(&outside, target).unwrap();
}

#[test]
fn a_link_planted_at_the_target_before_publish_is_left_alone() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    bank.add(fixture::png(8, 8, 3), &entry_named("octopus"), &owner)
        .unwrap();
    bank.before_publish = Some(plant_link_at_target);
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    let target = directory.path().join("out");
    let outcome = bank.export(&project, &collection, &target);
    assert!(outcome.is_err(), "export reported {outcome:?}");
    assert_eq!(
        fs::read_link(&target).unwrap(),
        directory.path().join("outside.txt")
    );
    assert_eq!(fs::read(directory.path().join("outside.txt")).unwrap(), b"kept");
    let leftovers = fs::read_dir(directory.path())
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".imagebank-export-")
        })
        .count();
    assert_eq!(leftovers, 0);
}

fn plant_empty_directory_at_target(target: &Path) {
    fs::create_dir(target).unwrap();
}

#[test]
fn an_empty_directory_planted_at_the_target_before_publish_is_not_replaced() {
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    bank.add(fixture::png(8, 8, 3), &entry_named("octopus"), &owner)
        .unwrap();
    bank.before_publish = Some(plant_empty_directory_at_target);
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    let target = directory.path().join("out");
    let outcome = bank.export(&project, &collection, &target);
    assert!(outcome.is_err(), "export reported {outcome:?}");
    assert_eq!(fs::read_dir(&target).unwrap().count(), 0);
    let leftovers = fs::read_dir(directory.path())
        .unwrap()
        .filter(|entry| {
            entry
                .as_ref()
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".imagebank-export-")
        })
        .count();
    assert_eq!(leftovers, 0);
}

#[test]
fn a_sweep_waits_out_a_writer_holding_the_anchor_for_twelve_seconds() {
    let directory = TempDir::new().unwrap();
    let data = directory.path().join("data");
    let bank = Bank::open(&data).unwrap();
    let shard = data.join("blobs").join("00");
    for index in 0..3 {
        old_file(&shard.join(format!("{index:064x}.png")), b"stored");
    }
    let writer = lock_shared_within(&bank.anchor, Duration::ZERO).unwrap();
    let release = thread::spawn(move || {
        thread::sleep(Duration::from_secs(12));
        drop(writer);
    });
    let report = bank.collect_garbage().unwrap();
    release.join().unwrap();
    assert_eq!(report.blobs_removed, 3);
}

static EXPORT_ROWS: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());
static EXPORT_WRITTEN: AtomicUsize = AtomicUsize::new(0);

fn record_export_row(row: usize) {
    EXPORT_ROWS
        .lock()
        .unwrap()
        .push((row, EXPORT_WRITTEN.load(Ordering::SeqCst)));
}

fn count_export_write() {
    EXPORT_WRITTEN.fetch_add(1, Ordering::SeqCst);
}

#[test]
fn each_entry_is_written_as_the_query_yields_it() {
    EXPORT_ROWS.lock().unwrap().clear();
    EXPORT_WRITTEN.store(0, Ordering::SeqCst);
    let directory = TempDir::new().unwrap();
    let mut bank = Bank::open(directory.path().join("data")).unwrap();
    let owner = "owner".parse::<Actor>().unwrap();
    let bytes = fixture::png(8, 8, 3);
    for index in 0..5 {
        bank.add(bytes.clone(), &entry_named(&format!("entry-{index:03}")), &owner)
            .unwrap();
    }
    bank.before_export_row = Some(record_export_row);
    bank.after_export_write = Some(count_export_write);
    let project = "enderbot".parse::<Slug>().unwrap();
    let collection = "pets".parse::<Slug>().unwrap();
    bank.export(&project, &collection, &directory.path().join("out"))
        .unwrap();
    let rows = EXPORT_ROWS.lock().unwrap().clone();
    assert_eq!(rows.len(), 5);
    for (row, written) in rows {
        assert_eq!(written, row - 1, "row {row} seen with {written} files written");
    }
}
