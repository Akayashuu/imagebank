use tempfile::TempDir;

use super::Bank;
use crate::annotation::AnnotationChange;
use crate::catalog::work::WorkDone;
use crate::entry::{NewEntry, Origin};
use crate::image::{ImageInfo, fixture};
use crate::name::{Actor, Slug};

fn bank_with_projects(directory: &TempDir, projects: u8) -> Bank {
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    for index in 0..projects {
        for collection in ["pets", "maps"] {
            let entry = NewEntry {
                project: format!("project-{index}").parse::<Slug>().unwrap(),
                collection: collection.parse::<Slug>().unwrap(),
                name: "first".parse().unwrap(),
                origin: Origin::Uploaded,
                source_path: None,
                generation: None,
                annotation: AnnotationChange::default(),
            };
            let salt = if collection == "pets" {
                index
            } else {
                index.wrapping_add(128)
            };
            bank.add(fixture::png(8, 8, salt), &entry, &actor).unwrap();
        }
    }
    bank
}

fn work_of(bank: &Bank, action: impl Fn(&Bank)) -> WorkDone {
    action(bank);
    let start = bank.catalog.work().done();
    action(bank);
    bank.catalog.work().since(start)
}

fn list_everything(bank: &Bank) {
    let listed = bank.projects_with_collections().unwrap();
    assert!(listed.iter().all(|project| project.collections.len() == 2));
}

#[test]
fn listing_every_project_with_its_collections_runs_the_same_statements_for_one_or_many() {
    let few = TempDir::new().unwrap();
    let many = TempDir::new().unwrap();
    let one = work_of(&bank_with_projects(&few, 1), list_everything);
    let twelve = work_of(&bank_with_projects(&many, 12), list_everything);
    assert_eq!(one.statements, twelve.statements);
}

#[test]
fn creating_a_project_does_work_that_does_not_grow_with_the_other_projects() {
    let few = TempDir::new().unwrap();
    let many = TempDir::new().unwrap();
    let create = |bank: &Bank| {
        let name: Slug = "fresh".parse().unwrap();
        let (summary, _) = bank.create_project(&name, "new").unwrap();
        assert_eq!(summary.name, name);
    };
    let alone = work_of(&bank_with_projects(&few, 1), create);
    let crowded = work_of(&bank_with_projects(&many, 40), create);
    assert_eq!(alone.statements, crowded.statements);
    assert!(
        crowded.steps <= alone.steps.saturating_mul(2),
        "{} steps among 40 projects against {} among one",
        crowded.steps,
        alone.steps
    );
}

#[test]
fn removing_unreferenced_blobs_runs_the_same_statements_for_one_or_many() {
    let directory = TempDir::new().unwrap();
    let bank = bank_with_projects(&directory, 1);
    let written = |count: u8| -> Vec<ImageInfo> {
        (0..count)
            .map(|salt| ImageInfo::read(&fixture::png(9, 9, salt)).unwrap())
            .collect()
    };
    let one = written(1);
    let many = written(64);
    let one_work = work_of(&bank, |bank| {
        assert_eq!(bank.remove_unreferenced(&one).len(), 0);
    });
    let many_work = work_of(&bank, |bank| {
        assert_eq!(bank.remove_unreferenced(&many).len(), 0);
    });
    assert_eq!(one_work.statements, many_work.statements);
}
