use std::collections::HashSet;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::plan::plan_for;
use super::row::{ENTRY_COLUMNS, ENTRY_JOINS, RawEntry, parse_object};
use super::{Catalog, from_millis, id_of, to_millis};
use crate::confusables::casefold;
use crate::entry::{Entry, EntryId};
use crate::error::{BankError, IndexAction, Missing};
use crate::image::{ImageFormat, ImageHash};
use crate::listing::{
    CollectionSummary, Cursor, JournalField, JournalRow, ProjectSummary, SearchPage, SearchQuery,
};
use crate::name::Slug;

fn count_matches(connection: &Connection, query: &SearchQuery) -> Result<u64, BankError> {
    let counted = Filter::from_query(query, ENTRY_JOINS, None);
    let count_sql = format!("SELECT count(*) {ENTRY_JOINS} {}", counted.clause());
    let total: i64 = connection
        .query_row(&count_sql, params_from_iter(&counted.values), |row| row.get(0))
        .map_err(|error| BankError::from(error).during(IndexAction::Count))?;
    u64::try_from(total).map_err(BankError::corrupt)
}

impl Catalog {
    pub(crate) fn entry(&self, id: EntryId) -> Result<Entry, BankError> {
        self.read(IndexAction::Read, |connection| entry_in(connection, id))
    }

    pub(crate) fn search(&self, query: &SearchQuery) -> Result<SearchPage, BankError> {
        self.snapshot(IndexAction::Search, |connection| {
            let choice = plan_for(connection, query)?;
            let total = match query.after {
                None => Some(count_matches(connection, query)?),
                Some(_) => None,
            };
            let page = Filter::from_query(query, choice.joins, choice.tag).after(query.after);
            let page_sql = format!("{} LIMIT ? OFFSET ?", page.ordered_entries_sql());
            let mut values = page.values;
            values.push(SqlValue::Integer(i64::from(query.limit)));
            values.push(SqlValue::Integer(i64::from(query.offset)));
            let entries = read_entries(connection, &page_sql, &values)?;
            let next = next_cursor(&entries, query.limit);
            Ok(SearchPage { entries, total, next })
        })
    }

    pub(crate) fn for_each_collection_entry(
        connection: &Connection,
        project: &Slug,
        collection: &Slug,
        mut visit: impl FnMut(Entry) -> Result<(), BankError>,
    ) -> Result<(), BankError> {
        let filter = Filter::from_query(
            &SearchQuery {
                project: Some(project.clone()),
                collection: Some(collection.clone()),
                ..SearchQuery::default()
            },
            ENTRY_JOINS,
            None,
        );
        let mut statement = connection.prepare(&filter.ordered_entries_sql())?;
        let rows = statement.query_map(params_from_iter(&filter.values), RawEntry::from_row)?;
        for raw in rows {
            visit(raw.map_err(BankError::from).and_then(RawEntry::into_entry)?)?;
        }
        Ok(())
    }

    pub(crate) fn require_project(&self, project: &Slug) -> Result<(), BankError> {
        self.read(IndexAction::Read, |connection| {
            project_id(connection, project)?
                .map(|_| ())
                .ok_or_else(|| BankError::NotFound(Missing::Project(project.clone())))
        })
    }

    pub(crate) fn require_collection(&self, project: &Slug, collection: &Slug) -> Result<(), BankError> {
        self.read(IndexAction::Read, |connection| {
            id_of(
                connection,
                "SELECT c.id FROM collection c JOIN project p ON p.id = c.project_id \
                 WHERE p.name = ? AND c.name = ?",
                params![project.as_str(), collection.as_str()],
            )?
            .map(|_| ())
            .ok_or_else(|| {
                BankError::NotFound(Missing::Collection {
                    project: project.clone(),
                    collection: collection.clone(),
                })
            })
        })
    }

