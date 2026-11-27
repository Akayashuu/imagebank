//! Writers keep making progress while a sweep removes blobs in batches.

#[path = "support/entries.rs"]
mod entries;
mod support;

use std::cmp::Reverse;
use std::env;
use std::fs;
use std::io::{self, Write};
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use imagebank_core::Bank;
use rustix::fs::{major, minor};
use tempfile::TempDir;

use entries::new_entry;
use support::{bank, owner, png};

const WRITE_LATENCY_BOUND: Duration = Duration::from_secs(2);
const EVIDENCE_KEEP: usize = 5;
const SAMPLE_EVERY: Duration = Duration::from_millis(5);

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
struct Sample {
    salt: u8,
    began: Duration,
    waited: Duration,
}

#[cfg(test)]
struct Hold {
    pid: String,
    began: Duration,
    held: Duration,
}

#[cfg(test)]
struct Run {
    removed: usize,
    failures: usize,
    samples: Vec<Sample>,
    holds: Vec<Hold>,
    elapsed: Duration,
    data: PathBuf,
    _directory: TempDir,
}

#[cfg(test)]
impl Run {
    fn percentile(&self, per_hundred: usize) -> Duration {
        let mut sorted: Vec<Duration> = self.samples.iter().map(|write| write.waited).collect();
        sorted.sort();
        let index = (sorted.len().saturating_mul(per_hundred) / 100).min(sorted.len().saturating_sub(1));
        sorted.get(index).copied().unwrap_or_default()
    }

    fn slowest(&self) -> Option<&Sample> {
        self.samples.iter().max_by_key(|write| write.waited)
    }

    fn worst(&self) -> Duration {
        self.slowest().map(|write| write.waited).unwrap_or_default()
    }
}

#[cfg(test)]
fn sweep_with_writers(orphans: usize, writers: u8) -> Run {
    let (directory, bank) = bank();
    let data = directory.path().join("data");
    plant_orphans(&data, orphans);
    let done = Arc::new(AtomicBool::new(false));
    let started = Instant::now();
    let monitor = {
        let data = data.clone();
        let done = Arc::clone(&done);
        thread::spawn(move || sample_holds(&data, started, &done))
    };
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
                    let waited = begun.elapsed();
                    samples.push(Sample {
                        salt,
                        began: begun.duration_since(started),
                        waited,
                    });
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
    let holds = monitor.join().unwrap();
    let removed = usize::try_from(report.unwrap().blobs_removed).unwrap();
    Run {
        removed,
        failures,
        samples,
        holds,
        elapsed,
        data,
        _directory: directory,
    }
}

#[cfg(test)]
fn sample_holds(data: &Path, started: Instant, done: &AtomicBool) -> Vec<Hold> {
    let mut holds = Vec::new();
    let mut open: Option<(String, Duration)> = None;
    while !done.load(Ordering::Acquire) {
        let now = started.elapsed();
        let holder = exclusive_holder(data);
        match open.take() {
            None => open = holder.map(|pid| (pid, now)),
            Some((pid, began)) if holder.is_some() => open = Some((pid, began)),
            Some((pid, began)) => holds.push(Hold {
                pid,
                began,
                held: now.saturating_sub(began),
            }),
        }
        thread::sleep(SAMPLE_EVERY);
    }
    if let Some((pid, began)) = open {
        holds.push(Hold {
            pid,
            began,
            held: started.elapsed().saturating_sub(began),
        });
    }
    holds
}

#[cfg(test)]
fn exclusive_holder(data: &Path) -> Option<String> {
    let metadata = fs::metadata(data).ok()?;
    let place = format!(
        "{:02x}:{:02x}:{}",
        major(metadata.dev()),
        minor(metadata.dev()),
        metadata.ino()
    );
    let table = fs::read_to_string("/proc/locks").ok()?;
    table.lines().find_map(|line| {
        let fields: Vec<&str> = line.split_whitespace().collect();
        match fields.as_slice() {
            [_, _, _, "WRITE", pid, found, ..] if *found == place => Some((*pid).to_owned()),
            _ => None,
        }
    })
}

