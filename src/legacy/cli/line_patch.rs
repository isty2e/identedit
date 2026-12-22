use std::fs;
use std::path::PathBuf;

use serde::Serialize;

use crate::legacy::apply::{EditLocations, StructureChanges, apply_resolved_text_update};
use crate::legacy::error::IdenteditError;
use crate::legacy::hashline::{
    HashlineApplyError, HashlineApplyMode, HashlineCheckError, HashlineCheckResult,
    HashlineCheckSummary, HashlineEdit, HashlineMismatch, HashlineMismatchStatus,
    apply_hashline_edits_with_mode, check_hashline_edits,
};

#[derive(Debug, Serialize)]
pub struct HashlineCheckPayload {
    pub ok: bool,
    pub summary: HashlineCheckSummary,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub mismatches: Option<Vec<HashlineMismatch>>,
}

#[derive(Debug, Serialize)]
pub struct HashlinePatchResponse {
    pub file: PathBuf,
    pub auto_repair: bool,
    pub dry_run: bool,
    pub strict_check: HashlineCheckPayload,
    pub applied_mode: HashlineApplyMode,
    pub changed: bool,
    pub operations_total: usize,
    pub operations_applied: usize,
    pub locations: EditLocations,
    pub structure_changes: StructureChanges,
}

#[derive(Debug)]
pub(crate) struct HashlinePatchExecution {
    pub response: HashlinePatchResponse,
    pub source: String,
    pub applied_content: String,
}

pub(crate) fn execute_hashline_patch_with_preview(
    file: PathBuf,
    edits: Vec<HashlineEdit>,
    auto_repair: bool,
    dry_run: bool,
) -> Result<HashlinePatchExecution, IdenteditError> {
    let source = fs::read_to_string(&file).map_err(|error| IdenteditError::io(&file, error))?;
    let strict_check_result =
        check_hashline_edits(&source, &edits).map_err(map_hashline_check_error)?;
    let applied_mode = if strict_check_result.ok {
        HashlineApplyMode::Strict
    } else if auto_repair && can_retry_with_repair(&strict_check_result) {
        HashlineApplyMode::Repair
    } else {
        return Err(hashline_precondition_failed_error(strict_check_result));
    };

    let strict_check = build_hashline_check_payload(strict_check_result, auto_repair);
    let applied = apply_hashline_edits_with_mode(&source, &edits, applied_mode)
        .map_err(map_hashline_apply_error)?;
    let changed = source != applied.content;
    let locations = EditLocations::for_text(
        &file,
        &source,
        applied
            .locations
            .into_iter()
            .map(|location| (location.edit_index, location.span)),
    );

    let structure_changes = StructureChanges::out_of_scope(&file);
    if changed {
        apply_resolved_text_update(
            &file,
            &source,
            applied.content.clone(),
            applied.operations_total,
            dry_run,
        )?;
    }

    let response = HashlinePatchResponse {
        file,
        auto_repair,
        dry_run,
        strict_check,
        applied_mode,
        changed,
        operations_total: applied.operations_total,
        operations_applied: applied.operations_applied,
        locations,
        structure_changes,
    };

    Ok(HashlinePatchExecution {
        response,
        source,
        applied_content: applied.content,
    })
}

fn build_hashline_check_payload(check: HashlineCheckResult, verbose: bool) -> HashlineCheckPayload {
    let HashlineCheckResult {
        ok,
        summary,
        mismatches,
    } = check;
    let include_mismatches = verbose || !ok;
    HashlineCheckPayload {
        ok,
        summary,
        mismatches: include_mismatches.then_some(mismatches),
    }
}

fn map_hashline_check_error(error: HashlineCheckError) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: error.to_string(),
    }
}

fn map_hashline_apply_error(error: HashlineApplyError) -> IdenteditError {
    match error {
        HashlineApplyError::Check(check_error) => map_hashline_check_error(check_error),
        HashlineApplyError::Overlap { .. } => IdenteditError::InvalidRequest {
            message: error.to_string(),
        },
        HashlineApplyError::PreconditionFailed { check } => {
            hashline_precondition_failed_error(check)
        }
    }
}

fn hashline_precondition_failed_error(check: HashlineCheckResult) -> IdenteditError {
    let diagnostic_check = canonicalize_check_for_diagnostics(check);
    IdenteditError::LinePreconditionFailed {
        check: Box::new(diagnostic_check),
    }
}

fn can_retry_with_repair(check: &HashlineCheckResult) -> bool {
    check.summary.remappable > 0
        && check.summary.ambiguous == 0
        && check.summary.mismatched == check.summary.remappable
}

fn canonicalize_check_for_diagnostics(mut check: HashlineCheckResult) -> HashlineCheckResult {
    for mismatch in &mut check.mismatches {
        mismatch.remaps.sort_by(|left, right| {
            left.line
                .cmp(&right.line)
                .then_with(|| left.hash.cmp(&right.hash))
        });
    }

    check.mismatches.sort_by(|left, right| {
        left.edit_index
            .cmp(&right.edit_index)
            .then_with(|| left.line.cmp(&right.line))
            .then_with(|| {
                mismatch_status_rank(&left.status).cmp(&mismatch_status_rank(&right.status))
            })
            .then_with(|| left.anchor.cmp(&right.anchor))
            .then_with(|| left.expected_hash.cmp(&right.expected_hash))
            .then_with(|| left.actual_hash.cmp(&right.actual_hash))
            .then_with(|| left.remaps.len().cmp(&right.remaps.len()))
    });

    check
}

fn mismatch_status_rank(status: &HashlineMismatchStatus) -> u8 {
    match status {
        HashlineMismatchStatus::Mismatch => 0,
        HashlineMismatchStatus::Remappable => 1,
        HashlineMismatchStatus::Ambiguous => 2,
    }
}
