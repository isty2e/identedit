use tempfile::tempdir;

use super::super::io::{AtomicWritePhase, acquire_apply_lock, sync_parent_directory};
use super::super::{
    commit_move_plans, commit_preflight_batch, preflight_changesets_in_order, preflight_move_plans,
    rename_file_no_replace, rollback_committed_moves, validate_move_operation_constraints,
};
use super::{
    create_python_target, prepare, replace_process, rewrite_preserving_size_and_mtime,
    scale_process,
};
use crate::legacy::changeset::{ChangeOp, ChangePreview, FileChange, OpKind, TransformTarget};
use crate::legacy::error::IdenteditError;
use crate::legacy::execution_context::ExecutionContext;
use crate::legacy::hash::{ContentHash, hash_bytes};
use crate::legacy::transform::build::build_changeset_with_context;

#[cfg(unix)]
use std::os::unix::fs::{PermissionsExt, symlink};

#[test]
fn guard_only_entries_are_not_written_or_rolled_back() {
    let directory = tempdir().unwrap();
    let guard_a = directory.path().join("a_guard.bin");
    let guard_m = directory.path().join("m_guard.bin");
    let guards = [&guard_a, &guard_m];
    let guard_bytes = b"\xff\0guard\r\n";
    let modified = std::time::SystemTime::UNIX_EPOCH + std::time::Duration::from_secs(60);
    let mut changesets = Vec::new();
    for file in guards {
        std::fs::write(file, guard_bytes).unwrap();
        std::fs::File::options()
            .write(true)
            .open(file)
            .unwrap()
            .set_modified(modified)
            .unwrap();
        changesets.push(FileChange {
            file: file.to_path_buf(),
            expected_file_hash: Some(hash_bytes(guard_bytes)),
            operations: vec![],
        });
    }

    let edits = [
        directory.path().join("b_edit.py"),
        directory.path().join("z_edit.py"),
    ];
    let original = "def process_data(value):\n    return value\n";
    for file in &edits {
        std::fs::write(file, original).unwrap();
        changesets.push(scale_process(file, 2));
    }

    let mut writes = 0;
    let error = prepare(&changesets)
        .unwrap()
        .commit(|| {
            writes += 1;
            if writes == 2 {
                assert!(
                    std::fs::read_to_string(&edits[0])
                        .unwrap()
                        .contains("return value * 2")
                );
                return Err(IdenteditError::InvalidRequest {
                    message: "injected second text write failure".to_string(),
                });
            }
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(error, IdenteditError::InvalidRequest { .. }));
    assert_eq!(writes, 2);
    for file in &edits {
        assert_eq!(std::fs::read_to_string(file).unwrap(), original);
    }
    for file in guards {
        assert_eq!(std::fs::read(file).unwrap(), guard_bytes);
        assert_eq!(
            std::fs::metadata(file).unwrap().modified().unwrap(),
            modified
        );
    }
}

#[test]
fn stale_guard_only_entry_rolls_back_text_but_preserves_external_bytes() {
    let directory = tempdir().unwrap();
    let edit_file = create_python_target(directory.path());
    let original = std::fs::read(&edit_file).unwrap();
    let guard_file = directory.path().join("z_guard.txt");
    let guard_bytes = b"stable\n";
    let changed = b"drift!\n";
    std::fs::write(&guard_file, guard_bytes).unwrap();
    let changesets = [
        scale_process(&edit_file, 2),
        FileChange {
            file: guard_file.clone(),
            expected_file_hash: Some(hash_bytes(guard_bytes)),
            operations: vec![],
        },
    ];

    let error = prepare(&changesets)
        .unwrap()
        .commit(|| {
            rewrite_preserving_size_and_mtime(&guard_file, changed);
            Ok(())
        })
        .unwrap_err();
    assert!(matches!(
        error,
        IdenteditError::FilePreconditionFailed { .. }
    ));
    assert_eq!(std::fs::read(&edit_file).unwrap(), original);
    assert_eq!(std::fs::read(&guard_file).unwrap(), changed);
}

#[test]
fn guard_only_locks_survive_until_whole_file_moves_finish() {
    let directory = tempdir().unwrap();
    let guard_file = directory.path().join("guard.bin");
    let guard_bytes = b"\xff\0guard\r\n";
    std::fs::write(&guard_file, guard_bytes).unwrap();
    let source = directory.path().join("source.bin");
    let destination = directory.path().join("destination.bin");
    let move_bytes = b"\x80\0moving";
    std::fs::write(&source, move_bytes).unwrap();
    let changesets = [
        FileChange {
            file: guard_file.clone(),
            expected_file_hash: Some(hash_bytes(guard_bytes)),
            operations: vec![],
        },
        build_move_changeset(&source, &destination),
    ];

    let mut writes = 0;
    let response = prepare(&changesets)
        .unwrap()
        .commit(|| {
            writes += 1;
            assert!(matches!(
                acquire_apply_lock(&guard_file),
                Err(IdenteditError::ResourceBusy { .. })
            ));
            Ok(())
        })
        .unwrap();
    assert_eq!(writes, 1);
    assert_eq!(response.summary.operations_applied, 1);
    assert_eq!(std::fs::read(&guard_file).unwrap(), guard_bytes);
    assert_eq!(std::fs::read(&destination).unwrap(), move_bytes);
    assert!(!source.exists());
    acquire_apply_lock(&guard_file).expect("completed apply must release the guard-only lock");
}

#[test]
fn dry_run_projects_owned_exact_snapshots_without_retaining_file_locks() {
    use crate::legacy::apply::{dry_run_multi_file_changeset, preview_multi_file_changeset};
    use crate::legacy::changeset::MultiFileChangeset;
    let root = tempdir().unwrap();
    let file = create_python_target(root.path());
    let before = std::fs::read_to_string(&file).unwrap();
    let replacement = "def process_data(value):\n    return value * 9";
    let change = replace_process(&file, replacement);
    let changeset = MultiFileChangeset {
        files: vec![change],
        transaction: Default::default(),
    };
    let preview = preview_multi_file_changeset(&changeset).unwrap();
    let response = dry_run_multi_file_changeset(&changeset).unwrap();
    assert_eq!(
        serde_json::to_value(&preview.response).unwrap(),
        serde_json::to_value(response).unwrap()
    );
    let lock = acquire_apply_lock(&file).expect("snapshots must release preflight locks");
    drop(lock);
    std::fs::write(&file, "external update\n").unwrap();
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].before, before);
    assert_eq!(
        preview.files[0].after,
        before.replace(
            "def process_data(value):\n    result = value + 1\n    return result",
            replacement
        )
    );
    assert!(
        dry_run_multi_file_changeset(&changeset).is_err(),
        "later use must revalidate"
    );
}

