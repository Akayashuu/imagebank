use std::path::Path;
use std::str::from_utf8;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::Multipart;
use axum::extract::multipart::Field;
use axum::http::HeaderMap;
use axum::http::header::CONTENT_LENGTH;
use imagebank_core::{
    AnnotationChange, BankError, EntryName, Generation, NewEntry, Origin, Slug, source_label,
};
use serde::Deserialize;
use tokio::time::timeout;

use crate::error::ApiError;
use crate::routes::MAX_BODY_BYTES;

mod assembly;

use assembly::PartAssembly;

const PROGRESS_WAIT: Duration = Duration::from_secs(10);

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

async fn next_part(multipart: &mut Multipart) -> Result<Option<Field<'_>>, ApiError> {
    match timeout(PROGRESS_WAIT, multipart.next_field()).await {
        Ok(field) => Ok(field?),
        Err(_elapsed) => Err(ApiError::Stalled),
    }
}

async fn part_bytes(mut field: Field<'_>, capacity_hint: Option<usize>) -> Result<Bytes, ApiError> {
    let mut assembly = PartAssembly::new(capacity_hint);
    loop {
        match timeout(PROGRESS_WAIT, field.chunk()).await {
            Ok(chunk) => match chunk? {
                Some(chunk) => assembly.push(chunk),
                None => return Ok(assembly.finish()),
            },
            Err(_elapsed) => return Err(ApiError::Stalled),
        }
    }
}

pub(crate) fn declared_body_length(headers: &HeaderMap) -> Option<usize> {
    headers
        .get(CONTENT_LENGTH)?
        .to_str()
        .ok()?
        .parse::<usize>()
        .ok()
        .map(|length| length.min(MAX_BODY_BYTES))
}

pub(crate) async fn read_upload(
    mut multipart: Multipart,
    declared_length: Option<usize>,
) -> Result<Upload, ApiError> {
    let mut image = None;
    let mut form = None;
    while let Some(field) = next_part(&mut multipart).await? {
        let part = field.name().map(str::to_owned);
        match part.as_deref() {
            Some("image") => {
                let file_name = field.file_name().map(str::to_owned);
                image = Some((part_bytes(field, declared_length).await?, file_name));
            }
            Some("entry") => {
                let raw = part_bytes(field, None).await?;
                let text = from_utf8(&raw).map_err(ApiError::malformed)?;
                form = Some(serde_json::from_str::<EntryForm>(text).map_err(ApiError::malformed)?);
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
            source_path: form.source_path.and_then(|path| source_label(Path::new(&path))),
            generation: form.generation,
            annotation: form.annotation,
        },
    })
}
