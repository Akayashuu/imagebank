use std::sync::Arc;

use rusqlite::Row;
use serde_json::{Map, Value};

use super::from_millis;
use crate::annotation::{Annotation, Rating, Status};
use crate::entry::{Entry, EntryId, Generation, Origin};
use crate::error::BankError;
use crate::image::{ImageFormat, ImageInfo};

pub(super) const ENTRY_COLUMNS: &str = "e.id, p.name, c.name, e.name, e.origin, e.source_path, e.created_at, \
     i.hash, i.format, i.width, i.height, i.bytes, \
     g.generator, g.model, g.prompt, g.negative, g.seed, g.size, g.options, \
     a.status, a.rating, a.note, a.updated_at, \
     (SELECT group_concat(tag, ' ') FROM (SELECT tag FROM tag WHERE entry_id = e.id ORDER BY tag))";

pub(super) const ENTRY_JOINS: &str = "FROM entry e \
     JOIN collection c ON c.id = e.collection_id \
     JOIN project p ON p.id = c.project_id \
     JOIN image i ON i.hash = e.image_hash \
     JOIN annotation a ON a.entry_id = e.id \
     LEFT JOIN generation g ON g.entry_id = e.id";

pub(super) const ENTRY_JOINS_ENTRY_FIRST: &str = "FROM entry e \
     CROSS JOIN collection c ON c.id = e.collection_id \
     CROSS JOIN project p ON p.id = c.project_id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     CROSS JOIN annotation a ON a.entry_id = e.id \
     LEFT JOIN generation g ON g.entry_id = e.id";

pub(super) const ENTRY_JOINS_ANNOTATION_FIRST: &str = "FROM annotation a \
     CROSS JOIN entry e ON e.id = a.entry_id \
     CROSS JOIN collection c ON c.id = e.collection_id \
     CROSS JOIN project p ON p.id = c.project_id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     LEFT JOIN generation g ON g.entry_id = e.id";

pub(super) const GENERATION_FIRST: &str = "FROM generation g \
     CROSS JOIN entry e ON e.id = g.entry_id \
     CROSS JOIN collection c ON c.id = e.collection_id \
     CROSS JOIN project p ON p.id = c.project_id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     CROSS JOIN annotation a ON a.entry_id = e.id";

pub(super) const TAG_FIRST: &str = "FROM tag t \
     CROSS JOIN entry e ON e.id = t.entry_id \
     CROSS JOIN collection c ON c.id = e.collection_id \
     CROSS JOIN project p ON p.id = c.project_id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     CROSS JOIN annotation a ON a.entry_id = e.id \
     LEFT JOIN generation g ON g.entry_id = e.id";

pub(super) const COLLECTION_FIRST: &str = "FROM collection c \
     CROSS JOIN entry e ON e.collection_id = c.id \
     CROSS JOIN project p ON p.id = c.project_id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     CROSS JOIN annotation a ON a.entry_id = e.id \
     LEFT JOIN generation g ON g.entry_id = e.id";

pub(super) const PROJECT_FIRST: &str = "FROM project p \
     CROSS JOIN collection c ON c.project_id = p.id \
     CROSS JOIN entry e ON e.collection_id = c.id \
     CROSS JOIN image i ON i.hash = e.image_hash \
     CROSS JOIN annotation a ON a.entry_id = e.id \
     LEFT JOIN generation g ON g.entry_id = e.id";

#[derive(Debug)]
pub(super) struct RawEntry {
    id: i64,
    project: String,
    collection: String,
    name: String,
    origin: String,
    source_path: Option<String>,
    created_at: i64,
    image: RawImage,
    generation: Option<RawGeneration>,
    annotation: RawAnnotation,
}

#[derive(Debug)]
struct RawImage {
    hash: String,
    format: String,
    width: i64,
    height: i64,
    bytes: i64,
}

