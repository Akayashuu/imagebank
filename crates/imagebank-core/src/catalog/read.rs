use std::collections::HashSet;

use rusqlite::types::Value as SqlValue;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use super::row::{ENTRY_COLUMNS, ENTRY_JOINS, RawEntry, parse_object};
use super::{Catalog, from_millis, id_of};
use crate::confusables::casefold;
use crate::entry::{Entry, EntryId};
use crate::error::{BankError, Missing};
use crate::image::{ImageFormat, ImageHash};
use crate::listing::{CollectionSummary, JournalField, JournalRow, ProjectSummary, SearchPage, SearchQuery};
use crate::name::Slug;

impl Catalog {
    pub(crate) fn entry(&self, id: EntryId) -> Result<Entry, BankError> {
        self.read(|connection| entry_in(connection, id))
    }

    pub(crate) fn search(&self, query: &SearchQuery) -> Result<SearchPage, BankError> {
        self.read(|connection| {
            let filter = Filter::from_query(query);
            let count_sql = format!("SELECT count(*) {ENTRY_JOINS} {}", filter.clause());
            let total: i64 =
                connection.query_row(&count_sql, params_from_iter(&filter.values), |row| row.get(0))?;
            let page_sql = format!("{} LIMIT ? OFFSET ?", filter.ordered_entries_sql());
            let mut values = filter.values;
            values.push(SqlValue::Integer(i64::from(query.limit)));
            values.push(SqlValue::Integer(i64::from(query.offset)));
            let entries = read_entries(connection, &page_sql, &values)?;
            Ok(SearchPage {
                entries,
                total: u64::try_from(total).map_err(BankError::corrupt)?,
            })
        })
    }

    pub(crate) fn collection_entries_after(
        connection: &Connection,
        project: &Slug,
        collection: &Slug,
        after: i64,
        limit: usize,
    ) -> Result<Vec<Entry>, BankError> {
        let mut filter = Filter::from_query(&SearchQuery {
            project: Some(project.clone()),
            collection: Some(collection.clone()),
            ..SearchQuery::default()
        });
        filter.add("e.id > ?", [SqlValue::Integer(after)]);
        let sql = format!(
            "SELECT {ENTRY_COLUMNS} {ENTRY_JOINS} {} ORDER BY e.id LIMIT ?",
            filter.clause()
        );
        let mut values = filter.values;
        values.push(SqlValue::Integer(i64::try_from(limit).unwrap_or(i64::MAX)));
        read_entries(connection, &sql, &values)
    }

    pub(crate) fn require_project(&self, project: &Slug) -> Result<(), BankError> {
        self.read(|connection| {
            project_id(connection, project)?
                .map(|_| ())
                .ok_or_else(|| BankError::NotFound(Missing::Project(project.clone())))
        })
    }

    pub(crate) fn require_collection(&self, project: &Slug, collection: &Slug) -> Result<(), BankError> {
        self.read(|connection| {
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
        self.read(|connection| {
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
        self.read(|connection| Self::collections_in(connection, project))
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
        self.read(|connection| {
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
        self.read(|connection| {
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
        self.read(|connection| {
            let mut statement = connection.prepare(&sql)?;
            let stored = statement
                .query_map(params_from_iter(hashes.iter().map(|hash| hash.as_str())), |row| {
                    row.get(0)
                })?
                .collect::<Result<_, _>>()?;
            Ok(stored)
        })
    }

    pub(crate) fn image_hashes(&self) -> Result<HashSet<String>, BankError> {
        self.read(|connection| {
            let mut statement = connection.prepare("SELECT hash FROM image")?;
            let hashes = statement
                .query_map([], |row| row.get(0))?
                .collect::<Result<_, _>>()?;
            Ok(hashes)
        })
    }

    pub(crate) fn entry_names(
        &self,
        project: &Slug,
        collection: &Slug,
    ) -> Result<HashSet<String>, BankError> {
        self.read(|connection| collection_names(connection, project, collection))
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

struct Filter {
    conditions: Vec<String>,
    values: Vec<SqlValue>,
}

impl Filter {
    fn from_query(query: &SearchQuery) -> Self {
        let mut filter = Self {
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
                "(casefold(e.name) LIKE ? ESCAPE '\\' OR casefold(g.prompt) LIKE ? ESCAPE '\\' \
                 OR casefold(g.negative) LIKE ? ESCAPE '\\' OR casefold(a.note) LIKE ? ESCAPE '\\')",
                [text(&pattern), text(&pattern), text(&pattern), text(&pattern)],
            );
        }
        filter
    }

    fn ordered_entries_sql(&self) -> String {
        format!(
            "SELECT {ENTRY_COLUMNS} {ENTRY_JOINS} {} ORDER BY e.created_at DESC, e.id DESC",
            self.clause()
        )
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

fn read_entries(connection: &Connection, sql: &str, values: &[SqlValue]) -> Result<Vec<Entry>, BankError> {
    let mut statement = connection.prepare(sql)?;
    let entries = statement
        .query_map(params_from_iter(values), RawEntry::from_row)?
        .map(|raw| raw.map_err(BankError::from).and_then(RawEntry::into_entry))
        .collect::<Result<_, _>>()?;
    Ok(entries)
}

fn text(value: &str) -> SqlValue {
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

    use super::{Catalog, Filter};
    use crate::listing::SearchQuery;

    fn plan_for(query: &SearchQuery) -> String {
        let directory = TempDir::new().expect("temp dir");
        let catalog = Catalog::open(&directory.path().join("imagebank.db")).expect("catalog");
        let filter = Filter::from_query(query);
        catalog
            .read(|connection| {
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
        let plan = plan_for(&query);
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }

    #[test]
    fn the_whole_catalog_listing_reads_its_entries_in_order_without_sorting() {
        let plan = plan_for(&SearchQuery::default());
        assert!(!plan.contains("TEMP B-TREE"), "{plan}");
    }
}
