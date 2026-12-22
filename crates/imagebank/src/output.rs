use std::io::{self, StdoutLock, Write};

use imagebank_core::{
    Added, Annotation, CollectionSummary, Door, Entry, ExportReport, GcReport, ImportReport, JournalRow,
    ProjectSummary, SearchPage, Slug,
};
use serde::Serialize;

use crate::failure::Failure;
use crate::visible::Visible;

const NONE: &str = "-";

pub(crate) trait Printable: Serialize {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()>;
}

#[derive(Debug)]
pub(crate) struct Output<Sink> {
    sink: Sink,
    json: bool,
}

impl Output<StdoutLock<'static>> {
    pub(crate) fn stdout(json: bool) -> Self {
        Self {
            sink: io::stdout().lock(),
            json,
        }
    }
}

impl<Sink: Write> Output<Sink> {
    pub(crate) fn show(&mut self, value: &impl Printable) -> Result<(), Failure> {
        if self.json {
            let text = serde_json::to_string(value).map_err(Failure::Encode)?;
            writeln!(self.sink, "{text}")?;
        } else {
            value.print(&mut self.sink)?;
        }
        Ok(())
    }
}

pub(crate) fn report(failure: &Failure) -> io::Result<()> {
    writeln!(
        io::stderr().lock(),
        "imagebank: {}",
        Visible(&failure.to_string())
    )
}

impl Printable for Vec<ProjectSummary> {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        self.iter().try_for_each(|project| {
            writeln!(
                sink,
                "{}\t{} collections\t{} entries",
                project.name, project.collections, project.entries
            )
        })
    }
}

impl Printable for Vec<CollectionSummary> {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        self.iter().try_for_each(|collection| {
            writeln!(
                sink,
                "{}\t{} entries\t{}",
                collection.name, collection.entries, collection.purpose
            )
        })
    }
}

impl Printable for SearchPage {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        for entry in &self.entries {
            writeln!(
                sink,
                "{}\t{}/{}/{}\t{}\t{}\t{}x{}",
                entry.id,
                entry.project,
                entry.collection,
                entry.name,
                entry.annotation.status,
                entry.annotation.rating,
                entry.image.width,
                entry.image.height
            )?;
        }
        match self.total {
            Some(total) => writeln!(sink, "{} of {total} entries", self.entries.len())?,
            None => writeln!(sink, "{} entries", self.entries.len())?,
        }
        match &self.next {
            Some(next) => writeln!(sink, "next\t{next}"),
            None => Ok(()),
        }
    }
}

impl Printable for Entry {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        writeln!(sink, "id\t{}", self.id)?;
        writeln!(sink, "entry\t{}/{}/{}", self.project, self.collection, self.name)?;
        writeln!(
            sink,
            "image\t{} {}x{} {} bytes",
            self.image.format, self.image.width, self.image.height, self.image.bytes
        )?;
        writeln!(sink, "hash\t{}", self.image.hash)?;
        writeln!(
            sink,
            "source\t{}",
            Visible(self.source_path.as_deref().unwrap_or(NONE))
        )?;
        writeln!(sink, "added\t{}", self.created_at)?;
        if let Some(generation) = &self.generation {
            writeln!(sink, "generator\t{}", generation.generator)?;
            writeln!(
                sink,
                "model\t{}",
                Visible(generation.model.as_deref().unwrap_or(NONE))
            )?;
            writeln!(
                sink,
                "prompt\t{}",
                Visible(generation.prompt.as_deref().unwrap_or(NONE))
            )?;
            writeln!(
                sink,
                "seed\t{}",
                generation
                    .seed
                    .map_or_else(|| NONE.to_owned(), |seed| seed.to_string())
            )?;
        }
        self.annotation.print(sink)
    }
}

impl Printable for Added {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        self.entry.print(sink)?;
        if self.redaction.dropped > 0 || self.redaction.redacted > 0 {
            writeln!(
                sink,
                "redaction\tdropped {} keys, redacted {} values",
                self.redaction.dropped, self.redaction.redacted
            )?;
        }
        Ok(())
    }
}

impl Printable for Annotation {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        let tags: Vec<&str> = self.tags.iter().map(Slug::as_str).collect();
        writeln!(sink, "status\t{}", self.status)?;
        writeln!(sink, "rating\t{}", self.rating)?;
        writeln!(sink, "tags\t{}", tags.join(" "))?;
        writeln!(sink, "note\t{}", Visible(&self.note))
    }
}