    pub(crate) fn projects(&self) -> Result<Vec<ProjectSummary>, BankError> {
        self.read(IndexAction::Read, |connection| {
            let mut statement = connection.prepare(
                "SELECT p.name, p.description, p.created_at, \
                 (SELECT count(*) FROM collection c WHERE c.project_id = p.id), \
                 (SELECT count(*) FROM entry e JOIN collection c ON c.id = e.collection_id WHERE c.project_id = p.id) \
                 FROM project p ORDER BY p.name",
            )?;
            let rows = statement.query_map([], |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, i64>(2)?,
                    row.get::<_, i64>(3)?,
                    row.get::<_, i64>(4)?,
                ))
            })?;
            rows.map(|row| {
                let (name, description, created_at, collections, entries) = row?;
                Ok(ProjectSummary {
                    name: name.parse()?,
                    description,
                    created_at: from_millis(created_at)?,
                    collections: count(collections)?,
                    entries: count(entries)?,
                })
            })
            .collect()
        })
    }

    pub(crate) fn collections(&self, project: &Slug) -> Result<Vec<CollectionSummary>, BankError> {
        self.read(IndexAction::Read, |connection| {
            Self::collections_in(connection, project)
        })
    }

    pub(crate) fn collections_in(
        connection: &Connection,
        project: &Slug,
    ) -> Result<Vec<CollectionSummary>, BankError> {
        project_id(connection, project)?
            .ok_or_else(|| BankError::NotFound(Missing::Project(project.clone())))?;
        let mut statement = connection.prepare(
            "SELECT c.name, c.purpose, c.metadata, c.created_at, \
                 (SELECT count(*) FROM entry e WHERE e.collection_id = c.id) \
                 FROM collection c JOIN project p ON p.id = c.project_id \
                 WHERE p.name = ? ORDER BY c.name DESC",
        )?;
        let rows = statement.query_map([project.as_str()], |row| {
            Ok((
                row.get::<_, String>(0)?,
                row.get::<_, String>(1)?,
                row.get::<_, String>(2)?,
                row.get::<_, i64>(3)?,
                row.get::<_, i64>(4)?,
            ))
        })?;
        rows.map(|row| {
            let (name, purpose, metadata, created_at, entries) = row?;
            Ok(CollectionSummary {
                project: project.clone(),
                name: name.parse()?,
                purpose,
                metadata: parse_object(&metadata)?,
                created_at: from_millis(created_at)?,
                entries: count(entries)?,
            })
        })
        .collect()
    }

    pub(crate) fn history(&self, id: EntryId) -> Result<Vec<JournalRow>, BankError> {
        self.read(IndexAction::Read, |connection| {
            entry_in(connection, id)?;
            let mut statement = connection.prepare(
                "SELECT at, actor, field, before, after FROM journal WHERE entry_id = ? ORDER BY id",
            )?;
            let rows = statement.query_map([id.get()], |row| {
                Ok((
                    row.get::<_, i64>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, String>(2)?,
                    row.get::<_, Option<String>>(3)?,
                    row.get::<_, Option<String>>(4)?,
                ))
            })?;
            rows.map(|row| {
                let (at, actor, field, before, after) = row?;
                Ok(JournalRow {
                    at: from_millis(at)?,
                    actor: actor.parse()?,
                    field: JournalField::parse_stored(&field)
                        .ok_or_else(|| BankError::corrupt(format!("journal field `{field}`")))?,
                    before,
                    after,
                })
            })
            .collect()
        })
    }

    pub(crate) fn image_format(&self, hash: &ImageHash) -> Result<ImageFormat, BankError> {
        self.read(IndexAction::Read, |connection| {
            let format: Option<String> = connection
                .query_row(
                    "SELECT format FROM image WHERE hash = ?",
                    [hash.as_str()],
                    |row| row.get(0),
                )
                .optional()?;
            let format = format.ok_or_else(|| BankError::NotFound(Missing::Image(hash.clone())))?;
            format
                .parse()
                .map_err(|_unknown| BankError::corrupt(format!("format `{format}`")))
        })
    }

    pub(crate) fn stored_among(&self, hashes: &[&ImageHash]) -> Result<HashSet<String>, BankError> {
        if hashes.is_empty() {
            return Ok(HashSet::new());
        }
        let placeholders = vec!["?"; hashes.len()].join(", ");
        let sql = format!("SELECT hash FROM image WHERE hash IN ({placeholders})");
        self.read(IndexAction::Read, |connection| {
            let mut statement = connection.prepare(&sql)?;
            let stored = statement
                .query_map(params_from_iter(hashes.iter().map(|hash| hash.as_str())), |row| {
                    row.get(0)
                })?
                .collect::<Result<_, _>>()?;
            Ok(stored)
        })
    }

    pub(crate) fn entry_names(
        &self,
        project: &Slug,
        collection: &Slug,
    ) -> Result<HashSet<String>, BankError> {
        self.read(IndexAction::Read, |connection| {
            collection_names(connection, project, collection)
        })
    }
}

