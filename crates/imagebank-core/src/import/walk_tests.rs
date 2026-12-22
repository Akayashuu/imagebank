use std::fs::{self, File};
use std::io::Write;
use std::os::unix::fs::symlink;

use rustix::fs::{Mode, OFlags, mkdirat, open, openat};

use super::*;
use crate::error::Refusal;
use crate::image::fixture::png;
use crate::{Actor, SearchQuery};

#[test]
fn a_refused_path_gives_an_import_reason_that_never_names_it() {
    for refused in [
        BankError::Refused {
            path: PathBuf::from("/private/holder/markerfile.png").into(),
            refusal: Refusal::Link,
        },
        BankError::Integrity {
            path: PathBuf::from("/private/holder/markerfile.png").into(),
        },
    ] {
        let reason = refused.import_reason();
        assert!(!reason.contains("marker"), "{reason}");
        assert!(!reason.contains("holder"), "{reason}");
    }
}

#[test]
fn a_folder_swapped_for_a_link_after_admission_is_refused_and_nothing_behind_it_is_imported() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let sub = admitted.join("sub");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("frame.png"), png(1, 1, 1)).unwrap();
    let root = HeldRoot::open(&admitted).unwrap();
    let outside = directory.path().join("outside");
    fs::create_dir(&outside).unwrap();
    fs::write(outside.join("frame.png"), png(2, 2, 2)).unwrap();
    fs::remove_dir_all(&sub).unwrap();
    symlink(&outside, &sub).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import_held(&root, Path::new("sub"), &options, &actor);
    assert!(
        matches!(
            outcome,
            Err(BankError::Refused {
                refusal: Refusal::Link,
                ..
            })
        ),
        "{outcome:?}"
    );
    assert_eq!(bank.search(&SearchQuery::default()).unwrap().total, Some(0));
}

#[test]
fn a_ten_thousand_level_tree_is_refused_past_the_depth_cap_and_the_scan_survives() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    fs::create_dir(&admitted).unwrap();
    let folder_flags = OFlags::DIRECTORY | OFlags::RDONLY | OFlags::CLOEXEC;
    let mut folder = open(&admitted, folder_flags, Mode::empty()).unwrap();
    for _ in 0..10_000 {
        mkdirat(&folder, "d", Mode::from_raw_mode(0o700)).unwrap();
        folder = openat(&folder, "d", folder_flags, Mode::empty()).unwrap();
    }
    let frame = openat(
        &folder,
        "frame.png",
        OFlags::CREATE | OFlags::WRONLY | OFlags::CLOEXEC,
        Mode::from_raw_mode(0o600),
    )
    .unwrap();
    File::from(frame).write_all(&png(1, 1, 1)).unwrap();
    drop(folder);
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let report = bank.import(&admitted, &options, &actor).unwrap();
    assert_eq!(report.added, 0);
    assert!(
        report
            .failures()
            .iter()
            .any(|failure| failure.reason.contains("levels deep"))
    );
}

#[test]
fn a_batch_whose_manifest_is_a_link_is_named_as_a_failure_and_nothing_in_it_is_imported() {
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    fs::create_dir_all(&shoot).unwrap();
    fs::write(shoot.join("frame.png"), png(1, 1, 1)).unwrap();
    let outside = directory.path().join("outside.json");
    fs::write(&outside, b"{}").unwrap();
    symlink(&outside, shoot.join("manifest.json")).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let report = bank.import(&admitted, &options, &actor).unwrap();
    assert_eq!(report.added, 0);
    assert!(
        report
            .failures()
            .iter()
            .any(|failure| failure.path.ends_with("manifest.json") && failure.reason.contains("not imported")),
        "{:?}",
        report.failures()
    );
}

#[test]
fn an_unreadable_subfolder_is_a_named_failure_with_its_relative_path_and_error_kind() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    let locked = admitted.join("locked");
    fs::create_dir_all(&shoot).unwrap();
    fs::create_dir_all(&locked).unwrap();
    fs::write(shoot.join("frame.png"), png(1, 1, 1)).unwrap();
    fs::write(locked.join("frame.png"), png(2, 2, 2)).unwrap();
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import(&admitted, &options, &actor);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o700)).unwrap();
    let report = outcome.unwrap();
    assert_eq!(report.added, 1);
    let failure = report
        .failures()
        .iter()
        .find(|failure| failure.path == Path::new("locked"))
        .unwrap_or_else(|| panic!("{:?}", report.failures()));
    assert_eq!(failure.reason, "cannot read this folder: permission denied");
}

#[test]
fn an_unreadable_file_in_a_batch_is_one_named_failure_and_the_rest_imports() {
    use std::os::unix::fs::PermissionsExt;
    let directory = tempfile::tempdir().unwrap();
    let admitted = directory.path().join("admitted");
    let shoot = admitted.join("shoot");
    fs::create_dir_all(&shoot).unwrap();
    fs::write(shoot.join("frame_a.png"), png(1, 1, 1)).unwrap();
    fs::write(shoot.join("frame_b.png"), png(2, 2, 2)).unwrap();
    fs::write(shoot.join("frame_c.png"), png(3, 3, 3)).unwrap();
    let locked = shoot.join("frame_c.png");
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
    let bank = Bank::open(directory.path().join("data")).unwrap();
    let actor: Actor = "owner".parse().unwrap();
    let options = ImportOptions {
        project: "pets".parse().unwrap(),
        generator: "generator".parse().unwrap(),
        dry_run: false,
    };
    let outcome = bank.import(&admitted, &options, &actor);
    fs::set_permissions(&locked, fs::Permissions::from_mode(0o600)).unwrap();
    let report = outcome.unwrap();
    assert_eq!(report.added, 2, "{report:?}");
    assert_eq!(report.failures().len(), 1, "{:?}", report.failures());
    let failure = &report.failures()[0];
    assert_eq!(failure.path, Path::new("shoot/frame_c.png"));
    assert_eq!(failure.reason, "cannot read this file");
}
