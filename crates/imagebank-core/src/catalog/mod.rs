mod held;
mod migrate;
mod plan;
mod read;
mod row;
mod summary;
#[cfg(test)]
mod tests;
#[cfg(test)]
pub(crate) mod work;
mod write;

use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use rusqlite::ffi::SQLITE_CANTOPEN_SYMLINK;
use rusqlite::functions::FunctionFlags;
#[cfg(test)]
use rusqlite::trace::{TraceEvent, TraceEventCodes};
use rusqlite::{Connection, OpenFlags, OptionalExtension, Transaction, TransactionBehavior};

use self::held::HeldDatabase;
use self::migrate::migrate;

use crate::confusables::{casefold, skeleton_of};
use crate::error::{BankError, IndexAction, Refusal};
use crate::private_file::refused;
use crate::root::PinnedDir;

const BUSY_TIMEOUT: Duration = Duration::from_secs(5);
const IDLE_CONNECTIONS: usize = 4;

#[derive(Debug, Clone)]
pub(crate) struct Catalog {
    held: Arc<HeldDatabase>,
    idle: Arc<Mutex<Vec<Connection>>>,
    #[cfg(test)]
    work: Arc<work::QueryWork>,
}

impl Catalog {
    pub(crate) fn open(root: &PinnedDir, name: &str) -> Result<Self, BankError> {
        let catalog = Self {
            held: Arc::new(HeldDatabase::open(root, name)?),
            idle: Arc::default(),
            #[cfg(test)]
            work: Arc::default(),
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
        self.held.check()?;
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
        register_functions(&connection)?;
        connection.pragma_update(None, "synchronous", "NORMAL")?;
        #[cfg(test)]
        let connection = self.traced(connection)?;
        Ok(connection)
    }

    #[cfg(test)]
    fn traced(&self, mut connection: Connection) -> Result<Connection, BankError> {
        let work = Arc::clone(&self.work);
        connection.trace_v2(
            TraceEventCodes::SQLITE_TRACE_PROFILE,
            Some(move |event: TraceEvent<'_>| work.record(&event)),
        )?;
        Ok(connection)
    }

    #[cfg(test)]
    pub(crate) fn work(&self) -> &work::QueryWork {
        &self.work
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

fn open_failure(error: rusqlite::Error, path: &Path) -> BankError {
    let symlink = error
        .sqlite_error()
        .is_some_and(|failure| failure.extended_code.get() == SQLITE_CANTOPEN_SYMLINK);
    if symlink {
        refused(path, Refusal::Link)
    } else {
        BankError::from(error)
    }
}

#[cfg(test)]
mod pool {
    use tempfile::TempDir;

    use super::Catalog;
    use crate::error::{BankError, IndexAction};
    use crate::root::PinnedDir;

    #[test]
    fn calls_reuse_the_connection_the_previous_call_left() {
        let directory = TempDir::new().unwrap();
        let root = PinnedDir::open_root(directory.path()).unwrap();
        let catalog = Catalog::open(&root, "imagebank.db").unwrap();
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
