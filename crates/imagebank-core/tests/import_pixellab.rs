//! A manifest in the pixellab generator's shape keeps its structured fields and no secret.

use std::fs;

use imagebank_core::{ImportOptions, SearchQuery};

mod support;

use support::{bank, owner, png, slug};

const MANIFEST: &str = r#"{
  "batch": "2026-10-04-arctic-fox",
  "date": "2026-10-04",
  "purpose": "arctic fox idle",
  "tool": {"skill": ".claude/skills/pixellab-pro", "script": "batch.mjs"},
  "tier": 1,
  "client": "pixellab-client",
  "client_version": "1.2.0",
  "api": {"endpoint": "wss://api.example.invalid/generate", "model_name": "generate_image_new", "tier": 1},
  "runs": {"1": "seeds at 256"},
  "jobs": [{
    "name": "fox",
    "description": "arctic fox idle",
    "seed": 37,
    "size": 128,
    "output": "fox.png",
    "source": "https://user:hunter2@example.com/fox128",
    "style": {"color_palette": true, "outline": "selective"},
    "no_background": true,
    "grid": [2, 2],
    "kept": 1,
    "style_image": "sources/fox_style.png",
    "first_frame": "fox_a.png",
    "last_frame": "fox_b.png",
    "frame_count": 8,
    "text_guidance_scale": 7,
    "candidates": ["a.png", "b.png"],
    "window": {"x": 1, "y": 2, "size": 64},
    "postprocess": "ghp_POSTLEAK1234",
    "endpoint": "wss://api.example.invalid/job",
    "run": 3,
    "mask": {"x": 3, "y": 4},
    "first": 0,
    "last": 7,
    "frames": 8,
    "frames_rendered": 8,
    "delay_ms": 120,
    "kind": "idle",
    "method": "pixellab",
    "candidate_grid": [2, 2],
    "post_processing": "outline",
    "enhance_prompt": "a fox",
    "shipped_to": "assets/public/pets/arctic_fox",
    "notes": "Authorization: Bearer ghp_NOTELEAK1234"
  }]
}"#;

#[test]
fn a_pixellab_manifest_keeps_its_structured_fields_and_no_secret() {
    let (directory, bank) = bank();
    let incoming = directory.path().join("incoming");
    let batch = incoming.join("2026-10-04-arctic-fox");
    fs::create_dir_all(&batch).unwrap();
    fs::write(batch.join("fox.png"), png(8, 8, 51)).unwrap();
    fs::write(batch.join("manifest.json"), MANIFEST).unwrap();
    let options = ImportOptions {
        project: slug("enderbot"),
        generator: slug("pixellab"),
        dry_run: false,
    };
    bank.import(&incoming, &options, &owner()).unwrap();

    let entries = bank.search(&SearchQuery::default()).unwrap().entries;
    let generation = entries.into_iter().find_map(|entry| entry.generation).unwrap();
    for key in [
        "output",
        "source",
        "style",
        "no_background",
        "grid",
        "kept",
        "style_image",
        "first_frame",
        "last_frame",
        "frame_count",
        "text_guidance_scale",
        "candidates",
        "window",
        "postprocess",
        "mask",
        "first",
        "last",
        "frames",
        "frames_rendered",
        "delay_ms",
        "kind",
        "method",
        "candidate_grid",
        "post_processing",
    ] {
        assert!(generation.options.contains_key(key), "{key} dropped");
    }
    for point in ["window", "mask"] {
        let object = generation.options.get(point).unwrap().to_string();
        assert!(object.contains("\"x\""), "{point}.x dropped: {object}");
        assert!(object.contains("\"y\""), "{point}.y dropped: {object}");
    }
    let style = generation.options.get("style").unwrap().to_string();
    assert!(style.contains("color_palette"), "{style}");

    let collection = bank.collections(&slug("enderbot")).unwrap();
    let metadata = collection.first().unwrap().metadata.clone();
    for key in ["date", "batch", "tier", "client", "client_version"] {
        assert!(metadata.contains_key(key), "{key} dropped");
    }

    for key in ["endpoint", "run", "enhance_prompt", "shipped_to", "note", "notes"] {
        assert!(!generation.options.contains_key(key), "{key} kept");
    }
    assert!(!metadata.contains_key("api"), "api kept");
    assert!(!metadata.contains_key("tool"), "an emptied tool was stored");
    let everything = format!(
        "{}{}",
        serde_json::Value::Object((*generation.options).clone()),
        serde_json::Value::Object(metadata)
    );
    for dropped in ["wss://", "hunter2", "LEAK"] {
        assert!(!everything.contains(dropped), "{dropped} kept");
    }
}
