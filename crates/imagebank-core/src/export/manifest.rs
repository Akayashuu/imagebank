use std::fs::File;
use std::io::{BufWriter, Write};
use std::path::PathBuf;

use jiff::Timestamp;
use serde::Serialize;
use serde_json::{Map, Value};

use super::MANIFEST_FILE;
use super::staging::Staging;
use crate::error::{BankError, FileAction};
use crate::name::Slug;

pub(super) struct ManifestWriter {
    file: BufWriter<File>,
    path: PathBuf,
    written: bool,
}

impl ManifestWriter {
    pub(super) fn begin(
        staging: &Staging,
        project: &Slug,
        collection: &Slug,
        purpose: &str,
        metadata: &Map<String, Value>,
    ) -> Result<Self, BankError> {
        let (path, file) = staging.open_new(MANIFEST_FILE)?;
        let mut writer = Self {
            file: BufWriter::new(file),
            path,
            written: false,
        };
        let header = format!(
            "{{\"project\":{},\"collection\":{},\"purpose\":{},\"metadata\":{},\"exported_at\":{},\"entries\":[",
            to_json_line(project)?,
            to_json_line(collection)?,
            to_json_line(purpose)?,
            to_json_line(metadata)?,
            to_json_line(&Timestamp::now())?,
        );
        staging.reserve(header.len())?;
        writer.put(header.as_bytes())?;
        Ok(writer)
    }

    pub(super) fn entry(&mut self, line: &str) -> Result<(), BankError> {
        if self.written {
            self.put(b",\n")?;
        }
        self.written = true;
        self.put(line.as_bytes())
    }

    pub(super) fn finish(mut self) -> Result<(), BankError> {
        self.put(b"]}\n")?;
        self.file
            .flush()
            .map_err(BankError::io(FileAction::Write, &self.path))
    }

    fn put(&mut self, bytes: &[u8]) -> Result<(), BankError> {
        self.file
            .write_all(bytes)
            .map_err(BankError::io(FileAction::Write, &self.path))
    }
}

pub(super) fn to_json_line<T: Serialize + ?Sized>(value: &T) -> Result<String, BankError> {
    serde_json::to_string(value).map_err(BankError::corrupt)
}
