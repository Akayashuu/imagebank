use imagebank_core::{AnnotationChange, Generation, NewEntry, Origin};

use crate::support::slug;

#[cfg(test)]
pub(crate) fn new_entry(name: &str) -> NewEntry {
    NewEntry {
        project: slug("enderbot"),
        collection: slug("pets"),
        name: name.parse().unwrap(),
        origin: Origin::Uploaded,
        source_path: None,
        generation: Some(Generation {
            prompt: Some(format!("a purple {name}")),
            seed: Some(7),
            ..Generation::by(slug("pixellab"))
        }),
        annotation: AnnotationChange::default(),
    }
}
