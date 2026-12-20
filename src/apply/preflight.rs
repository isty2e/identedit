use std::collections::HashMap;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::changeset::FileChange;
use crate::error::IdenteditError;
use crate::execution_context::ExecutionContext;
use crate::hash::hash_bytes;
use crate::transform::build::resolve_changeset_targets_in_handles;
use crate::transform::conflict::validate_change_conflicts;

use super::io::{
    ApplyFileLock, ApplyGuardState, ApplyTarget, AtomicWriteFailure, acquire_apply_lock,
    capture_apply_guard_state, verify_apply_guard_state, write_text_atomically,
    write_text_atomically_tracked,
};
#[cfg(test)]
use super::io::{AtomicWritePhase, write_text_atomically_tracked_with_hook};
use super::replacements::{
    apply_replacements_to_text, matched_changes_to_replacements, validate_preview_consistency,
};
use super::structure_report::FileObservation;
use super::{ApplyFileResult, ApplyFileStatus, EditLocations};

#[cfg(any(test, feature = "guarded"))]
pub(crate) mod guarded;

#[derive(Debug)]
pub(super) enum PreflightFilePlan {
    Text(Box<PreflightTextPlan>),
    GuardOnly(PreflightGuardPlan),
}

#[derive(Debug)]
pub(super) struct PreflightGuardPlan {
    file: PathBuf,
    guard_state: ApplyGuardState,
    _lock_guard: ApplyFileLock,
}

#[derive(Debug)]
pub(super) struct PreflightTextPlan {
    pub(super) file: PathBuf,
    pub(super) operations_total: usize,
    pub(super) locations: EditLocations,
    pub(super) structure: FileObservation,
    original_text: String,
    original_permissions: std::fs::Permissions,
    pub(super) updated_text: String,
    guard_state: ApplyGuardState,
    lock_guard: ApplyFileLock,
}

impl PreflightFilePlan {
    pub(super) fn file(&self) -> &Path {
        match self {
            Self::Text(plan) => &plan.file,
            Self::GuardOnly(plan) => &plan.file,
        }
    }

    pub(super) fn text_update(&self) -> Option<&PreflightTextPlan> {
        match self {
            Self::Text(plan) => Some(plan),
            Self::GuardOnly(_) => None,
        }
    }

    pub(super) fn operations_total(&self) -> usize {
        self.text_update().map_or(0, |plan| plan.operations_total)
    }

    pub(super) fn into_text_preview(self) -> Option<super::TextPreview> {
        match self {
            Self::Text(plan) => Some(plan.into_text_preview()),
            Self::GuardOnly(_) => None,
        }
    }
}

impl PreflightTextPlan {
    fn verify_fingerprint(
        &self,
        operand: &Path,
        metadata: &fs::Metadata,
    ) -> Result<(), IdenteditError> {
        if super::io::fingerprint(metadata) != self.guard_state.path_fingerprint {
            return Err(IdenteditError::PathChanged {
                path: operand.display().to_string(),
            });
        }
        Ok(())
    }

    fn verify_changeset(&self) -> Result<(), IdenteditError> {
        let (bytes, metadata) = self
            .lock_guard
            .read_original(ApplyTarget::direct(&self.file))?;
        self.verify_fingerprint(&self.file, &metadata)?;
        if bytes != self.original_text.as_bytes() {
            return Err(IdenteditError::FilePreconditionFailed {
                path: self.file.display().to_string(),
                expected_hash: self.guard_state.source_hash.to_string(),
                actual_hash: hash_bytes(&bytes).to_string(),
            });
        }
        Ok(())
    }

    fn into_text_preview(self) -> super::TextPreview {
        super::TextPreview {
            file: self.file,
            before: self.original_text,
            after: self.updated_text,
        }
    }
}

pub(super) fn preflight_changesets_in_order(
    changesets: &[FileChange],
    context: &ExecutionContext,
) -> Result<Vec<PreflightFilePlan>, IdenteditError> {
    let ordered_changesets = order_changesets_for_preflight(changesets)?;
    let plans = ordered_changesets
        .into_iter()
        .map(|changeset| preflight_changeset(changeset, context))
        .collect();
    context.clear_source_observation();

    plans
}

