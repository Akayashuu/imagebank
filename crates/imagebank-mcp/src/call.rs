use std::path::{Path, PathBuf};

use imagebank_core::{
    Actor, AnnotationChange, Bank, BankError, CollectionSummary, EntryId, EntryName, Generation,
    ImportOptions, MAX_PAGE, NewEntry, Origin, ProjectSummary, Rating, Report, SearchQuery, Slug, Status,
};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use thiserror::Error;

use crate::roots::AllowedRoots;
use crate::rpc::{Answer, ImageReply};

const DEFAULT_PAGE: u32 = 100;
const DEFAULT_GENERATOR: &str = "pixellab";

/// Why a tool call failed; the agent reads it as the tool's answer.
#[derive(Debug, Error)]
pub(crate) enum ToolError {
    #[error(transparent)]
    Bank(#[from] BankError),
    #[error("the arguments do not fit the tool")]
    Arguments(#[source] serde_json::Error),
    #[error("`{key}` is not an argument of this tool")]
    Unexpected { key: String },
    #[error("`{name}` is not a tool of this server")]
    Unknown { name: String },
    #[error("this server reads local files only from its allowed folders")]
    Outside,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct SearchArgs {
    project: Option<Slug>,
    collection: Option<Slug>,
    #[serde(default)]
    status: Vec<Status>,
    #[serde(default)]
    tags: Vec<Slug>,
    min_rating: Option<Rating>,
    generator: Option<Slug>,
    seed: Option<i64>,
    text: Option<String>,
    limit: Option<u32>,
    offset: Option<u32>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct GetArgs {
    id: EntryId,
    #[serde(default)]
    view: bool,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct IdArgs {
    id: EntryId,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AddArgs {
    path: PathBuf,
    project: Slug,
    collection: Slug,
    name: Option<EntryName>,
    generation: Option<Generation>,
    #[serde(default)]
    annotation: AnnotationChange,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct AnnotateArgs {
    id: EntryId,
    status: Option<Status>,
    rating: Option<Rating>,
    note: Option<String>,
    #[serde(default)]
    tags_add: Vec<Slug>,
    #[serde(default)]
    tags_remove: Vec<Slug>,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct ImportArgs {
    path: PathBuf,
    project: Slug,
    generator: Option<Slug>,
    #[serde(default)]
    dry_run: bool,
}

#[derive(Serialize)]
struct ProjectView {
    #[serde(flatten)]
    project: ProjectSummary,
    collections: Vec<CollectionSummary>,
}

/// Runs one tool and returns its answer: JSON content, or content with a viewed image.
pub(crate) fn call(
    bank: &Bank,
    roots: &AllowedRoots,
    actor: &Actor,
    name: &str,
    arguments: Value,
) -> Result<Answer, ToolError> {
    match name {
        "bank_get" => get(bank, arguments),
        _ => call_json(bank, roots, actor, name, arguments)
            .map(|content| Answer::Json(json!({"content": content, "isError": false}))),
    }
}

fn get(bank: &Bank, arguments: Value) -> Result<Answer, ToolError> {
    let args: GetArgs = parse(arguments)?;
    let entry = bank.get(args.id)?;
    let content = vec![text(&entry)];
    if !args.view {
        return Ok(Answer::Json(json!({"content": content, "isError": false})));
    }
    let (format, file) = bank.open_image(&entry.image.hash)?;
    Ok(Answer::Image(ImageReply {
        content,
        media_type: format.media_type(),
        file,
    }))
}

fn call_json(
    bank: &Bank,
    roots: &AllowedRoots,
    actor: &Actor,
    name: &str,
    arguments: Value,
) -> Result<Vec<Value>, ToolError> {
    match name {
        "bank_projects" => {
            let extra: Map<String, Value> = parse(arguments)?;
            if let Some(key) = extra.keys().next() {
                return Err(ToolError::Unexpected { key: key.clone() });
            }
            let mut views = Vec::new();
            for project in bank.projects()? {
                let collections = bank.collections(&project.name)?;
                views.push(ProjectView { project, collections });
            }
            Ok(vec![text(&views)])
        }
        "bank_search" => {
            let args: SearchArgs = parse(arguments)?;
            Ok(vec![text(&bank.search(&search_query(args))?)])
        }
        "bank_add" => {
            let args: AddArgs = parse(arguments)?;
            let bytes = Bank::read_image_file(&roots.admit(&args.path)?)?;
            let entry = new_entry(args)?;
            Ok(vec![text(&bank.add(&bytes, &entry, actor)?)])
        }
        "bank_annotate" => {
            let args: AnnotateArgs = parse(arguments)?;
            let change = AnnotationChange {
                status: args.status,
                rating: args.rating,
                note: args.note,
                tags_add: args.tags_add,
                tags_remove: args.tags_remove,
            };
            Ok(vec![text(&bank.annotate(args.id, &change, actor)?)])
        }
        "bank_history" => {
            let args: IdArgs = parse(arguments)?;
            Ok(vec![text(&bank.history(args.id)?)])
        }
        "bank_import" => {
            let args: ImportArgs = parse(arguments)?;
            let options = ImportOptions {
                project: args.project,
                generator: args
                    .generator
                    .map_or_else(|| DEFAULT_GENERATOR.parse(), Ok)
                    .map_err(BankError::from)?,
                dry_run: args.dry_run,
            };
            let directory = roots.admit(&args.path)?;
            Ok(vec![text(&bank.import(&directory, &options, actor)?)])
        }
        _unknown => Err(ToolError::Unknown {
            name: name.to_owned(),
        }),
    }
}

/// The content of a failed call, flagged so the agent sees it failed.
pub(crate) fn failure(error: &ToolError) -> Value {
    json!({
        "content": [{"type": "text", "text": Report(error).to_string()}],
        "isError": true
    })
}

fn parse<T: DeserializeOwned>(arguments: Value) -> Result<T, ToolError> {
    let arguments = if arguments.is_null() { json!({}) } else { arguments };
    serde_json::from_value(arguments).map_err(ToolError::Arguments)
}

fn text(value: &impl Serialize) -> Value {
    let rendered =
        serde_json::to_string(value).unwrap_or_else(|error| format!("unrenderable result: {error}"));
    json!({"type": "text", "text": rendered})
}

fn search_query(args: SearchArgs) -> SearchQuery {
    SearchQuery {
        project: args.project,
        collection: args.collection,
        statuses: args.status,
        tags: args.tags,
        min_rating: args.min_rating,
        generator: args.generator,
        seed: args.seed,
        text: args.text,
        limit: args.limit.unwrap_or(DEFAULT_PAGE).min(MAX_PAGE),
        offset: args.offset.unwrap_or_default(),
    }
}

fn new_entry(args: AddArgs) -> Result<NewEntry, BankError> {
    let name = match args.name {
        Some(name) => name,
        None => NewEntry::name_from_file(&file_name_of(&args.path))?,
    };
    Ok(NewEntry {
        project: args.project,
        collection: args.collection,
        name,
        origin: Origin::Uploaded,
        source_path: Some(args.path.display().to_string()),
        generation: args.generation,
        annotation: args.annotation,
    })
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use std::io;

    use imagebank_core::FileAction;

    use super::*;

    #[test]
    fn a_bank_io_failure_names_the_file_without_its_directory() {
        let directory = tempfile::tempdir().unwrap();
        let blob = directory.path().join("blobs").join("ab").join("hash.png");
        let error = ToolError::Bank(BankError::Io {
            action: FileAction::Write,
            path: blob.into(),
            source: io::Error::other("denied"),
        });
        let text = failure(&error)["content"][0]["text"].as_str().unwrap().to_owned();
        assert_eq!(text, "cannot write hash.png: denied");
        assert!(!text.contains(&*directory.path().to_string_lossy()));
    }
}
