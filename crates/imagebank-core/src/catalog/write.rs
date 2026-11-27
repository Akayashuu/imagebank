use jiff::Timestamp;
use rusqlite::{Connection, Error, OptionalExtension, Transaction, ffi, params};
use serde_json::{Map, Value};

use super::read::{entry_in, project_id};
use super::{Catalog, id_of, now, to_millis};
use crate::annotation::{Annotation, AnnotationChange, FieldChange};
use crate::confusables::{casefold, skeleton_of};
use crate::entry::{Entry, EntryId, Generation, NewEntry};
use crate::error::{BankError, IndexAction};
use crate::image::{ImageHash, ImageInfo};
use crate::listing::JournalField;
use crate::name::{Actor, Slug};
use crate::text::{MAX_DESCRIPTION_BYTES, check_text};

#[derive(Debug, Clone, Copy)]
struct Placement {
    collection_id: i64,
}

impl Catalog {
    pub(crate) fn add_entry(
        &self,
        entry: &NewEntry,
        image: &ImageInfo,
        actor: &Actor,
    ) -> Result<Entry, BankError> {
        self.write(IndexAction::Add, |transaction| {
            entry.annotation.check_limits()?;
            add_in(transaction, entry, image, actor)
        })?
        .ok_or_else(|| BankError::Conflict {
            project: entry.project.clone(),
            collection: entry.collection.clone(),
            name: entry.name.clone(),
        })
    }

    pub(crate) fn add_entries(
        &self,
        items: &[(&NewEntry, &ImageInfo)],
        actor: &Actor,
    ) -> Result<Vec<Result<Option<Entry>, BankError>>, BankError> {
        self.write(IndexAction::Add, |transaction| {
            items
                .iter()
                .map(|(entry, image)| {
                    entry.annotation.check_limits()?;
                    match add_in(transaction, entry, image, actor) {
                        Err(refusal @ BankError::Confusable { .. }) => Ok(Err(refusal)),
                        outcome => outcome.map(Ok),
                    }
                })
                .collect()
        })
    }

    pub(crate) fn check_name_free(&self, entry: &NewEntry) -> Result<(), BankError> {
        self.read(IndexAction::Add, |connection| name_free_in(connection, entry))
    }

    pub(crate) fn image_stored(&self, hash: &ImageHash) -> Result<bool, BankError> {
        self.read(IndexAction::Add, |connection| {
            Ok(id_of(connection, "SELECT 1 FROM image WHERE hash = ?", [hash.as_str()])?.is_some())
        })
    }

    pub(crate) fn annotate(
        &self,
        id: EntryId,
        change: &AnnotationChange,
        actor: &Actor,
    ) -> Result<Annotation, BankError> {
        change.check_limits()?;
        self.write(IndexAction::Annotate, |transaction| {
            let mut annotation = entry_in(transaction, id)?.annotation;
            let at = now();
            let moved = annotation.apply(change, at);
            annotation.check_tag_total()?;
            if !moved.is_empty() {
                save_annotation(transaction, id, &annotation)?;
                save_tag_changes(transaction, id, &moved)?;
                journal(transaction, id, actor, at, &moved)?;
            }
            Ok(annotation)
        })
    }

    pub(crate) fn create_project(&self, project: &Slug, description: &str) -> Result<bool, BankError> {
        check_text("project description", description, MAX_DESCRIPTION_BYTES)?;
        self.write(IndexAction::CreateProject, |transaction| {
            let inserted = transaction.execute(
                "INSERT INTO project (name, description, created_at) VALUES (?, ?, ?) ON CONFLICT (name) DO NOTHING",
                params![project.as_str(), description, to_millis(now())],
            )?;
            Ok(inserted > 0)
        })
    }

    pub(crate) fn describe_collection(
        &self,
        project: &Slug,
        collection: &Slug,
        purpose: &str,
        metadata: &Map<String, Value>,
    ) -> Result<(), BankError> {
        check_text("collection purpose", purpose, MAX_DESCRIPTION_BYTES)?;
        let metadata = Value::Object(metadata.clone()).to_string();
        self.write(IndexAction::Describe, |transaction| {
            let placement = ensure_collection(transaction, project, collection, now())?;
            transaction.execute(
                "UPDATE collection SET purpose = ?, metadata = ? WHERE id = ?",
                params![purpose, metadata, placement.collection_id],
            )?;
            Ok(())
        })
    }
}

