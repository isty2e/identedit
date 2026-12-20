use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::apply::io::{
    ApplyFileLock, ApplyGuardState, ApplyTarget, AtomicWritePhase, LockMode,
    capture_path_fingerprint, fingerprint, write_text_atomically_with_hook_guard_and_rename,
};
use crate::apply::receipt::LOCATION_LIMIT;
use crate::apply::structure_report::FileObservation;
use crate::apply::{EditLocations, TextPreview};
use crate::error::{GuardedFailure, IdenteditError};
use crate::guarded::plan::{FixedPlan, Origin, PlannedSource, Role, SeenSources};
use crate::guarded::source::SourceSnapshot;
use crate::handle::Span;
use crate::hash::hash_bytes;

use super::{
    CommittedFileRollback, FileRollbackSnapshot, PreflightFilePlan, PreflightGuardPlan,
    PreflightTextPlan, commit_preflight_batch_with_writer, prepare_commit_batch,
};

#[derive(Clone, Copy)]
pub(crate) enum Mode {
    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Preview is internal until plan loading is available"
        )
    )]
    Preview,
    Commit,
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome {
    Preview { would_change: bool },
    Committed { changed: bool },
}

#[derive(Debug, Serialize)]
struct Location<'a> {
    file: &'a Path,
    origin: &'a Origin,
    role: Role,
    span: Span,
}

#[derive(Debug, Serialize)]
struct Locations<'a> {
    total: usize,
    omitted: usize,
    entries: Vec<Location<'a>>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Receipt<'a> {
    #[serde(flatten)]
    outcome: Outcome,
    checked_files: usize,
    change_count: usize,
    locations: Locations<'a>,
    #[serde(skip)]
    pub(crate) text: Vec<TextPreview>,
}

fn target(source: &PlannedSource) -> ApplyTarget<'_> {
    let binding = source.binding();
    ApplyTarget {
        path: &binding.resolved,
        operand: &binding.file,
    }
}

fn preflight(
    plan: &PlannedSource,
    lock: ApplyFileLock,
) -> Result<PreflightFilePlan, IdenteditError> {
    let binding = plan.binding();
    let file = &binding.resolved;
    let (bytes, metadata) = lock.read_original(target(plan))?;
    plan.recheck()?;
    let snapshot = SourceSnapshot::from_bytes(binding.clone(), bytes);
    let updated = plan.materialize(&snapshot)?;
    let guard_state = ApplyGuardState {
        path_fingerprint: fingerprint(&metadata),
        source_hash: hash_bytes(&snapshot.bytes),
    };
    let Some(updated_text) = updated else {
        return Ok(PreflightFilePlan::GuardOnly(PreflightGuardPlan {
            file: file.clone(),
            guard_state,
            _lock_guard: lock,
        }));
    };
    let original_text =
        String::from_utf8(snapshot.bytes).expect("Materializing text checked UTF-8 on this buffer");
    Ok(PreflightFilePlan::Text(Box::new(PreflightTextPlan {
        file: file.clone(),
        original_text,
        original_permissions: metadata.permissions(),
        updated_text,
        operations_total: plan.splices().len(),
        locations: EditLocations::default(),
        structure: FileObservation::out_of_scope(),
        guard_state,
        lock_guard: lock,
    })))
}

fn verify(plan: &FixedPlan, update: &PreflightTextPlan) -> Result<(), IdenteditError> {
    let source = plan.source(&update.file);
    let target = target(source);
    let (bytes, metadata) = update.lock_guard.read_original(target)?;
    source.recheck()?;
    // Once the path is verified, changed bytes take precedence over size or mtime drift.
    if bytes != update.original_text.as_bytes() {
        return Err(source.version_mismatch(&bytes));
    }
    update.verify_fingerprint(target.operand, &metadata)
}

pub(crate) fn execute(plan: &FixedPlan, mode: Mode) -> Result<Receipt<'_>, IdenteditError> {
    execute_with_hook(plan, mode, |_| Ok(()))
}

