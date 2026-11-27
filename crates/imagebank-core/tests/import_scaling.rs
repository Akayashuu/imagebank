//! Importing a job's images stays linear in their count, with a bounded cost per image.

use std::fs;
use std::time::{Duration, Instant};

use imagebank_core::{Actor, Bank, ImportOptions, MAX_OPTIONS_BYTES, Slug};

#[path = "support/png.rs"]
mod png;

use png::png;

const CANONICAL_OVERHEAD: usize = 74;
const NOTES_BYTES: usize = MAX_OPTIONS_BYTES - CANONICAL_OVERHEAD - 4 * 1024;
const SMALL_IMAGES: usize = 250;
const LARGE_IMAGES: usize = 1000;
const LINEAR_GROWTH_LIMIT: f64 = 8.0;
const PER_IMAGE_CEILING: Duration = Duration::from_millis(10);

#[cfg(test)]
fn time_import(images: usize) -> Duration {
    let work = tempfile::tempdir().unwrap();
    let batch = work.path().join("import").join("batch");
    let images_dir = batch.join("images");
    fs::create_dir_all(&images_dir).unwrap();
    for index in 0..images {
        let salt = u8::try_from(index % 256).unwrap();
        fs::write(images_dir.join(format!("photo_{index:04}.png")), png(4, 4, salt)).unwrap();
    }
    let notes = "n".repeat(NOTES_BYTES);
    fs::write(
        batch.join("manifest.json"),
        format!(
            r#"{{"purpose":"pets","jobs":[{{"name":"photo","description":"a cat","candidates":["{notes}"],"output":"images"}}]}}"#
        ),
    )
    .unwrap();
    let bank = Bank::open(work.path().join("bank")).unwrap();
    let options = ImportOptions {
        project: "scale-proj".parse::<Slug>().unwrap(),
        generator: "pixellab".parse().unwrap(),
        dry_run: false,
    };
    let actor: Actor = "scale".parse().unwrap();
    let started = Instant::now();
    let report = bank
        .import(&work.path().join("import"), &options, &actor)
        .unwrap();
    let elapsed = started.elapsed();
    assert_eq!(report.added, u64::try_from(images).unwrap());
    elapsed
}

#[test]
fn import_time_grows_linearly_with_the_image_count() {
    let small = time_import(SMALL_IMAGES);
    let large = time_import(LARGE_IMAGES);
    let growth = large.as_secs_f64() / small.as_secs_f64();
    assert!(
        growth < LINEAR_GROWTH_LIMIT,
        "{LARGE_IMAGES} images took {large:?}, {growth:.1}x the {SMALL_IMAGES}-image time {small:?}"
    );
}

#[test]
fn import_costs_a_bounded_time_per_image() {
    let large = time_import(LARGE_IMAGES);
    let per_image = large / u32::try_from(LARGE_IMAGES).unwrap();
    assert!(
        per_image < PER_IMAGE_CEILING,
        "{per_image:?} per image over {LARGE_IMAGES} images, ceiling {PER_IMAGE_CEILING:?}"
    );
}