#[test]
fn dry_run_snapshot_composes_all_operations_for_one_file() {
    use crate::legacy::apply::preview_multi_file_changeset;
    use crate::legacy::changeset::{EditOperation, MultiFileChangeset};

    let root = tempdir().unwrap();
    let file = root.path().join("sample.txt");
    let before = "a\r\nb\n";
    std::fs::write(&file, before).unwrap();
    let hash = hash_bytes(before.as_bytes());
    let operations = vec![
        EditOperation::try_new(
            TransformTarget::FileStart {
                expected_file_hash: hash.clone(),
            },
            OpKind::Insert {
                new_text: "prefix\n".to_string(),
            },
        )
        .unwrap(),
        EditOperation::try_new(
            TransformTarget::FileEnd {
                expected_file_hash: hash,
            },
            OpKind::Insert {
                new_text: "suffix".to_string(),
            },
        )
        .unwrap(),
    ];
    let change =
        build_changeset_with_context(&file, operations, None, &ExecutionContext::new()).unwrap();
    let changeset = MultiFileChangeset {
        files: vec![change],
        transaction: Default::default(),
    };
    let preview = preview_multi_file_changeset(&changeset).unwrap();
    assert_eq!(preview.files.len(), 1);
    assert_eq!(preview.files[0].before, before);
    assert_eq!(preview.files[0].after, "prefix\na\r\nb\nsuffix");
    assert_eq!(preview.response.summary.operations_applied, 2);
    assert_eq!(std::fs::read_to_string(&file).unwrap(), before);
}

fn build_move_changeset(source: &std::path::Path, destination: &std::path::Path) -> FileChange {
    let source_bytes = std::fs::read(source).expect("move source should be readable");
    build_move_changeset_with_hash(source, destination, hash_bytes(&source_bytes))
}

fn build_move_changeset_with_hash(
    source: &std::path::Path,
    destination: &std::path::Path,
    expected_file_hash: ContentHash,
) -> FileChange {
    FileChange {
        expected_file_hash: None,
        file: source.to_path_buf(),
        operations: vec![
            ChangeOp::from_parts(
                TransformTarget::File { expected_file_hash },
                OpKind::Move {
                    to: destination.to_path_buf(),
                },
                ChangePreview::move_operation(crate::legacy::changeset::MovePreview {
                    from: source.to_path_buf(),
                    to: destination.to_path_buf(),
                }),
            )
            .expect("move changeset should be canonical"),
        ],
    }
}

#[test]
fn move_preflight_rejects_stale_expected_file_hash() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    std::fs::write(&source, "def moved():\n    return 1\n")
        .expect("source fixture write should succeed");
    let changeset = build_move_changeset_with_hash(
        &source,
        &destination,
        ContentHash::parse("0000000000000000").expect("test hash should be valid"),
    );

    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("stale hash should not invalidate move graph shape");
    let error = preflight_move_plans(execution_order)
        .expect_err("move preflight must reject a stale whole-file hash");
    match error {
        IdenteditError::FilePreconditionFailed {
            expected_hash,
            actual_hash,
            ..
        } => {
            assert_eq!(expected_hash, "0000000000000000");
            assert_ne!(actual_hash, expected_hash);
        }
        other => panic!("unexpected error variant: {other}"),
    }
    assert!(source.exists(), "preflight failure must preserve source");
    assert!(
        !destination.exists(),
        "preflight failure must not create destination"
    );
}

#[test]
fn move_preflight_accepts_exact_hash_for_non_utf8_source() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.bin");
    let destination = directory.path().join("destination.bin");
    let source_bytes = [0x00, 0xFF, 0x80, b'\n'];
    std::fs::write(&source, source_bytes).expect("binary source fixture write should succeed");
    let changeset =
        build_move_changeset_with_hash(&source, &destination, hash_bytes(&source_bytes));

    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("binary file move should pass graph validation");
    let plans = preflight_move_plans(execution_order)
        .expect("whole-file move preconditions must hash raw bytes, not decoded text");

    assert_eq!(plans.len(), 1);
    assert!(source.exists(), "preflight must preserve binary source");
    assert!(
        !destination.exists(),
        "preflight must not create destination"
    );
}