fn lock_sources(
    plan: &FixedPlan,
    mode: Mode,
) -> Result<Vec<(&PlannedSource, ApplyFileLock)>, IdenteditError> {
    let mut seen = SeenSources::default();
    plan.sources()
        .map(|source| {
            source.recheck()?;
            let mode = if matches!(mode, Mode::Preview) || source.is_check_only() {
                LockMode::Shared
            } else {
                LockMode::Exclusive
            };
            // A second lock on a hard link can contend with the batch's own first lock.
            let lock = target(source).lock_checked(mode, |file| seen.check(source, Some(file)))?;
            Ok((source, lock))
        })
        .collect()
}

fn execute_with_hook(
    plan: &FixedPlan,
    mode: Mode,
    mut phase_hook: impl FnMut(AtomicWritePhase) -> std::io::Result<()>,
) -> Result<Receipt<'_>, IdenteditError> {
    let locked = lock_sources(plan, mode)?;
    let mut writes = Vec::new();
    let mut retained = Vec::new();
    for (source, lock) in locked {
        let checked = preflight(source, lock)?;
        if checked
            .text_update()
            .is_some_and(|t| t.original_text != t.updated_text)
        {
            writes.push(checked);
        } else {
            retained.push(checked);
        }
    }
    let change_count = writes.len();
    let changed = change_count != 0;
    let mut text = if matches!(mode, Mode::Commit) && changed {
        commit_preflight_batch_with_writer(
            prepare_commit_batch(writes),
            || Ok(()),
            |update| verify(plan, update),
            |update| {
                let target = target(plan.source(&update.file));
                write_text_atomically_with_hook_guard_and_rename(
                    target,
                    &update.updated_text,
                    None,
                    &mut phase_hook,
                    |from, to| {
                        verify(plan, update)?;
                        fs::rename(from, to).map_err(|e| IdenteditError::io(target.operand, e))
                    },
                )
            },
            |error, snapshots, installed| recover(plan, error, snapshots, installed),
        )?
        .files
    } else {
        writes
            .into_iter()
            .filter_map(PreflightFilePlan::into_text_preview)
            .collect()
    };
    // Keep the check-only and unchanged files locked through commit and recovery.
    text.extend(
        retained
            .into_iter()
            .filter_map(PreflightFilePlan::into_text_preview),
    );
    text.sort_unstable_by(|a, b| a.file.cmp(&b.file));
    for preview in &mut text {
        preview.file = plan.source(&preview.file).binding().file.clone();
    }
    let total = plan.sources().map(|s| s.splices().len()).sum::<usize>();
    let entries = plan
        .sources()
        .flat_map(|source| {
            source.splices().iter().map(move |splice| Location {
                file: &source.binding().file,
                origin: &splice.origin,
                role: splice.role,
                span: splice.span,
            })
        })
        .take(LOCATION_LIMIT)
        .collect::<Vec<_>>();
    Ok(Receipt {
        outcome: match mode {
            Mode::Preview => Outcome::Preview {
                would_change: changed,
            },
            Mode::Commit => Outcome::Committed { changed },
        },
        checked_files: plan.sources().len(),
        change_count,
        locations: Locations {
            total,
            omitted: total - entries.len(),
            entries,
        },
        text,
    })
}

fn recover(
    plan: &FixedPlan,
    error: IdenteditError,
    snapshots: &[FileRollbackSnapshot],
    installed: &[CommittedFileRollback],
) -> IdenteditError {
    if installed.is_empty() {
        return error;
    }
    let mut restored = Vec::new();
    let mut unresolved = Vec::new();
    for step in installed.iter().rev() {
        let snapshot = &snapshots[step.snapshot_index];
        let source = plan.source(&snapshot.file);
        if restore(source, snapshot, &step.expected_guard).is_ok() {
            restored.push(snapshot.file.clone());
        } else {
            unresolved.push(snapshot.file.clone());
        }
    }
    IdenteditError::GuardedFailure {
        source: Box::new(error),
        outcome: if unresolved.is_empty() {
            GuardedFailure::RolledBack { restored }
        } else {
            GuardedFailure::RollbackFailed {
                restored,
                unresolved,
            }
        },
    }
}

