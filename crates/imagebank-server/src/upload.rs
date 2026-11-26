use std::path::Path;

use axum::body::Bytes;
use axum::extract::Multipart;
use imagebank_core::{AnnotationChange, BankError, EntryName, Generation, NewEntry, Origin, Slug};
use serde::Deserialize;

use crate::error::ApiError;

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct EntryForm {
    project: Slug,
    collection: Slug,
    name: Option<EntryName>,
    source_path: Option<String>,
    generation: Option<Generation>,
    #[serde(default)]
    annotation: AnnotationChange,
}

#[derive(Debug)]
pub(crate) struct Upload {
    pub(crate) bytes: Bytes,
    pub(crate) entry: NewEntry,
}

pub(crate) async fn read_upload(mut multipart: Multipart) -> Result<Upload, ApiError> {
    let mut image = None;
    let mut form = None;
    while let Some(field) = multipart.next_field().await? {
        let part = field.name().map(str::to_owned);
        match part.as_deref() {
            Some("image") => {
                let file_name = field.file_name().map(str::to_owned);
                image = Some((field.bytes().await?, file_name));
            }
            Some("entry") => {
                let text = field.text().await?;
                form = Some(serde_json::from_str::<EntryForm>(&text).map_err(ApiError::invalid)?);
            }
            Some(_) | None => {
                return Err(ApiError::invalid(
                    "the body holds a part other than `image` and `entry`",
                ));
            }
        }
    }
    let (bytes, file_name) = image.ok_or_else(|| ApiError::invalid("the `image` part is missing"))?;
    let form = form.ok_or_else(|| ApiError::invalid("the `entry` part is missing"))?;
    let name = match form.name {
        Some(name) => name,
        None => {
            NewEntry::name_from_file(file_name.as_deref().unwrap_or_default()).map_err(BankError::from)?
        }
    };
    Ok(Upload {
        bytes,
        entry: NewEntry {
            project: form.project,
            collection: form.collection,
            name,
            origin: Origin::Uploaded,
            source_path: form.source_path.map(|path| source_label(&path)),
            generation: form.generation,
            annotation: form.annotation,
        },
    })
}

fn source_label(text: &str) -> String {
    let path = Path::new(text);
    if path.is_absolute() {
        path.file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default()
    } else {
        text.to_owned()
    }
}