pub(super) fn validate_unique_changeset_files(
    changesets: &[FileChange],
) -> Result<(), IdenteditError> {
    order_changesets_for_preflight(changesets).map(|_| ())
}

pub(super) fn preflight_resolved_text_update(
    file: &Path,
    expected_source: &str,
    updated_text: String,
    operations_total: usize,
) -> Result<PreflightFilePlan, IdenteditError> {
    let lock_guard = acquire_apply_lock(file)?;
    let guard_state = capture_apply_guard_state(file)?;
    let source_bytes = fs::read(file).map_err(|error| IdenteditError::io(file, error))?;
    if source_bytes != expected_source.as_bytes() {
        return Err(IdenteditError::FilePreconditionFailed {
            path: file.display().to_string(),
            expected_hash: hash_bytes(expected_source.as_bytes()).to_string(),
            actual_hash: hash_bytes(&source_bytes).to_string(),
        });
    }
    let source_text = expected_source.to_owned();
    let original_permissions = fs::metadata(file)
        .map_err(|error| IdenteditError::io(file, error))?
        .permissions();

    Ok(PreflightFilePlan::Text(Box::new(PreflightTextPlan {
        file: file.to_path_buf(),
        operations_total,
        locations: EditLocations::default(),
        structure: FileObservation::out_of_scope(),
        original_text: source_text,
        original_permissions,
        updated_text,
        guard_state,
        lock_guard,
    })))
}

#[derive(Debug)]
struct OrderedChangeset<'a> {
    canonical_path: PathBuf,
    duplicate_key: ChangesetDuplicateKey,
    sort_key: String,
    original_index: usize,
    changeset: &'a FileChange,
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum ChangesetDuplicateKey {
    #[cfg(unix)]
    UnixInode { device: u64, inode: u64 },
    #[cfg(not(unix))]
    CanonicalPath(PathBuf),
}

fn duplicate_key_for_canonical_path(path: &Path) -> Result<ChangesetDuplicateKey, IdenteditError> {
    #[cfg(unix)]
    {
        let metadata = fs::metadata(path).map_err(|error| IdenteditError::io(path, error))?;
        Ok(ChangesetDuplicateKey::UnixInode {
            device: metadata.dev(),
            inode: metadata.ino(),
        })
    }

    #[cfg(not(unix))]
    {
        Ok(ChangesetDuplicateKey::CanonicalPath(path.to_path_buf()))
    }
}

fn order_changesets_for_preflight(
    changesets: &[FileChange],
) -> Result<Vec<&FileChange>, IdenteditError> {
    let mut ordered = Vec::with_capacity(changesets.len());
    for (index, changeset) in changesets.iter().enumerate() {
        let canonical_path = std::fs::canonicalize(&changeset.file)
            .map_err(|error| IdenteditError::io(&changeset.file, error))?;
        let duplicate_key = duplicate_key_for_canonical_path(&canonical_path)?;
        let sort_key = canonical_path.to_string_lossy().into_owned();
        ordered.push(OrderedChangeset {
            canonical_path,
            duplicate_key,
            sort_key,
            original_index: index,
            changeset,
        });
    }

    ordered.sort_by(|left, right| {
        left.sort_key
            .cmp(&right.sort_key)
            .then(left.original_index.cmp(&right.original_index))
    });

    let mut seen_duplicate_keys = HashMap::with_capacity(ordered.len());
    for entry in &ordered {
        if let Some(first_seen_path) =
            seen_duplicate_keys.insert(entry.duplicate_key.clone(), entry.canonical_path.clone())
        {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Duplicate file entry in changeset.files is not supported: '{}' appears more than once",
                    first_seen_path.display()
                ),
            });
        }
    }

    Ok(ordered.into_iter().map(|entry| entry.changeset).collect())
}

