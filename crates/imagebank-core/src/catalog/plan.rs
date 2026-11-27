use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, params_from_iter};

use super::read::text;
use super::row::{
    COLLECTION_FIRST, ENTRY_JOINS, ENTRY_JOINS_ANNOTATION_FIRST, ENTRY_JOINS_ENTRY_FIRST, GENERATION_FIRST,
    PROJECT_FIRST, TAG_FIRST,
};
use crate::error::{BankError, IndexAction};
use crate::listing::SearchQuery;
use crate::name::Slug;

pub(super) const SELECTIVE_MATCHES: i64 = 2_000;

pub(super) struct Choice<'a> {
    pub(super) joins: &'static str,
    pub(super) tag: Option<&'a Slug>,
}

impl Choice<'static> {
    fn plain(joins: &'static str) -> Self {
        Self { joins, tag: None }
    }
}

struct Driver<'a> {
    choice: Choice<'a>,
    from: &'static str,
    condition: &'static str,
    value: SqlValue,
}

pub(super) fn plan_for<'a>(connection: &Connection, query: &'a SearchQuery) -> Result<Choice<'a>, BankError> {
    if query.statuses.is_empty() {
        return Ok(Choice::plain(ENTRY_JOINS));
    }
    let placeholders = vec!["?"; query.statuses.len()].join(", ");
    let statuses = query
        .statuses
        .iter()
        .map(|status| text(status.as_str()))
        .collect();
    let status_matches = bounded_matches(
        connection,
        "annotation a",
        &format!("a.status IN ({placeholders})"),
        statuses,
    )?;
    if status_matches <= SELECTIVE_MATCHES {
        return Ok(Choice::plain(ENTRY_JOINS_ANNOTATION_FIRST));
    }
    Ok(selective_driver(connection, query)?.unwrap_or(Choice::plain(ENTRY_JOINS_ENTRY_FIRST)))
}

fn selective_driver<'a>(
    connection: &Connection,
    query: &'a SearchQuery,
) -> Result<Option<Choice<'a>>, BankError> {
    let mut best: Option<(i64, Choice<'a>)> = None;
    for driver in drivers(query) {
        let matches = bounded_matches(connection, driver.from, driver.condition, vec![driver.value])?;
        let beats_best = best.as_ref().is_none_or(|(known, _)| matches < *known);
        if matches <= SELECTIVE_MATCHES && beats_best {
            best = Some((matches, driver.choice));
        }
    }
    Ok(best.map(|(_, choice)| choice))
}

fn drivers(query: &SearchQuery) -> Vec<Driver<'_>> {
    let mut drivers = Vec::new();
    if let Some(seed) = query.seed {
        drivers.push(Driver {
            choice: Choice::plain(GENERATION_FIRST),
            from: "generation g",
            condition: "g.seed = ?",
            value: SqlValue::Integer(seed),
        });
    }
    if let Some(generator) = &query.generator {
        drivers.push(Driver {
            choice: Choice::plain(GENERATION_FIRST),
            from: "generation g",
            condition: "g.generator = ?",
            value: text(generator.as_str()),
        });
    }
    for tag in &query.tags {
        drivers.push(Driver {
            choice: Choice {
                joins: TAG_FIRST,
                tag: Some(tag),
            },
            from: "tag t",
            condition: "t.tag = ?",
            value: text(tag.as_str()),
        });
    }
    if let Some(collection) = &query.collection {
        drivers.push(Driver {
            choice: Choice::plain(COLLECTION_FIRST),
            from: "collection c JOIN entry e ON e.collection_id = c.id",
            condition: "c.name = ?",
            value: text(collection.as_str()),
        });
    }
    if let Some(project) = &query.project {
        drivers.push(Driver {
            choice: Choice::plain(PROJECT_FIRST),
            from: "project p JOIN collection c ON c.project_id = p.id JOIN entry e ON e.collection_id = c.id",
            condition: "p.name = ?",
            value: text(project.as_str()),
        });
    }
    drivers
}

fn bounded_matches(
    connection: &Connection,
    from: &str,
    condition: &str,
    mut values: Vec<SqlValue>,
) -> Result<i64, BankError> {
    values.push(SqlValue::Integer(SELECTIVE_MATCHES + 1));
    let sql = format!("SELECT count(*) FROM (SELECT 1 FROM {from} WHERE {condition} LIMIT ?)");
    connection
        .query_row(&sql, params_from_iter(values), |row| row.get(0))
        .map_err(|error| BankError::from(error).during(IndexAction::Count))
}