pub(super) const TAKEN_NAME: &str = "SELECT id FROM entry WHERE collection_id = ? AND name = ?";
pub(super) const CLASHING_SKELETON: &str =
    "SELECT name FROM entry WHERE collection_id = ? AND name_skeleton = ?";

fn add_in(
    transaction: &Transaction<'_>,
    entry: &NewEntry,
    image: &ImageInfo,
    actor: &Actor,
) -> Result<Option<Entry>, BankError> {
    let at = now();
    let placement = ensure_collection(transaction, &entry.project, &entry.collection, at)?;
    let taken = id_of(
        transaction,
        TAKEN_NAME,
        params![placement.collection_id, entry.name.as_str()],
    )?;
    if taken.is_some() {
        return Ok(None);
    }
    let key = skeleton_of(entry.name.as_str());
    if let Some(other) = clashing_name(transaction, placement, &key)? {
        return Err(confusable(entry, other));
    }
    insert_image(transaction, image, at)?;
    let id = insert_entry(transaction, entry, image, placement, &key, at)?;
    if let Some(generation) = &entry.generation {
        insert_generation(transaction, id, generation)?;
    }
    let mut annotation = Annotation::fresh(at);
    let moved = annotation.apply(&entry.annotation, at);
    save_annotation(transaction, id, &annotation)?;
    save_tag_changes(transaction, id, &moved)?;
    let added = FieldChange {
        field: JournalField::Added,
        before: None,
        after: Some(format!("{}/{}/{}", entry.project, entry.collection, entry.name)),
    };
    journal(transaction, id, actor, at, &[added])?;
    journal(transaction, id, actor, at, &moved)?;
    entry_in(transaction, id).map(Some)
}

fn insert_entry(
    transaction: &Transaction<'_>,
    entry: &NewEntry,
    image: &ImageInfo,
    placement: Placement,
    key: &str,
    at: Timestamp,
) -> Result<EntryId, BankError> {
    let inserted = transaction.execute(
        "INSERT INTO entry (collection_id, image_hash, name, origin, source_path, created_at, name_skeleton, name_casefold) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            placement.collection_id,
            image.hash.as_str(),
            entry.name.as_str(),
            entry.origin.as_str(),
            entry.source_path,
            to_millis(at),
            key,
            casefold(entry.name.as_str())
        ],
    );
    match inserted {
        Ok(_) => Ok(EntryId::from_row(transaction.last_insert_rowid())),
        Err(error) if is_unique_violation(&error) => Err(unique_clash(
            transaction,
            entry,
            placement.collection_id,
            key,
            error,
        )),
        Err(error) => Err(error.into()),
    }
}

pub(super) fn unique_clash(
    connection: &Connection,
    entry: &NewEntry,
    collection_id: i64,
    key: &str,
    error: Error,
) -> BankError {
    match clashing_name(connection, Placement { collection_id }, key) {
        Ok(Some(other)) => confusable(entry, other),
        _ => error.into(),
    }
}

fn is_unique_violation(error: &Error) -> bool {
    matches!(
        error,
        Error::SqliteFailure(failure, _) if failure.extended_code == ffi::SQLITE_CONSTRAINT_UNIQUE
    )
}

fn name_free_in(connection: &Connection, entry: &NewEntry) -> Result<(), BankError> {
    let Some(project_id) = project_id(connection, &entry.project)? else {
        return Ok(());
    };
    let Some(collection_id) = id_of(
        connection,
        "SELECT id FROM collection WHERE project_id = ? AND name = ?",
        params![project_id, entry.collection.as_str()],
    )?
    else {
        return Ok(());
    };
    let taken = id_of(
        connection,
        TAKEN_NAME,
        params![collection_id, entry.name.as_str()],
    )?;
    if taken.is_some() {
        return Err(BankError::Conflict {
            project: entry.project.clone(),
            collection: entry.collection.clone(),
            name: entry.name.clone(),
        });
    }
    let key = skeleton_of(entry.name.as_str());
    match clashing_name(connection, Placement { collection_id }, &key)? {
        Some(other) => Err(confusable(entry, other)),
        None => Ok(()),
    }
}

fn clashing_name(
    connection: &Connection,
    placement: Placement,
    key: &str,
) -> Result<Option<String>, BankError> {
    Ok(connection
        .query_row(CLASHING_SKELETON, params![placement.collection_id, key], |row| {
            row.get(0)
        })
        .optional()?)
}

