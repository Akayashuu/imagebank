use std::collections::{HashMap, HashSet};

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::confusables::skeleton_of;
use crate::error::BankError;

const INIT: &str = include_str!("../../migrations/0001_init.sql");
const LISTING_INDEXES: &str = include_str!("../../migrations/0002_listing_indexes.sql");
const SEARCH_COLUMNS: &str = include_str!("../../migrations/0003_search_columns.sql");
const ANNOTATION_STATUS: &str = include_str!("../../migrations/0004_annotation_status.sql");
const JOURNAL_VIA: &str = include_str!("../../migrations/0005_journal_via.sql");
const LEGACY_KEY_SEPARATOR: char = '\u{0}';
const TEMPORARY_KEY_PREFIX: char = '\u{1}';
const KEYED_BEFORE_THE_FINAL_RULE: i64 = 3;

const ENTRY_REBUILT: &str = "CREATE TABLE entry_rebuilt (
    id INTEGER PRIMARY KEY,
    collection_id INTEGER NOT NULL REFERENCES collection (id) ON DELETE CASCADE,
    image_hash TEXT NOT NULL REFERENCES image (hash),
    name TEXT NOT NULL,
    origin TEXT NOT NULL,
    source_path TEXT,
    created_at INTEGER NOT NULL,
    name_skeleton TEXT NOT NULL,
    UNIQUE (collection_id, name),
    UNIQUE (collection_id, name_skeleton)
)";

const ENTRY_REBUILD_COPY: &str = "INSERT INTO entry_rebuilt (id, collection_id, image_hash, name, origin, source_path, created_at, name_skeleton)
    SELECT id, collection_id, image_hash, name, origin, source_path, created_at,
        CASE WHEN first_of_skeleton = 1 THEN skeleton_key ELSE skeleton_key || char(0) || id END
    FROM (
        SELECT e.*, skeleton(e.name) AS skeleton_key,
            row_number() OVER (PARTITION BY e.collection_id, skeleton(e.name) ORDER BY e.id) AS first_of_skeleton
        FROM entry AS e
    )
    ORDER BY id;";

const ENTRY_SWAP: &str = "DROP TABLE entry;
    ALTER TABLE entry_rebuilt RENAME TO entry;
    CREATE INDEX entry_image ON entry (image_hash);
    CREATE INDEX entry_collection_created ON entry (collection_id, created_at, id);
    CREATE INDEX entry_created ON entry (created_at, id);";

enum Step {
    Sql(&'static str),
    NameSkeletons,
    RekeyNameSkeletons,
}

static STEPS: [Step; 7] = [
    Step::Sql(INIT),
    Step::Sql(LISTING_INDEXES),
    Step::NameSkeletons,
    Step::RekeyNameSkeletons,
    Step::Sql(SEARCH_COLUMNS),
    Step::Sql(ANNOTATION_STATUS),
    Step::Sql(JOURNAL_VIA),
];

pub(super) fn migrate(connection: &mut Connection) -> Result<(), BankError> {
    let foreign_keys = connection.query_row("PRAGMA foreign_keys", [], |row| row.get::<_, i64>(0))? == 1;
    connection.pragma_update(None, "foreign_keys", false)?;
    let outcome = migrate_steps(connection);
    let restored = connection.pragma_update(None, "foreign_keys", foreign_keys);
    outcome.and(restored.map_err(BankError::from))
}

fn pending(current: i64) -> impl Iterator<Item = (i64, &'static Step)> {
    (1_i64..)
        .zip(STEPS.iter())
        .filter(move |(version, _)| *version > current)
}

fn migrate_steps(connection: &mut Connection) -> Result<(), BankError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (version, step) in pending(current) {
        if step.runs_on(current) {
            step.apply(&transaction)
                .map_err(|error| error.in_migration(version))?;
        }
        transaction.pragma_update(None, "user_version", version)?;
    }
    transaction.commit()?;
    Ok(())
}

impl Step {
    fn runs_on(&self, current: i64) -> bool {
        match self {
            Self::RekeyNameSkeletons => current >= KEYED_BEFORE_THE_FINAL_RULE,
            Self::Sql(_) | Self::NameSkeletons => true,
        }
    }

