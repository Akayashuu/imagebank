use std::path::PathBuf;

use clap::{Args, Parser, Subcommand};
use imagebank_core::{Actor, DEFAULT_PAGE, EntryId, EntryName, Rating, Slug, Status};

/// Stores generated images with how they were made and what you think of them.
#[derive(Debug, Parser)]
#[command(version)]
pub(crate) struct Cli {
    /// The bank directory.
    #[arg(long, global = true, env = "IMAGEBANK_DATA")]
    pub(crate) data: Option<PathBuf>,
    /// Prints JSON documents instead of text.
    #[arg(long, global = true)]
    pub(crate) json: bool,
    /// Who the journal records for changes.
    #[arg(long, global = true, default_value = "owner")]
    pub(crate) actor: Actor,
    #[command(subcommand)]
    pub(crate) command: Command,
}

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    /// Lists projects with their counts.
    Projects,
    /// Lists the collections of a project.
    Collections {
        /// The project.
        project: Slug,
    },
    /// Adds an image.
    Add(AddArgs),
    /// Finds entries.
    Search(SearchArgs),
    /// Shows one entry in full.
    Show {
        /// The entry id.
        id: EntryId,
    },
    /// Changes the annotation of an entry.
    Annotate {
        /// The entry id.
        id: EntryId,
        #[command(flatten)]
        annotation: AnnotationArgs,
        /// Tags to remove.
        #[arg(long = "untag")]
        untags: Vec<Slug>,
    },
    /// Shows the journal of an entry.
    History {
        /// The entry id.
        id: EntryId,
    },
    /// Imports a folder of generation batches; the folder is only read.
    Import {
        /// The folder.
        directory: PathBuf,
        /// The project every batch goes into.
        #[arg(long)]
        project: Slug,
        /// The generator recorded for linked images.
        #[arg(long, default_value = "pixellab")]
        generator: Slug,
        /// Reports what would be added, changes nothing.
        #[arg(long)]
        dry_run: bool,
    },
    /// Writes a collection as `manifest.json` plus `sources/`.
    Export {
        /// The project.
        project: Slug,
        /// The collection.
        collection: Slug,
        /// A new or empty directory.
        directory: PathBuf,
    },
    /// Removes unreferenced blobs and leftover temporary files.
    Gc,
    /// Runs the HTTP API on an owner-only Unix socket.
    Serve {
        /// The socket to listen on, by default imagebank.sock in the bank directory.
        #[arg(long)]
        socket: Option<PathBuf>,
    },
    /// Runs the MCP server on stdin and stdout.
    Mcp {
        /// A folder whose files `bank_add` and `bank_import` may read; repeatable.
        #[arg(long = "allow-root", value_name = "DIR")]
        allow_root: Vec<PathBuf>,
    },
}

#[derive(Debug, Args)]
pub(crate) struct AddArgs {
    /// The image file.
    pub(crate) file: PathBuf,
    /// The project, created when missing.
    #[arg(long)]
    pub(crate) project: Slug,
    /// The collection, created when missing.
    #[arg(long)]
    pub(crate) collection: Slug,
    /// The entry name; the file stem when left out.
    #[arg(long)]
    pub(crate) name: Option<EntryName>,
    #[command(flatten)]
    pub(crate) generation: GenerationArgs,
    #[command(flatten)]
    pub(crate) annotation: AnnotationArgs,
}

#[derive(Debug, Args)]
pub(crate) struct GenerationArgs {
    /// The generator that made the image, `pixellab` for example.
    #[arg(long)]
    pub(crate) generator: Option<Slug>,
    /// The model or endpoint inside the generator.
    #[arg(long, requires = "generator")]
    pub(crate) model: Option<String>,
    /// The text the image was asked from.
    #[arg(long, requires = "generator")]
    pub(crate) prompt: Option<String>,
    /// What the image was asked not to show.
    #[arg(long, requires = "generator")]
    pub(crate) negative: Option<String>,
    /// The seed.
    #[arg(long, requires = "generator")]
    pub(crate) seed: Option<i64>,
    /// The requested size in pixels.
    #[arg(long, requires = "generator")]
    pub(crate) size: Option<u32>,
    /// Every other parameter, as a JSON object. Visible to other local accounts in the process list: prefer `--options-file`.
    #[arg(long, requires = "generator", conflicts_with = "options_file")]
    pub(crate) options: Option<String>,
    /// Every other parameter, as a JSON object read from this file, or from stdin for `-`.
    #[arg(long, requires = "generator", value_name = "PATH", conflicts_with = "options")]
    pub(crate) options_file: Option<PathBuf>,
}

#[derive(Debug, Args)]
pub(crate) struct AnnotationArgs {
    /// unreviewed, keep, maybe or reject.
    #[arg(long)]
    pub(crate) status: Option<Status>,
    /// 0 to 5.
    #[arg(long)]
    pub(crate) rating: Option<Rating>,
    /// Free text; an empty text clears it.
    #[arg(long)]
    pub(crate) note: Option<String>,
    /// A note written only when the entry holds none.
    #[arg(long, value_name = "NOTE", conflicts_with = "note")]
    pub(crate) note_if_empty: Option<String>,
    /// Tags to add.
    #[arg(long = "tag")]
    pub(crate) tags: Vec<Slug>,
}

#[derive(Debug, Args)]
pub(crate) struct SearchArgs {
    /// Only this project.
    #[arg(long)]
    pub(crate) project: Option<Slug>,
    /// Only this collection; needs its project.
    #[arg(long, requires = "project")]
    pub(crate) collection: Option<Slug>,
    /// Any of these statuses.
    #[arg(long)]
    pub(crate) status: Vec<Status>,
    /// All of these tags.
    #[arg(long = "tag")]
    pub(crate) tags: Vec<Slug>,
    /// At least this rating.
    #[arg(long)]
    pub(crate) min_rating: Option<Rating>,
    /// Made by this generator.
    #[arg(long)]
    pub(crate) generator: Option<Slug>,
    /// Made with this seed.
    #[arg(long)]
    pub(crate) seed: Option<i64>,
    /// Words found in the name, prompt or note.
    #[arg(long)]
    pub(crate) text: Option<String>,
    /// Entries per page.
    #[arg(long, default_value_t = DEFAULT_PAGE)]
    pub(crate) limit: u32,
    /// Entries to skip.
    #[arg(long, default_value_t = 0)]
    pub(crate) offset: u32,
    /// Continue after the `next` of the previous page.
    #[arg(long)]
    pub(crate) after: Option<String>,
}

#[cfg(test)]
mod tests {
    use clap::CommandFactory;

    use super::*;

    #[test]
    fn the_command_line_definition_is_consistent() {
        Cli::command().debug_assert();
    }

    #[test]
    fn generation_flags_need_a_generator() {
        Cli::try_parse_from([
            "imagebank",
            "add",
            "a.png",
            "--project",
            "p",
            "--collection",
            "c",
            "--prompt",
            "x",
        ])
        .unwrap_err();
    }
}
