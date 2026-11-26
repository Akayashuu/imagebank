mod migrate;
mod plan;
mod read;
mod row;
#[cfg(test)]
mod tests;
mod write;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::functions::FunctionFlags;
use rusqlite::{Connection, OptionalExtension, Transaction, TransactionBehavior};

use self::migrate::migrate;

use crate::confusables::{casefold, skeleton_of};
use crate::error::{BankError, FileAction, IndexAction};
use crate::private_file::open_private;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_CONNECTIONS: usize = 4;

#[derive(Debug, Clone)]
pub(crate) struct Catalog {
    path: PathBuf,
    idle: Arc<Mutex<Vec<Connection>>>,
}

impl Catalog {
    pub(crate) fn open(path: &Path) -> Result<Self, BankError> {
        open_private(path).map_err(BankError::io(FileAction::Write, path))?;
        let catalog = Self {
            path: path.to_owned(),
            idle: Arc::default(),
        };
        let mut connection = catalog.connect()?;
        migrate(&mut connection)?;
        catalog.check_in(connection);
        Ok(catalog)
    }

    fn with_connection<T>(
        &self,
        work: impl FnOnce(&mut Connection) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        let mut connection = self.check_out()?;
        let outcome = work(&mut connection);
        self.check_in(connection);
        outcome
    }

    fn check_out(&self) -> Result<Connection, BankError> {
        let idle = self.idle.lock().ok().and_then(|mut idle| idle.pop());
        match idle {
            Some(connection) => Ok(connection),
            None => self.connect(),
        }
    }

    fn check_in(&self, connection: Connection) {
        let Ok(mut idle) = self.idle.lock() else {
            return;
        };
        if idle.len() < IDLE_CONNECTIONS {
            idle.push(connection);
        }
    }

    fn connect(&self) -> Result<Connection, BankError> {
        let connection = Connection::open(&self.path)?;
        connection.busy_timeout(BUSY_TIMEOUT)?;
        connection.pragma_update_and_check(None, "journal_mode", "WAL", |row| row.get::<_, String>(0))?;
        connection.pragma_update(None, "foreign_keys", "ON")?;
        register_functions(&connection)?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        Ok(connection)
    }

    pub(crate) fn read<T>(
        &self,
        action: IndexAction,
        work: impl FnOnce(&Connection) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        self.with_connection(|connection| work(connection).map_err(|error| error.during(action)))
    }

    pub(crate) fn snapshot<T>(
        &self,
        action: IndexAction,
        work: impl FnOnce(&Connection) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        self.with_connection(|connection| {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Deferred)
                .map_err(|error| BankError::from(error).during(action))?;
            let value = work(&transaction).map_err(|error| error.during(action))?;
            transaction
                .commit()
                .map_err(|error| BankError::from(error).during(action))?;
            Ok(value)
        })
    }

    pub(crate) fn write<T>(
        &self,
        action: IndexAction,
        work: impl FnOnce(&Transaction<'_>) -> Result<T, BankError>,
    ) -> Result<T, BankError> {
        self.with_connection(|connection| {
            let transaction = connection
                .transaction_with_behavior(TransactionBehavior::Immediate)
                .map_err(|error| BankError::from(error).during(action))?;
            let value = work(&transaction).map_err(|error| error.during(action))?;
            transaction
                .commit()
                .map_err(|error| BankError::from(error).during(action))?;
            Ok(value)
        })
    }
}

pub(crate) fn register_functions(connection: &Connection) -> rusqlite::Result<()> {
    let flags = FunctionFlags::SQLITE_UTF8 | FunctionFlags::SQLITE_DETERMINISTIC;
    connection.create_scalar_function("casefold", 1, flags, |context| {
        let value: Option<String> = context.get(0)?;
        Ok(value.map(|text| casefold(&text)))
    })?;
    connection.create_scalar_function("skeleton", 1, flags, |context| {
        let value: Option<String> = context.get(0)?;
        Ok(value.map(|text| skeleton_of(&text)))
    })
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

#[cfg(test)]
mod pool {
    use tempfile::TempDir;

    use super::Catalog;
    use crate::error::BankError;
    use crate::error::IndexAction;

    #[test]
    fn calls_reuse_the_connection_the_previous_call_left() {
        let directory = TempDir::new().unwrap();
        let catalog = Catalog::open(&directory.path().join("imagebank.db")).unwrap();
        for _ in 0..5 {
            catalog
                .read(IndexAction::Read, |connection| {
                    Ok::<_, BankError>(connection.query_row("SELECT 1", [], |_| Ok(()))?)
                })
                .unwrap();
        }
        assert_eq!(catalog.idle.lock().unwrap().len(), 1);
    }
}
