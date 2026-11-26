mod migrate;
mod read;
mod row;
#[cfg(test)]
mod tests;
mod write;

use std::path::{Path, PathBuf};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};

use self::migrate::migrate;

use crate::confusables::casefold;
use crate::error::{BankError, FileAction};
use crate::private_file::{open_private, refuse_link_if_present, sidecars_of};

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(crate) struct Catalog {
    path: PathBuf,
    #[cfg(test)]
    after_check: Option<fn(&Path)>,
}

impl Catalog {
    pub(crate) fn open(path: &Path) -> Result<Self, BankError> {
        open_private(path, FileAction::Write)?;
        let catalog = Self {
            path: path.to_owned(),
            #[cfg(test)]
            after_check: None,
        };
        let mut connection = catalog.connect()?;
        migrate(&mut connection)?;
        Ok(catalog)
    }

    fn connect(&self) -> Result<Connection, BankError> {
        refuse_link_if_present(&self.path)?;
        for sidecar in sidecars_of(&self.path) {
            refuse_link_if_present(&sidecar)?;
        }
        #[cfg(test)]
        if let Some(hook) = self.after_check {
            hook(&self.path);
        }
        let connection =
            Connection::open_with_flags(&self.path, OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        connection.create_scalar_function(
            "casefold",
            1,
            FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC,
            |context| {
                let value: Option<String> = context.get(0)?;
                Ok(value.map(|text| casefold(&text)))
            },
        )?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(connection)
    }

    pub(crate) fn read<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        let connection = self.connect()?;
        work(&connection)
    }

    pub(crate) fn snapshot<T>(
        &self,
        work: impl FnOnce(&Connection) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        self.read(|connection| {
            let transaction = connection.unchecked_transaction()?;
            work(&transaction)
        })
    }

    pub(crate) fn write<T>(
        &self,
        work: impl FnOnce(&Transaction<'_>) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        let mut connection = self.connect()?;
        let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let value = work(&transaction)?;
        transaction.commit()?;
        Ok(value)
    }
}

pub(crate) fn now() -> Timestamp {
    Timestamp::now()
}

pub(crate) fn to_millis(at: Timestamp) -> i64 {
    at.as_millisecond()
}

pub(crate) fn from_millis(millis: i64) -> Result<Timestamp, BankError> {
    Timestamp::from_millisecond(millis).map_err(BankError::corrupt)
}

pub(crate) fn id_of(
    connection: &Connection,
    sql: &str,
    params: impl rusqlite::Params,
) -> Result<Option<i64>, BankError> {
    Ok(connection.query_row(sql, params, |row| row.get(0)).optional()?)
}
