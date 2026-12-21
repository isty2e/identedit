#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;

use tempfile::tempdir;

use super::{
    apply_changeset, create_python_target, prepare, rewrite_preserving_size_and_mtime,
    scale_process,
};
use crate::legacy::error::IdenteditError;

#[test]
fn apply_detects_path_swap_with_the_same_size_and_mtime() {
    let directory = tempdir().unwrap();
    let file = create_python_target(directory.path());
    let previous = std::fs::read_to_string(&file).unwrap();
    let modified = std::fs::metadata(&file).unwrap().modified().unwrap();
    let batch = prepare(&[scale_process(&file, 10)]).unwrap();

    std::fs::rename(&file, directory.path().join("original.py")).unwrap();
    let replacement = previous.replace("value + 1", "value - 1");
    assert_ne!(previous, replacement);
    std::fs::write(&file, &replacement).unwrap();
    std::fs::File::options()
        .write(true)
        .open(&file)
        .unwrap()
        .set_modified(modified)
        .unwrap();
    let current = std::fs::metadata(&file).unwrap();
    assert_eq!(current.len(), previous.len() as u64);
    assert_eq!(current.modified().unwrap(), modified);

    let error = batch.commit(|| Ok(())).unwrap_err();
    assert!(
        matches!(error, IdenteditError::PathChanged { path } if path == file.display().to_string())
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), replacement);
}

fn check_external_write(operand: &std::path::Path, writer: &std::path::Path) {
    let original = std::fs::read_to_string(operand).unwrap();
    let changed = original.replace("value + 1", "value - 9");
    let batch = prepare(&[scale_process(operand, 10)]).unwrap();
    rewrite_preserving_size_and_mtime(writer, changed.as_bytes());
    let error = batch.commit(|| Ok(())).unwrap_err();
    assert!(matches!(
        error,
        IdenteditError::FilePreconditionFailed { .. }
    ));
    assert_eq!(std::fs::read_to_string(operand).unwrap(), changed);
}

#[test]
fn apply_detects_alias_write_race_without_inode_swap() {
    let dir = tempdir().unwrap();
    let file = create_python_target(dir.path());
    let alias = dir.path().join("alias.py");
    std::fs::hard_link(&file, &alias).unwrap();
    check_external_write(&file, &alias);
}

#[cfg(unix)]
#[test]
fn apply_detects_symlinked_ancestor_alias_write_race_without_inode_swap() {
    let dir = tempdir().unwrap();
    let real = dir.path().join("real");
    std::fs::create_dir(&real).unwrap();
    let alias = dir.path().join("alias");
    std::os::unix::fs::symlink(&real, &alias).unwrap();
    let file = create_python_target(&real);
    check_external_write(&alias.join(file.file_name().unwrap()), &file);
}

#[test]
fn apply_detects_post_verify_mutation_before_atomic_write() {
    let dir = tempdir().unwrap();
    let file = create_python_target(dir.path());
    let original = std::fs::read_to_string(&file).unwrap();
    let changed = original.replace("value + 1", "value - 9");
    let error = prepare(&[scale_process(&file, 10)])
        .unwrap()
        .commit(|| {
            rewrite_preserving_size_and_mtime(&file, changed.as_bytes());
            Ok(())
        })
        .unwrap_err();
    let IdenteditError::FilePreconditionFailed {
        path,
        expected_hash,
        actual_hash,
    } = error
    else {
        panic!("unexpected error: {error}");
    };
    assert_eq!(path, file.display().to_string());
    assert_eq!(
        expected_hash,
        crate::legacy::hash::hash_text(&original).to_string()
    );
    assert_eq!(
        actual_hash,
        crate::legacy::hash::hash_text(&changed).to_string()
    );
    assert_eq!(std::fs::read_to_string(&file).unwrap(), changed);
}