#[test]
fn preflight_builds_file_plans_without_mutating_sources() {
    let directory = tempdir().expect("tempdir should be created");
    let file_a = create_python_target(directory.path());
    let file_b = directory.path().join("target_b.py");
    std::fs::write(
        &file_b,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");

    let before_a = std::fs::read_to_string(&file_a).expect("file_a should be readable");
    let before_b = std::fs::read_to_string(&file_b).expect("file_b should be readable");
    let changeset_a = scale_process(&file_a, 10);
    let changeset_b = scale_process(&file_b, 11);

    let context = ExecutionContext::new();
    let plans = preflight_changesets_in_order(&[changeset_a, changeset_b], &context)
        .expect("preflight should succeed for both files");

    assert_eq!(plans.len(), 2);
    assert_eq!(plans[0].file(), file_a);
    assert_eq!(plans[1].file(), file_b);
    assert!(
        plans[0]
            .text_update()
            .unwrap()
            .updated_text
            .contains("return value * 10"),
        "first preflight plan should include replacement"
    );
    assert!(
        plans[1]
            .text_update()
            .unwrap()
            .updated_text
            .contains("return value * 11"),
        "second preflight plan should include replacement"
    );

    let after_a = std::fs::read_to_string(&file_a).expect("file_a should remain readable");
    let after_b = std::fs::read_to_string(&file_b).expect("file_b should remain readable");
    assert_eq!(after_a, before_a, "preflight must not write file_a");
    assert_eq!(after_b, before_b, "preflight must not write file_b");
}

#[test]
fn preflight_fails_fast_and_preserves_all_file_contents() {
    let directory = tempdir().expect("tempdir should be created");
    let file_a = create_python_target(directory.path());
    let file_b = directory.path().join("target_b.py");
    std::fs::write(
        &file_b,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");

    let before_a = std::fs::read_to_string(&file_a).expect("file_a should be readable");
    let before_b = std::fs::read_to_string(&file_b).expect("file_b should be readable");
    let changeset_a = scale_process(&file_a, 10);
    let mut changeset_b = scale_process(&file_b, 11);
    let stale_span_hint = match changeset_b.operations[0].target() {
        TransformTarget::Node { span_hint, .. } => *span_hint,
        _ => None,
    };
    changeset_b.operations[0]
        .replace_target(TransformTarget::node(
            "missing-preflight-identity".to_string(),
            "function_definition".to_string(),
            stale_span_hint,
            ContentHash::parse("0000000000000000").expect("test hash should be valid"),
        ))
        .expect("node replacement target should remain canonical");

    let context = ExecutionContext::new();
    let error = preflight_changesets_in_order(&[changeset_a, changeset_b], &context)
        .expect_err("preflight should fail when one file has an unresolved target");
    match error {
        IdenteditError::PreconditionFailed { .. } => {}
        other => panic!("unexpected error variant: {other}"),
    }

    let after_a = std::fs::read_to_string(&file_a).expect("file_a should remain readable");
    let after_b = std::fs::read_to_string(&file_b).expect("file_b should remain readable");
    assert_eq!(after_a, before_a, "preflight failure must not write file_a");
    assert_eq!(after_b, before_b, "preflight failure must not write file_b");
}

#[test]
fn preflight_holds_file_locks_until_plans_are_dropped() {
    let directory = tempdir().expect("tempdir should be created");
    let file_path = create_python_target(directory.path());
    let changeset = scale_process(&file_path, 42);

    let context = ExecutionContext::new();
    let plans =
        preflight_changesets_in_order(&[changeset], &context).expect("preflight should succeed");
    assert_eq!(plans.len(), 1);

    let lock_error =
        acquire_apply_lock(&file_path).expect_err("preflight lock should block concurrent lock");
    match lock_error {
        IdenteditError::ResourceBusy { path } => {
            assert_eq!(path, file_path.display().to_string());
        }
        other => panic!("unexpected lock error variant: {other}"),
    }

    drop(plans);

    let post_drop_lock = acquire_apply_lock(&file_path);
    assert!(
        post_drop_lock.is_ok(),
        "lock should be acquirable after preflight plans are dropped"
    );
}

#[test]
fn preflight_orders_plans_by_canonical_path_not_input_order() {
    let directory = tempdir().expect("tempdir should be created");
    let file_a = directory.path().join("a_target.py");
    let file_b = directory.path().join("b_target.py");
    let fixture = "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n";
    std::fs::write(&file_a, fixture).expect("file_a fixture write should succeed");
    std::fs::write(&file_b, fixture).expect("file_b fixture write should succeed");

    let changeset_b = scale_process(&file_b, 20);
    let changeset_a = scale_process(&file_a, 21);

    let context = ExecutionContext::new();
    let plans = preflight_changesets_in_order(&[changeset_b, changeset_a], &context)
        .expect("preflight should succeed");
    assert_eq!(plans.len(), 2);
    assert_eq!(
        plans[0].file(),
        file_a,
        "preflight plans should be ordered by canonical path, not input order"
    );
    assert_eq!(plans[1].file(), file_b);
}

#[test]
fn preflight_rejects_duplicate_logical_file_entries_before_locking() {
    let directory = tempdir().expect("tempdir should be created");
    let canonical = directory.path().join("target.py");
    std::fs::write(
        &canonical,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");

    let dot_alias = directory
        .path()
        .join(".")
        .join(canonical.file_name().expect("file name should exist"));
    let changeset_a = scale_process(&canonical, 30);
    let changeset_b = scale_process(&dot_alias, 31);

    let context = ExecutionContext::new();
    let error = preflight_changesets_in_order(&[changeset_a, changeset_b], &context)
        .expect_err("duplicate logical path entries should be rejected");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("Duplicate file entry in changeset.files"),
                "unexpected duplicate-entry message: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }
}

#[cfg(unix)]
#[test]
fn preflight_rejects_duplicate_entries_for_hardlink_aliases() {
    let directory = tempdir().expect("tempdir should be created");
    let canonical = directory.path().join("target.py");
    std::fs::write(
        &canonical,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");
    let hardlink_alias = directory.path().join("target_alias.py");
    std::fs::hard_link(&canonical, &hardlink_alias).expect("hardlink alias should be created");

    let changeset_a = scale_process(&canonical, 34);
    let changeset_b = scale_process(&hardlink_alias, 35);

    let context = ExecutionContext::new();
    let error = preflight_changesets_in_order(&[changeset_a, changeset_b], &context)
        .expect_err("hardlink alias entries should be rejected as duplicate file entries");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("Duplicate file entry in changeset.files"),
                "unexpected duplicate-entry message: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }
}

#[cfg(unix)]
#[test]
fn preflight_rejects_duplicate_entries_for_symlinked_dot_segment_aliases() {
    let directory = tempdir().expect("tempdir should be created");
    let real_dir = directory.path().join("real");
    std::fs::create_dir(&real_dir).expect("real directory should be created");
    let alias_dir = directory.path().join("alias");
    symlink(&real_dir, &alias_dir).expect("directory symlink should be created");

    let canonical = real_dir.join("target.py");
    std::fs::write(
        &canonical,
        "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n",
    )
    .expect("fixture write should succeed");

    let symlink_dot_alias = alias_dir
        .join("..")
        .join("alias")
        .join(canonical.file_name().expect("file name should exist"));
    let changeset_a = scale_process(&canonical, 32);
    let changeset_b = scale_process(&symlink_dot_alias, 33);

    let context = ExecutionContext::new();
    let error = preflight_changesets_in_order(&[changeset_a, changeset_b], &context)
        .expect_err("duplicate canonical entries through symlink+dot aliases should be rejected");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("Duplicate file entry in changeset.files"),
                "unexpected duplicate-entry message: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }
}

#[cfg(unix)]
#[test]
fn hardlink_duplicates_are_reported_before_locking_independently_of_input_order() {
    let directory = tempdir().unwrap();
    let [first, middle, last, another] =
        ["a.py", "m.py", "y.py", "z.py"].map(|name| directory.path().join(name));
    let source = "def process_data(value):\n    return value\n";
    std::fs::write(&first, source).unwrap();
    std::fs::write(&middle, source).unwrap();
    std::fs::hard_link(&first, &last).unwrap();
    std::fs::hard_link(&first, &another).unwrap();
    let mut changes = [&first, &middle, &last, &another].map(|file| scale_process(file, 2));
    let _busy = acquire_apply_lock(&middle).unwrap();

    let duplicate = |changes: &[FileChange]| match prepare(changes).unwrap_err() {
        IdenteditError::InvalidRequest { message } => message,
        other => panic!("expected duplicate-file rejection before lock contention: {other}"),
    };
    let message = duplicate(&changes[..3]);
    assert!(message.contains(&std::fs::canonicalize(&first).unwrap().display().to_string()));
    changes[..3].reverse();
    assert_eq!(duplicate(&changes[..3]), message);
    assert_eq!(duplicate(&changes), message);
    for file in [first, middle, last, another] {
        assert_eq!(std::fs::read_to_string(file).unwrap(), source);
    }
}

#[test]
fn preflight_allows_three_distinct_files_with_identical_contents() {
    let directory = tempdir().expect("tempdir should be created");
    let fixture = "def process_data(value):\n    result = value + 1\n    return result\n\n\ndef helper():\n    return \"helper\"\n";
    let file_a = directory.path().join("a_target.py");
    let file_m = directory.path().join("m_target.py");
    let file_z = directory.path().join("z_target.py");
    std::fs::write(&file_a, fixture).expect("file_a fixture write should succeed");
    std::fs::write(&file_m, fixture).expect("file_m fixture write should succeed");
    std::fs::write(&file_z, fixture).expect("file_z fixture write should succeed");

    let changeset_z = scale_process(&file_z, 53);
    let changeset_a = scale_process(&file_a, 54);
    let changeset_m = scale_process(&file_m, 55);

    let context = ExecutionContext::new();
    let plans = preflight_changesets_in_order(&[changeset_z, changeset_a, changeset_m], &context)
        .expect("distinct files should be accepted");

    assert_eq!(plans.len(), 3);
    assert_eq!(plans[0].file(), file_a);
    assert_eq!(plans[1].file(), file_m);
    assert_eq!(plans[2].file(), file_z);
}

#[test]
fn second_file_failure_on_either_side_of_rename_restores_the_batch() {
    for fail_at in [AtomicWritePhase::TempSynced, AtomicWritePhase::Renamed] {
        let directory = tempdir().unwrap();
        let [a, b] = ["a.py", "b.py"].map(|name| directory.path().join(name));
        let source = "def process_data(value):\n    return value\n";
        for file in [&a, &b] {
            std::fs::write(file, source).unwrap();
        }
        #[cfg(unix)]
        std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o751)).unwrap();
        let batch = prepare(&[scale_process(&b, 2), scale_process(&a, 3)]).unwrap();
        let mut first_installed = false;
        let error = commit_preflight_batch(
            &batch.edits,
            || Ok(()),
            |phase| {
                if first_installed && phase == fail_at {
                    assert!(std::fs::read_to_string(&a)?.contains("value * 3"));
                    if phase == AtomicWritePhase::Renamed {
                        assert!(std::fs::read_to_string(&b)?.contains("value * 2"));
                    }
                    #[cfg(unix)]
                    std::fs::set_permissions(&a, std::fs::Permissions::from_mode(0o600))?;
                    return Err(std::io::Error::other("interrupted second file"));
                }
                first_installed |= phase == AtomicWritePhase::Renamed;
                Ok(())
            },
        )
        .unwrap_err();
        assert!(
            matches!(error, IdenteditError::Io { source, .. } if source.kind() == std::io::ErrorKind::Other)
        );
        drop(batch);
        #[cfg(unix)]
        assert_eq!(
            std::fs::metadata(&a).unwrap().permissions().mode() & 0o777,
            0o751
        );
        for file in [a, b] {
            assert_eq!(std::fs::read_to_string(file).unwrap(), source);
        }
    }
}

fn two_edits(dir: &std::path::Path) -> [std::path::PathBuf; 2] {
    ["a.py", "b.py"].map(|name| {
        let file = dir.join(name);
        std::fs::write(&file, "def process_data(value):\n    return value + 1\n").unwrap();
        file
    })
}

#[test]
fn rollback_refuses_to_overwrite_external_change_after_commit() {
    for swap_file in [false, true] {
        let directory = tempdir().unwrap();
        let [a, b] = two_edits(directory.path());
        let original = std::fs::read(&b).unwrap();
        let batch = prepare(&[scale_process(&b, 202), scale_process(&a, 201)]).unwrap();
        let mut external = None;
        let error = commit_preflight_batch(
            &batch.edits,
            || Ok(()),
            |phase| {
                if phase == AtomicWritePhase::Renamed {
                    let installed = std::fs::read_to_string(&a)?;
                    external = Some(if swap_file {
                        let modified = std::fs::metadata(&a)?.modified()?;
                        std::fs::rename(&a, directory.path().join("installed.py"))?;
                        std::fs::write(&a, &installed)?;
                        std::fs::File::options()
                            .write(true)
                            .open(&a)?
                            .set_modified(modified)?;
                        assert_eq!(std::fs::metadata(&a)?.modified()?, modified);
                        installed
                    } else {
                        let changed = installed.replace("value * 201", "value * 901");
                        assert_ne!(installed, changed);
                        rewrite_preserving_size_and_mtime(&a, changed.as_bytes());
                        changed
                    });
                } else if phase == AtomicWritePhase::TempWritten && external.is_some() {
                    return Err(std::io::Error::other("interrupted second file"));
                }
                Ok(())
            },
        )
        .unwrap_err();
        drop(batch);
        assert!(matches!(error, IdenteditError::RollbackFailed { .. }));
        assert_eq!(std::fs::read_to_string(a).unwrap(), external.unwrap());
        assert_eq!(std::fs::read(b).unwrap(), original);
    }
}

#[test]
fn commit_batch_precondition_failure_rolls_back_already_written_files() {
    let dir = tempdir().unwrap();
    let [a, b] = two_edits(dir.path());
    let original = std::fs::read_to_string(&a).unwrap();
    let stale = original.replace("value + 1", "value + 2");
    let batch = prepare(&[scale_process(&b, 121), scale_process(&a, 120)]).unwrap();
    let error = batch
        .commit(|| {
            rewrite_preserving_size_and_mtime(&b, stale.as_bytes());
            Ok(())
        })
        .unwrap_err();
    assert!(
        matches!(error, IdenteditError::FilePreconditionFailed { path, .. } if path == b.display().to_string())
    );
    assert_eq!(std::fs::read_to_string(a).unwrap(), original);
    assert_eq!(std::fs::read_to_string(b).unwrap(), stale);
}

#[test]
fn commit_batch_path_swap_failure_rolls_back_already_written_files() {
    let dir = tempdir().unwrap();
    let [a, b] = two_edits(dir.path());
    let backup = dir.path().join("original.py");
    let original = std::fs::read(&b).unwrap();
    let batch = prepare(&[scale_process(&b, 131), scale_process(&a, 130)]).unwrap();
    let error = batch
        .commit(|| {
            std::fs::rename(&b, &backup).unwrap();
            std::fs::write(&b, &original).unwrap();
            Ok(())
        })
        .unwrap_err();
    assert!(
        matches!(error, IdenteditError::PathChanged { path } if path == b.display().to_string())
    );
    for file in [a, b, backup] {
        assert_eq!(std::fs::read(file).unwrap(), original);
    }
}

#[test]
fn rollback_refuses_to_replace_a_directory_at_the_committed_path() {
    let dir = tempdir().unwrap();
    let [a, b] = two_edits(dir.path());
    let backup = dir.path().join("installed.py");
    let original = std::fs::read(&b).unwrap();
    let batch = prepare(&[scale_process(&b, 111), scale_process(&a, 110)]).unwrap();
    let mut first = true;
    let error = batch
        .commit(|| {
            if first {
                first = false;
                return Ok(());
            }
            std::fs::rename(&a, &backup).unwrap();
            std::fs::create_dir(&a).unwrap();
            Err(IdenteditError::InvalidRequest {
                message: "interrupted second file".to_string(),
            })
        })
        .unwrap_err();
    assert!(matches!(error, IdenteditError::RollbackFailed { .. }));
    assert!(a.is_dir());
    assert!(
        std::fs::read_to_string(backup)
            .unwrap()
            .contains("return value * 110")
    );
    assert_eq!(std::fs::read(b).unwrap(), original);
}

#[test]
fn move_commit_failure_rolls_back_previously_committed_moves() {
    let directory = tempdir().expect("tempdir should be created");
    let source_a = directory.path().join("a.py");
    let source_b = directory.path().join("b.py");
    let destination_c = directory.path().join("c.py");
    std::fs::write(&source_a, "def from_a():\n    return 'a'\n")
        .expect("source_a fixture write should succeed");
    std::fs::write(&source_b, "def from_b():\n    return 'b'\n")
        .expect("source_b fixture write should succeed");
    let before_a = std::fs::read_to_string(&source_a).expect("source_a should be readable");
    let before_b = std::fs::read_to_string(&source_b).expect("source_b should be readable");

    let changeset_a_to_b = build_move_changeset(&source_a, &source_b);
    let changeset_b_to_c = build_move_changeset(&source_b, &destination_c);

    let mut hook_calls = 0usize;
    let error = prepare(&[changeset_a_to_b, changeset_b_to_c])
        .unwrap()
        .commit(|| {
            hook_calls += 1;
            if hook_calls == 2 {
                return Err(IdenteditError::InvalidRequest {
                    message: "injected move commit failure".to_string(),
                });
            }
            Ok(())
        })
        .expect_err("second move hook failure should abort commit and trigger rollback");

    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("injected move commit failure"),
                "expected injected failure message, got: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    assert!(source_a.exists(), "rollback should restore source_a path");
    assert!(source_b.exists(), "rollback should restore source_b path");
    assert!(
        !destination_c.exists(),
        "rollback should remove intermediate destination_c path"
    );

    let after_a = std::fs::read_to_string(&source_a).expect("source_a should remain readable");
    let after_b = std::fs::read_to_string(&source_b).expect("source_b should remain readable");
    assert_eq!(
        after_a, before_a,
        "source_a content should be restored on rollback"
    );
    assert_eq!(
        after_b, before_b,
        "source_b content should be restored on rollback"
    );
}

#[test]
fn move_rollback_failure_surfaces_rollback_failed_error() {
    let directory = tempdir().expect("tempdir should be created");
    let source_a = directory.path().join("a.py");
    let source_b = directory.path().join("b.py");
    let destination_c = directory.path().join("c.py");
    std::fs::write(&source_a, "def from_a():\n    return 'a'\n")
        .expect("source_a fixture write should succeed");
    std::fs::write(&source_b, "def from_b():\n    return 'b'\n")
        .expect("source_b fixture write should succeed");

    let changeset_a_to_b = build_move_changeset(&source_a, &source_b);
    let changeset_b_to_c = build_move_changeset(&source_b, &destination_c);

    let destination_c_for_hook = destination_c.clone();
    let mut hook_calls = 0usize;
    let error = prepare(&[changeset_a_to_b, changeset_b_to_c])
        .unwrap()
        .commit(|| {
            hook_calls += 1;
            if hook_calls == 2 {
                std::fs::remove_file(&destination_c_for_hook)
                    .expect("sabotage should delete destination_c before rollback");
                return Err(IdenteditError::InvalidRequest {
                    message: "injected move commit failure with rollback sabotage".to_string(),
                });
            }
            Ok(())
        })
        .expect_err("rollback sabotage should surface rollback_failed");

    match error {
        IdenteditError::RollbackFailed { message } => {
            assert!(
                message.contains("move rollback failed"),
                "rollback_failed should include move rollback failure details: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    assert!(
        !source_b.exists(),
        "move rollback failure should leave source_b missing after first move was committed"
    );
}

#[test]
fn move_commit_exdev_like_error_does_not_fallback_to_copy() {
    const EXDEV_LIKE_RAW_CODE: i32 = 18;

    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    std::fs::write(&source, "def moved():\n    return 1\n")
        .expect("source fixture write should succeed");

    let changeset = build_move_changeset(&source, &destination);
    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("single move should pass graph validation");
    let plans =
        preflight_move_plans(execution_order).expect("move preflight should produce one plan");
    assert_eq!(plans.len(), 1);

    let (error, installed) = commit_move_plans(
        &plans,
        || Ok(()),
        |_, _| Err(std::io::Error::from_raw_os_error(EXDEV_LIKE_RAW_CODE)),
        sync_parent_directory,
    )
    .expect_err("exdev-like rename failure should bubble up as io error");
    assert!(installed.is_empty());

    match error {
        IdenteditError::Io {
            path,
            source: io_error,
        } => {
            let canonical_source =
                std::fs::canonicalize(&source).expect("source path should canonicalize");
            assert_eq!(path, canonical_source.display().to_string());
            assert_eq!(io_error.raw_os_error(), Some(EXDEV_LIKE_RAW_CODE));
        }
        other => panic!("unexpected error variant: {other}"),
    }

    assert!(
        source.exists(),
        "source file should remain at original path"
    );
    assert!(
        !destination.exists(),
        "destination file should not be created when rename fails"
    );
}

#[test]
fn post_rename_move_failure_marks_current_move_for_rollback() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    let original = "def moved():\n    return 1\n";
    std::fs::write(&source, original).expect("source fixture write should succeed");

    let changeset = build_move_changeset(&source, &destination);
    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("single move should pass graph validation");
    let plans =
        preflight_move_plans(execution_order).expect("move preflight should produce one plan");

    let (error, installed) = commit_move_plans(
        &plans,
        || Ok(()),
        rename_file_no_replace,
        |_| {
            Err(IdenteditError::InvalidRequest {
                message: "injected post-rename failure".to_string(),
            })
        },
    )
    .expect_err("directory sync failure should abort move commit");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert_eq!(message, "injected post-rename failure");
        }
        other => panic!("unexpected error variant: {other}"),
    }

    rollback_committed_moves(installed)
        .expect("the renamed file should be included in move rollback");
    assert!(source.exists(), "rollback should restore the source path");
    assert!(
        !destination.exists(),
        "rollback should remove the destination path"
    );
    assert_eq!(
        std::fs::read_to_string(&source).expect("restored source should be readable"),
        original
    );
}

#[test]
fn move_rollback_refuses_to_replace_recreated_source_path() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    let original = "def moved():\n    return 1\n";
    let external = "def external():\n    return 2\n";
    std::fs::write(&source, original).expect("source fixture write should succeed");

    let changeset = build_move_changeset(&source, &destination);
    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("single move should pass graph validation");
    let plans =
        preflight_move_plans(execution_order).expect("move preflight should produce one plan");

    let source_for_hook = source.clone();
    let (commit_error, installed) = commit_move_plans(
        &plans,
        || Ok(()),
        rename_file_no_replace,
        |_| {
            std::fs::write(&source_for_hook, external)
                .expect("external writer should recreate the source path");
            Err(IdenteditError::InvalidRequest {
                message: "injected post-rename failure".to_string(),
            })
        },
    )
    .expect_err("directory sync failure should abort move commit");
    assert!(
        commit_error
            .to_string()
            .contains("injected post-rename failure")
    );

    rollback_committed_moves(installed)
        .expect_err("rollback must not replace the recreated source path");
    assert_eq!(
        std::fs::read_to_string(&source).expect("recreated source should remain readable"),
        external
    );
    assert_eq!(
        std::fs::read_to_string(&destination).expect("moved destination should remain readable"),
        original
    );
}

