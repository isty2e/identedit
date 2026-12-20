use serde::Serialize;
use std::path::Path;

use crate::changeset::{FileChange, MultiFileChangeset, TransactionMode};
use crate::error::IdenteditError;
use crate::execution_context::ExecutionContext;

mod io;
mod move_ops;
mod preflight;
mod receipt;
mod replacements;
mod structure_report;

#[cfg(any(test, feature = "guarded"))]
pub(crate) use preflight::guarded;
pub(crate) use receipt::EditLocations;
pub(crate) use structure_report::StructureChanges;

use move_ops::{
    commit_move_plans, preflight_move_plans, rollback_committed_moves,
    validate_move_operation_constraints,
};
use preflight::{
    CommittedEditBatch, commit_preflight_batch, preflight_changesets_in_order,
    preflight_resolved_text_update, prepare_commit_batch, rollback_committed_files,
    validate_unique_changeset_files,
};

#[cfg(test)]
use io::{
    ApplyGuardState, AtomicWritePhase, acquire_apply_lock, capture_apply_guard_state,
    capture_path_fingerprint, verify_apply_guard_state, write_text_atomically_with_hook,
    write_text_atomically_with_hook_and_rename,
};
#[cfg(test)]
use move_ops::{
    commit_move_plan_with_before_rename_hook, commit_move_plan_with_rename,
    commit_move_plans_with_after_rename_hook,
};
#[cfg(test)]
use preflight::{
    CommittedFileRollback, FileRollbackSnapshot, commit_preflight_batch_with_write_hook,
};
#[cfg(test)]
use replacements::{ResolvedReplacement, apply_replacements_to_text, ensure_non_overlapping};

#[derive(Debug, Clone, Serialize)]
pub struct ApplyResponse {
    pub applied: Vec<ApplyFileResult>,
    pub summary: ApplySummary,
    pub transaction: ApplyTransaction,
    pub locations: EditLocations,
    pub structure_changes: StructureChanges,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub dry_run: Option<ApplyDryRunSummary>,
    #[serde(skip)]
    pub(crate) committed_changes: Option<CommittedChanges>,
}

