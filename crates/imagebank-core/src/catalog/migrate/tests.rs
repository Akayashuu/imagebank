use super::*;
use crate::catalog::register_functions;

fn steps_run(current: i64) -> Vec<&'static Step> {
    pending(current)
        .filter(|(_, step)| step.runs_on(current))
        .map(|(_, step)| step)
        .collect()
}

fn schema() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    register_functions(&connection).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection
}

#[test]
fn a_bank_at_version_one_rebuilds_the_entry_table_once() {
    assert!(matches!(
        steps_run(1).as_slice(),
        [
            Step::Sql(_),
            Step::NameSkeletons,
            Step::Sql(_),
            Step::Sql(_),
            Step::Sql(_)
        ]
    ));
}

#[test]
fn a_bank_keyed_by_the_previous_rule_only_rekeys() {
    assert!(matches!(
        steps_run(3).as_slice(),
        [Step::RekeyNameSkeletons, Step::Sql(_), Step::Sql(_), Step::Sql(_)]
    ));
}

#[test]
fn a_dangling_row_outside_the_entry_references_is_not_blamed_on_the_rebuild() {
    let mut connection = schema();
    connection
        .execute(
            "INSERT INTO collection (project_id, name, created_at) VALUES (999, 'orphan', 0)",
            [],
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();
    assert!(matches!(ensure_foreign_keys_hold(&transaction), Ok(())));
}

#[test]
fn a_dangling_child_of_entry_is_named_by_its_table() {
    let mut connection = schema();
    connection
        .execute(
            "INSERT INTO annotation (entry_id, status, rating, updated_at) VALUES (7, 'new', 0, 0)",
            [],
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();
    let error = ensure_foreign_keys_hold(&transaction).unwrap_err();
    assert!(error.to_string().contains("annotation"));
}

#[test]
fn a_bank_with_an_entry_whose_image_is_missing_refuses_to_open() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = Connection::open(directory.path().join("index.sqlite")).unwrap();
    register_functions(&connection).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection
        .execute_batch(
            "INSERT INTO project (id, name, created_at) VALUES (1, 'pets', 0);
             INSERT INTO collection (id, project_id, name, created_at) VALUES (1, 1, 'batch', 0);
             INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at)
                 VALUES (1, 1, 'missing', 'frame', 'imported', 0);",
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    let error = migrate(&mut connection).unwrap_err();
    assert!(
        error
            .to_string()
            .contains("the entry table holds a row pointing at a missing image row")
    );
}

#[test]
fn the_sql_rebuild_keys_each_name_as_the_rust_rule_does() {
    let mut connection = schema();
    register_functions(&connection).unwrap();
    connection
        .execute_batch(
            "INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at) VALUES
             (1, 1, 'h', 'cop', 'imported', 0),
             (2, 1, 'h', 'сор', 'imported', 0),
             (3, 1, 'h', 'cöp', 'imported', 0),
             (4, 2, 'h', 'cop', 'imported', 0),
             (5, 1, 'h', 'cop-two', 'imported', 0),
             (6, 1, 'h', 'сор-two', 'imported', 0);",
        )
        .unwrap();
    let transaction = connection.transaction().unwrap();
    let expected = name_skeleton_keys(&entries_by_id(&transaction).unwrap());
    transaction.execute_batch(ENTRY_REBUILT).unwrap();
    transaction.execute_batch(ENTRY_REBUILD_COPY).unwrap();
    let actual: Vec<(i64, String)> = transaction
        .prepare("SELECT id, name_skeleton FROM entry_rebuilt ORDER BY id")
        .unwrap()
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .unwrap()
        .collect::<Result<_, _>>()
        .unwrap();
    assert_eq!(actual, expected);
}

#[test]
fn a_failed_migration_names_its_step_and_nothing_else() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = Connection::open(directory.path().join("index.sqlite")).unwrap();
    register_functions(&connection).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection.execute_batch("DROP TABLE annotation;").unwrap();
    connection.pragma_update(None, "user_version", 5).unwrap();
    let message = migrate(&mut connection).unwrap_err().to_string();
    assert_eq!(message, "migration 6 failed to run a statement");
}

#[test]
fn a_failed_migration_reports_no_sqlite_text() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = Connection::open(directory.path().join("index.sqlite")).unwrap();
    register_functions(&connection).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection.execute_batch("DROP TABLE annotation;").unwrap();
    connection.pragma_update(None, "user_version", 5).unwrap();
    let error = migrate(&mut connection).unwrap_err();
    let rendered = crate::Report(&error).to_string();
    assert!(!rendered.contains("annotation"), "{rendered}");
    assert!(!rendered.contains("no such"), "{rendered}");
    assert_eq!(rendered, "migration 6 failed to run a statement");
}

#[test]
fn a_failed_migration_keeps_the_sqlite_codes_for_the_log_and_no_statement() {
    let directory = tempfile::tempdir().unwrap();
    let mut connection = Connection::open(directory.path().join("index.sqlite")).unwrap();
    register_functions(&connection).unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection.execute_batch("DROP TABLE annotation;").unwrap();
    connection.pragma_update(None, "user_version", 5).unwrap();
    let error = migrate(&mut connection).unwrap_err();
    let debugged = format!("{error:?}");
    let BankError::Migration {
        version,
        code,
        extended_code,
    } = error
    else {
        panic!("{debugged}");
    };
    assert_eq!(
        (version, code, extended_code),
        (6, rusqlite::ErrorCode::Unknown, 1)
    );
    assert!(!debugged.contains("annotation"), "{debugged}");
    assert!(!debugged.contains("no such"), "{debugged}");
}

#[test]
fn a_journal_row_written_before_the_doors_were_recorded_has_none() {
    let mut connection = schema();
    connection
        .execute_batch(
            "INSERT INTO project (id, name, created_at) VALUES (1, 'pets', 0);
             INSERT INTO collection (id, project_id, name, created_at) VALUES (1, 1, 'batch', 0);
             INSERT INTO image (hash, format, width, height, bytes, created_at)
                 VALUES ('h', 'png', 8, 8, 8, 0);
             INSERT INTO entry (id, collection_id, image_hash, name, origin, created_at)
                 VALUES (1, 1, 'h', 'frame', 'imported', 0);
             INSERT INTO journal (entry_id, at, actor, field) VALUES (1, 0, 'owner', 'added');",
        )
        .unwrap();
    connection.pragma_update(None, "user_version", 1).unwrap();
    migrate(&mut connection).unwrap();
    let (actor, via): (String, Option<String>) = connection
        .query_row("SELECT actor, via FROM journal", [], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })
        .unwrap();
    assert_eq!((actor.as_str(), via), ("owner", None));
}
