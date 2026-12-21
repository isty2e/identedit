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
    MovePreflightPlan, commit_move_plans, preflight_move_plans, rename_file_no_replace,
    rollback_committed_moves, validate_move_operation_constraints,
};
use preflight::{
    PreflightFilePlan, commit_preflight_batch, preflight_changesets_in_order,
    preflight_resolved_text_update, rollback_committed_files,
};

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

#[derive(Debug, Clone, PartialEq, Eq)]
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

fn summarize_dry_run(applied: &[ApplyFileResult], summary: &ApplySummary) -> ApplyDryRunSummary {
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
        would_modify_files: summary.files_modified,
        would_apply_operations: summary.operations_applied,
        preconditions: ApplyDryRunPreconditions::Passed,
        ambiguous_targets: 0,
        stale_targets: 0,
        files,
    }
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

    commit_preflight_batch(&[plan], || Ok(()), |_| Ok(())).map(|_| ())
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
    let batch = CheckedBatch::prepare(&changeset.files, context)?;
    Ok(DryRunPreview {
        response: batch.response(TransactionStatus::DryRun),
        files: batch.into_text_previews(),
    })
}

pub(crate) fn apply_multi_file_changeset(
    changeset: &MultiFileChangeset,
    failure_injection: Option<ApplyFailureInjection>,
) -> Result<ApplyResponse, IdenteditError> {
    let batch = CheckedBatch::prepare(&changeset.files, &ExecutionContext::new())?;
    let mut committed_writes = 0usize;
    batch.commit(|| {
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
    })
}

pub(crate) fn apply_multi_file_changeset_with_context(
    changeset: &MultiFileChangeset,
    context: &ExecutionContext,
) -> Result<ApplyResponse, IdenteditError> {
    CheckedBatch::prepare(&changeset.files, context)?.commit(|| Ok(()))
}

#[derive(Debug)]
struct CheckedBatch {
    edits: Vec<PreflightFilePlan>,
    moves: Vec<MovePreflightPlan>,
}

impl CheckedBatch {
    fn prepare(
        changesets: &[FileChange],
        context: &ExecutionContext,
    ) -> Result<Self, IdenteditError> {
        if changesets.is_empty() {
            return Err(IdenteditError::InvalidRequest {
                message: "changeset.files must contain at least one file".to_string(),
            });
        }
        let move_order = validate_move_operation_constraints(changesets)?;
        let edits = preflight_changesets_in_order(changesets, context)?;
        let moves = preflight_move_plans(move_order)?;
        Ok(Self { edits, moves })
    }

    fn commit(
        self,
        mut after_verify: impl FnMut() -> Result<(), IdenteditError>,
    ) -> Result<ApplyResponse, IdenteditError> {
        let installed = commit_preflight_batch(&self.edits, &mut after_verify, |_| Ok(()))?;
        if let Err((commit_error, moved)) = commit_move_plans(
            &self.moves,
            after_verify,
            rename_file_no_replace,
            io::sync_parent_directory,
        ) {
            let move_rollback_error = rollback_committed_moves(moved).err();
            let edit_rollback_error = rollback_committed_files(&installed).err();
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

        let mut response = self.response(TransactionStatus::Committed);
        response.committed_changes = Some(CommittedChanges {
            file_moves: self
                .moves
                .iter()
                .map(|plan| FileMoveChange {
                    source: plan.source.display().to_string(),
                    destination: plan.destination.display().to_string(),
                })
                .collect(),
            files: self.into_text_previews(),
        });
        Ok(response)
    }

    fn response(&self, status: TransactionStatus) -> ApplyResponse {
        let edits = self
            .edits
            .iter()
            .map(|plan| (plan.file(), plan.operations_total()));
        let moves = self.moves.iter().map(|plan| (plan.source.as_path(), 1));
        let applied: Vec<_> = edits
            .chain(moves)
            .map(|(file, count)| ApplyFileResult {
                file: file.display().to_string(),
                operations_applied: count,
                operations_total: count,
                status: ApplyFileStatus::Applied,
            })
            .collect();
        let summary = ApplySummary {
            files_modified: applied
                .iter()
                .filter(|file| file.operations_applied > 0)
                .count(),
            operations_applied: applied.iter().map(|file| file.operations_applied).sum(),
            operations_failed: 0,
        };
        ApplyResponse {
            dry_run: (status == TransactionStatus::DryRun)
                .then(|| summarize_dry_run(&applied, &summary)),
            applied,
            summary,
            transaction: ApplyTransaction {
                mode: TransactionMode::AllOrNothing,
                status,
            },
            locations: EditLocations::from_plans(&self.edits, &self.moves),
            structure_changes: StructureChanges::from_plans(&self.edits, &self.moves),
            committed_changes: None,
        }
    }

    fn into_text_previews(self) -> Vec<TextPreview> {
        self.edits
            .into_iter()
            .filter_map(PreflightFilePlan::into_text_preview)
            .collect()
    }
}

#[cfg(test)]
mod tests;