    fn apply(&self, transaction: &Transaction<'_>) -> Result<(), BankError> {
        match self {
            Self::Sql(script) => transaction.execute_batch(script).map_err(BankError::from),
            Self::NameSkeletons => rebuild_entries_with_name_skeletons(transaction),
            Self::RekeyNameSkeletons => rekey_name_skeletons(transaction),
        }
    }
}

fn rebuild_entries_with_name_skeletons(transaction: &Transaction<'_>) -> Result<(), BankError> {
    transaction.execute_batch(ENTRY_REBUILT)?;
    transaction.execute_batch(ENTRY_REBUILD_COPY)?;
    transaction.execute_batch(ENTRY_SWAP)?;
    ensure_foreign_keys_hold(transaction)
}

fn rekey_name_skeletons(transaction: &Transaction<'_>) -> Result<(), BankError> {
    let stored = stored_name_skeletons(transaction)?;
    let changed: Vec<(i64, String)> = name_skeleton_keys(&entries_by_id(transaction)?)
        .into_iter()
        .filter(|(id, key)| stored.get(id) != Some(key))
        .collect();
    for (id, _) in &changed {
        transaction.execute(
            "UPDATE entry SET name_skeleton = ? WHERE id = ?",
            params![format!("{TEMPORARY_KEY_PREFIX}{id}"), id],
        )?;
    }
    for (id, key) in &changed {
        transaction.execute(
            "UPDATE entry SET name_skeleton = ? WHERE id = ?",
            params![key, id],
        )?;
    }
    Ok(())
}

fn name_skeleton_keys(rows: &[(i64, i64, String)]) -> Vec<(i64, String)> {
    let mut taken = HashSet::new();
    rows.iter()
        .map(|(id, collection_id, name)| {
            let skeleton = skeleton_of(name);
            let key = if taken.insert((*collection_id, skeleton.clone())) {
                skeleton
            } else {
                format!("{skeleton}{LEGACY_KEY_SEPARATOR}{id}")
            };
            (*id, key)
        })
        .collect()
}

fn ensure_foreign_keys_hold(transaction: &Transaction<'_>) -> Result<(), BankError> {
    let mut tables = tables_referencing_entry(transaction)?;
    tables.push("entry".to_owned());
    for table in &tables {
        let quoted = table.replace('"', "\"\"");
        let mut statement = transaction.prepare(&format!("PRAGMA foreign_key_check(\"{quoted}\")"))?;
        let mut violations = statement.query([])?;
        if let Some(violation) = violations.next()? {
            let parent: String = violation.get(2)?;
            return Err(BankError::corrupt(format!(
                "the {table} table holds a row pointing at a missing {parent} row"
            )));
        }
    }
    Ok(())
}

fn tables_referencing_entry(transaction: &Transaction<'_>) -> Result<Vec<String>, BankError> {
    let mut statement = transaction.prepare(
        "SELECT DISTINCT m.name FROM sqlite_master AS m, pragma_foreign_key_list(m.name) AS f \
         WHERE m.type = 'table' AND f.\"table\" = 'entry' ORDER BY m.name",
    )?;
    let names = statement.query_map([], |row| row.get::<_, String>(0))?;
    Ok(names.collect::<Result<_, _>>()?)
}

fn entries_by_id(transaction: &Transaction<'_>) -> Result<Vec<(i64, i64, String)>, BankError> {
    let mut statement = transaction.prepare("SELECT id, collection_id, name FROM entry ORDER BY id")?;
    let rows = statement.query_map([], |row| {
        Ok((
            row.get::<_, i64>(0)?,
            row.get::<_, i64>(1)?,
            row.get::<_, String>(2)?,
        ))
    })?;
    Ok(rows.collect::<Result<_, _>>()?)
}

fn stored_name_skeletons(transaction: &Transaction<'_>) -> Result<HashMap<i64, String>, BankError> {
    let mut statement = transaction.prepare("SELECT id, name_skeleton FROM entry")?;
    let rows = statement.query_map([], |row| Ok((row.get::<_, i64>(0)?, row.get::<_, String>(1)?)))?;
    Ok(rows.collect::<Result<_, _>>()?)
}

#[cfg(test)]
mod tests;
