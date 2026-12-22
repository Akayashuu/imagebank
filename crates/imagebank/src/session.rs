use std::fs::File;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use imagebank_core::{
    Actor, AnnotationChange, Bank, BankError, Cursor, Door, Generation, ImportOptions, InvalidInput,
    NewEntry, Origin, SearchQuery, read_at_most, source_label,
};
use imagebank_mcp::{AllowedRoots, McpServer};
use serde_json::{Map, Value};

use crate::cli::{AddArgs, AnnotationArgs, Command, GenerationArgs, SearchArgs};
use crate::failure::Failure;
use crate::output::Output;
use crate::serve::{self, SOCKET_FILE};

const MAX_OPTIONS_FILE_BYTES: u64 = 1 << 20;

pub(crate) struct Session<Sink> {
    bank: Bank,
    actor: Actor,
    output: Output<Sink>,
}

impl<Sink: Write> Session<Sink> {
    pub(crate) const fn new(bank: Bank, actor: Actor, output: Output<Sink>) -> Self {
        Self { bank, actor, output }
    }

    pub(crate) fn run(mut self, command: Command) -> Result<(), Failure> {
        match command {
            Command::Projects => self.output.show(&self.bank.projects()?),
            Command::Collections { project } => self.output.show(&self.bank.collections(&project)?),
            Command::Add(args) => self.add(args),
            Command::Search(args) => {
                let query = search_query(args)?;
                self.output.show(&self.bank.search(&query)?)
            }
            Command::Show { id } => self.output.show(&self.bank.get(id)?),
            Command::Annotate {
                id,
                annotation,
                untags,
            } => {
                let mut change = annotation_change(annotation);
                change.tags_remove = untags;
                self.output
                    .show(&self.bank.annotate(id, &change, Door::Cli.by(&self.actor))?)
            }
            Command::History { id } => self.output.show(&self.bank.history(id)?),
            Command::Import {
                directory,
                project,
                generator,
                dry_run,
            } => {
                let options = ImportOptions {
                    project,
                    generator,
                    dry_run,
                };
                self.output.show(
                    &self
                        .bank
                        .import(&directory, &options, Door::Cli.by(&self.actor))?,
                )
            }
            Command::Export {
                project,
                collection,
                directory,
            } => self
                .output
                .show(&self.bank.export(&project, &collection, &directory)?),
            Command::Gc => self.output.show(&self.bank.collect_garbage()?),
            Command::Serve { socket } => {
                let socket = socket.unwrap_or_else(|| self.bank.root().join(SOCKET_FILE));
                serve::run(self.bank, &socket)
            }
            Command::Mcp { allow_root } => self.mcp(allow_root),
        }
    }

    fn mcp(self, allow_root: Vec<PathBuf>) -> Result<(), Failure> {
        let roots = AllowedRoots::new(allow_root).map_err(Failure::Roots)?;
        Ok(McpServer::new(self.bank, roots).run(io::stdin().lock(), io::stdout().lock())?)
    }

    fn add(&mut self, args: AddArgs) -> Result<(), Failure> {
        let bytes = Bank::read_image_file(&args.file)?;
        let name = match args.name {
            Some(name) => name,
            None => NewEntry::name_from_file(&file_name_of(&args.file)).map_err(BankError::from)?,
        };
        let entry = NewEntry {
            project: args.project,
            collection: args.collection,
            name,
            origin: Origin::Uploaded,
            source_path: source_label(&args.file),
            generation: generation(args.generation)?,
            annotation: annotation_change(args.annotation),
        };
        self.output.show(
            &self
                .bank
                .add_reporting(&bytes, &entry, Door::Cli.by(&self.actor))?,
        )
    }
}

fn generation(args: GenerationArgs) -> Result<Option<Generation>, Failure> {
    let Some(generator) = args.generator else {
        return Ok(None);
    };
    let options = match (args.options, args.options_file) {
        (Some(text), _) => json_object(&text)?,
        (None, Some(source)) => json_object(&read_options(&source)?)?,
        (None, None) => Map::new(),
    };
    Ok(Some(Generation {
        model: args.model,
        prompt: args.prompt,
        negative: args.negative,
        seed: args.seed,
        size: args.size,
        options: Arc::new(options),
        ..Generation::by(generator)
    }))
}

fn read_options(source: &Path) -> Result<String, Failure> {
    if source == Path::new("-") {
        options_text(io::stdin().lock(), 0, source)
    } else {
        let file = File::open(source).map_err(Failure::OptionsFile)?;
        let stated_length = file.metadata().map_err(Failure::OptionsFile)?.len();
        options_text(file, stated_length, source)
    }
}

fn options_text(reader: impl Read, stated_length: u64, source: &Path) -> Result<String, Failure> {
    let bytes = read_at_most(reader, stated_length, MAX_OPTIONS_FILE_BYTES).map_err(Failure::OptionsFile)?;
    if u64::try_from(bytes.len()).unwrap_or(u64::MAX) > MAX_OPTIONS_FILE_BYTES {
        return Err(BankError::from(InvalidInput::FileTooLarge {
            path: source.to_owned().into(),
            limit: MAX_OPTIONS_FILE_BYTES,
        })
        .into());
    }
    String::from_utf8(bytes)
        .map_err(|invalid| Failure::OptionsFile(io::Error::new(io::ErrorKind::InvalidData, invalid)))
}

fn json_object(text: &str) -> Result<Map<String, Value>, Failure> {
    match serde_json::from_str(text).map_err(Failure::Options)? {
        Value::Object(object) => Ok(object),
        Value::Null | Value::Bool(_) | Value::Number(_) | Value::String(_) | Value::Array(_) => {
            Err(BankError::from(InvalidInput::NotAnObject { what: "--options" }).into())
        }
    }
}

fn annotation_change(args: AnnotationArgs) -> AnnotationChange {
    AnnotationChange {
        status: args.status,
        rating: args.rating,
        note: args.note,
        note_if_empty: args.note_if_empty,
        tags_add: args.tags,
        tags_remove: Vec::new(),
    }
}

fn search_query(args: SearchArgs) -> Result<SearchQuery, BankError> {
    let after = args.after.map(|text| text.parse::<Cursor>()).transpose()?;
    Ok(SearchQuery {
        project: args.project,
        collection: args.collection,
        statuses: args.status,
        tags: args.tags,
        min_rating: args.min_rating,
        generator: args.generator,
        seed: args.seed,
        text: args.text,
        limit: args.limit,
        offset: args.offset,
        after,
    })
}

fn file_name_of(path: &Path) -> String {
    path.file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_endless_options_stream_is_read_only_one_byte_past_the_limit() {
        let offered = 16 * MAX_OPTIONS_FILE_BYTES;
        let mut reader = io::repeat(b' ').take(offered);
        let refused = options_text(&mut reader, 0, Path::new("-"));
        assert!(matches!(
            refused,
            Err(Failure::Bank(BankError::Input(InvalidInput::FileTooLarge { .. })))
        ));
        assert_eq!(offered - reader.limit(), MAX_OPTIONS_FILE_BYTES + 1);
    }
}