#[test]
fn move_rollback_refuses_to_overwrite_modified_destination() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    let original = "def moved():\n    return 1\n";
    let external = "def externally_modified():\n    return 3\n";
    std::fs::write(&source, original).expect("source fixture write should succeed");

    let changeset = build_move_changeset(&source, &destination);
    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("single move should pass graph validation");
    let plans =
        preflight_move_plans(execution_order).expect("move preflight should produce one plan");

    let destination_for_hook = destination.clone();
    let (_, installed) = commit_move_plans(
        &plans,
        || Ok(()),
        rename_file_no_replace,
        |_| {
            std::fs::write(&destination_for_hook, external)
                .expect("external writer should modify move destination");
            Err(IdenteditError::InvalidRequest {
                message: "injected post-rename failure".to_string(),
            })
        },
    )
    .expect_err("directory sync failure should abort move commit");

    rollback_committed_moves(installed)
        .expect_err("rollback must not overwrite the modified destination");
    assert!(
        !source.exists(),
        "source must stay absent when destination ownership changed"
    );
    assert_eq!(
        std::fs::read_to_string(&destination).expect("destination should remain readable"),
        external
    );
}

#[test]
fn move_commit_does_not_replace_destination_created_after_preflight_check() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    let source_text = "def moved():\n    return 'source'\n";
    let competing_text = "def competing():\n    return 'destination'\n";
    std::fs::write(&source, source_text).expect("source fixture write should succeed");

    let changeset = build_move_changeset(&source, &destination);
    let execution_order = validate_move_operation_constraints(&[changeset])
        .expect("single move should pass graph validation");
    let plans =
        preflight_move_plans(execution_order).expect("move preflight should produce one plan");

    let (_, installed) = commit_move_plans(
        &plans,
        || Ok(()),
        |from, to| {
            std::fs::write(to, competing_text)?;
            rename_file_no_replace(from, to)
        },
        sync_parent_directory,
    )
    .expect_err("move must not replace a concurrently created destination");
    assert!(installed.is_empty());

    assert_eq!(
        std::fs::read_to_string(&source).expect("source should remain readable"),
        source_text
    );
    assert_eq!(
        std::fs::read_to_string(&destination)
            .expect("concurrently created destination should remain readable"),
        competing_text
    );
}

