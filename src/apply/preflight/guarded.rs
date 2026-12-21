use std::fs;
use std::path::Path;

use serde::Serialize;

use crate::apply::TextPreview;
use crate::apply::io::{
    ApplyFileLock, ApplyTarget, LockMode,
    staged::{HeldFile, StagedText, require_identity},
    sync_parent_directory,
};
use crate::apply::receipt::LOCATION_LIMIT;
use crate::error::{GuardedFailure, IdenteditError};
use crate::guarded::plan::{FixedPlan, Origin, PlannedSource, Role, SeenSources};
use crate::guarded::source::{Binding, LiveIdentity, SourceSnapshot};
use crate::handle::Span;

#[cfg(test)]
mod tests;

#[derive(Clone, Copy)]
pub(crate) enum Mode {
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
#[serde(rename_all = "snake_case")]
enum Effect {
    CheckOnly,
    SameBytes,
    DifferentBytes,
}

#[derive(Debug, Serialize)]
struct FileEffect<'a> {
    file: &'a Path,
    effect: Effect,
}

#[derive(Debug, Serialize)]
struct Location<'a> {
    file: &'a Path,
    origin: Origin,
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
    file_effects: Vec<FileEffect<'a>>,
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

struct CheckedSource<'a> {
    plan: &'a PlannedSource,
    lock: ApplyFileLock,
    identity: Option<LiveIdentity>,
    text: Option<CheckedText>,
}

struct CheckedText {
    preview: TextPreview,
    changed: bool,
    permissions: fs::Permissions,
}

impl<'a> CheckedSource<'a> {
    fn read(plan: &'a PlannedSource, lock: ApplyFileLock) -> Result<Self, IdenteditError> {
        let original = lock.read_original(target(plan))?;
        plan.recheck()?;
        let snapshot = SourceSnapshot::from_bytes(plan.binding().clone(), original.bytes);
        let text = plan.materialize(&snapshot)?.map(|after| CheckedText {
            changed: snapshot.bytes != after.as_bytes(),
            preview: TextPreview {
                file: snapshot.binding.file,
                before: String::from_utf8(snapshot.bytes).expect("Materialization checked UTF-8"),
                after,
            },
            permissions: original.permissions,
        });
        Ok(Self {
            plan,
            lock,
            identity: original.fingerprint.live_identity(),
            text,
        })
    }

    fn file_effect(&self) -> FileEffect<'a> {
        let effect = match &self.text {
            None => Effect::CheckOnly,
            Some(text) if text.changed => Effect::DifferentBytes,
            Some(_) => Effect::SameBytes,
        };
        FileEffect {
            file: &self.plan.binding().file,
            effect,
        }
    }

    fn replacement(&self) -> Option<&CheckedText> {
        self.text.as_ref().filter(|text| text.changed)
    }

    fn identity(&self) -> Result<LiveIdentity, IdenteditError> {
        require_identity(&self.plan.binding().file, self.identity)
    }

    fn verify(&self) -> Result<(), IdenteditError> {
        let target = target(self.plan);
        let current = self.lock.read_original(target)?;
        self.plan.recheck()?;
        current
            .fingerprint
            .verify_identity(target.operand, self.identity()?)?;
        self.plan.verify_input(&SourceSnapshot::from_bytes(
            self.plan.binding().clone(),
            current.bytes,
        ))
    }
}

pub(crate) fn execute(plan: &FixedPlan, mode: Mode) -> Result<Receipt<'_>, IdenteditError> {
    execute_with_hook(plan, mode, |_, _| Ok(()))
}

fn preflight(plan: &FixedPlan, mode: Mode) -> Result<Vec<CheckedSource<'_>>, IdenteditError> {
    let mut seen = SeenSources::default();
    let locks = plan
        .sources()
        .map(|source| {
            source.recheck()?;
            let mode = if matches!(mode, Mode::Preview) || source.is_check_only() {
                LockMode::Shared
            } else {
                LockMode::Exclusive
            };
            // A second lock on a hard link can contend with the batch's own first lock.
            let lock = source.with_source_origin(|| {
                target(source).lock_checked(mode, |file| seen.check(source, Some(file)))
            })?;
            Ok((source, lock))
        })
        .collect::<Result<Vec<_>, IdenteditError>>()?;
    locks
        .into_iter()
        .map(|(source, lock)| source.with_source_origin(|| CheckedSource::read(source, lock)))
        .collect()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    SyncTemp,
    Install,
    ConfirmInstall,
    SyncInstall,
    Restore,
    ConfirmRestore,
    SyncRestore,
}