fn preflight_changeset(
    changeset: &FileChange,
    context: &ExecutionContext,
) -> Result<PreflightFilePlan, IdenteditError> {
    let lock_guard = acquire_apply_lock(&changeset.file)?;
    let guard_state = capture_apply_guard_state(&changeset.file)?;
    if changeset.is_file_guard_only() {
        changeset.verify_source_hash(&guard_state.source_hash)?;
        return Ok(PreflightFilePlan::GuardOnly(PreflightGuardPlan {
            file: changeset.file.clone(),
            guard_state,
            _lock_guard: lock_guard,
        }));
    }

    let source_text = context.read_changeset_text(changeset)?;
    let original_permissions = fs::metadata(&changeset.file)
        .map_err(|error| IdenteditError::io(&changeset.file, error))?
        .permissions();
    let has_node_operations = changeset
        .operations
        .iter()
        .any(|operation| operation.target().requires_node_resolution());
    let provider = if changeset.operations.is_empty() || has_node_operations {
        Some(context.registry().provider_for(&changeset.file)?)
    } else {
        None
    };
    let observation = provider
        .map(|_| context.observe_source(&changeset.file, source_text.as_bytes()))
        .transpose()?;
    let handles = observation
        .as_ref()
        .map_or(&[][..], |source| source.handles());
    let matched_changes = resolve_changeset_targets_in_handles(changeset, &source_text, handles)?;
    validate_change_conflicts(&matched_changes)?;
    validate_preview_consistency(changeset, &matched_changes)?;
    let replacements = matched_changes_to_replacements(matched_changes)?;
    let locations = EditLocations::for_text(
        &changeset.file,
        &source_text,
        replacements.iter().map(|replacement| {
            (
                replacement.index,
                crate::handle::Span {
                    start: replacement.start,
                    end: replacement.end,
                },
            )
        }),
    );
    let original_text = source_text.clone();
    let updated_text = apply_replacements_to_text(&changeset.file, source_text, replacements)?;

    let structure = if !has_node_operations {
        FileObservation::out_of_scope()
    } else if let Some(provider) = provider.filter(|provider| provider.supports_syntax_validation())
    {
        let result = provider
            .parse_proposed_source(&changeset.file, updated_text.as_bytes())
            .map_err(|error| match error {
                IdenteditError::ParseFailure { provider, message } => {
                    IdenteditError::ResultParseFailure {
                        path: changeset.file.display().to_string(),
                        provider,
                        message,
                    }
                }
                other => other,
            })?;
        FileObservation::observe(&original_text, handles, &result)
    } else {
        FileObservation::unsupported()
    };

    Ok(PreflightFilePlan::Text(Box::new(PreflightTextPlan {
        file: changeset.file.clone(),
        operations_total: changeset.operations.len(),
        locations,
        structure,
        original_text,
        original_permissions,
        updated_text,
        guard_state,
        lock_guard,
    })))
}

#[derive(Debug, Clone)]
pub(super) struct FileRollbackSnapshot {
    pub(super) file: PathBuf,
    pub(super) original_text: String,
    pub(super) original_permissions: std::fs::Permissions,
}

#[derive(Debug)]
pub(super) struct CommitBatch {
    pub(super) preflight_plans: Vec<PreflightFilePlan>,
    pub(super) rollback_snapshots: Vec<FileRollbackSnapshot>,
}

#[derive(Debug)]
pub(super) struct CommittedEditBatch {
    pub(super) applied: Vec<ApplyFileResult>,
    pub(super) rollback_snapshots: Vec<FileRollbackSnapshot>,
    pub(super) committed_files: Vec<CommittedFileRollback>,
    pub(super) guard_plans: Vec<PreflightGuardPlan>,
    pub(super) files: Vec<super::TextPreview>,
}

#[derive(Debug, Clone)]
pub(super) struct CommittedFileRollback {
    pub(super) snapshot_index: usize,
    pub(super) expected_guard: ApplyGuardState,
}

