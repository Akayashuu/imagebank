use super::*;

fn steps_run(current: i64) -> Vec<&'static Step> {
    pending(current)
        .filter(|(_, step)| step.runs_on(current))
        .map(|(_, step)| step)
        .collect()
}

fn schema() -> Connection {
    let connection = Connection::open_in_memory().unwrap();
    connection.pragma_update(None, "foreign_keys", false).unwrap();
    connection.execute_batch(INIT).unwrap();
    connection
}

#[test]
fn a_bank_at_version_one_rebuilds_the_entry_table_once() {
    assert!(matches!(
        steps_run(1).as_slice(),
        [Step::Sql(_), Step::NameSkeletons]
    ));
}

#[test]
fn a_bank_keyed_by_the_previous_rule_only_rekeys() {
    assert!(matches!(steps_run(3).as_slice(), [Step::RekeyNameSkeletons]));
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