impl Printable for Vec<JournalRow> {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        self.iter().try_for_each(|row| {
            writeln!(
                sink,
                "{}\t{}\t{}\t{}\t{} -> {}",
                row.at,
                Visible(row.actor.as_ref()),
                row.via.map_or(NONE, Door::as_str),
                row.field,
                Visible(row.before.as_deref().unwrap_or(NONE)),
                Visible(row.after.as_deref().unwrap_or(NONE))
            )
        })
    }
}

impl Printable for ImportReport {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        let verb = if self.dry_run { "would add" } else { "added" };
        writeln!(
            sink,
            "{} collections, {verb} {} images ({} linked to their job), skipped {}",
            self.collections, self.added, self.linked, self.skipped
        )?;
        for failure in self.failures() {
            writeln!(
                sink,
                "refused\t{}\t{}",
                Visible(&failure.path.display().to_string()),
                Visible(&failure.reason)
            )?;
        }
        for cleanup in &self.cleanup_failures {
            writeln!(sink, "cleanup\tleftover blobs kept for gc\t{}", Visible(cleanup))?;
        }
        for dropped in &self.dropped_keys {
            writeln!(
                sink,
                "dropped keys\t{}\t{}\tredacted values\t{}",
                Visible(&dropped.path.display().to_string()),
                dropped.dropped,
                dropped.redacted
            )?;
        }
        let omitted = [
            self.failures_omitted,
            self.cleanup_failures_omitted,
            self.dropped_keys_omitted,
        ];
        if omitted.iter().any(|count| *count > 0) {
            let [refused, cleanup, dropped] = omitted;
            writeln!(
                sink,
                "omitted\trefused {refused}, cleanup {cleanup}, dropped keys {dropped} not listed"
            )?;
        }
        Ok(())
    }
}

impl Printable for ExportReport {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        writeln!(
            sink,
            "{} images written to {}",
            self.images,
            self.directory.display()
        )
    }
}

impl Printable for GcReport {
    fn print(&self, sink: &mut dyn Write) -> io::Result<()> {
        writeln!(
            sink,
            "removed {} blobs and {} temporary files, {} bytes freed",
            self.blobs_removed, self.temp_files_removed, self.bytes_freed
        )
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use imagebank_core::DroppedKeys;

    use super::*;

    #[test]
    fn json_output_is_one_document_per_line() {
        let mut output = Output {
            sink: Vec::new(),
            json: true,
        };
        output.show(&GcReport::default()).unwrap();
        assert_eq!(
            output.sink,
            b"{\"blobs_removed\":0,\"temp_files_removed\":0,\"bytes_freed\":0}\n"
        );
    }

    #[test]
    fn a_terminal_escape_in_a_printed_path_is_written_visibly() {
        let mut output = Output {
            sink: Vec::new(),
            json: false,
        };
        let mut report = ImportReport::default();
        report.dropped_keys = vec![DroppedKeys {
            path: PathBuf::from("pets\u{1b}[2J/manifest.json"),
            dropped: 1,
            redacted: 0,
        }];
        output.show(&report).unwrap();
        assert_eq!(
            String::from_utf8(output.sink).unwrap(),
            "0 collections, added 0 images (0 linked to their job), skipped 0\ndropped keys\tpets\\u{1b}[2J/manifest.json\t1\tredacted values\t0\n"
        );
    }

    #[test]
    fn a_capped_list_says_how_many_entries_it_left_out() {
        let mut output = Output {
            sink: Vec::new(),
            json: false,
        };
        let mut report = ImportReport::default();
        report.failures_omitted = 3;
        report.cleanup_failures_omitted = 2;
        report.dropped_keys_omitted = 1;
        output.show(&report).unwrap();
        assert_eq!(
            String::from_utf8(output.sink).unwrap(),
            "0 collections, added 0 images (0 linked to their job), skipped 0\nomitted\trefused 3, cleanup 2, dropped keys 1 not listed\n"
        );
    }

    #[test]
    fn text_output_names_what_was_done() {
        let mut output = Output {
            sink: Vec::new(),
            json: false,
        };
        let mut report = ImportReport::default();
        report.dry_run = true;
        report.collections = 2;
        report.added = 5;
        report.linked = 4;
        output.show(&report).unwrap();
        assert_eq!(
            String::from_utf8(output.sink).unwrap(),
            "2 collections, would add 5 images (4 linked to their job), skipped 0\n"
        );
    }
}