#[derive(Debug, Clone)]
pub(crate) struct TextPreview {
    pub file: std::path::PathBuf,
    pub before: String,
    pub after: String,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CommittedChanges {
    pub files: Vec<TextPreview>,
    pub file_moves: Vec<FileMoveChange>,
}

#[derive(Debug, Clone, Serialize)]
pub(crate) struct FileMoveChange {
    pub source: String,
    pub destination: String,
}

pub(crate) struct DryRunPreview {
    pub response: ApplyResponse,
    pub files: Vec<TextPreview>,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyFileResult {
    pub file: String,
    pub operations_applied: usize,
    pub operations_total: usize,
    pub status: ApplyFileStatus,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplySummary {
    pub files_modified: usize,
    pub operations_applied: usize,
    pub operations_failed: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyDryRunSummary {
    pub status: ApplyDryRunStatus,
    pub files_checked: usize,
    pub would_modify_files: usize,
    pub would_apply_operations: usize,
    pub preconditions: ApplyDryRunPreconditions,
    pub ambiguous_targets: usize,
    pub stale_targets: usize,
    pub files: Vec<ApplyDryRunFileSummary>,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApplyDryRunStatus {
    Ready,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApplyDryRunPreconditions {
    Passed,
}

#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
pub struct ApplyDryRunFileSummary {
    pub file: String,
    pub operations: usize,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum ApplyFileStatus {
    Applied,
}

#[derive(Debug, Clone, Copy, Serialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TransactionStatus {
    Committed,
    DryRun,
}

#[derive(Debug, Clone, Serialize)]
pub struct ApplyTransaction {
    pub mode: TransactionMode,
    pub status: TransactionStatus,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ApplyFailureInjection {
    pub(crate) after_writes: usize,
}

fn summarize_apply_results(applied: &[ApplyFileResult]) -> ApplySummary {
    let files_modified = applied
        .iter()
        .filter(|result| result.operations_applied > 0)
        .count();
    let operations_applied = applied.iter().map(|result| result.operations_applied).sum();
    let operations_failed = applied
        .iter()
        .map(|result| {
            result
                .operations_total
                .saturating_sub(result.operations_applied)
        })
        .sum();

    ApplySummary {
        files_modified,
        operations_applied,
        operations_failed,
    }
}

fn summarize_dry_run(applied: &[ApplyFileResult]) -> ApplyDryRunSummary {
    let files = applied
        .iter()
        .map(|result| ApplyDryRunFileSummary {
            file: result.file.clone(),
            operations: result.operations_total,
        })
        .collect::<Vec<_>>();

    ApplyDryRunSummary {
        status: ApplyDryRunStatus::Ready,
        files_checked: applied.len(),
        would_modify_files: applied
            .iter()
            .filter(|result| result.operations_total > 0)
            .count(),
        would_apply_operations: applied.iter().map(|result| result.operations_total).sum(),
        preconditions: ApplyDryRunPreconditions::Passed,
        ambiguous_targets: 0,
        stale_targets: 0,
        files,
    }
}

#[cfg(test)]
pub(crate) fn apply_changeset(changeset: &FileChange) -> Result<ApplyResponse, IdenteditError> {
    apply_changeset_with_hooks(changeset, || Ok(()), || Ok(()))
}

pub fn apply_multi_file_changeset(
    changeset: &MultiFileChangeset,
) -> Result<ApplyResponse, IdenteditError> {
    apply_multi_file_changeset_with_injection(changeset, None)
}

pub(crate) fn apply_resolved_text_update(
    file: &Path,
    expected_source: &str,
    updated_text: String,
    operations_total: usize,
    dry_run: bool,
) -> Result<(), IdenteditError> {
    let plan =
        preflight_resolved_text_update(file, expected_source, updated_text, operations_total)?;
    if dry_run {
        return Ok(());
    }

    let batch = prepare_commit_batch(vec![plan]);
    commit_preflight_batch(batch, || Ok(()), || Ok(())).map(|_| ())
}

pub fn dry_run_multi_file_changeset(
    changeset: &MultiFileChangeset,
) -> Result<ApplyResponse, IdenteditError> {
    Ok(preview_multi_file_changeset(changeset)?.response)
}

pub(crate) fn preview_multi_file_changeset(
    changeset: &MultiFileChangeset,
) -> Result<DryRunPreview, IdenteditError> {
    preview_multi_file_changeset_with_context(changeset, &ExecutionContext::new())
}

pub(crate) fn preview_multi_file_changeset_with_context(
    changeset: &MultiFileChangeset,
    context: &ExecutionContext,
) -> Result<DryRunPreview, IdenteditError> {
    if changeset.files.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: "changeset.files must contain at least one file".to_string(),
        });
    }

    let move_execution_order = validate_move_operation_constraints(&changeset.files)?;
    validate_unique_changeset_files(&changeset.files)?;
    let edit_changesets = changeset
        .files
        .iter()
        .filter(|changeset| !changeset.has_file_move())
        .cloned()
        .collect::<Vec<_>>();

    let preflight_plans = preflight_changesets_in_order(&edit_changesets, context)?;
    let move_plans = preflight_move_plans(&move_execution_order)?;

    let locations = EditLocations::from_plans(&preflight_plans, &move_plans);
    let structure_changes = StructureChanges::from_plans(&preflight_plans, &move_plans);

    let mut applied = Vec::with_capacity(preflight_plans.len() + move_plans.len());
    let mut files = Vec::with_capacity(preflight_plans.len());
    for plan in preflight_plans {
        applied.push(ApplyFileResult {
            file: plan.file().display().to_string(),
            operations_applied: plan.operations_total(),
            operations_total: plan.operations_total(),
            status: ApplyFileStatus::Applied,
        });
        if let Some(preview) = plan.into_text_preview() {
            files.push(preview);
        }
    }
    for plan in move_plans {
        applied.push(ApplyFileResult {
            file: plan.source.display().to_string(),
            operations_applied: plan.operations_total,
            operations_total: plan.operations_total,
            status: ApplyFileStatus::Applied,
        });
    }

    let summary = summarize_apply_results(&applied);
    let transaction = ApplyTransaction {
        mode: TransactionMode::AllOrNothing,
        status: TransactionStatus::DryRun,
    };
    let dry_run = summarize_dry_run(&applied);

    Ok(DryRunPreview {
        response: ApplyResponse {
            applied,
            summary,
            transaction,
            dry_run: Some(dry_run),
            committed_changes: None,
            locations,
            structure_changes,
        },
        files,
    })
}

pub(crate) fn apply_multi_file_changeset_with_injection(
    changeset: &MultiFileChangeset,
    failure_injection: Option<ApplyFailureInjection>,
) -> Result<ApplyResponse, IdenteditError> {
    if changeset.files.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: "changeset.files must contain at least one file".to_string(),
        });
    }