fn restore(
    source: &PlannedSource,
    snapshot: &FileRollbackSnapshot,
    installed: &ApplyGuardState,
) -> Result<(), IdenteditError> {
    // The original lock follows the replaced inode. Acquire the installed file by
    // its bound location, never by an operand that may have been redirected.
    let file = &snapshot.file;
    let target = ApplyTarget::direct(file);
    source.binding().recheck_location()?;
    let changed = || IdenteditError::PathChanged {
        path: file.display().to_string(),
    };
    if capture_path_fingerprint(file)? != installed.path_fingerprint {
        return Err(changed());
    }
    let lock = target.lock(LockMode::Exclusive)?;
    let verify = || {
        source.binding().recheck_location()?;
        let (bytes, metadata) = lock.read_original(target)?;
        if fingerprint(&metadata) != installed.path_fingerprint || !source.matches_result(&bytes) {
            return Err(changed());
        }
        Ok(())
    };
    verify()?;
    write_text_atomically_with_hook_guard_and_rename(
        target,
        &snapshot.original_text,
        None,
        |_| Ok(()),
        |from, to| {
            verify()?;
            fs::rename(from, to).map_err(|e| IdenteditError::io(file, e))
        },
    )
    .map_err(|failure| failure.into_parts().0)?;
    let restored = SourceSnapshot::read(file)?;
    if &restored.binding.resolved != file || restored.bytes != snapshot.original_text.as_bytes() {
        return Err(changed());
    }
    Ok(())
}

#[cfg(test)]
#[test]
fn failed_commit_recovers_only_visible_steps_without_overwriting_other_writers() {
    use crate::guarded::request::Input;
    use serde_json::{Value, json};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join(name));
    for (fail_at, overwrite) in [
        (AtomicWritePhase::TempSynced, false),
        (AtomicWritePhase::Renamed, false),
        (AtomicWritePhase::Renamed, true),
    ] {
        let entries = [&a, &b, &c].map(|file| {
            fs::write(file, "old").unwrap();
            let base = SourceSnapshot::read(file).unwrap().base.to_string();
            json!({"file":file,"base":base,"edits":[
                {"target":{"lines":[1,1]},"op":{"type":"replace","text":"new"}}
            ]})
        });
        let bytes = serde_json::to_vec(&json!({"version":1,"files":entries})).unwrap();
        let plan = FixedPlan::bind(vec![Input::decode(0, &bytes).unwrap()]).unwrap();
        let mut count = 0;
        let error = execute_with_hook(&plan, Mode::Commit, |phase| {
            if phase == fail_at {
                count += 1;
                if count == 2 {
                    assert_eq!(fs::read(&a)?, b"new");
                    if overwrite {
                        // Preserve the installed size and mtime: the bytes must still match.
                        let modified = fs::metadata(&b)?.modified()?;
                        fs::write(&b, "own")?;
                        fs::File::options()
                            .write(true)
                            .open(&b)?
                            .set_modified(modified)?;
                    }
                    return Err(std::io::Error::other("injected second write failure"));
                }
            }
            Ok(())
        })
        .unwrap_err();
        let failure: Value =
            serde_json::from_str(&crate::cli::render_error_response(&error)).unwrap();
        assert!(failure.get("changed").is_none());
        if overwrite {
            assert_eq!(failure["status"], "rollback_failed");
            assert_eq!(failure["restored"], json!([a]));
            assert_eq!(failure["unresolved"], json!([b]));
            assert_eq!(fs::read(&b).unwrap(), b"own");
        } else {
            assert_eq!(failure["status"], "rolled_back");
            assert_eq!(
                failure["restored"],
                if fail_at == AtomicWritePhase::Renamed {
                    json!([b, a])
                } else {
                    json!([a])
                }
            );
            assert_eq!(fs::read(&b).unwrap(), b"old");
        }
        assert_eq!(fs::read(&a).unwrap(), b"old");
        assert_eq!(fs::read(&c).unwrap(), b"old");
    }
}