#[test]
fn mixed_edit_and_move_failure_rolls_back_committed_edit() {
    let directory = tempdir().expect("tempdir should be created");
    let edit_file = create_python_target(directory.path());
    let move_source = directory.path().join("move_source.py");
    let move_destination = directory.path().join("move_destination.py");
    std::fs::write(&move_source, "def move_me():\n    return 10\n")
        .expect("move source fixture write should succeed");

    let before_edit = std::fs::read_to_string(&edit_file).expect("edit file should be readable");
    let before_move =
        std::fs::read_to_string(&move_source).expect("move source should be readable");

    let edit_changeset = scale_process(&edit_file, 777);
    let move_changeset = build_move_changeset(&move_source, &move_destination);

    let mut hook_calls = 0usize;
    let error = prepare(&[edit_changeset, move_changeset])
        .unwrap()
        .commit(|| {
            hook_calls += 1;
            if hook_calls == 2 {
                return Err(IdenteditError::InvalidRequest {
                    message: "injected mixed edit/move failure".to_string(),
                });
            }
            Ok(())
        })
        .expect_err("move-stage hook failure should rollback prior edit commit");

    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("injected mixed edit/move failure"),
                "expected injected failure message, got: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    let after_edit = std::fs::read_to_string(&edit_file).expect("edit file should remain readable");
    let after_move =
        std::fs::read_to_string(&move_source).expect("move source should remain readable");
    assert_eq!(
        after_edit, before_edit,
        "edit content should rollback to original"
    );
    assert_eq!(
        after_move, before_move,
        "move source should remain unchanged"
    );
    assert!(
        !move_destination.exists(),
        "failed move should not leave destination file behind"
    );
}