pub(super) fn collection_names(
    connection: &Connection,
    project: &Slug,
    collection: &Slug,
) -> Result<HashSet<String>, BankError> {
    let mut statement = connection.prepare(
        "SELECT e.name FROM entry e JOIN collection c ON c.id = e.collection_id \
         JOIN project p ON p.id = c.project_id WHERE p.name = ? AND c.name = ?",
    )?;
    let names = statement
        .query_map(params![project.as_str(), collection.as_str()], |row| row.get(0))?
        .collect::<Result<_, _>>()?;
    Ok(names)
}

pub(super) fn entry_in(connection: &Connection, id: EntryId) -> Result<Entry, BankError> {
    let sql = format!("SELECT {ENTRY_COLUMNS} {ENTRY_JOINS} WHERE e.id = ?");
    let raw = connection
        .query_row(&sql, [id.get()], RawEntry::from_row)
        .optional()?
        .ok_or(BankError::NotFound(Missing::Entry(id)))?;
    raw.into_entry()
}

pub(super) fn project_id(connection: &Connection, project: &Slug) -> Result<Option<i64>, BankError> {
    id_of(
        connection,
        "SELECT id FROM project WHERE name = ?",
        [project.as_str()],
    )
}

fn count(value: i64) -> Result<u64, BankError> {
    u64::try_from(value).map_err(BankError::corrupt)
}

#[derive(Clone)]
struct Filter {
    joins: &'static str,
    conditions: Vec<String>,
    values: Vec<SqlValue>,
}

impl Filter {
    fn from_query(query: &SearchQuery, joins: &'static str, driving_tag: Option<&Slug>) -> Self {
        let mut filter = Self {
            joins,
            conditions: Vec::new(),
            values: Vec::new(),
        };
        if let Some(project) = &query.project {
            filter.add("p.name = ?", [text(project.as_str())]);
        }
        if let Some(collection) = &query.collection {
            filter.add("c.name = ?", [text(collection.as_str())]);
        }
        if !query.statuses.is_empty() {
            let placeholders = vec!["?"; query.statuses.len()].join(", ");
            let statuses = query.statuses.iter().map(|status| text(status.as_str()));
            filter.add(format!("a.status IN ({placeholders})"), statuses);
        }
        for tag in &query.tags {
            filter.add(
                "EXISTS (SELECT 1 FROM tag t WHERE t.entry_id = e.id AND t.tag = ?)",
                [text(tag.as_str())],
            );
        }
        if let Some(tag) = driving_tag {
            filter.add("t.tag = ?", [text(tag.as_str())]);
        }
        if let Some(rating) = query.min_rating {
            filter.add("a.rating >= ?", [SqlValue::Integer(i64::from(rating.get()))]);
        }
        if let Some(generator) = &query.generator {
            filter.add("g.generator = ?", [text(generator.as_str())]);
        }
        if let Some(seed) = query.seed {
            filter.add("g.seed = ?", [SqlValue::Integer(seed)]);
        }
        if let Some(needle) = query.text.as_deref().filter(|needle| !needle.trim().is_empty()) {
            let pattern = like_pattern(&casefold(needle.trim()));
            filter.add(
                "(e.name_casefold LIKE ? ESCAPE '\\' OR g.prompt_casefold LIKE ? ESCAPE '\\' \
                 OR g.negative_casefold LIKE ? ESCAPE '\\' OR a.note_casefold LIKE ? ESCAPE '\\')",
                [text(&pattern), text(&pattern), text(&pattern), text(&pattern)],
            );
        }
        filter
    }

    fn ordered_entries_sql(&self) -> String {
        format!(
            "SELECT {ENTRY_COLUMNS} {} {} ORDER BY e.created_at DESC, e.id DESC",
            self.joins,
            self.clause()
        )
    }

