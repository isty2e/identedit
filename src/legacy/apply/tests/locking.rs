use std::thread;

use tempfile::tempdir;

use super::super::io::acquire_apply_lock;
use super::{
    apply_changeset, create_python_target, named_handle, node_change, prepare, scale_process,
};
use crate::legacy::changeset::OpKind;
use crate::legacy::error::IdenteditError;

#[test]
fn apply_lock_rejects_second_concurrent_holder_on_same_file() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = directory.path().join("target.py");
    std::fs::write(&file_path, "def a():\n    return 1").expect("fixture write should succeed");

    let first_lock = acquire_apply_lock(&file_path).expect("first lock should succeed");
    let second_attempt = acquire_apply_lock(&file_path);
    let error = second_attempt.expect_err("second lock should fail while first lock is held");

    match error {
        IdenteditError::ResourceBusy { path } => {
            assert_eq!(path, file_path.display().to_string());
        }
        other => panic!("unexpected lock error variant: {other}"),
    }

    drop(first_lock);

    let third_attempt = acquire_apply_lock(&file_path);
    assert!(
        third_attempt.is_ok(),
        "lock should be acquirable after previous holder is dropped"
    );
}

#[test]
fn apply_lock_allows_independent_files_in_parallel() {
    let directory = tempdir().expect("tempdir should be created");
    let first_file = directory.path().join("first.py");
    let second_file = directory.path().join("second.py");
    std::fs::write(&first_file, "def first():\n    return 1")
        .expect("first fixture write should succeed");
    std::fs::write(&second_file, "def second():\n    return 2")
        .expect("second fixture write should succeed");

    let first_lock = acquire_apply_lock(&first_file).expect("first file lock should succeed");
    let second_lock = acquire_apply_lock(&second_file).expect("second file lock should succeed");

    drop(first_lock);
    drop(second_lock);
}

#[test]
fn apply_lock_rejects_hardlink_alias_for_same_underlying_file() {
    let directory = tempdir().expect("tempdir should be created");
    let canonical = directory.path().join("canonical.py");
    let alias = directory.path().join("alias.py");
    std::fs::write(&canonical, "def value():\n    return 1").expect("fixture write should succeed");
    std::fs::hard_link(&canonical, &alias).expect("hard link should be created");

    let first_lock = acquire_apply_lock(&canonical).expect("first lock should succeed");
    let second_attempt = acquire_apply_lock(&alias);
    let error = second_attempt.expect_err("hardlink alias should contend for the same file lock");

    match error {
        IdenteditError::ResourceBusy { path } => {
            assert_eq!(path, alias.display().to_string());
        }
        other => panic!("unexpected lock error variant: {other}"),
    }

    drop(first_lock);
}

#[test]
fn apply_on_hardlinked_target_splits_alias_after_atomic_rename() {
    let directory = tempdir().expect("tempdir should be created");
    let canonical = directory.path().join("canonical.py");
    let alias = directory.path().join("alias.py");
    std::fs::write(
        &canonical,
        "def process_data(value):\n    return value + 1\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");
    std::fs::hard_link(&canonical, &alias).expect("hard link should be created");

    let changeset = scale_process(&canonical, 10);

    apply_changeset(&changeset).expect("apply should succeed on canonical path");

    let canonical_contents =
        std::fs::read_to_string(&canonical).expect("canonical should be readable");
    let alias_contents = std::fs::read_to_string(&alias).expect("alias should be readable");
    assert!(
        canonical_contents.contains("return value * 10"),
        "canonical path should reflect replacement"
    );
    assert!(
        alias_contents.contains("return value + 1"),
        "hardlink alias should remain on previous inode contents"
    );
    assert_ne!(
        canonical_contents, alias_contents,
        "atomic rename should split canonical path from hardlink alias"
    );
}

#[test]
fn apply_lock_rejects_dot_segment_alias_for_same_file() {
    let directory = tempdir().expect("tempdir should be created");
    let nested = directory.path().join("nested");
    std::fs::create_dir(&nested).expect("nested directory should be created");
    let canonical = nested.join("target.py");
    std::fs::write(&canonical, "def value():\n    return 1").expect("fixture write should succeed");
    let alias = nested.join("..").join("nested").join("target.py");

    let first_lock = acquire_apply_lock(&canonical).expect("first lock should succeed");
    let second_attempt = acquire_apply_lock(&alias);
    let error =
        second_attempt.expect_err("dot-segment alias should contend for the same file lock");

    match error {
        IdenteditError::ResourceBusy { path } => {
            assert_eq!(path, alias.display().to_string());
        }
        other => panic!("unexpected lock error variant: {other}"),
    }

    drop(first_lock);
}

#[cfg(unix)]
#[test]
fn apply_lock_rejects_symlinked_ancestor_alias_for_same_file() {
    use std::os::unix::fs::symlink;

    let directory = tempdir().expect("tempdir should be created");
    let real_dir = directory.path().join("real");
    std::fs::create_dir(&real_dir).expect("real directory should be created");
    let alias_dir = directory.path().join("alias");
    symlink(&real_dir, &alias_dir).expect("directory symlink should be created");

    let canonical = real_dir.join("target.py");
    let alias = alias_dir.join("target.py");
    std::fs::write(&canonical, "def value():\n    return 1").expect("fixture write should succeed");

    let first_lock = acquire_apply_lock(&canonical).expect("first lock should succeed");
    let second_attempt = acquire_apply_lock(&alias);
    let error =
        second_attempt.expect_err("symlinked-ancestor alias should contend for the same lock");

    match error {
        IdenteditError::ResourceBusy { path } => {
            assert_eq!(path, alias.display().to_string());
        }
        other => panic!("unexpected lock error variant: {other}"),
    }

    drop(first_lock);
}

#[test]
fn concurrent_insert_is_busy_then_loses_its_target_after_delete_commits() {
    let directory = tempdir().unwrap();
    let file = create_python_target(directory.path());
    let handle = named_handle(&file, "process_data");
    let delete = node_change(&file, &handle, OpKind::Delete);
    let insert = node_change(
        &file,
        &handle,
        OpKind::InsertBefore {
            new_text: "# inserted-by-loser\n".to_string(),
        },
    );

    let winner = prepare(&[delete]).unwrap();
    let loser = thread::scope(|scope| scope.spawn(|| apply_changeset(&insert)).join().unwrap());
    assert!(
        matches!(loser, Err(IdenteditError::ResourceBusy { path }) if path == file.display().to_string())
    );
    winner.commit(|| Ok(())).unwrap();

    let updated = std::fs::read_to_string(&file).unwrap();
    assert!(!updated.contains("def process_data"));
    assert!(!updated.contains("# inserted-by-loser"));
    assert!(matches!(
        apply_changeset(&insert),
        Err(IdenteditError::TargetMissing { identity, file: path })
            if identity == handle.identity && path == file.display().to_string()
    ));
    assert_eq!(std::fs::read_to_string(&file).unwrap(), updated);
}
