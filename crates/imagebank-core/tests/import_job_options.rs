//! A job whose options are over the cap is refused whole, and the failure budget bounds every refusal kind.

use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::symlink;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use imagebank_core::{Actor, Bank, ImportOptions, ImportReport, MAX_OPTIONS_BYTES, SearchQuery, Slug};

#[path = "support/png.rs"]
mod png;

use png::png;

const MAX_LISTED: usize = 1000;
const CANONICAL_OVERHEAD: usize = 74;
const NOTES_AT_CAP: usize = MAX_OPTIONS_BYTES - CANONICAL_OVERHEAD;

#[cfg(test)]
struct Fixture {
    _work: tempfile::TempDir,
    import: PathBuf,
    bank: Bank,
}

#[cfg(test)]
fn fixture() -> Fixture {
    let work = tempfile::tempdir().unwrap();
    let import = work.path().join("import");
    fs::create_dir_all(&import).unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    Fixture {
        _work: work,
        import,
        bank,
    }
}

#[cfg(test)]
fn import(fixture: &Fixture) -> ImportReport {
    let options = ImportOptions {
        project: "opt-proj".parse::<Slug>().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "opt".parse().unwrap();
    fixture.bank.import(&fixture.import, &options, &actor).unwrap()
}

#[cfg(test)]
fn stored_count(bank: &Bank) -> usize {
    bank.search(&SearchQuery::default()).unwrap().entries.len()
}

#[cfg(test)]
#[derive(Clone, Copy)]
enum Pixels {
    Distinct,
    Shared,
}

#[cfg(test)]
impl Pixels {
    fn salt(self, index: usize) -> u8 {
        match self {
            Self::Distinct => u8::try_from(index % 256).unwrap(),
            Self::Shared => 0,
        }
    }
}

#[cfg(test)]
fn one_job_with_notes(notes_bytes: usize, images: usize) -> Fixture {
    one_job_of(notes_bytes, images, Pixels::Distinct)
}

#[cfg(test)]
fn one_job_of(notes_bytes: usize, images: usize, pixels: Pixels) -> Fixture {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    let images_dir = batch.join("images");
    fs::create_dir_all(&images_dir).unwrap();
    for index in 0..images {
        let salt = pixels.salt(index);
        fs::write(images_dir.join(format!("photo_{index:04}.png")), png(4, 4, salt)).unwrap();
    }
    fs::write(batch.join("manifest.json"), manifest_with_notes(notes_bytes)).unwrap();
    fixture
}

#[cfg(test)]
fn manifest_with_notes(notes_bytes: usize) -> String {
    let notes = "n".repeat(notes_bytes);
    format!(
        r#"{{"purpose":"pets","jobs":[{{"name":"photo","description":"a cat","candidates":["{notes}"],"output":"images"}}]}}"#
    )
}

#[cfg(test)]
fn refused_batches(batches: usize, images: usize) -> Fixture {
    let fixture = fixture();
    let manifest = manifest_with_notes(MAX_OPTIONS_BYTES - CANONICAL_OVERHEAD + 1);
    for batch_index in 0..batches {
        let batch = fixture.import.join(format!("batch_{batch_index:05}"));
        let images_dir = batch.join("images");
        fs::create_dir_all(&images_dir).unwrap();
        for index in 0..images {
            let salt = u8::try_from(index % 256).unwrap();
            fs::write(images_dir.join(format!("photo_{index:04}.png")), png(4, 4, salt)).unwrap();
        }
        fs::write(batch.join("manifest.json"), &manifest).unwrap();
    }
    fixture
}

#[cfg(test)]
fn assert_capped(report: &ImportReport, total: usize) {
    assert_eq!(
        report.failures().len(),
        MAX_LISTED.min(total),
        "{:?}",
        report.failures().len()
    );
    assert_eq!(
        report.failures_omitted,
        u64::try_from(total.saturating_sub(MAX_LISTED)).unwrap()
    );
    assert_ne!(report.failures().len(), 0);
}

#[test]
fn a_job_just_over_the_options_cap_is_refused_and_every_skipped_image_is_named() {
    let fixture = one_job_with_notes(NOTES_AT_CAP + 1, 3);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    assert_eq!(report.added, 0);
    let mut named: Vec<String> = report
        .failures()
        .iter()
        .filter(|failure| failure.path.to_string_lossy().contains("photo_"))
        .map(|failure| failure.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    named.sort();
    assert_eq!(
        named,
        ["photo_0000.png", "photo_0001.png", "photo_0002.png"],
        "{:?}",
        report.failures()
    );
    assert!(
        report.failures()[0]
            .reason
            .contains(&format!("above the limit of {MAX_OPTIONS_BYTES} bytes")),
        "{:?}",
        report.failures()[0]
    );
}

#[test]
fn a_job_at_the_options_cap_imports_all_its_images_under_a_fifteen_second_smoke_bound() {
    let fixture = one_job_of(NOTES_AT_CAP - 4 * 1024, 1000, Pixels::Shared);
    let started = Instant::now();
    let report = import(&fixture);
    let elapsed = started.elapsed();
    assert_eq!(report.added, 1000, "{:?}", report.failures());
    assert!(elapsed < Duration::from_secs(15), "took {elapsed:?}");
}

#[test]
fn a_job_whose_canonical_options_are_exactly_at_the_cap_is_accepted() {
    let fixture = one_job_with_notes(NOTES_AT_CAP, 3);
    let report = import(&fixture);
    assert_eq!(report.added, 3, "{:?}", report.failures());
    assert_eq!(stored_count(&fixture.bank), 3);
    assert!(
        report
            .failures()
            .iter()
            .all(|failure| !failure.reason.contains("options")),
        "{:?}",
        report.failures()
    );
}

#[test]
fn a_job_whose_canonical_options_are_one_byte_over_the_cap_is_refused() {
    let fixture = one_job_with_notes(NOTES_AT_CAP + 1, 3);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    assert_eq!(report.added, 0);
    let over = MAX_OPTIONS_BYTES + 1;
    assert!(
        report
            .failures()
            .iter()
            .any(|failure| failure.reason.contains(&format!("options of {over} bytes"))),
        "{:?}",
        report.failures()
    );
}

#[test]
fn a_refused_job_past_the_budget_lists_one_thousand_lines_and_counts_the_rest() {
    let fixture = one_job_with_notes(MAX_OPTIONS_BYTES, 1100);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    assert_capped(&report, 1101);
}

#[test]
fn two_hundred_refused_jobs_of_a_hundred_images_stay_within_one_budget_per_import() {
    let fixture = refused_batches(200, 100);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    assert_capped(&report, 200 * 101);
}

#[test]
fn ten_thousand_symlinks_and_ten_thousand_invalid_manifests_give_a_bounded_report() {
    let fixture = fixture();
    for index in 0..10_000 {
        symlink(
            format!("missing_{index:05}"),
            fixture.import.join(format!("link_{index:05}")),
        )
        .unwrap();
    }
    for index in 0..10_000 {
        let batch = fixture.import.join(format!("batch_{index:05}"));
        fs::create_dir_all(&batch).unwrap();
        fs::write(batch.join("photo_0000.png"), png(4, 4, 0)).unwrap();
        fs::write(batch.join("manifest.json"), "{not json").unwrap();
    }
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    assert_capped(&report, 20_000);
}

#[test]
fn distinct_reasons_past_the_budget_give_one_thousand_lines_and_no_more() {
    let fixture = fixture();
    let batches = 1_100;
    for index in 0..batches {
        let images = fixture.import.join(format!("batch_{index:05}")).join("images");
        fs::create_dir_all(&images).unwrap();
        fs::write(images.join("photo_0000.png"), png(4, 4, 0)).unwrap();
        fs::write(
            images.with_file_name("manifest.json"),
            manifest_with_notes(NOTES_AT_CAP + 1 + index),
        )
        .unwrap();
    }
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    let listed_reasons: HashSet<&str> = report
        .failures()
        .iter()
        .map(|failure| failure.reason.as_str())
        .collect();
    assert_eq!(
        listed_reasons.len(),
        MAX_LISTED / 2,
        "{:?}",
        report.failures().len()
    );
    assert_capped(&report, 2 * batches);
}

#[test]
fn ten_thousand_corrupt_pngs_give_one_thousand_lines_and_count_the_rest() {
    let fixture = fixture();
    let batch = fixture.import.join("corrupt");
    fs::create_dir_all(&batch).unwrap();
    for index in 0..10_000 {
        fs::write(batch.join(format!("photo_{index:05}.png")), b"not a png").unwrap();
    }
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    assert_capped(&report, 10_000);
}

#[test]
fn every_kind_of_failure_at_once_stays_within_one_budget_per_import() {
    let fixture = fixture();
    for index in 0..700 {
        symlink(
            format!("missing_{index:04}"),
            fixture.import.join(format!("link_{index:04}")),
        )
        .unwrap();
    }
    fs::write(fixture.import.join("stray.png"), png(4, 4, 1)).unwrap();
    for index in 0..300 {
        let batch = fixture.import.join(format!("broken_manifest_{index:04}"));
        fs::create_dir_all(&batch).unwrap();
        fs::write(batch.join("photo_0000.png"), png(4, 4, 2)).unwrap();
        fs::write(batch.join("manifest.json"), "{not json").unwrap();
    }
    let unreadable = fixture.import.join("unreadable");
    fs::create_dir_all(&unreadable).unwrap();
    fs::write(unreadable.join("broken.png"), b"not a png").unwrap();
    let refused = fixture.import.join("refused");
    fs::create_dir_all(refused.join("images")).unwrap();
    fs::write(refused.join("images").join("photo_0000.png"), png(4, 4, 3)).unwrap();
    fs::write(
        refused.join("manifest.json"),
        manifest_with_notes(MAX_OPTIONS_BYTES),
    )
    .unwrap();
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    assert_capped(&report, 700 + 1 + 300 + 1 + 2);
}