fn execute_with_hook(
    plan: &FixedPlan,
    mode: Mode,
    mut hook: impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> Result<Receipt<'_>, IdenteditError> {
    let checked = preflight(plan, mode)?;
    let change_count = apply_checked(&checked, mode, &mut hook)?;
    let changed = change_count != 0;
    let mut file_effects = Vec::with_capacity(checked.len());
    let mut text = Vec::new();
    for source in checked {
        file_effects.push(source.file_effect());
        if let Some(edit) = source.text {
            text.push(edit.preview);
        }
    }
    let total = plan.sources().map(|s| s.splices().len()).sum::<usize>();
    let entries = plan
        .sources()
        .flat_map(|source| {
            source.splices().iter().map(move |splice| Location {
                file: &source.binding().file,
                origin: splice.origin(),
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
        checked_files: file_effects.len(),
        file_effects,
        change_count,
        locations: Locations {
            total,
            omitted: total - entries.len(),
            entries,
        },
        text,
    })
}

struct Installed<'a> {
    binding: &'a Binding,
    text: &'a CheckedText,
    held: HeldFile,
}

fn apply_checked(
    checked: &[CheckedSource<'_>],
    mode: Mode,
    hook: &mut impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> Result<usize, IdenteditError> {
    let mut writes = checked
        .iter()
        .filter_map(|source| Some((source, source.replacement()?)))
        .peekable();
    if matches!(mode, Mode::Preview) {
        return Ok(writes.count());
    }
    let Some(&(first, _)) = writes.peek() else {
        return Ok(0);
    };
    for source in checked {
        source.plan.with_source_origin(|| source.identity())?;
    }

    let mut prepared = Vec::new();
    for (source, text) in writes {
        let staged = source.plan.with_source_origin(|| {
            let target = target(source.plan);
            source.plan.recheck()?;
            target
                .fingerprint()?
                .verify_identity(target.operand, source.identity()?)?;
            StagedText::prepare(target, &text.preview.after, &text.permissions, || {
                hook(Step::SyncTemp, target.path)
            })
        })?;
        prepared.push((source, text, staged));
    }

    // Probe with every lock and staged file open. Sync still follows each rename.
    #[cfg(unix)]
    for (source, _, _) in &prepared {
        source.plan.with_source_origin(|| {
            crate::apply::io::open_parent_directory(&source.plan.binding().resolved)
        })?;
    }

    // The first install finishes the batch recheck. Later installs recheck only their target.
    for source in checked {
        if source.plan.binding().resolved != first.plan.binding().resolved {
            source.plan.with_source_origin(|| source.verify())?;
        }
    }

    let mut installed = Vec::with_capacity(prepared.len());
    let result = prepared.into_iter().try_for_each(|(source, text, staged)| {
        source.plan.with_source_origin(|| {
            let target = target(source.plan);
            let error = |e| IdenteditError::io(target.operand, e);
            source.verify()?;
            hook(Step::Install, target.path).map_err(error)?;
            let visible = staged.install(target, || hook(Step::ConfirmInstall, target.path))?;
            installed.push(Installed {
                binding: source.plan.binding(),
                text,
                held: visible.held,
            });
            visible.rename?;
            hook(Step::SyncInstall, target.path).map_err(error)?;
            sync_parent_directory(target.path)
        })
    });
    result.map_err(|e| recover(e, &installed, hook))?;
    Ok(installed.len())
}

fn recover(
    error: IdenteditError,
    installed: &[Installed<'_>],
    hook: &mut impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> IdenteditError {
    if installed.is_empty() {
        return error;
    }
    let mut restored = Vec::new();
    let mut unresolved = Vec::new();
    for entry in installed.iter().rev() {
        let path = entry.binding.resolved.clone();
        if restore(entry, hook).is_ok() {
            restored.push(path);
        } else {
            unresolved.push(path);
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
    entry: &Installed<'_>,
    hook: &mut impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> Result<(), IdenteditError> {
    // The original lock follows the replaced file, not the name we must restore.
    let file = &entry.binding.resolved;
    let target = ApplyTarget::direct(file);
    entry.binding.recheck_location()?;
    target
        .fingerprint()?
        .verify_identity(file, entry.held.identity)?;
    let lock = target.lock(LockMode::Exclusive)?;
    let text = &entry.text.preview;
    let staged = StagedText::prepare(target, &text.before, &entry.text.permissions, || Ok(()))?;
    hook(Step::Restore, file).map_err(|e| IdenteditError::io(file, e))?;
    entry.binding.recheck_location()?;
    let current = lock.read_original(target)?;
    current
        .fingerprint
        .verify_identity(file, entry.held.identity)?;
    let changed = || IdenteditError::PathChanged {
        path: file.display().to_string(),
    };
    if current.bytes != text.after.as_bytes() {
        return Err(changed());
    }

    let restored = staged.install(target, || hook(Step::ConfirmRestore, file))?;
    restored.rename?;
    hook(Step::SyncRestore, file).map_err(|e| IdenteditError::io(file, e))?;
    sync_parent_directory(file)?;
    entry.binding.recheck_location()?;
    if fs::read(file).map_err(|e| IdenteditError::io(file, e))? != text.before.as_bytes() {
        return Err(changed());
    }
    Ok(())
}
