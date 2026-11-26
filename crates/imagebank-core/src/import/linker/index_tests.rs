use std::iter;

use serde_json::{Map, Value};

use super::Manifest;
use crate::image::ImageFormat;

type Job = Map<String, Value>;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Rank {
    Name,
    Folder,
    FileName,
    Path,
}

const REFERENCES: [&str; 27] = [
    "hero",
    "hero.png",
    "sources/concepts/casino_a.png",
    "./sources/anim",
    "sources/anim/",
    "x/sources/anim",
    "sources/anim/north",
    "north",
    "a/b/c",
    "b/c.png",
    "c.webp",
    "",
    " ",
    "./",
    "a//b",
    "anim/north/frame_0.png",
    "é/a.png",
    "sources",
    "Z",
    "b",
    "/a",
    "x//a",
    "anim",
    "a/b",
    "hero.jpg",
    "sources/anim/north/frame_0.png",
    "north/",
];

const PATH_PARTS: [&str; 11] = [
    "sources", "anim", "north", "a", "b", "c", "x", "hero", "é", "concepts", "sources",
];

const FILE_NAMES: [&str; 7] = ["hero.png", "frame_0.png", "c.png", "a.webp", "b", "hero", "a"];

const KEYS: [&str; 6] = ["output", "source", "name", "action", "image", "refs"];

struct Lcg(u64);

impl Lcg {
    fn below(&mut self, bound: usize) -> usize {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let modulus = u64::try_from(bound).unwrap();
        usize::try_from((self.0 >> 33).rem_euclid(modulus)).unwrap()
    }

    fn pick<'a>(&mut self, items: &[&'a str]) -> &'a str {
        items[self.below(items.len())]
    }
}

fn fixture(seed: u64) -> String {
    let mut random = Lcg(seed);
    let mut jobs: Vec<Value> = Vec::new();
    for position in 0..150 {
        let mut job = Map::new();
        job.insert(
            "name".to_owned(),
            Value::String(random.pick(&PATH_PARTS).to_owned()),
        );
        for key in KEYS.iter().skip(1) {
            match random.below(4) {
                0 => {}
                1 => {
                    job.insert(
                        (*key).to_owned(),
                        Value::String(random.pick(&REFERENCES).to_owned()),
                    );
                }
                2 => {
                    let items = (0..=random.below(3))
                        .map(|_| Value::String(random.pick(&REFERENCES).to_owned()))
                        .chain(iter::once(Value::Number(7.into())))
                        .collect();
                    job.insert((*key).to_owned(), Value::Array(items));
                }
                _ => {
                    job.insert(
                        (*key).to_owned(),
                        serde_json::json!({"inner": random.pick(&REFERENCES)}),
                    );
                }
            }
        }
        job.insert("seed".to_owned(), Value::from(position));
        if position % 4 == 0 {
            job.insert(
                "children".to_owned(),
                Value::Array(vec![Value::Object(job.clone())]),
            );
        }
        jobs.push(Value::Object(job));
    }
    serde_json::json!({
        "purpose": "pets",
        "api": {"model_name": "generate_image"},
        "steps": [{"jobs": jobs}],
    })
    .to_string()
}

fn image_paths(seed: u64) -> Vec<String> {
    let mut random = Lcg(seed ^ 0x9e37_79b9);
    (0..600)
        .map(|_| {
            let depth = random.below(5);
            let mut parts: Vec<&str> = (0..depth).map(|_| random.pick(&PATH_PARTS)).collect();
            parts.push(random.pick(&FILE_NAMES));
            parts.join("/")
        })
        .collect()
}

fn collect_objects(value: &Value, into: &mut Vec<Job>) {
    match value {
        Value::Object(object) => {
            into.push(object.clone());
            for nested in object.values() {
                collect_objects(nested, into);
            }
        }
        Value::Array(items) => {
            for item in items {
                collect_objects(item, into);
            }
        }
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) => {}
    }
}

fn linear_jobs(text: &str) -> Vec<Job> {
    let Value::Object(root) = serde_json::from_str(text).unwrap() else {
        return Vec::new();
    };
    let mut jobs = Vec::new();
    for value in root.values() {
        collect_objects(value, &mut jobs);
    }
    jobs
}

fn linear_job_for<'a>(jobs: &'a [Job], relative_path: &str) -> Option<&'a Job> {
    let file_name = relative_path.rsplit('/').next().unwrap_or(relative_path);
    let stem = file_name.rsplit_once('.').map_or(file_name, |(stem, _)| stem);
    let mut best: Option<((Rank, usize), &Job)> = None;
    for job in jobs {
        if let Some(score) = linear_score(job, relative_path, file_name, stem)
            && best.is_none_or(|(held, _)| score > held)
        {
            best = Some((score, job));
        }
    }
    best.map(|(_, job)| job)
}

