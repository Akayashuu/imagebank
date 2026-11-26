//! Peak memory of an export of one collection, measured on request.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::time::Instant;

use entries::new_entry;
use support::{bank, owner, png, slug};

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_export_peak_rss() {
    let count = env::var("IMAGEBANK_MEASURE_ENTRIES")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(20_000);
    let (directory, bank) = bank();
    let owner = owner();
    let bytes = png(8, 8, 3);
    for index in 0..count {
        bank.add(bytes.clone(), &new_entry(&format!("entry-{index:06}")), &owner)
            .unwrap();
    }
    let project = slug("enderbot");
    let collection = slug("pets");
    fs::write("/proc/self/clear_refs", "5").unwrap();
    let started = Instant::now();
    let report = bank
        .export(&project, &collection, &directory.path().join("out"))
        .unwrap();
    let elapsed = started.elapsed();
    let peak = fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|line| line.starts_with("VmHWM"))
        .unwrap_or_default()
        .to_owned();
    writeln!(
        io::stdout().lock(),
        "entries {count} exported {} export {elapsed:?} {peak}",
        report.images
    )
    .unwrap();
}
