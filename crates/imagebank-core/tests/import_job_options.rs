//! A job whose options are too large is refused as a whole, and a job within the cap imports all its images.
use std::fs;
use std::path::PathBuf;
use std::time::{Duration, Instant};

use imagebank_core::{Actor, Bank, ImportFailure, ImportOptions, ImportReport, SearchQuery, Slug};

#[path = "support/png.rs"]
mod png;

use png::png;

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
fn one_job_with_notes(notes_bytes: usize, images: usize) -> Fixture {
    let fixture = fixture();
    let batch = fixture.import.join("batch");
    let images_dir = batch.join("images");
    fs::create_dir_all(&images_dir).unwrap();
    for index in 0..images {
        let salt = u8::try_from(index % 256).unwrap();
        fs::write(images_dir.join(format!("photo_{index:04}.png")), png(4, 4, salt)).unwrap();
    }
    let notes = "n".repeat(notes_bytes);
    let manifest = format!(
        r#"{{"purpose":"pets","jobs":[{{"name":"photo","description":"a cat","candidates":["{notes}"],"output":"images"}}]}}"#
    );
    fs::write(batch.join("manifest.json"), manifest).unwrap();
    fixture
}

#[test]
fn a_job_just_over_the_options_cap_is_refused_and_every_skipped_image_is_named() {
    let fixture = one_job_with_notes(64 * 1024 + 1, 3);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    assert_eq!(report.added, 0);
    let refusals: Vec<_> = report
        .failures
        .iter()
        .filter(|failure| failure.reason.contains("the job at "))
        .collect();
    let mut named: Vec<String> = refusals
        .iter()
        .filter(|failure| is_named_image(failure))
        .map(|failure| failure.path.file_name().unwrap().to_string_lossy().into_owned())
        .collect();
    named.sort();
    assert_eq!(
        named,
        ["photo_0000.png", "photo_0001.png", "photo_0002.png"],
        "{:?}",
        report.failures
    );
    assert!(
        refusals[0].reason.contains("above the limit of 65536 bytes"),
        "{:?}",
        refusals[0]
    );
}

#[test]
fn a_refused_job_names_at_most_one_hundred_images_and_then_one_summary_line_with_the_count() {
    let fixture = one_job_with_notes(64 * 1024 + 1, 105);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    let listed = report
        .failures
        .iter()
        .filter(|failure| is_named_image(failure))
        .count();
    assert_eq!(listed, 100, "{:?}", report.failures.len());
    let summaries: Vec<_> = report
        .failures
        .iter()
        .filter(|failure| failure.reason.contains("5 more images"))
        .collect();
    assert_eq!(summaries.len(), 1, "{:?}", report.failures);
    assert_eq!(report.failures.len(), 102, "{:?}", report.failures);
}

#[test]
fn a_job_at_the_options_cap_imports_all_its_images_within_the_time_bound() {
    let fixture = one_job_with_notes(60 * 1024, 1000);
    let started = Instant::now();
    let report = import(&fixture);
    let elapsed = started.elapsed();
    assert_eq!(report.added, 1000, "{:?}", report.failures);
    assert!(elapsed < Duration::from_secs(60), "took {elapsed:?}");
}

#[test]
fn a_job_whose_canonical_options_are_exactly_at_the_cap_is_accepted() {
    let fixture = one_job_with_notes(65_462, 3);
    let report = import(&fixture);
    assert_eq!(report.added, 3, "{:?}", report.failures);
    assert_eq!(stored_count(&fixture.bank), 3);
    assert!(
        report
            .failures
            .iter()
            .all(|failure| !failure.reason.contains("options")),
        "{:?}",
        report.failures
    );
}

#[test]
fn a_job_whose_canonical_options_are_one_byte_over_the_cap_is_refused() {
    let fixture = one_job_with_notes(65_463, 3);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0, "{report:?}");
    assert_eq!(report.added, 0);
    assert!(
        report
            .failures
            .iter()
            .any(|failure| failure.reason.contains("options of 65537 bytes")),
        "{:?}",
        report.failures
    );
}

#[cfg(test)]
fn refused_batches(batches: usize, images: usize) -> Fixture {
    let fixture = fixture();
    let notes = "n".repeat(64 * 1024 + 1);
    let manifest = format!(
        r#"{{"purpose":"pets","jobs":[{{"name":"photo","description":"a cat","candidates":["{notes}"],"output":"images"}}]}}"#
    );
    for batch_index in 0..batches {
        let batch = fixture.import.join(format!("batch_{batch_index:04}"));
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

#[test]
fn two_hundred_refused_jobs_name_at_most_a_hundred_lines_per_import_and_count_the_rest() {
    let fixture = refused_batches(200, 100);
    let report = import(&fixture);
    assert_eq!(stored_count(&fixture.bank), 0);
    let named_images = report
        .failures
        .iter()
        .filter(|failure| is_named_image(failure))
        .count();
    assert_eq!(named_images, 100, "{:?}", report.failures.len());
    let named_jobs = report
        .failures
        .iter()
        .filter(|failure| {
            failure.path.ends_with("manifest.json") && failure.reason.starts_with("the job at ")
        })
        .count();
    assert_eq!(named_jobs, 100, "{:?}", report.failures.len());
    let summaries: Vec<&str> = report
        .failures
        .iter()
        .map(|failure| failure.reason.as_str())
        .filter(|reason| reason.starts_with(char::is_numeric))
        .collect();
    assert!(
        summaries
            .iter()
            .any(|reason| reason.starts_with("19900 more images")),
        "{summaries:?}"
    );
    assert!(
        summaries.iter().any(|reason| reason.starts_with("100 more job")),
        "{summaries:?}"
    );
    assert_eq!(report.failures.len(), 202, "{:?}", report.failures.len());
}

fn is_named_image(failure: &ImportFailure) -> bool {
    failure.path.to_string_lossy().contains("photo_") && !failure.reason.starts_with(char::is_numeric)
}