    let mut committed_writes = 0usize;
    apply_changesets_with_hooks(
        &changeset.files,
        || Ok(()),
        || {
            if let Some(injection) = failure_injection {
                if committed_writes == injection.after_writes {
                    return Err(IdenteditError::InvalidRequest {
                        message: format!(
                            "Injected apply failure for rollback rehearsal after {} committed writes (blocked write #{})",
                            injection.after_writes,
                            injection.after_writes + 1
                        ),
                    });
                }
                committed_writes += 1;
            }
            Ok(())
        },
    )
}

#[cfg(test)]
fn apply_changeset_with_hook<F>(
    changeset: &FileChange,
    mut before_write_hook: F,
) -> Result<ApplyResponse, IdenteditError>
where
    F: FnMut() -> Result<(), IdenteditError>,
{
    apply_changeset_with_hooks(changeset, &mut before_write_hook, || Ok(()))
}

#[cfg(test)]
fn apply_changeset_with_hooks<Before, After>(
    changeset: &FileChange,
    before_write_hook: Before,
    after_verify_hook: After,
) -> Result<ApplyResponse, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    After: FnMut() -> Result<(), IdenteditError>,
{
    apply_changesets_with_hooks(
        std::slice::from_ref(changeset),
        before_write_hook,
        after_verify_hook,
    )
}

fn apply_changesets_with_hooks<Before, After>(
    changesets: &[FileChange],
    before_write_hook: Before,
    after_verify_hook: After,
) -> Result<ApplyResponse, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    After: FnMut() -> Result<(), IdenteditError>,
{
    apply_changesets_with_context(
        changesets,
        &ExecutionContext::new(),
        before_write_hook,
        after_verify_hook,
    )
}

pub(crate) fn apply_multi_file_changeset_with_context(
    changeset: &MultiFileChangeset,
    context: &ExecutionContext,
) -> Result<ApplyResponse, IdenteditError> {
    if changeset.files.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: "changeset.files must contain at least one file".to_string(),
        });
    }
    apply_changesets_with_context(&changeset.files, context, || Ok(()), || Ok(()))
}

fn apply_changesets_with_context<Before, After>(
    changesets: &[FileChange],
    context: &ExecutionContext,
    mut before_write_hook: Before,
    mut after_verify_hook: After,
) -> Result<ApplyResponse, IdenteditError>
where
    Before: FnMut() -> Result<(), IdenteditError>,
    After: FnMut() -> Result<(), IdenteditError>,
{
    let move_execution_order = validate_move_operation_constraints(changesets)?;
    validate_unique_changeset_files(changesets)?;
    let edit_changesets = changesets
        .iter()
        .filter(|changeset| !changeset.has_file_move())
        .cloned()
        .collect::<Vec<_>>();

    let preflight_plans = preflight_changesets_in_order(&edit_changesets, context)?;
    let move_plans = preflight_move_plans(&move_execution_order)?;
    let locations = EditLocations::from_plans(&preflight_plans, &move_plans);
    let structure_changes = StructureChanges::from_plans(&preflight_plans, &move_plans);
    let commit_batch = prepare_commit_batch(preflight_plans);

    let committed_edits = if commit_batch.preflight_plans.is_empty() {
        if !move_plans.is_empty() {
            before_write_hook()?;
        }
        CommittedEditBatch {
            applied: Vec::new(),
            rollback_snapshots: Vec::new(),
            committed_files: Vec::new(),
            guard_plans: Vec::new(),
            files: Vec::new(),
        }
    } else {
        commit_preflight_batch(commit_batch, &mut before_write_hook, &mut after_verify_hook)?
    };
    let CommittedEditBatch {
        mut applied,
        rollback_snapshots: edit_rollback_snapshots,
        committed_files: committed_edit_files,
        files,
        // Retain guard-only locks through moves without making them rollback targets.
        guard_plans: _guard_plans,
    } = committed_edits;

    if !move_plans.is_empty() {
        match commit_move_plans(&move_plans, &mut after_verify_hook) {
            Ok(mut move_applied) => applied.append(&mut move_applied),
            Err((commit_error, committed_move_indices)) => {
                let move_rollback_error =
                    rollback_committed_moves(&move_plans, &committed_move_indices).err();
                let edit_rollback_error =
                    rollback_committed_files(&edit_rollback_snapshots, &committed_edit_files).err();

                if move_rollback_error.is_none() && edit_rollback_error.is_none() {
                    return Err(commit_error);
                }

                let mut rollback_details = vec![format!("Commit failed ({commit_error})")];
                if let Some(move_error) = move_rollback_error {
                    rollback_details.push(format!("move rollback failed ({move_error})"));
                }
                if let Some(edit_error) = edit_rollback_error {
                    rollback_details.push(format!("content rollback failed ({edit_error})"));
                }
                return Err(IdenteditError::RollbackFailed {
                    message: rollback_details.join("; "),
                });
            }
        }
    }

    let summary = summarize_apply_results(&applied);
    let transaction = ApplyTransaction {
        mode: TransactionMode::AllOrNothing,
        status: TransactionStatus::Committed,
    };

    Ok(ApplyResponse {
        applied,
        summary,
        transaction,
        dry_run: None,
        locations,
        structure_changes,
        committed_changes: Some(CommittedChanges {
            files,
            file_moves: move_plans
                .iter()
                .map(|plan| FileMoveChange {
                    source: plan.source.display().to_string(),
                    destination: plan.destination.display().to_string(),
                })
                .collect(),
        }),
    })
}

#[cfg(test)]
mod tests;
