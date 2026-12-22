use std::path::Path;
use std::str::from_utf8;
use std::time::Duration;

use axum::body::Bytes;
use axum::extract::Multipart;
use axum::extract::multipart::Field;
use imagebank_core::{
    AnnotationChange, BankError, EntryName, Generation, NewEntry, Origin, Slug, source_label,
};
use serde::Deserialize;
use tokio::sync::OwnedSemaphorePermit;
use tokio::time::timeout;

use crate::error::ApiError;
use crate::progress::{BodyBudget, BodyBudgetExceeded, Prepayment};

mod assembly;

use assembly::{Part, PartAssembly};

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
    footprint: usize,
    prepaid: Option<OwnedSemaphorePermit>,
}

impl Upload {
    pub(crate) fn charged(
        &mut self,
        bodies: &BodyBudget,
    ) -> Result<OwnedSemaphorePermit, BodyBudgetExceeded> {
        let prepaid = self.prepaid.take();
        let already = prepaid.as_ref().map_or(0, OwnedSemaphorePermit::num_permits);
        let mut held = bodies.charge(self.footprint.saturating_sub(already))?;
        if let Some(prepaid) = prepaid {
            held.merge(prepaid);
        }
        Ok(held)
    }
}

async fn next_part(multipart: &mut Multipart) -> Result<Option<Field<'_>>, ApiError> {
    match timeout(PROGRESS_WAIT, multipart.next_field()).await {
        Ok(field) => Ok(field?),
        Err(_elapsed) => Err(ApiError::Stalled),
    }
}

async fn received_part(mut field: Field<'_>, mut assembly: PartAssembly) -> Result<Part, ApiError> {
    loop {
        match timeout(PROGRESS_WAIT, field.chunk()).await {
            Ok(chunk) => match chunk? {
                Some(chunk) => assembly.push(chunk),
                None => {
                    return assembly.finish().map_err(|_over_budget| ApiError::BodyBudget);
                }
            },
            Err(_elapsed) => return Err(ApiError::Stalled),
        }
    }
}

fn entry_form(text: &str) -> Result<EntryForm, ApiError> {
    let mut json = serde_json::Deserializer::from_str(text);
    let form = serde_path_to_error::deserialize(&mut json).map_err(|error| ApiError::misfit(&error))?;
    json.end().map_err(ApiError::malformed)?;
    Ok(form)
}

pub(crate) async fn read_upload(
    mut multipart: Multipart,
    declared_length: Option<usize>,
    prepayment: Option<Prepayment>,
) -> Result<Upload, ApiError> {
    let mut image = None;
    let mut form = None;
    while let Some(field) = next_part(&mut multipart).await? {
        let part = field.name().map(str::to_owned);
        match part.as_deref() {
            Some("image") => {
                let file_name = field.file_name().map(str::to_owned);
                let assembly = PartAssembly::new(declared_length, prepayment.clone());
                let mut received = received_part(field, assembly).await?;
                if let Some((earlier, _)) = image.take() {
                    received.keep_prepaid_of(earlier);
                }
                image = Some((received, file_name));
            }
            Some("entry") => {
                let raw = received_part(field, PartAssembly::new(None, None)).await?;
                let text = from_utf8(&raw.bytes).map_err(ApiError::malformed)?;
                form = Some(entry_form(text)?);
            }
            Some(_) | None => {
                return Err(ApiError::invalid(
                    "the body holds a part other than `image` and `entry`",
                ));
            }
        }
    }
    let (part, file_name) = image.ok_or_else(|| ApiError::invalid("the `image` part is missing"))?;
    let form = form.ok_or_else(|| ApiError::invalid("the `entry` part is missing"))?;
    let name = match form.name {
        Some(name) => name,
        None => {
            NewEntry::name_from_file(file_name.as_deref().unwrap_or_default()).map_err(BankError::from)?
        }
    };
    Ok(Upload {
        bytes: part.bytes,
        footprint: part.footprint,
        prepaid: part.prepaid,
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

#[cfg(test)]
mod tests;