#[test]
fn mixed_edit_and_move_rollback_sabotage_returns_rollback_failed() {
    let directory = tempdir().expect("tempdir should be created");
    let edit_file = create_python_target(directory.path());
    let edit_backup = directory.path().join("edit_file.backup.py");
    let move_source = directory.path().join("move_source.py");
    let move_destination = directory.path().join("move_destination.py");
    std::fs::write(&move_source, "def move_me():\n    return 20\n")
        .expect("move source fixture write should succeed");

    let edit_changeset = scale_process(&edit_file, 888);
    let move_changeset = build_move_changeset(&move_source, &move_destination);

    let edit_file_for_hook = edit_file.clone();
    let backup_for_hook = edit_backup.clone();
    let mut hook_calls = 0usize;
    let error = prepare(&[edit_changeset, move_changeset])
        .unwrap()
        .commit(|| {
            hook_calls += 1;
            if hook_calls == 2 {
                std::fs::rename(&edit_file_for_hook, &backup_for_hook)
                    .expect("sabotage should move committed edit file aside");
                std::fs::create_dir(&edit_file_for_hook)
                    .expect("sabotage should replace edit file path with directory");
                return Err(IdenteditError::InvalidRequest {
                    message: "injected mixed edit/move failure with rollback sabotage".to_string(),
                });
            }
            Ok(())
        })
        .expect_err("rollback sabotage should surface rollback_failed");

    match error {
        IdenteditError::RollbackFailed { message } => {
            assert!(
                message.contains("content rollback failed"),
                "rollback_failed should report content rollback failure details: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    let backup_contents =
        std::fs::read_to_string(&edit_backup).expect("backup file should preserve committed edit");
    assert!(
        backup_contents.contains("return value * 888"),
        "backup should contain committed edit state after rollback sabotage"
    );
}

#[test]
fn mixed_batch_commits_both_the_edit_and_the_move() {
    let directory = tempdir().expect("tempdir should be created");
    let edit_file = create_python_target(directory.path());
    let move_source = directory.path().join("move_source.py");
    let move_destination = directory.path().join("move_destination.py");
    std::fs::write(&move_source, "def move_me():\n    return 30\n")
        .expect("move source fixture write should succeed");

    let edit_changeset = scale_process(&edit_file, 321);
    let move_changeset = build_move_changeset(&move_source, &move_destination);

    let response = prepare(&[edit_changeset, move_changeset])
        .unwrap()
        .commit(|| Ok(()))
        .unwrap();
    assert_eq!(
        response.summary.operations_applied, 2,
        "mixed batch should apply both edit and move operations"
    );
    let updated_edit = std::fs::read_to_string(&edit_file).expect("edit file should be readable");
    assert!(
        updated_edit.contains("return value * 321"),
        "edit change should be committed in mixed batch"
    );
    assert!(
        !move_source.exists(),
        "move source should be renamed away in mixed batch"
    );
    assert!(
        move_destination.exists(),
        "move destination should exist in mixed batch"
    );
}

#[test]
fn move_validation_rejects_mismatched_move_preview_paths() {
    let directory = tempdir().expect("tempdir should be created");
    let source = directory.path().join("source.py");
    let destination = directory.path().join("destination.py");
    std::fs::write(&source, "def move_me():\n    return 1\n").expect("fixture write should work");

    let mut move_changeset = build_move_changeset(&source, &destination);
    move_changeset.operations[0]
        .replace_preview(ChangePreview::move_operation(
            crate::legacy::changeset::MovePreview {
                from: directory.path().join("other.py"),
                to: destination.clone(),
            },
        ))
        .expect("mismatched move paths still use the canonical move preview family");

    let error = validate_move_operation_constraints(&[move_changeset])
        .expect_err("mismatched move preview should be rejected");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("Move preview mismatch"),
                "expected move preview mismatch message, got: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }
}

#[test]
fn move_destination_exists_validation_preserves_mixed_batch_edit_file() {
    let directory = tempdir().expect("tempdir should be created");
    let edit_file = create_python_target(directory.path());
    let move_source = directory.path().join("move_source.py");
    let move_destination = directory.path().join("existing_destination.py");
    std::fs::write(&move_source, "def move_me():\n    return 40\n")
        .expect("move source fixture write should succeed");
    std::fs::write(&move_destination, "def occupied():\n    return 99\n")
        .expect("destination fixture write should succeed");
    let before_edit = std::fs::read_to_string(&edit_file).expect("edit file should be readable");

    let edit_changeset = scale_process(&edit_file, 654);
    let move_changeset = build_move_changeset(&move_source, &move_destination);

    let error = prepare(&[edit_changeset, move_changeset])
        .expect_err("destination-exists validation should reject mixed batch before commit");
    match error {
        IdenteditError::InvalidRequest { message } => {
            assert!(
                message.contains("Destination path already exists"),
                "expected destination-exists validation message, got: {message}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    let after_edit = std::fs::read_to_string(&edit_file).expect("edit file should remain readable");
    assert_eq!(
        after_edit, before_edit,
        "edit file must remain unchanged when move validation rejects batch"
    );
}

#[test]
fn mixed_batch_with_missing_move_source_preserves_edit_file() {
    let directory = tempdir().expect("tempdir should be created");
    let edit_file = create_python_target(directory.path());
    let missing_move_source = directory.path().join("missing_move_source.py");
    let move_destination = directory.path().join("move_destination.py");
    let before_edit = std::fs::read_to_string(&edit_file).expect("edit file should be readable");

    let edit_changeset = scale_process(&edit_file, 987);
    let move_changeset = build_move_changeset_with_hash(
        &missing_move_source,
        &move_destination,
        ContentHash::parse("0000000000000000").expect("test hash should be valid"),
    );

    let error = prepare(&[edit_changeset, move_changeset])
        .expect_err("missing move source should fail before any commit");
    match error {
        IdenteditError::Io { path, .. } => {
            assert!(
                path.contains("missing_move_source.py"),
                "io error should reference missing move source path: {path}"
            );
        }
        other => panic!("unexpected error variant: {other}"),
    }

    let after_edit = std::fs::read_to_string(&edit_file).expect("edit file should remain readable");
    assert_eq!(
        after_edit, before_edit,
        "edit file must remain unchanged when move source is missing"
    );
}