#[derive(Debug)]
struct RawGeneration {
    generator: String,
    model: Option<String>,
    prompt: Option<String>,
    negative: Option<String>,
    seed: Option<i64>,
    size: Option<i64>,
    options: String,
}

#[derive(Debug)]
struct RawAnnotation {
    status: String,
    rating: i64,
    note: String,
    updated_at: i64,
    tags: Option<String>,
}

impl RawEntry {
    pub(super) fn from_row(row: &Row<'_>) -> rusqlite::Result<Self> {
        let generator: Option<String> = row.get(12)?;
        let generation = match generator {
            Some(generator) => Some(RawGeneration {
                generator,
                model: row.get(13)?,
                prompt: row.get(14)?,
                negative: row.get(15)?,
                seed: row.get(16)?,
                size: row.get(17)?,
                options: row.get(18)?,
            }),
            None => None,
        };
        Ok(Self {
            id: row.get(0)?,
            project: row.get(1)?,
            collection: row.get(2)?,
            name: row.get(3)?,
            origin: row.get(4)?,
            source_path: row.get(5)?,
            created_at: row.get(6)?,
            image: RawImage {
                hash: row.get(7)?,
                format: row.get(8)?,
                width: row.get(9)?,
                height: row.get(10)?,
                bytes: row.get(11)?,
            },
            generation,
            annotation: RawAnnotation {
                status: row.get(19)?,
                rating: row.get(20)?,
                note: row.get(21)?,
                updated_at: row.get(22)?,
                tags: row.get(23)?,
            },
        })
    }

    pub(super) fn into_entry(self) -> Result<Entry, BankError> {
        Ok(Entry {
            id: EntryId::from_row(self.id),
            project: self.project.parse()?,
            collection: self.collection.parse()?,
            name: self.name.parse()?,
            origin: Origin::parse_stored(&self.origin)
                .ok_or_else(|| BankError::corrupt(format!("origin `{}`", self.origin)))?,
            source_path: self.source_path,
            created_at: from_millis(self.created_at)?,
            image: self.image.into_info()?,
            generation: self.generation.map(RawGeneration::into_generation).transpose()?,
            annotation: self.annotation.into_annotation()?,
        })
    }
}

impl RawImage {
    fn into_info(self) -> Result<ImageInfo, BankError> {
        Ok(ImageInfo {
            hash: self.hash.parse()?,
            format: self
                .format
                .parse::<ImageFormat>()
                .map_err(|_unknown| BankError::corrupt(format!("format `{}`", self.format)))?,
            width: u32::try_from(self.width).map_err(BankError::corrupt)?,
            height: u32::try_from(self.height).map_err(BankError::corrupt)?,
            bytes: u64::try_from(self.bytes).map_err(BankError::corrupt)?,
        })
    }
}

impl RawGeneration {
    fn into_generation(self) -> Result<Generation, BankError> {
        Ok(Generation {
            generator: self.generator.parse()?,
            model: self.model,
            prompt: self.prompt,
            negative: self.negative,
            seed: self.seed,
            size: self
                .size
                .map(u32::try_from)
                .transpose()
                .map_err(BankError::corrupt)?,
            options: Arc::new(parse_object(&self.options)?),
        })
    }
}

impl RawAnnotation {
    fn into_annotation(self) -> Result<Annotation, BankError> {
        let tags = self
            .tags
            .unwrap_or_default()
            .split_whitespace()
            .map(str::parse)
            .collect::<Result<_, _>>()?;
        Ok(Annotation {
            status: self.status.parse::<Status>()?,
            rating: Rating::try_from(self.rating)?,
            note: self.note,
            tags,
            updated_at: from_millis(self.updated_at)?,
        })
    }
}

pub(super) fn parse_object(text: &str) -> Result<Map<String, Value>, BankError> {
    match serde_json::from_str(text).map_err(BankError::corrupt)? {
        Value::Object(object) => Ok(object),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            Err(BankError::corrupt("a stored JSON value is not an object"))
        }
    }
}