#[cfg(test)]
fn evidence(run: &Run) -> String {
    let slowest = run.slowest().map_or_else(
        || "no write completed".to_owned(),
        |write| {
            format!(
                "slowest write: writer {} began {:?} and waited {:?}",
                write.salt, write.began, write.waited
            )
        },
    );
    let overlapping = run
        .slowest()
        .map(|write| overlapping_holds(&run.holds, write))
        .unwrap_or_default();
    format!(
        "{slowest}\n{overlapping}\nsweep elapsed {:?}, failures {}\n{}",
        run.elapsed,
        run.failures,
        keep_evidence(&run.data)
    )
}

#[cfg(test)]
fn overlapping_holds(holds: &[Hold], write: &Sample) -> String {
    let wait_ends = write.began.saturating_add(write.waited);
    let found: Vec<String> = holds
        .iter()
        .enumerate()
        .filter(|(_, hold)| hold.began < wait_ends && write.began < hold.began.saturating_add(hold.held))
        .map(|(index, hold)| {
            format!(
                "exclusive hold {} by pid {} began {:?} held {:?}",
                index.saturating_add(1),
                hold.pid,
                hold.began,
                hold.held
            )
        })
        .collect();
    if found.is_empty() {
        "no exclusive hold overlapped that write".to_owned()
    } else {
        format!("overlapping: {}", found.join("; "))
    }
}

#[cfg(test)]
fn keep_evidence(data: &Path) -> String {
    let root = env::var_os("IMAGEBANK_EVIDENCE_DIR").map_or_else(
        || PathBuf::from(env!("CARGO_TARGET_TMPDIR")).join("gc-evidence"),
        PathBuf::from,
    );
    let stamp = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_millis());
    let kept = root.join(format!("{stamp}-{}", process::id()));
    let copied = match copy_tree(data, &kept) {
        Ok(()) => kept.display().to_string(),
        Err(reason) => format!("copy failed: {reason}"),
    };
    let pruned = match prune(&root) {
        Ok(()) => String::new(),
        Err(reason) => format!(" (prune failed: {reason})"),
    };
    format!("kept bank directory: {copied}{pruned}")
}

#[cfg(test)]
fn prune(root: &Path) -> Result<(), String> {
    let entries = fs::read_dir(root).map_err(|error| error.to_string())?;
    let mut captures: Vec<(SystemTime, PathBuf)> = entries
        .filter_map(Result::ok)
        .filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .filter_map(|entry| Some((entry.metadata().ok()?.modified().ok()?, entry.path())))
        .collect();
    captures.sort_by_key(|(modified, _)| Reverse(*modified));
    for (_, path) in captures.into_iter().skip(EVIDENCE_KEEP) {
        fs::remove_dir_all(path).map_err(|error| error.to_string())?;
    }
    Ok(())
}

#[cfg(test)]
fn copy_tree(source: &Path, kept: &Path) -> Result<(), String> {
    fs::create_dir_all(kept).map_err(|error| error.to_string())?;
    for entry in fs::read_dir(source).map_err(|error| error.to_string())? {
        let entry = entry.map_err(|error| error.to_string())?;
        let target = kept.join(entry.file_name());
        if entry.file_type().map_err(|error| error.to_string())?.is_dir() {
            copy_tree(&entry.path(), &target)?;
        } else {
            fs::copy(entry.path(), target).map_err(|error| error.to_string())?;
        }
    }
    Ok(())
}

#[test]
fn five_writers_keep_writing_behind_a_sweep_of_many_batches() {
    let run = sweep_with_writers(30_000, 5);
    assert_eq!(run.removed, 30_000, "{}", evidence(&run));
    assert_eq!(run.failures, 0, "{}", evidence(&run));
    assert!(
        run.worst() < WRITE_LATENCY_BOUND,
        "worst write wait {:?}\n{}",
        run.worst(),
        evidence(&run)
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