fn confusable(entry: &NewEntry, other: String) -> BankError {
    BankError::Confusable {
        project: entry.project.clone(),
        collection: entry.collection.clone(),
        name: entry.name.clone(),
        other,
    }
}

fn ensure_collection(
    connection: &Connection,
    project: &Slug,
    collection: &Slug,
    at: Timestamp,
) -> Result<Placement, BankError> {
    connection.execute(
        "INSERT INTO project (name, created_at) VALUES (?, ?) ON CONFLICT (name) DO NOTHING",
        params![project.as_str(), to_millis(at)],
    )?;
    let project_id = project_id(connection, project)?
        .ok_or_else(|| BankError::corrupt("a project vanished inside its transaction"))?;
    connection.execute(
        "INSERT INTO collection (project_id, name, created_at) VALUES (?, ?, ?) \
         ON CONFLICT (project_id, name) DO NOTHING",
        params![project_id, collection.as_str(), to_millis(at)],
    )?;
    let collection_id = id_of(
        connection,
        "SELECT id FROM collection WHERE project_id = ? AND name = ?",
        params![project_id, collection.as_str()],
    )?
    .ok_or_else(|| BankError::corrupt("a collection vanished inside its transaction"))?;
    Ok(Placement { collection_id })
}

fn insert_image(transaction: &Transaction<'_>, image: &ImageInfo, at: Timestamp) -> Result<(), BankError> {
    transaction.execute(
        "INSERT INTO image (hash, format, width, height, bytes, created_at) VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT (hash) DO NOTHING",
        params![
            image.hash.as_str(),
            image.format.extension(),
            image.width,
            image.height,
            i64::try_from(image.bytes).map_err(BankError::corrupt)?,
            to_millis(at)
        ],
    )?;
    Ok(())
}

fn insert_generation(
    transaction: &Transaction<'_>,
    id: EntryId,
    generation: &Generation,
) -> Result<(), BankError> {
    let options = serde_json::to_string(generation.options.as_ref()).map_err(BankError::corrupt)?;
    transaction.execute(
        "INSERT INTO generation (entry_id, generator, model, prompt, negative, seed, size, options, prompt_casefold, negative_casefold) \
         VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
        params![
            id.get(),
            generation.generator.as_str(),
            generation.model,
            generation.prompt,
            generation.negative,
            generation.seed,
            generation.size,
            options,
            generation.prompt.as_deref().map(casefold),
            generation.negative.as_deref().map(casefold)
        ],
    )?;
    Ok(())
}

fn save_annotation(
    transaction: &Transaction<'_>,
    id: EntryId,
    annotation: &Annotation,
) -> Result<(), BankError> {
    transaction.execute(
        "INSERT INTO annotation (entry_id, status, rating, note, updated_at, note_casefold) VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT (entry_id) DO UPDATE SET status = excluded.status, rating = excluded.rating, \
         note = excluded.note, updated_at = excluded.updated_at, note_casefold = excluded.note_casefold",
        params![
            id.get(),
            annotation.status.as_str(),
            annotation.rating.get(),
            annotation.note,
            to_millis(annotation.updated_at),
            casefold(&annotation.note)
        ],
    )?;
    Ok(())
}

fn save_tag_changes(
    transaction: &Transaction<'_>,
    id: EntryId,
    moved: &[FieldChange],
) -> Result<(), BankError> {
    for change in moved
        .iter()
        .filter(|change| matches!(change.field, JournalField::Tag))
    {
        if let Some(removed) = &change.before {
            transaction.execute(
                "DELETE FROM tag WHERE entry_id = ? AND tag = ?",
                params![id.get(), removed],
            )?;
        }
        if let Some(added) = &change.after {
            transaction.execute(
                "INSERT INTO tag (entry_id, tag) VALUES (?, ?)",
                params![id.get(), added],
            )?;
        }
    }
    Ok(())
}

fn journal(
    transaction: &Transaction<'_>,
    id: EntryId,
    actor: &Actor,
    at: Timestamp,
    changes: &[FieldChange],
) -> Result<(), BankError> {
    let mut statement = transaction.prepare_cached(
        "INSERT INTO journal (entry_id, at, actor, field, before, after) VALUES (?, ?, ?, ?, ?, ?)",
    )?;
    for change in changes {
        statement.execute(params![
            id.get(),
            to_millis(at),
            actor.as_str(),
            change.field.as_str(),
            change.before,
            change.after
        ])?;
    }
    Ok(())
}
