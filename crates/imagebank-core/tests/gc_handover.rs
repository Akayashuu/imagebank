//! Writers keep making progress while a sweep removes blobs in batches.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::env;
use std::fs;
use std::io::{self, Write};
use std::path::Path;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime};

use imagebank_core::Bank;

use entries::new_entry;
use support::{bank, owner, png};

const WRITE_LATENCY_BOUND: Duration = Duration::from_secs(2);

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
fn pictures(salt: u8) -> impl Iterator<Item = Vec<u8>> {
    (1..=250_u8).flat_map(move |width| (1..=250_u8).map(move |height| png(width, height, salt)))
}

#[cfg(test)]
struct Run {
    removed: usize,
    failures: usize,
    samples: Vec<Duration>,
    elapsed: Duration,
}

#[cfg(test)]
impl Run {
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
fn sweep_with_writers(orphans: usize, writers: u8) -> Run {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    plant_orphans(&data, orphans);
    let done = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let sweep = thread::spawn(move || bank.collect_garbage());
    let handles: Vec<_> = (0..writers)
        .map(|salt| {
            let data = data.clone();
            let done = Arc::clone(&done);
            thread::spawn(move || {
                let writer = Bank::open(&data).unwrap();
                let mut samples = Vec::new();
                let mut failures = 0_usize;
                for (index, picture) in (0_usize..).zip(pictures(salt)) {
                    if done.load(Ordering::Acquire) {
                        break;
                    }
                    let begun = Instant::now();
                    let outcome = writer.add(picture, &new_entry(&format!("sweep-{salt}-{index}")), &owner());
                    samples.push(begun.elapsed());
                    if outcome.is_err() {
                        failures = failures.saturating_add(1);
                    }
                }
                (samples, failures)
            })
        })
        .collect();
    let report = sweep.join().unwrap();
    let elapsed = started.elapsed();
    done.store(true, Ordering::Release);
    let mut samples = Vec::new();
    let mut failures = 0_usize;
    for handle in handles {
        let (writer_samples, writer_failures) = handle.join().unwrap();
        samples.extend(writer_samples);
        failures = failures.saturating_add(writer_failures);
    }
    let removed = usize::try_from(report.unwrap().blobs_removed).unwrap();
    Run {
        removed,
        failures,
        samples,
        elapsed,
    }
}

#[test]
fn five_writers_keep_writing_behind_a_sweep_of_many_batches() {
    let run = sweep_with_writers(30_000, 5);
    assert_eq!(run.removed, 30_000);
    assert_eq!(run.failures, 0);
    assert!(
        run.worst() < WRITE_LATENCY_BOUND,
        "worst write wait {:?}",
        run.worst()
    );
}

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_three_writers_behind_a_200k_sweep() {
    report_run(3, &sweep_with_writers(200_000, 3));
}

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_five_writers_behind_a_200k_sweep() {
    report_run(5, &sweep_with_writers(200_000, 5));
}

#[cfg(test)]
fn report_run(writers: u8, run: &Run) {
    writeln!(
        io::stdout().lock(),
        "writers {writers} removed {} sweep {:?} writes {} failures {} p50 {:?} p95 {:?} max {:?}",
        run.removed,
        run.elapsed,
        run.samples.len(),
        run.failures,
        run.percentile(50),
        run.percentile(95),
        run.worst(),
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

#[test]
#[ignore = "measurement: run with --release --ignored --nocapture"]
fn measure_peak_rss_of_a_sweep_of_one_shard() {
    let count = env::var("IMAGEBANK_MEASURE_ORPHANS")
        .ok()
        .and_then(|value| value.parse::<usize>().ok())
        .unwrap_or(100_000);
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    plant_orphans(&data, count);
    let started = Instant::now();
    let report = bank.collect_garbage().unwrap();
    let peak = fs::read_to_string("/proc/self/status")
        .unwrap()
        .lines()
        .find(|line| line.starts_with("VmHWM"))
        .unwrap_or_default()
        .to_owned();
    writeln!(
        io::stdout().lock(),
        "orphans {count} removed {} sweep {:?} {peak}",
        report.blobs_removed,
        started.elapsed(),
    )
    .unwrap();
}
