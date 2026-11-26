use std::collections::HashSet;

use rusqlite::{Connection, Transaction, TransactionBehavior, params};

use crate::confusables::skeleton_of;
use crate::error::BankError;

const INIT: &str = include_str!("../../migrations/0001_init.sql");
const LEGACY_KEY_SEPARATOR: char = '\u{0}';

enum Step {
    Sql(&'static str),
    NameSkeletons,
}

const STEPS: [Step; 2] = [Step::Sql(INIT), Step::NameSkeletons];

pub(super) fn migrate(connection: &mut Connection) -> Result<(), BankError> {
    let transaction = connection.transaction_with_behavior(TransactionBehavior::Immediate)?;
    let current: i64 = transaction.query_row("PRAGMA user_version", [], |row| row.get(0))?;
    for (version, step) in (1_i64..).zip(STEPS) {
        if version > current {
            step.apply(&transaction)?;
            transaction.pragma_update(None, "user_version", version)?;
        }
    }
    transaction.commit()?;
    Ok(())
}

impl Step {
    fn apply(&self, transaction: &Transaction<'_>) -> Result<(), BankError> {
        match self {
            Self::Sql(script) => transaction.execute_batch(script).map_err(BankError::from),
            Self::NameSkeletons => add_name_skeletons(transaction),
        }
    }
}

fn add_name_skeletons(transaction: &Transaction<'_>) -> Result<(), BankError> {
    transaction.execute("ALTER TABLE entry ADD COLUMN name_skeleton TEXT", [])?;
    let rows = entries_by_id(transaction)?;
    let mut taken = HashSet::new();
    for (id, collection_id, name) in rows {
        let skeleton = skeleton_of(&name);
        let key = if taken.insert((collection_id, skeleton.clone())) {
            skeleton
        } else {
            format!("{skeleton}{LEGACY_KEY_SEPARATOR}{id}")
        };
        transaction.execute(
            "UPDATE entry SET name_skeleton = ? WHERE id = ?",
            params![key, id],
        )?;
    }
    transaction.execute(
        "CREATE UNIQUE INDEX entry_name_skeleton ON entry (collection_id, name_skeleton)",
        [],
    )?;
    Ok(())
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
