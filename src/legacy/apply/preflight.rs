use std::collections::HashMap;
use std::fs;
#[cfg(unix)]
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

use crate::legacy::changeset::FileChange;
use crate::legacy::error::IdenteditError;
use crate::legacy::execution_context::ExecutionContext;
use crate::legacy::hash::hash_bytes;
use crate::legacy::transform::build::resolve_changeset_targets_in_handles;
use crate::legacy::transform::conflict::validate_change_conflicts;

use super::EditLocations;
use super::io::{
    ApplyFileLock, ApplyGuardState, ApplyTarget, AtomicWriteFailure, AtomicWritePhase,
    PathFingerprint, acquire_apply_lock, write_text_atomically,
};
use super::replacements::{
    apply_replacements_to_text, matched_changes_to_replacements, validate_preview_consistency,
};
use super::structure_report::FileObservation;

#[derive(Debug)]
pub(super) enum PreflightFilePlan {
    Text(Box<PreflightTextPlan>),
    GuardOnly(PreflightGuardPlan),
}

#[derive(Debug)]
pub(super) struct PreflightGuardPlan {
    file: PathBuf,
    guard_state: ApplyGuardState,
    lock_guard: ApplyFileLock,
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
    original_fingerprint: PathFingerprint,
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

fn verify_text(file: &Path, expected: &str, bytes: &[u8]) -> Result<(), IdenteditError> {
    if bytes != expected.as_bytes() {
        return Err(IdenteditError::FilePreconditionFailed {
            path: file.display().to_string(),
            expected_hash: hash_bytes(expected.as_bytes()).to_string(),
            actual_hash: hash_bytes(bytes).to_string(),
        });
    }
    Ok(())
}

impl PreflightTextPlan {
    fn verify_changeset(&self) -> Result<(), IdenteditError> {
        let original = self
            .lock_guard
            .read_original(ApplyTarget::direct(&self.file))?;
        self.original_fingerprint
            .verify(&self.file, original.fingerprint)?;
        verify_text(&self.file, &self.original_text, &original.bytes)
    }

    fn verify_installed(&self, installed: &PathFingerprint) -> Result<(), IdenteditError> {
        installed.verify(&self.file, ApplyTarget::direct(&self.file).fingerprint()?)?;
        let bytes = fs::read(&self.file).map_err(|e| IdenteditError::io(&self.file, e))?;
        verify_text(&self.file, &self.updated_text, &bytes)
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
        .filter(|change| !change.has_file_move())
        .map(|changeset| preflight_changeset(changeset, context))
        .collect();
    context.clear_source_observation();

    plans
}

pub(super) fn preflight_resolved_text_update(
    file: &Path,
    expected_source: &str,
    updated_text: String,
    operations_total: usize,
) -> Result<PreflightFilePlan, IdenteditError> {
    let lock_guard = acquire_apply_lock(file)?;
    let original = lock_guard.read_original(ApplyTarget::direct(file))?;
    verify_text(file, expected_source, &original.bytes)?;

    Ok(PreflightFilePlan::Text(Box::new(PreflightTextPlan {
        file: file.to_path_buf(),
        operations_total,
        locations: EditLocations::default(),
        structure: FileObservation::out_of_scope(),
        original_text: String::from_utf8(original.bytes)
            .expect("source bytes equal the expected UTF-8 text"),
        original_permissions: original.permissions,
        updated_text,
        original_fingerprint: original.fingerprint,
        lock_guard,
    })))
}

#[derive(Debug)]
struct OrderedChangeset<'a> {
    canonical_path: PathBuf,
    duplicate_key: ChangesetDuplicateKey,
    sort_key: String,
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
    for changeset in changesets {
        let canonical_path = std::fs::canonicalize(&changeset.file)
            .map_err(|error| IdenteditError::io(&changeset.file, error))?;
        let duplicate_key = duplicate_key_for_canonical_path(&canonical_path)?;
        let sort_key = canonical_path.to_string_lossy().into_owned();
        ordered.push(OrderedChangeset {
            canonical_path,
            duplicate_key,
            sort_key,
            changeset,
        });
    }