    fn after(mut self, cursor: Option<Cursor>) -> Self {
        if let Some(cursor) = cursor {
            self.add(
                "(e.created_at, e.id) < (?, ?)",
                [
                    SqlValue::Integer(to_millis(cursor.created_at)),
                    SqlValue::Integer(cursor.id.get()),
                ],
            );
        }
        self
    }

    fn add(&mut self, condition: impl Into<String>, values: impl IntoIterator<Item = SqlValue>) {
        self.conditions.push(condition.into());
        self.values.extend(values);
    }

    fn clause(&self) -> String {
        if self.conditions.is_empty() {
            String::new()
        } else {
            format!("WHERE {}", self.conditions.join(" AND "))
        }
    }
}

#[cfg(test)]
pub(super) fn search_plan(connection: &Connection, query: &SearchQuery) -> Result<String, BankError> {
    let choice = plan_for(connection, query)?;
    let filter = Filter::from_query(query, choice.joins, choice.tag);
    let sql = format!("EXPLAIN QUERY PLAN {} LIMIT 100", filter.ordered_entries_sql());
    let mut statement = connection.prepare(&sql)?;
    let details = statement.query_map(params_from_iter(&filter.values), |row| row.get::<_, String>(3))?;
    let lines: Vec<String> = details.collect::<Result<_, _>>()?;
    Ok(lines.join("\n"))
}

fn next_cursor(entries: &[Entry], limit: u32) -> Option<Cursor> {
    let full = usize::try_from(limit).is_ok_and(|limit| entries.len() >= limit);
    entries.last().filter(|_| full).map(|last| Cursor {
        created_at: last.created_at,
        id: last.id,
    })
}

fn read_entries(connection: &Connection, sql: &str, values: &[SqlValue]) -> Result<Vec<Entry>, BankError> {
    let mut statement = connection.prepare(sql)?;
    let entries = statement
        .query_map(params_from_iter(values), RawEntry::from_row)?
        .map(|raw| raw.map_err(BankError::from).and_then(RawEntry::into_entry))
        .collect::<Result<_, _>>()?;
    Ok(entries)
}

pub(super) fn text(value: &str) -> SqlValue {
    SqlValue::Text(value.to_owned())
}

fn like_pattern(needle: &str) -> String {
    let mut pattern = String::with_capacity(needle.len().saturating_add(2));
    pattern.push('%');
    for character in needle.chars() {
        if matches!(character, '%' | '_' | '\\') {
            pattern.push('\\');
        }
        pattern.push(character);
    }
    pattern.push('%');
    pattern
}

#[cfg(test)]
mod tests {
    use rusqlite::params_from_iter;
    use tempfile::TempDir;

    use super::super::plan::plan_for;
    use super::{Catalog, Filter};
    use crate::error::IndexAction;
    use crate::listing::SearchQuery;
    use crate::root::PinnedDir;

    fn listing_plan(query: &SearchQuery) -> String {
        let directory = TempDir::new().expect("temp dir");
        let root = PinnedDir::open_root(directory.path()).expect("root");
        let catalog = Catalog::open(&root, "imagebank.db").expect("catalog");
        catalog
            .read(IndexAction::Read, |connection| {
                let choice = plan_for(connection, query)?;
                let filter = Filter::from_query(query, choice.joins, choice.tag);
                let sql = format!("EXPLAIN QUERY PLAN {}", filter.ordered_entries_sql());
                let mut statement = connection.prepare(&sql)?;
                let details =
                    statement.query_map(params_from_iter(&filter.values), |row| row.get::<_, String>(3))?;
                let lines: Vec<String> = details.collect::<Result<_, _>>()?;
                Ok(lines.join("\n"))
            })
            .expect("query plan")
    }

    #[test]
    fn a_collection_listing_reads_its_entries_in_order_without_sorting() {
        let query = SearchQuery {
            project: Some("project".parse().expect("slug")),
            collection: Some("collection".parse().expect("slug")),
            ..SearchQuery::default()
        };
        let plan = listing_plan(&query);
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    #[test]
    fn the_whole_catalog_listing_reads_its_entries_in_order_without_sorting() {
        let plan = listing_plan(&SearchQuery::default());
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
