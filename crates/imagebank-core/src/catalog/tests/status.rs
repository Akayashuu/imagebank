use super::*;
use crate::catalog::read;

fn rejected_entries_catalog(rejected: i64) -> (TempDir, Catalog) {
    let (directory, catalog) = catalog();
    add(&catalog, "cats", "seed").unwrap();
    catalog
        .write(IndexAction::Add, |transaction| {
            transaction.execute(
                "WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < ?1) \
                 INSERT INTO entry (collection_id, image_hash, name, origin, created_at, name_skeleton, name_casefold) \
                 SELECT e.collection_id, e.image_hash, 'bulk' || i, e.origin, i, 'bulk' || i, 'bulk' || i FROM n, entry e",
                params![rejected],
            )?;
            Ok(transaction.execute(
                "INSERT INTO annotation (entry_id, status, rating, note, updated_at) \
                 SELECT id, 'reject', 0, '', 0 FROM entry WHERE name LIKE 'bulk%'",
                [],
            )?)
        })
        .unwrap();
    (directory, catalog)
}

fn rejected_plan(catalog: &Catalog, query: SearchQuery) -> String {
    let query = SearchQuery {
        statuses: vec!["reject".parse().unwrap()],
        ..query
    };
    catalog
        .read(IndexAction::Search, |connection| {
            read::search_plan(connection, &query)
        })
        .unwrap()
}

#[test]
fn a_status_with_two_thousand_matches_still_starts_from_its_annotations() {
    let (_directory, catalog) = rejected_entries_catalog(2_000);
    let plan = rejected_plan(&catalog, SearchQuery::default());
    let first = plan.lines().next().unwrap_or_default();
    assert!(first.contains("annotation"), "{plan}");
}

#[test]
fn a_status_with_two_thousand_and_one_matches_starts_from_its_entries() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let plan = rejected_plan(&catalog, SearchQuery::default());
    let first = plan.lines().next().unwrap_or_default();
    assert!(!first.contains("annotation"), "{plan}");
}

fn assert_not_from_entries(plan: &str) {
    let first = plan.lines().next().unwrap_or_default();
    assert!(!first.starts_with("SCAN e"), "{plan}");
}

#[test]
fn a_dense_status_with_a_selective_seed_starts_from_its_generations() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let query = SearchQuery {
        seed: Some(-1),
        ..SearchQuery::default()
    };
    let plan = rejected_plan(&catalog, query);
    let first = plan.lines().next().unwrap_or_default();
    assert!(first.contains("generation"), "{plan}");
}

#[test]
fn a_dense_status_with_a_selective_generator_starts_from_its_generations() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let query = SearchQuery {
        generator: Some("nobody".parse().unwrap()),
        ..SearchQuery::default()
    };
    assert_not_from_entries(&rejected_plan(&catalog, query));
}

#[test]
fn a_dense_status_with_a_selective_tag_starts_from_its_tags() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let query = SearchQuery {
        tags: vec!["rare".parse().unwrap()],
        ..SearchQuery::default()
    };
    let plan = rejected_plan(&catalog, query);
    let first = plan.lines().next().unwrap_or_default();
    assert!(first.contains("tag"), "{plan}");
}

#[test]
fn a_dense_status_with_a_selective_collection_starts_from_it() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let query = SearchQuery {
        collection: Some("nowhere".parse().unwrap()),
        ..SearchQuery::default()
    };
    assert_not_from_entries(&rejected_plan(&catalog, query));
}

#[test]
fn a_dense_status_with_a_selective_project_starts_from_it() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    let query = SearchQuery {
        project: Some("nowhere".parse().unwrap()),
        ..SearchQuery::default()
    };
    assert_not_from_entries(&rejected_plan(&catalog, query));
}

#[test]
fn a_dense_status_with_a_common_generator_still_starts_from_its_entries() {
    let (_directory, catalog) = rejected_entries_catalog(2_001);
    catalog
        .write(IndexAction::Add, |transaction| {
            Ok(transaction.execute(
                "INSERT INTO generation (entry_id, generator, seed) SELECT id, 'common', id FROM entry",
                [],
            )?)
        })
        .unwrap();
    let query = SearchQuery {
        generator: Some("common".parse().unwrap()),
        ..SearchQuery::default()
    };
    let plan = rejected_plan(&catalog, query);
    let first = plan.lines().next().unwrap_or_default();
    assert!(first.starts_with("SCAN e"), "{plan}");
}