#[cfg(all(test, unix))]
fn delete_first_line(original: &SourceSnapshot) -> FixedPlan {
    use crate::guarded::request::Input;
    let request = serde_json::json!({"version":1,"files":[{
        "file":original.binding.file, "base":original.base.to_string(),
        "edits":[{"target":{"lines":[1,1]}, "op":{"type":"delete"}}]
    }]});
    FixedPlan::bind(vec![
        Input::decode(0, request.to_string().as_bytes()).unwrap(),
    ])
    .unwrap()
}

#[cfg(all(test, unix))]
#[test]
fn recovery_uses_the_bound_location_after_an_alias_disappears() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let parent = dir.path().join("work");
    fs::create_dir(&parent).unwrap();
    let alias = dir.path().join("alias");
    symlink(&parent, &alias).unwrap();
    let operand = alias.join("source");
    fs::write(&operand, "old").unwrap();
    let original = SourceSnapshot::read(&operand).unwrap();
    let plan = delete_first_line(&original);
    let error = execute_with_hook(&plan, Mode::Commit, |phase| {
        if phase == AtomicWritePhase::Renamed {
            fs::remove_file(&alias)?;
            return Err(std::io::Error::other("lost alias after write"));
        }
        Ok(())
    })
    .unwrap_err();
    let failure: serde_json::Value =
        serde_json::from_str(&crate::cli::render_error_response(&error)).unwrap();
    assert_eq!(failure["status"], "rolled_back");
    let resolved = original.binding.resolved;
    assert_eq!(failure["restored"][0], serde_json::json!(resolved));
    assert_eq!(fs::read(resolved).unwrap(), b"old");
}

#[cfg(all(test, unix))]
#[test]
fn final_byte_check_reports_the_supplied_operand_and_both_read_versions() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("alias");
    symlink(".", &link).unwrap();
    let file = link.join("source");
    for changed in ["two", "another value"] {
        fs::write(&file, "one").unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let before = SourceSnapshot::read(&file).unwrap();
        let plan = delete_first_line(&before);
        let error = execute_with_hook(&plan, Mode::Commit, |phase| {
            if phase == AtomicWritePhase::TempSynced {
                fs::write(&file, changed)?;
                fs::File::options()
                    .write(true)
                    .open(&file)?
                    .set_modified(modified)?;
            }
            Ok(())
        })
        .unwrap_err();
        let IdenteditError::FilePreconditionFailed {
            path,
            expected_hash,
            actual_hash,
        } = error
        else {
            panic!("{error}");
        };
        let after = SourceSnapshot::read(&file).unwrap();
        assert_eq!(after.bytes, changed.as_bytes());
        assert_eq!(Path::new(&path), file);
        assert_eq!(expected_hash, before.base.to_string());
        assert_eq!(actual_hash, after.base.to_string());
    }
}

#[cfg(all(test, unix))]
#[test]
fn final_byte_check_does_not_attribute_stale_bytes_to_a_redirected_operand() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("alias");
    let other = dir.path().join("other");
    fs::create_dir(&other).unwrap();
    symlink(".", &link).unwrap();
    let file = link.join("source");
    fs::write(&file, "one").unwrap();
    fs::write(other.join("source"), "unrelated").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let plan = delete_first_line(&original);
    let error = execute_with_hook(&plan, Mode::Commit, |phase| {
        if phase == AtomicWritePhase::TempSynced {
            fs::write(&file, "changed")?;
            fs::remove_file(&link)?;
            symlink(&other, &link)?;
        }
        Ok(())
    })
    .unwrap_err();
    assert!(matches!(error, IdenteditError::PathChanged { path } if Path::new(&path) == file));
    assert_eq!(fs::read(original.binding.resolved).unwrap(), b"changed");
    assert_eq!(fs::read(file).unwrap(), b"unrelated");
}