    ordered.sort_by(|left, right| left.sort_key.cmp(&right.sort_key));

    let mut seen_duplicate_keys = HashMap::with_capacity(ordered.len());
    for entry in &ordered {
        if let Some(first_seen_path) =
            seen_duplicate_keys.insert(&entry.duplicate_key, &entry.canonical_path)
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
    let original = lock_guard.read_original(ApplyTarget::direct(&changeset.file))?;
    if changeset.is_file_guard_only() {
        let guard_state = ApplyGuardState::new(&original.bytes, original.fingerprint);
        changeset.verify_source_hash(&guard_state.source_hash)?;
        return Ok(PreflightFilePlan::GuardOnly(PreflightGuardPlan {
            file: changeset.file.clone(),
            guard_state,
            lock_guard,
        }));
    }

    changeset.verify_source(&original.bytes)?;
    let source_text = ExecutionContext::decode_file_utf8(&changeset.file, original.bytes)?;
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
                crate::legacy::handle::Span {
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
        let result = crate::legacy::provider::parse_proposed_source(
            provider,
            &changeset.file,
            updated_text.as_bytes(),
        )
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
        original_permissions: original.permissions,
        updated_text,
        original_fingerprint: original.fingerprint,
        lock_guard,
    })))
}

pub(super) type Installed<'a> = (&'a PreflightTextPlan, PathFingerprint);

pub(super) fn commit_preflight_batch(
    plans: &[PreflightFilePlan],
    mut after_verify: impl FnMut() -> Result<(), IdenteditError>,
    mut phase_hook: impl FnMut(AtomicWritePhase) -> std::io::Result<()>,
) -> Result<Vec<Installed<'_>>, IdenteditError> {
    commit_preflight_batch_with_writer(
        plans,
        |plan| {
            plan.verify_changeset()?;
            after_verify()?;
            write_text_atomically(
                ApplyTarget::direct(&plan.file),
                &plan.updated_text,
                None,
                &mut phase_hook,
                || plan.verify_changeset(),
                |from, to| fs::rename(from, to),
            )
        },
        |commit_error, installed| match rollback_committed_files(installed) {
            Ok(()) => commit_error,
            Err(rollback_error) => IdenteditError::RollbackFailed {
                message: format!(
                    "Commit failed ({commit_error}); rollback failed ({rollback_error})"
                ),
            },
        },
    )
}

fn commit_preflight_batch_with_writer<'a>(
    plans: impl IntoIterator<Item = &'a PreflightFilePlan>,
    mut write: impl FnMut(&PreflightTextPlan) -> Result<PathFingerprint, AtomicWriteFailure>,
    recover: impl FnOnce(IdenteditError, &[Installed<'_>]) -> IdenteditError,
) -> Result<Vec<Installed<'a>>, IdenteditError> {
    let mut installed = Vec::new();
    for plan in plans {
        match plan {
            PreflightFilePlan::GuardOnly(check) => {
                if let Err(error) = check
                    .guard_state
                    .verify_locked(&check.file, &check.lock_guard)
                {
                    return Err(recover(error, &installed));
                }
            }
            PreflightFilePlan::Text(update) => match write(update) {
                Ok(guard) => installed.push((update.as_ref(), guard)),
                Err(failure) => {
                    // A directory sync can fail after the replacement is already visible.
                    if let Some(guard) = failure.installed {
                        installed.push((update, guard));
                    }
                    return Err(recover(*failure.error, &installed));
                }
            },
        }
    }
    Ok(installed)
}

pub(super) fn rollback_committed_files(installed: &[Installed<'_>]) -> Result<(), IdenteditError> {
    for (plan, guard) in installed.iter().rev() {
        plan.verify_installed(guard)?;
    }
    for (plan, guard) in installed.iter().rev() {
        write_text_atomically(
            ApplyTarget::direct(&plan.file),
            &plan.original_text,
            Some(&plan.original_permissions),
            |_| Ok(()),
            || plan.verify_installed(guard),
            |from, to| fs::rename(from, to),
        )
        .map_err(|failure| *failure.error)?;
    }
    Ok(())
}