fn linear_own_strings(job: &Job) -> impl Iterator<Item = &str> {
    job.values().flat_map(|value| match value {
        Value::String(text) => vec![text.as_str()],
        Value::Array(items) => items.iter().filter_map(Value::as_str).collect(),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::Object(_) => Vec::new(),
    })
}

fn linear_score(job: &Job, relative_path: &str, file_name: &str, stem: &str) -> Option<(Rank, usize)> {
    let mut best = None;
    for reference in linear_own_strings(job) {
        let reference = reference.trim().trim_start_matches("./");
        let found = if reference == relative_path || reference.ends_with(&format!("/{relative_path}")) {
            Some(Rank::Path)
        } else if reference == file_name || relative_path.ends_with(&format!("/{reference}")) {
            Some(Rank::FileName)
        } else if !ImageFormat::has_image_extension(reference)
            && linear_contains_folder(relative_path, reference)
        {
            Some(Rank::Folder)
        } else {
            None
        };
        if let Some(rank) = found {
            best = best.max(Some((rank, reference.len())));
        }
    }
    let named = job.get("name").and_then(Value::as_str) == Some(stem);
    best.or_else(|| named.then_some((Rank::Name, stem.len())))
}

fn linear_contains_folder(relative_path: &str, reference: &str) -> bool {
    let folder = reference.trim_end_matches('/');
    let Some((mut ancestor, _)) = relative_path.rsplit_once('/') else {
        return false;
    };
    if folder.is_empty() {
        return false;
    }
    loop {
        if folder == ancestor || folder.ends_with(&format!("/{ancestor}")) {
            return true;
        }
        match ancestor.rsplit_once('/') {
            Some((parent, _)) => ancestor = parent,
            None => return false,
        }
    }
}

#[test]
fn the_index_picks_the_job_the_linear_scan_picks() {
    let mut matched = 0_usize;
    let mut total = 0_usize;
    for seed in 1..=8 {
        let text = fixture(seed);
        let manifest = Manifest::parse(&text).unwrap();
        let jobs = linear_jobs(&text);
        for path in image_paths(seed) {
            let expected = linear_job_for(&jobs, &path).cloned();
            let actual = manifest.job_for(&path).unwrap().cloned();
            assert_eq!(actual, expected, "{path}, fixture seed {seed}");
            total = total.saturating_add(1);
            if expected.is_some() {
                matched = matched.saturating_add(1);
            }
        }
    }
    assert!(matched > total / 2, "{matched} of {total} paths matched a job");
}