#[cfg(unix)]
#[test]
fn apply_detects_symlink_swap_after_verify_before_atomic_write() {
    use std::os::unix::fs::symlink;

    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let symlink_target = directory.path().join("symlink-target.py");
    std::fs::write(
        &symlink_target,
        "def process_data(value):\n    return value - 3\n\n\ndef helper():\n    return \"alt\"\n",
    )
    .expect("symlink target fixture should be written");

    let changeset = scale_process(&file_path, 10);

    let after_verify = || -> Result<(), IdenteditError> {
        std::fs::remove_file(&file_path).expect("target file should be removed");
        symlink(&symlink_target, &file_path).expect("target path should be replaced by symlink");
        Ok(())
    };
    let error = prepare(&[changeset])
        .unwrap()
        .commit(after_verify)
        .expect_err("symlink swap after verify should be detected");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("symbolic link"),
                "expected symbolic link rejection message"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    let symlink_contents =
        std::fs::read_to_string(&symlink_target).expect("symlink target should be readable");
    assert!(
        symlink_contents.contains("return value - 3"),
        "symlink target contents should remain unchanged"
    );
    let link_metadata = std::fs::symlink_metadata(&file_path).expect("swapped path should exist");
    assert!(
        link_metadata.file_type().is_symlink(),
        "swapped path should remain a symlink after aborted apply"
    );
}

#[cfg(unix)]
#[test]
fn apply_fails_atomically_when_directory_permissions_flip_mid_apply() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let before = std::fs::read_to_string(&file_path).expect("fixture should be readable");
    let parent = file_path.parent().expect("target should have parent");
    let original_permissions = std::fs::metadata(parent)
        .expect("parent metadata should be readable")
        .permissions();

    let changeset = scale_process(&file_path, 10);

    let batch = prepare(&[changeset]).unwrap();
    let mut read_only_permissions = original_permissions.clone();
    read_only_permissions.set_mode(0o555);
    std::fs::set_permissions(parent, read_only_permissions)
        .expect("parent directory permissions should be flipped");
    let result = batch.commit(|| Ok(()));
    std::fs::set_permissions(parent, original_permissions)
        .expect("parent directory permissions should be restorable");

    let error = result.expect_err("apply should fail once directory becomes read-only");
    match error {
        IdenteditError::Io { .. } => {}
        other => panic!("unexpected error variant: {other}"),
    }

    let after = std::fs::read_to_string(&file_path).expect("target should remain readable");
    assert_eq!(
        before, after,
        "apply must remain atomic under permission-flip failure"
    );
}

#[test]
fn apply_failure_path_releases_file_lock_for_subsequent_retry() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let changeset = scale_process(&file_path, 10);

    let batch = prepare(std::slice::from_ref(&changeset)).unwrap();
    let first_error = batch
        .commit(|| {
            Err(IdenteditError::InvalidRequest {
                message: "injected interruption".into(),
            })
        })
        .unwrap_err();
    assert!(matches!(first_error, IdenteditError::InvalidRequest { .. }));

    let retry_response = apply_changeset(&changeset)
        .expect("retry should succeed if failed path released file lock");
    assert_eq!(retry_response.summary.operations_applied, 1);
}

#[test]
fn apply_reports_io_error_when_target_is_deleted_mid_flight() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let changeset = scale_process(&file_path, 10);

    let batch = prepare(&[changeset]).unwrap();
    std::fs::remove_file(&file_path).expect("target should be deleted");
    let error = batch
        .commit(|| Ok(()))
        .expect_err("deleted target should fail apply");
    match error {
        IdenteditError::Io { .. } => {}
        other => panic!("unexpected error variant: {other}"),
    }

    assert!(
        !file_path.exists(),
        "apply should not recreate deleted target after failure"
    );
}

#[test]
fn apply_reports_path_changed_when_target_is_swapped_to_directory() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let changeset = scale_process(&file_path, 10);

    let batch = prepare(&[changeset]).unwrap();
    std::fs::remove_file(&file_path).expect("target file should be removed");
    std::fs::create_dir(&file_path).expect("directory swap should succeed");
    let error = batch
        .commit(|| Ok(()))
        .expect_err("directory swap should fail apply");
    match error {
        IdenteditError::PathChanged { .. } => {}
        other => panic!("unexpected error variant: {other}"),
    }

    let metadata = std::fs::metadata(&file_path).expect("swapped path should still exist");
    assert!(
        metadata.is_dir(),
        "apply should not overwrite swapped directory path"
    );
}
