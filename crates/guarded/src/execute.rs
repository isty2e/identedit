use std::fs;
use std::path::Path;

use serde::Serialize;

use identedit_common::diff::{ColorMode, DiffPath, render_file_diff};
use identedit_common::file::{ApplyFileLock, ApplyTarget, LockMode, sync_parent_directory};
use staged::{FingerprintIdentity, HeldFile, StagedText, require_identity};

use crate::error::{GuardedFailure, IdenteditError};
use crate::plan::{
    FixedPlan, InverseSources, Origin, PlanStep, PlannedSource, PublishedPlan, Role, SeenSources,
};
use crate::source::{Binding, LiveIdentity, SourceSnapshot};
use identedit_common::Span;
use identedit_common::path::PathValue;

mod observations;
mod staged;
#[cfg(test)]
mod tests;

const ENTRY_LIMIT: usize = 16;

#[derive(Clone, Copy)]
pub(crate) enum Mode<'a> {
    Preview,
    Commit,
    CommitWithInverse(&'a Path),
}

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum Outcome<'a> {
    Preview {
        would_change: bool,
    },
    Committed {
        changed: bool,
        #[serde(skip_serializing_if = "Option::is_none")]
        inverse: Option<PublishedPlan<'a>>,
    },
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
    file: &'a PathValue,
    effect: Effect,
    #[serde(flatten)]
    observations: observations::Observations,
}

#[derive(Debug, Serialize)]
struct Location<'a> {
    file: &'a PathValue,
    origin: Origin,
    role: Role,
    span: Span,
}

#[derive(Debug, Serialize)]
struct Details<T> {
    total: usize,
    omitted: usize,
    entries: Vec<T>,
}

impl<T> Default for Details<T> {
    fn default() -> Self {
        Self {
            total: 0,
            omitted: 0,
            entries: Vec::new(),
        }
    }
}

impl<T> Details<T> {
    fn push(&mut self, entry: T) {
        self.total += 1;
        if self.entries.len() < ENTRY_LIMIT {
            self.entries.push(entry);
        } else {
            self.omitted += 1;
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Receipt<'a> {
    #[serde(flatten)]
    outcome: Outcome<'a>,
    checked_files: usize,
    file_effects: Vec<FileEffect<'a>>,
    change_count: usize,
    locations: Details<Location<'a>>,
    #[serde(skip)]
    pub(crate) text: Vec<TextPreview<'a>>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct TextPreview<'a> {
    pub(crate) file: &'a Path,
    pub(crate) before: String,
    pub(crate) after: String,
    header: Option<DiffPath<'a>>,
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
    text: Option<CheckedText<'a>>,
}

struct CheckedText<'a> {
    preview: TextPreview<'a>,
    changed: bool,
    permissions: fs::Permissions,
}

impl<'a> CheckedSource<'a> {
    fn read(
        plan: &'a PlannedSource,
        lock: ApplyFileLock,
        inverse: Option<&mut InverseSources>,
        include_diff: bool,
    ) -> Result<Self, IdenteditError> {
        let original = lock.read_original(target(plan))?;
        plan.recheck()?;
        let snapshot = SourceSnapshot::from_bytes(plan.binding().clone(), original.bytes);
        let text = if let Some(after) = plan.materialize(&snapshot, inverse)? {
            let changed = snapshot.bytes != after.as_bytes();
            if changed {
                plan.binding().require_single_link(lock.hard_link_count())?;
            }
            let mut preview = TextPreview {
                file: &plan.binding().file,
                before: String::from_utf8(snapshot.bytes).expect("Materialization checked UTF-8"),
                after,
                header: None,
            };
            if changed && include_diff {
                preview.header = Some(DiffPath::new(preview.file).ok_or_else(|| {
                    crate::invalid(
                        "Cannot represent this path in a unified diff header; use --no-diff to omit the diff for the entire batch",
                    )
                })?);
            }
            Some(CheckedText {
                preview,
                changed,
                permissions: original.permissions,
            })
        } else {
            None
        };
        Ok(Self {
            plan,
            lock,
            identity: original.fingerprint.live_identity(),
            text,
        })
    }

    fn file_effect(&self, checkers: &mut observations::Checkers) -> FileEffect<'a> {
        let (effect, observations) = match &self.text {
            None => (Effect::CheckOnly, observations::Observations::OutOfScope),
            Some(text) => {
                let effect = if text.changed {
                    Effect::DifferentBytes
                } else {
                    Effect::SameBytes
                };
                (
                    effect,
                    checkers.observe(self.plan.reporting(), text.preview.after.as_bytes()),
                )
            }
        };
        FileEffect {
            file: &self.plan.binding().file,
            effect,
            observations,
        }
    }

    fn replacement(&self) -> Option<&CheckedText<'a>> {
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
        ))?;
        if self.replacement().is_some() {
            self.plan
                .binding()
                .require_single_link(self.lock.hard_link_count())?;
        }
        Ok(())
    }
}

