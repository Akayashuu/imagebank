mod held;
mod migrate;
mod read;
mod row;
#[cfg(test)]
mod tests;
mod write;

use std::path::Path;
use std::sync::Arc;
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::ffi::SQLITE_CANTOPEN_SYMLINK;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};

use self::held::HeldDatabase;
use self::migrate::migrate;

use crate::confusables::casefold;
use crate::error::{BankError, Refusal};
use crate::private_file::refused;
use crate::root::PinnedDir;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);

#[derive(Debug, Clone)]
pub(crate) struct Catalog {
    held: Arc<HeldDatabase>,
}

impl Catalog {
    pub(crate) fn open(root: &PinnedDir, name: &str) -> Result<Self, BankError> {
        let catalog = Self {
            held: Arc::new(HeldDatabase::open(root, name)?),
        };
        let mut connection = catalog.connect()?;
        migrate(&mut connection)?;
        Ok(catalog)
    }

    fn connect(&self) -> Result<Connection, BankError> {
        self.connect_between(|| {})
    }

    fn connect_between(&self, between_check_and_open: impl FnOnce()) -> Result<Connection, BankError> {
        self.held.check()?;
        between_check_and_open();
        let flags = OpenFlags::default() | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let connection = Connection::open_with_flags(self.held.path(), flags)
            .map_err(|error| open_failure(error, self.held.path()))?;
        self.held.check()?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        connection.query_row("SELECT count(*) FROM sqlite_master", [], |_| Ok(()))?;
        self.held.check()?;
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

fn open_failure(error: rusqlite::Error, path: &Path) -> BankError {
    let symlink = error
        .sqlite_error()
        .is_some_and(|failure| failure.extended_code == SQLITE_CANTOPEN_SYMLINK);
    if symlink {
        refused(path, Refusal::Link)
    } else {
        BankError::from(error)
    }
}