pub(super) fn prepare_commit_batch(preflight_plans: Vec<PreflightFilePlan>) -> CommitBatch {
    let rollback_snapshots = preflight_plans
        .iter()
        .filter_map(PreflightFilePlan::text_update)
        .map(|plan| FileRollbackSnapshot {
            file: plan.file.clone(),
            original_text: plan.original_text.clone(),
            original_permissions: plan.original_permissions.clone(),
        })
        .collect();

    CommitBatch {
        preflight_plans,
        rollback_snapshots,
    }
}

fn validate_commit_batch_invariants(batch: &CommitBatch) -> Result<(), IdenteditError> {
    if batch
        .preflight_plans
        .iter()
        .filter_map(PreflightFilePlan::text_update)
        .count()
        != batch.rollback_snapshots.len()
    {
        return Err(IdenteditError::InvalidRequest {
            message: "Internal commit planning error: rollback snapshot count mismatch".to_string(),
        });
    }

    for (index, (plan, snapshot)) in batch
        .preflight_plans
        .iter()
        .filter_map(PreflightFilePlan::text_update)
        .zip(batch.rollback_snapshots.iter())
        .enumerate()
    {
        if snapshot.file != plan.file {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Internal commit planning error at index {index}: snapshot file '{}' does not match plan file '{}'",
                    snapshot.file.display(),
                    plan.file.display()
                ),
            });
        }

        let snapshot_hash = hash_bytes(snapshot.original_text.as_bytes());
        if snapshot_hash != plan.guard_state.source_hash {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Internal commit planning error at index {index}: snapshot hash does not match preflight source hash for '{}'",
                    plan.file.display()
                ),
            });
        }

        let _snapshot_readonly = snapshot.original_permissions.readonly();
    }

    Ok(())
}

pub(super) fn commit_preflight_batch<Before, After>(
    batch: CommitBatch,
    before_write_hook: Before,
    mut after_verify_hook: After,
) -> Result<CommittedEditBatch, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    After: FnMut() -> Result<(), IdenteditError>,
{
    commit_preflight_batch_with_writer(
        batch,
        before_write_hook,
        |plan| {
            plan.verify_changeset()?;
            after_verify_hook()
        },
        |plan| {
            write_text_atomically_tracked(&plan.file, &plan.updated_text, Some(&plan.guard_state))
        },
        recover_changesets,
    )
}

#[cfg(test)]
pub(super) fn commit_preflight_batch_with_write_hook<Before, After, Phase>(
    batch: CommitBatch,
    before_write_hook: Before,
    mut after_verify_hook: After,
    mut phase_hook: Phase,
) -> Result<CommittedEditBatch, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    After: FnMut() -> Result<(), IdenteditError>,
    Phase: FnMut(AtomicWritePhase) -> std::io::Result<()>,
{
    commit_preflight_batch_with_writer(
        batch,
        before_write_hook,
        |plan| {
            plan.verify_changeset()?;
            after_verify_hook()
        },
        |plan| {
            write_text_atomically_tracked_with_hook(
                &plan.file,
                &plan.updated_text,
                Some(&plan.guard_state),
                &mut phase_hook,
            )
        },
        recover_changesets,
    )
}