pub(crate) fn execute<'a>(
    plan: &'a FixedPlan,
    mode: Mode<'a>,
    include_diff: bool,
) -> Result<Receipt<'a>, IdenteditError> {
    execute_with_hook(plan, mode, include_diff, |_, _| Ok(()))
}

impl Receipt<'_> {
    pub(crate) fn render_diff(&self, color: ColorMode) -> String {
        self.text
            .iter()
            .filter_map(|text| {
                let path = text.header?;
                Some(render_file_diff(path, &text.before, &text.after, color))
            })
            .collect()
    }

    pub(crate) fn notices(&self, digest: Option<blake3::Hash>) -> serde_json::Result<String> {
        use observations::{Diagnostics, Finding, Observations, Reason};
        use std::fmt::Write;
        let mut text = String::new();
        if let Some(digest) = digest {
            writeln!(text, "plan_digest={digest}").unwrap();
        }
        for row in &self.file_effects {
            let Observations::Structural { diagnostics, .. } = &row.observations else {
                continue;
            };
            let detail = match diagnostics {
                Diagnostics::Checked(findings) => {
                    let Some(first) = findings.entries.first() else {
                        continue;
                    };
                    let kind = match first {
                        Finding::SyntaxError { .. } => "syntax_error",
                        Finding::EmptyBlock { .. } => "empty_block",
                    };
                    format!("total={} first={kind}", findings.total)
                }
                Diagnostics::Unavailable { reason } => match reason {
                    Reason::UnsupportedProvider => "unavailable=unsupported_provider".into(),
                    Reason::CheckerUnavailable => "unavailable=checker_unavailable".into(),
                },
            };
            writeln!(
                text,
                "diagnostic: {} {detail}",
                serde_json::to_string(row.file)?
            )
            .unwrap();
        }
        Ok(text)
    }
}

fn text_previews(sources: Vec<CheckedSource<'_>>) -> Vec<TextPreview<'_>> {
    sources
        .into_iter()
        .filter_map(|source| source.text.map(|text| text.preview))
        .collect()
}

struct CheckedBatch<'a> {
    sources: Vec<CheckedSource<'a>>,
    action: CheckedAction<'a>,
}

enum CheckedAction<'a> {
    Preview,
    Commit {
        inverse: Option<(&'a Path, FixedPlan)>,
    },
}

