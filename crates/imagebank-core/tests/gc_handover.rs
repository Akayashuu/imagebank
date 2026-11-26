//! A write waits a bounded time behind a sweep that removes blobs in batches.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use imagebank_core::Bank;

use entries::new_entry;
use support::{bank, owner, png};

const MAX_ADD_WAIT: Duration = Duration::from_secs(1);
const ADD_INTERVAL: Duration = Duration::from_millis(20);

#[cfg(test)]
fn plant_orphans(data: &Path, count: usize) {
    let shard = data.join("blobs").join("00");
    fs::create_dir_all(&shard).unwrap();
    let past = SystemTime::now().checked_sub(Duration::from_secs(7200)).unwrap();
    for index in 0..count {
        let path = shard.join(format!("{index:064x}.png"));
        fs::write(&path, b"stored").unwrap();
        fs::File::open(&path).unwrap().set_modified(past).unwrap();
    }
}

#[cfg(test)]
fn pictures() -> impl Iterator<Item = Vec<u8>> {
    (1..=250_u8).flat_map(|width| (1..=250_u8).map(move |height| png(width, height, 1)))
}

#[cfg(test)]
struct Waits {
    failures: usize,
    samples: Vec<Duration>,
}

#[cfg(test)]
impl Waits {
    fn percentile(&self, per_hundred: usize) -> Duration {
        let mut sorted = self.samples.clone();
        sorted.sort();
        let index = (sorted.len().saturating_mul(per_hundred) / 100).min(sorted.len().saturating_sub(1));
        sorted.get(index).copied().unwrap_or_default()
    }

    fn worst(&self) -> Duration {
        self.samples.iter().copied().max().unwrap_or_default()
    }
}

#[cfg(test)]
fn sweep_with_writes(orphans: usize) -> (usize, Waits, Duration) {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    plant_orphans(&data, orphans);
    let writer = Bank::open(&data).unwrap();
    let started = Instant::now();
    let sweep = thread::spawn(move || bank.collect_garbage());
    let mut waits = Waits {
        failures: 0,
        samples: Vec::new(),
    };
    let mut next_write = (0..).zip(pictures());
    while !sweep.is_finished() {
        let Some((index, picture)) = next_write.next() else {
            break;
        };
        let begun = Instant::now();
        let outcome = writer.add(picture, &new_entry(&format!("sweep-{index}")), &owner());
        waits.samples.push(begun.elapsed());
        if outcome.is_err() {
            waits.failures = waits.failures.saturating_add(1);
        }
        thread::sleep(ADD_INTERVAL);
    }
    let report = sweep.join().unwrap().unwrap();
    (
        usize::try_from(report.blobs_removed).unwrap(),
        waits,
        started.elapsed(),
    )
}

#[test]
fn a_write_waits_a_bounded_time_behind_a_sweep_of_many_batches() {
    let (removed, waits, _) = sweep_with_writes(30_000);
    assert_eq!(removed, 30_000);
    assert_eq!(waits.failures, 0);
    assert!(
        waits.worst() < MAX_ADD_WAIT,
        "worst write wait {:?}",
        waits.worst()
    );
}

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_writes_behind_a_200k_sweep() {
    let (removed, waits, elapsed) = sweep_with_writes(200_000);
    writeln!(
        io::stdout().lock(),
        "removed {removed} sweep {elapsed:?} writes {} failures {} p50 {:?} p95 {:?} max {:?}",
        waits.samples.len(),
        waits.failures,
        waits.percentile(50),
        waits.percentile(95),
        waits.worst(),
    )
    .unwrap();
}

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_a_200k_sweep_alone() {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    plant_orphans(&data, 200_000);
    let started = Instant::now();
    let report = bank.collect_garbage().unwrap();
    writeln!(
        io::stdout().lock(),
        "alone removed {} sweep {:?}",
        report.blobs_removed,
        started.elapsed(),
    )
    .unwrap();
}