fn dense_jobs(seed: u64, count: usize) -> Vec<(String, Option<&'static str>)> {
    let mut random = Lcg(seed ^ 0x5bd1_e995);
    let mut jobs: Vec<(String, Option<&'static str>)> = Vec::with_capacity(count);
    for _ in 0..count {
        let reference = if !jobs.is_empty() && random.below(8) == 0 {
            let earlier = random.below(jobs.len());
            jobs[earlier].0.clone()
        } else {
            let depth = random.below(4);
            let mut parts: Vec<&str> = (0..depth).map(|_| random.pick(&PATH_PARTS)).collect();
            parts.push(random.pick(&FILE_NAMES));
            let mut text = parts.join("/");
            match random.below(10) {
                0 => text.insert_str(0, "./"),
                1 => text.push('/'),
                2 => text.clear(),
                _ => {}
            }
            text
        };
        let name = (random.below(5) == 0).then(|| random.pick(&FILE_NAMES));
        jobs.push((reference, name));
    }
    jobs
}

fn dense_manifest(jobs: &[(String, Option<&str>)]) -> String {
    let objects = jobs
        .iter()
        .map(|(reference, name)| {
            let mut job = Map::new();
            job.insert("output".to_owned(), Value::String(reference.clone()));
            if let Some(name) = name {
                job.insert("name".to_owned(), Value::String((*name).to_owned()));
            }
            Value::Object(job)
        })
        .collect();
    let mut root = Map::new();
    root.insert("jobs".to_owned(), Value::Array(objects));
    Value::Object(root).to_string()
}

fn dense_paths(seed: u64, count: usize) -> Vec<String> {
    let mut random = Lcg(seed ^ 0x1b87_3593);
    (0..count)
        .map(|_| {
            let depth = random.below(4);
            let mut parts: Vec<&str> = (0..depth).map(|_| random.pick(&PATH_PARTS)).collect();
            parts.push(random.pick(&FILE_NAMES));
            parts.join("/")
        })
        .collect()
}

#[test]
fn a_dense_manifest_picks_the_job_the_linear_scan_picks() {
    let mut lookups = 0_usize;
    for seed in 1..=6 {
        let jobs = dense_jobs(seed, 1500);
        let text = dense_manifest(&jobs);
        let manifest = Manifest::parse(&text).unwrap();
        let linear = linear_jobs(&text);
        for path in dense_paths(seed, 4000) {
            let expected = linear_job_for(&linear, &path).cloned();
            let actual = manifest.job_for(&path).unwrap().cloned();
            assert_eq!(actual, expected, "{path}, dense seed {seed}");
            lookups = lookups.saturating_add(1);
        }
    }
    assert_eq!(lookups, 24_000);
}

#[test]
fn ten_thousand_frames_link_to_their_own_job_among_two_thousand() {
    let jobs: Vec<String> = (0..2000)
        .map(|position| {
            format!(
                r#"{{"name":"job_{position}","description":"prompt {position}","output":"sources/concepts/job_{position}"}}"#
            )
        })
        .collect();
    let text = format!(r#"{{"api":{{"model_name":"m"}},"jobs":[{}]}}"#, jobs.join(","));
    let manifest = Manifest::parse(&text).unwrap();
    for position in 0..2000 {
        for frame in 0..5 {
            let path = format!("sources/concepts/job_{position}/frame_{frame}.png");
            let job = manifest.job_for(&path).unwrap().unwrap();
            assert_eq!(job.get("name"), Some(&Value::String(format!("job_{position}"))));
        }
    }
}

#[test]
fn a_reference_deeper_than_the_cap_takes_no_index_keys() {
    let deep = vec!["a"; 2000].join("/");
    let text = format!(r#"{{"jobs":[{{"output":"{deep}"}}]}}"#);
    let manifest = Manifest::parse(&text).unwrap();
    assert_eq!(manifest.index.owned_text_bytes(), 0);
    assert_eq!(manifest.unlinkable().len(), 1);
    assert!(manifest.job_for(&format!("{deep}/frame.png")).unwrap().is_none());
}

#[test]
fn a_reference_at_the_cap_still_links_its_images() {
    let reference = vec!["a"; 33].join("/");
    let text =
        format!(r#"{{"api":{{"model_name":"m"}},"jobs":[{{"name":"capped","output":"{reference}"}}]}}"#);
    let manifest = Manifest::parse(&text).unwrap();
    assert_eq!(manifest.unlinkable(), Vec::<String>::new());
    let job = manifest
        .job_for(&format!("{reference}/frame.png"))
        .unwrap()
        .unwrap();
    assert_eq!(job.get("name"), Some(&Value::String("capped".to_owned())));
}

#[test]
fn the_index_owns_no_more_text_than_the_references_hold() {
    let references: Vec<String> = (0..6)
        .map(|index| vec![format!("{index}{}", "p".repeat(200)); 33].join("/"))
        .collect();
    let text = format!(
        r#"{{"jobs":[{{"refs":{}}}]}}"#,
        serde_json::to_string(&references).unwrap()
    );
    let manifest = Manifest::parse(&text).unwrap();
    let total: usize = references.iter().map(String::len).sum();
    assert!(
        manifest.index.owned_text_bytes() <= 2 * total,
        "{} owned bytes for {total} bytes of references",
        manifest.index.owned_text_bytes()
    );
}

#[test]
fn the_job_locations_keep_no_more_key_text_than_the_cap_allows() {
    let key = "k".repeat(2048);
    let mut text = String::from(r#"{"jobs":"#);
    let link = format!(r#"{{"{key}":"#);
    for _ in 1..120 {
        text.push_str(&link);
    }
    text.push_str(r#"{"name":"deep"}"#);
    text.push_str(&"}".repeat(120));
    let manifest = Manifest::parse(&text).unwrap();
    assert!(
        manifest.location_bytes() <= 64 * 1024,
        "{} bytes of job locations",
        manifest.location_bytes()
    );
}

fn nested_job(levels: usize) -> String {
    let mut text = String::from(r#"{"j":"#);
    for _ in 0..levels {
        text.push_str(r#"{"n":"#);
    }
    text.push_str(r#"{"name":"deep"}"#);
    for _ in 0..=levels {
        text.push('}');
    }
    text
}

#[test]
fn a_job_at_the_depth_cap_still_links_its_images() {
    let manifest = Manifest::parse(&nested_job(15)).unwrap();
    assert!(manifest.job_for("deep.png").unwrap().is_some());
    assert_eq!(manifest.unlinkable(), Vec::<String>::new());
}

#[test]
fn an_object_past_the_depth_cap_is_reported_with_its_pointer_and_not_linked() {
    let manifest = Manifest::parse(&nested_job(16)).unwrap();
    assert!(manifest.job_for("deep.png").unwrap().is_none());
    let reasons = manifest.unlinkable();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains(&format!("/j{}", "/n".repeat(16))));
    assert!(reasons[0].contains("nested deeper than 16 levels"));
}