fn preflight<'a>(
    plan: &'a FixedPlan,
    mode: Mode<'a>,
    include_diff: bool,
) -> Result<CheckedBatch<'a>, IdenteditError> {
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
    let read = |mut inverse: Option<&mut InverseSources>| {
        locks
            .into_iter()
            .map(|(source, lock)| {
                source.with_source_origin(|| {
                    CheckedSource::read(source, lock, inverse.as_deref_mut(), include_diff)
                })
            })
            .collect::<Result<Vec<_>, _>>()
    };
    let (sources, action) = match mode {
        Mode::Preview => (read(None)?, CheckedAction::Preview),
        Mode::Commit => (read(None)?, CheckedAction::Commit { inverse: None }),
        Mode::CommitWithInverse(output) => {
            let mut inverse = InverseSources::default();
            let sources = read(Some(&mut inverse))?;
            let inverse = Some((output, plan.assemble_inverse(inverse)?));
            (sources, CheckedAction::Commit { inverse })
        }
    };
    Ok(CheckedBatch { sources, action })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Step {
    SyncTemp,
    Inverse(PlanStep),
    Install,
    ConfirmInstall,
    SyncInstall,
    Restore,
    ConfirmRestore,
    SyncRestore,
}

fn execute_with_hook<'a>(
    plan: &'a FixedPlan,
    mode: Mode<'a>,
    include_diff: bool,
    mut hook: impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> Result<Receipt<'a>, IdenteditError> {
    let CheckedBatch {
        sources: checked,
        action,
    } = preflight(plan, mode, include_diff)?;
    let mut checkers = observations::Checkers::default();
    let file_effects: Vec<_> = checked
        .iter()
        .map(|source| source.file_effect(&mut checkers))
        .collect();
    let (change_count, outcome) = apply_checked(&checked, action, &mut hook)?;
    let text = text_previews(checked);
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
        .take(ENTRY_LIMIT)
        .collect::<Vec<_>>();
    Ok(Receipt {
        outcome,
        checked_files: file_effects.len(),
        file_effects,
        change_count,
        locations: Details {
            total,
            omitted: total - entries.len(),
            entries,
        },
        text,
    })
}

struct Installed<'a> {
    binding: &'a Binding,
    text: &'a CheckedText<'a>,
    held: HeldFile,
}

fn apply_checked<'a>(
    checked: &[CheckedSource<'_>],
    action: CheckedAction<'a>,
    hook: &mut impl FnMut(Step, &Path) -> std::io::Result<()>,
) -> Result<(usize, Outcome<'a>), IdenteditError> {
    let writes = checked
        .iter()
        .filter_map(|source| Some((source, source.replacement()?)));
    let CheckedAction::Commit { inverse } = action else {
        let count = writes.count();
        return Ok((
            count,
            Outcome::Preview {
                would_change: count != 0,
            },
        ));
    };
    let mut writes = writes.peekable();
    if writes.peek().is_some() {
        for source in checked {
            source.plan.with_source_origin(|| source.identity())?;
        }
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
            identedit_common::file::open_parent_directory(&source.plan.binding().resolved)
                .map_err(Into::into)
        })?;
    }

    let inverse = inverse
        .map(|(output, plan)| {
            plan.publish_with_hook(output, |step| hook(Step::Inverse(step), output))
        })
        .transpose()?;
    let mut installed = Vec::with_capacity(prepared.len());
    let result = (|| {
        let Some((first, _, _)) = prepared.first() else {
            return Ok(());
        };
        let first = first.plan.binding();
        // The first install finishes the batch recheck. Later installs recheck only their target.
        for source in checked {
            if !source.plan.binding().same_location(first) {
                source.plan.with_source_origin(|| source.verify())?;
            }
        }

        for (source, text, staged) in prepared {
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
                sync_parent_directory(target.path).map_err(Into::into)
            })?;
        }
        Ok(())
    })();
    result.map_err(|cause| {
        let cause = match &inverse {
            Some(saved) => saved.with_cause(cause),
            None => cause,
        };
        recover(cause, &installed, hook)
    })?;
    Ok((
        installed.len(),
        Outcome::Committed {
            changed: !installed.is_empty(),
            inverse,
        },
    ))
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
        let path = PathValue(entry.binding.resolved.as_os_str().to_owned());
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
    let changed = || IdenteditError::changed(file);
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
