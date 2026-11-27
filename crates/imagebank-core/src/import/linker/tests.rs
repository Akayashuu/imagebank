use super::*;
use std::fs;
use std::os::unix::fs::symlink;
use std::time::{Duration, Instant};

trait Linked {
    fn linked(self) -> Option<Generation>;
}

impl Linked for Linking {
    fn linked(self) -> Option<Generation> {
        match self {
            Linking::Linked(generation) => Some(generation.into_generation()),
            Linking::Unlinked | Linking::Refused(_) => None,
        }
    }
}

fn manifest(text: &str) -> Manifest {
    Manifest::parse(text).unwrap()
}

fn pixellab() -> Slug {
    "pixellab".parse().unwrap()
}

#[test]
fn a_manifest_reached_through_a_linked_folder_is_refused() {
    let directory = tempfile::tempdir().unwrap();
    let root = directory.path().join("root");
    let outside = directory.path().join("outside");
    fs::create_dir_all(&root).unwrap();
    fs::create_dir_all(&outside).unwrap();
    fs::write(outside.join("manifest.json"), "{}").unwrap();
    symlink(&outside, root.join("batch")).unwrap();
    let held = crate::HeldRoot::open(&root).unwrap();
    let outcome = Manifest::load(&Tree::new(&held, Path::new("")), Path::new("batch/manifest.json"));
    assert!(matches!(outcome, Err(ManifestError::File(_))));
}

#[test]
fn an_exact_path_wins_over_a_name_match() {
    let batch = manifest(
        r#"{"api":{"model_name":"generate_image_new"},"jobs":[
            {"name":"casino_a","description":"wrong one","seed":1},
            {"name":"other","description":"purple dice pet","seed":11,"size":256,
             "output":"sources/concepts/casino_a.png"}]}"#,
    );
    let generation = batch
        .generation(
            "sources/concepts/casino_a.png",
            &pixellab(),
            &mut Redaction::default(),
        )
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("purple dice pet"));
    assert_eq!(generation.seed, Some(11));
    assert_eq!(generation.size, Some(256));
    assert_eq!(generation.model.as_deref(), Some("generate_image_new"));
}

#[test]
fn frames_link_to_the_job_owning_their_folder() {
    let batch = manifest(
        r#"{"steps":[{"jobs":[
            {"name":"walk","description":"walk cycle","output":"sources/anim"},
            {"name":"walk_north","description":"north walk","output":"sources/anim/north"}]}]}"#,
    );
    let generation = batch
        .generation(
            "sources/anim/north/frame_0.png",
            &pixellab(),
            &mut Redaction::default(),
        )
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("north walk"));
}

#[test]
fn a_folder_reference_must_be_an_ancestor_of_the_image() {
    let wrong =
        manifest(r#"{"jobs":[{"name":"walk","description":"wrong folder","output":"x/sources/anim"}]}"#);
    assert!(
        wrong
            .generation("sources/anim/f.png", &pixellab(), &mut Redaction::default(),)
            .unwrap()
            .linked()
            .is_none()
    );
    let right =
        manifest(r#"{"jobs":[{"name":"walk","description":"right folder","output":"./sources/anim/"}]}"#);
    let generation = right
        .generation("sources/anim/north/f.png", &pixellab(), &mut Redaction::default())
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("right folder"));
}

#[test]
fn a_secret_shaped_key_at_the_cut_is_not_printed_in_the_reason() {
    let secret = "sk_live_SECRETKEY1234567890";
    let mut text = String::from("{}");
    for level in (1..=17).rev() {
        let key = if level == 17 { secret } else { "k" };
        text = format!("{{\"{key}\":{text}}}");
    }
    let reasons = manifest(&text).unlinkable();
    assert_eq!(reasons.len(), 1);
    assert!(reasons[0].contains("is nested deeper than 16 levels"));
    assert!(!reasons[0].contains("SECRET"), "{}", reasons[0]);
    assert!(reasons[0].contains(&"/?".repeat(17)), "{}", reasons[0]);
}

#[test]
fn an_animation_job_gives_its_action_as_prompt() {
    let batch = manifest(
        r#"{"jobs":[{"name":"eating","action":"munches a fish","source":"sources/animations/eating/"}]}"#,
    );
    let generation = batch
        .generation(
            "sources/animations/eating/f000.png",
            &pixellab(),
            &mut Redaction::default(),
        )
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("munches a fish"));
}

#[test]
fn a_job_named_after_the_stem_is_the_last_resort() {
    let batch = manifest(r#"{"jobs":[{"name":"hero","prompt":"a knight"}]}"#);
    let generation = batch
        .generation("out/hero.png", &pixellab(), &mut Redaction::default())
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("a knight"));
    assert!(
        batch
            .generation("out/villain.png", &pixellab(), &mut Redaction::default())
            .unwrap()
            .linked()
            .is_none()
    );
}

