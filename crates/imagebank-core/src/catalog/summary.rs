use std::collections::HashMap;

use rusqlite::{Connection, Params, params};

use super::read::project_id;
use super::row::parse_object;
use super::{Catalog, from_millis};
use crate::error::{BankError, IndexAction, Missing};
use crate::listing::{CollectionSummary, ProjectCollections, ProjectSummary};
use crate::name::Slug;

const PROJECT_SELECT: &str = "SELECT p.name, p.description, p.created_at, \
     (SELECT count(*) FROM collection c WHERE c.project_id = p.id), \
     (SELECT count(*) FROM entry e JOIN collection c ON c.id = e.collection_id WHERE c.project_id = p.id) \
     FROM project p";

const COLLECTION_SELECT: &str = "SELECT p.name, c.name, c.purpose, c.metadata, c.created_at, \
     (SELECT count(*) FROM entry e WHERE e.collection_id = c.id) \
     FROM collection c JOIN project p ON p.id = c.project_id";

impl Catalog {
    pub(crate) fn projects(&self) -> Result<Vec<ProjectSummary>, BankError> {
        self.read(IndexAction::Read, |connection| {
            project_rows(connection, "ORDER BY p.name", [])
        })
    }

    pub(crate) fn project_summary(&self, project: &Slug) -> Result<ProjectSummary, BankError> {
        self.read(IndexAction::Read, |connection| {
            project_rows(connection, "WHERE p.name = ?", [project.as_str()])?
                .pop()
                .ok_or_else(|| BankError::NotFound(Missing::Project(project.clone())))
        })
    }

    pub(crate) fn projects_with_collections(&self) -> Result<Vec<ProjectCollections>, BankError> {
        self.snapshot(IndexAction::Read, |connection| {
            let projects = project_rows(connection, "ORDER BY p.name", [])?;
            let mut by_project: HashMap<Slug, Vec<CollectionSummary>> = HashMap::new();
            for collection in collection_rows(connection, "ORDER BY c.name DESC", [])? {
                by_project
                    .entry(collection.project.clone())
                    .or_default()
                    .push(collection);
            }
            Ok(projects
                .into_iter()
                .map(|project| ProjectCollections {
                    collections: by_project.remove(&project.name).unwrap_or_default(),
                    project,
                })
                .collect())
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
        collection_rows(
            connection,
            "WHERE p.name = ? ORDER BY c.name DESC",
            params![project.as_str()],
        )
    }
}

fn project_rows(
    connection: &Connection,
    tail: &str,
    values: impl Params,
) -> Result<Vec<ProjectSummary>, BankError> {
    let mut statement = connection.prepare(&format!("{PROJECT_SELECT} {tail}"))?;
    let rows = statement.query_map(values, |row| {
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
}

fn collection_rows(
    connection: &Connection,
    tail: &str,
    values: impl Params,
) -> Result<Vec<CollectionSummary>, BankError> {
    let mut statement = connection.prepare(&format!("{COLLECTION_SELECT} {tail}"))?;
    let rows = statement.query_map(values, |row| {
        Ok((
            row.get::<_, String>(0)?,
            row.get::<_, String>(1)?,
            row.get::<_, String>(2)?,
            row.get::<_, String>(3)?,
            row.get::<_, i64>(4)?,
            row.get::<_, i64>(5)?,
        ))
    })?;
    rows.map(|row| {
        let (project, name, purpose, metadata, created_at, entries) = row?;
        Ok(CollectionSummary {
            project: project.parse()?,
            name: name.parse()?,
            purpose,
            metadata: parse_object(&metadata)?,
            created_at: from_millis(created_at)?,
            entries: count(entries)?,
        })
    })
    .collect()
}

fn count(value: i64) -> Result<u64, BankError> {
    u64::try_from(value).map_err(BankError::corrupt)
}