fn commit_preflight_batch_with_writer<Before, Verify, Write>(
    batch: CommitBatch,
    mut before_write_hook: Before,
    mut verify: Verify,
    mut write_plan: Write,
    recover: impl FnOnce(
        IdenteditError,
        &[FileRollbackSnapshot],
        &[CommittedFileRollback],
    ) -> IdenteditError,
) -> Result<CommittedEditBatch, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    Verify: FnMut(&PreflightTextPlan) -> Result<(), IdenteditError>,
    Write: FnMut(&PreflightTextPlan) -> Result<ApplyGuardState, AtomicWriteFailure>,
{
    validate_commit_batch_invariants(&batch)?;
    before_write_hook()?;

    let rollback_snapshots = batch.rollback_snapshots;
    let mut applied = Vec::with_capacity(batch.preflight_plans.len());
    let mut committed_files = Vec::with_capacity(batch.preflight_plans.len());
    let mut guard_plans = Vec::new();
    let mut files = Vec::new();
    let mut snapshot_index = 0;
    for plan in batch.preflight_plans {
        let index = snapshot_index;
        let committed = match plan {
            PreflightFilePlan::GuardOnly(plan) => {
                match verify_apply_guard_state(&plan.file, &plan.guard_state) {
                    Ok(()) => {
                        applied.push(ApplyFileResult {
                            file: plan.file.display().to_string(),
                            operations_applied: 0,
                            operations_total: 0,
                            status: ApplyFileStatus::Applied,
                        });
                        guard_plans.push(plan);
                        continue;
                    }
                    Err(error) => Err(AtomicWriteFailure::from(error)),
                }
            }
            PreflightFilePlan::Text(plan) => {
                snapshot_index += 1;
                commit_preflight_plan(*plan, &mut verify, &mut write_plan)
            }
        };
        match committed {
            Ok((applied_result, expected_guard, preview)) => {
                applied.push(applied_result);
                files.push(preview);
                committed_files.push(CommittedFileRollback {
                    snapshot_index: index,
                    expected_guard,
                });
            }
            Err(commit_failure) => {
                let (commit_error, committed_guard) = commit_failure.into_parts();
                if let Some(expected_guard) = committed_guard {
                    committed_files.push(CommittedFileRollback {
                        snapshot_index: index,
                        expected_guard,
                    });
                }
                return Err(recover(commit_error, &rollback_snapshots, &committed_files));
            }
        }
    }

    Ok(CommittedEditBatch {
        applied,
        rollback_snapshots,
        committed_files,
        guard_plans,
        files,
    })
}

fn recover_changesets(
    commit_error: IdenteditError,
    snapshots: &[FileRollbackSnapshot],
    installed: &[CommittedFileRollback],
) -> IdenteditError {
    match rollback_committed_files(snapshots, installed) {
        Ok(()) => commit_error,
        Err(rollback_error) => IdenteditError::RollbackFailed {
            message: format!("Commit failed ({commit_error}); rollback failed ({rollback_error})"),
        },
    }
}

pub(super) fn rollback_committed_files(
    rollback_snapshots: &[FileRollbackSnapshot],
    committed_files: &[CommittedFileRollback],
) -> Result<(), IdenteditError> {
    for committed_file in committed_files.iter().rev() {
        let snapshot = rollback_snapshots
            .get(committed_file.snapshot_index)
            .ok_or_else(|| IdenteditError::InvalidRequest {
                message: format!(
                    "Internal rollback error: missing snapshot for committed index {}",
                    committed_file.snapshot_index
                ),
            })?;
        verify_apply_guard_state(&snapshot.file, &committed_file.expected_guard)?;
    }

    for committed_file in committed_files.iter().rev() {
        let snapshot = rollback_snapshots
            .get(committed_file.snapshot_index)
            .ok_or_else(|| IdenteditError::InvalidRequest {
                message: format!(
                    "Internal rollback error: missing snapshot for committed index {}",
                    committed_file.snapshot_index
                ),
            })?;
        write_text_atomically(
            &snapshot.file,
            &snapshot.original_text,
            Some(&committed_file.expected_guard),
        )?;
        fs::set_permissions(&snapshot.file, snapshot.original_permissions.clone())
            .map_err(|error| IdenteditError::io(&snapshot.file, error))?;
    }

    Ok(())
}

fn commit_preflight_plan<Verify, Write>(
    plan: PreflightTextPlan,
    mut verify: Verify,
    mut write_plan: Write,
) -> Result<(ApplyFileResult, ApplyGuardState, super::TextPreview), AtomicWriteFailure>
where
    Verify: FnMut(&PreflightTextPlan) -> Result<(), IdenteditError>,
    Write: FnMut(&PreflightTextPlan) -> Result<ApplyGuardState, AtomicWriteFailure>,
{
    verify(&plan)?;
    let expected_guard = write_plan(&plan)?;

    Ok((
        ApplyFileResult {
            file: plan.file.display().to_string(),
            operations_applied: plan.operations_total,
            operations_total: plan.operations_total,
            status: ApplyFileStatus::Applied,
        },
        expected_guard,
        plan.into_text_preview(),
    ))
}