#[test]
fn secrets_never_reach_options_or_metadata() {
    let batch = manifest(
        r#"{"purpose":"pets","api_key":"k","api":{"token":"t"},
            "jobs":[{"name":"hero","prompt":"x","auth":{"password":"p"}}]}"#,
    );
    let mut findings = Redaction::default();
    let generation = batch
        .generation("hero.png", &pixellab(), &mut findings)
        .unwrap()
        .linked()
        .unwrap();
    let metadata = batch.metadata(&mut findings);
    assert!(
        !Value::Object((*generation.options).clone())
            .to_string()
            .contains("password")
    );
    assert!(!Value::Object(metadata).to_string().contains("api_key"));
    assert_eq!(batch.purpose(&mut findings), "pets");
    assert!(findings.dropped > 0);
}

fn notes_job(count: usize) -> String {
    let notes: Vec<String> = (0..count).map(|index| format!("note {index}")).collect();
    serde_json::json!({
        "jobs": [{
            "name": "walk",
            "description": "walk cycle",
            "output": "sources/anim",
            "notes": notes,
        }]
    })
    .to_string()
}

#[test]
fn five_hundred_images_of_one_large_job_resolve_within_an_absolute_120_ms_bound() {
    let batch = manifest(&notes_job(100_000));
    let started = Instant::now();
    let mut findings = Redaction::default();
    for index in 0..500 {
        let generation = batch
            .generation(
                &format!("sources/anim/frame_{index}.png"),
                &pixellab(),
                &mut findings,
            )
            .unwrap()
            .linked()
            .unwrap();
        assert_eq!(generation.prompt.as_deref(), Some("walk cycle"));
        assert!(!generation.options.contains_key("notes"));
    }
    assert!(
        started.elapsed() < Duration::from_millis(120),
        "500 images of one job took {:?}",
        started.elapsed()
    );
    assert_eq!(findings.dropped, 500);
}

#[test]
fn a_manifest_with_more_values_than_the_budget_is_refused_while_it_is_read() {
    let values = vec!["0"; locations::MAX_MANIFEST_VALUES].join(",");
    let text = format!("{{\"jobs\":[{values}]}}");
    assert!(matches!(
        Manifest::parse(&text),
        Err(ManifestError::Budget(LocationBudget::Values))
    ));
}

#[test]
fn a_manifest_with_more_job_locations_than_the_budget_is_refused() {
    let jobs = vec!["{}"; locations::MAX_LOCATION_NODES].join(",");
    let text = format!("{{\"jobs\":[{jobs}]}}");
    assert!(matches!(
        Manifest::parse(&text),
        Err(ManifestError::Budget(LocationBudget::Nodes))
    ));
}

#[test]
fn a_manifest_text_past_the_byte_cap_is_refused_by_parse() {
    let text = format!(
        "{{}}{}",
        " ".repeat(usize::try_from(MAX_MANIFEST_BYTES).unwrap_or(usize::MAX) + 1)
    );
    assert!(matches!(Manifest::parse(&text), Err(ManifestError::TooLarge)));
}

#[test]
fn a_linked_generation_carries_the_scrubbed_prompt() {
    let batch = manifest(
        r#"{"jobs":[{"name":"fox","description":"a fox sk-LEAKTOKEN123456789 at dusk","output":"sources/fox.png"}]}"#,
    );
    let generation = batch
        .generation("sources/fox.png", &pixellab(), &mut Redaction::default())
        .unwrap()
        .linked()
        .unwrap();
    assert_eq!(generation.prompt.as_deref(), Some("a fox [redacted] at dusk"));
}

fn job_scrubs_while(run: impl FnOnce()) -> usize {
    JOB_SCRUBS.with(|count| count.set(0));
    run();
    JOB_SCRUBS.with(Cell::get)
}

#[test]
fn listing_refused_jobs_reuses_the_scrubbed_job_of_each_position() {
    let text = r#"{"jobs":[{"name":"fox","description":"a fox at dusk","output":"sources/fox.png"}]}"#;
    let linked_alone = job_scrubs_while(|| {
        manifest(text)
            .generation("sources/fox.png", &pixellab(), &mut Redaction::default())
            .unwrap();
    });
    let listed_then_linked = job_scrubs_while(|| {
        let batch = manifest(text);
        assert_eq!(batch.refused_jobs(), Vec::<String>::new());
        batch
            .generation("sources/fox.png", &pixellab(), &mut Redaction::default())
            .unwrap();
    });
    assert_eq!(linked_alone, 1);
    assert_eq!(listed_then_linked, 1);
}
