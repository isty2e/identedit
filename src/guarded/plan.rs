use std::cell::OnceCell;
use std::collections::btree_map::Entry;
use std::collections::{BTreeMap, HashMap};
use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use super::compose::{BoundEdits, Fragments};
use super::invalid;
pub(crate) use super::request::Origin;
use super::request::{Base, EditPosition, FilePosition, FileScope, Input, InputSummary, TextEdit};
use super::source::{BaseToken, Binding, DuplicateKey, SourceSnapshot};
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::provider::GrammarPolicy;

mod artifact;
mod publish;

pub(crate) use artifact::LoadedPlan;
pub(crate) use publish::PublishedPlan;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Edit,
    Source,
    Destination,
}

impl Role {
    fn inverse(self) -> Self {
        match self {
            Self::Edit => Self::Edit,
            Self::Source => Self::Destination,
            Self::Destination => Self::Source,
        }
    }
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Splice {
    pub span: Span,
    pub replacement: String,
    pub(super) position: EditPosition,
    pub role: Role,
}

impl Splice {
    pub(crate) fn origin(&self) -> Origin {
        self.position.origin()
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ReportScope {
    Plain,
    Structural {
        provider: String,
        grammar: GrammarPolicy,
    },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
enum Action {
    Check,
    Text {
        splices: Vec<Splice>,
        reporting: ReportScope,
        result: blake3::Hash,
    },
}

impl Action {
    fn compose(
        edits: Option<BoundEdits<'_>>,
        fragments: &Fragments<'_>,
    ) -> Result<Self, IdenteditError> {
        let Some(edits) = edits else {
            return Ok(Self::Check);
        };
        let text = edits.text;
        let (splices, reporting) = edits.compose(fragments)?;
        let result = blake3::hash(render(text, &splices, None)?.as_bytes());
        Ok(Self::Text {
            splices,
            reporting,
            result,
        })
    }
}

#[derive(Debug)]
pub(crate) struct FixedPlan {
    inputs: Vec<InputSummary>,
    sources: BTreeMap<PathBuf, PlannedSource>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Operand {
    binding: Binding,
    position: FilePosition,
}

impl Operand {
    fn origin(&self, scope: FileScope) -> Origin {
        self.position.origin(&self.binding.file, scope)
    }

    fn source_error(&self, cause: IdenteditError) -> IdenteditError {
        match cause {
            IdenteditError::GuardedInput { .. } => cause,
            _ => cause.with_origins([self.origin(FileScope::Source)]),
        }
    }

    fn recheck(&self) -> Result<(), IdenteditError> {
        self.binding
            .recheck()
            .map_err(|e| e.with_origins([self.origin(FileScope::Entry)]))
    }
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PlannedSource {
    first: Operand,
    aliases: Vec<Operand>,
    base: BaseToken,
    action: Action,
}

struct Group {
    original: SourceSnapshot,
    operands: Vec<Operand>,
    edits: Vec<(EditPosition, TextEdit)>,
}

#[derive(Default)]
pub(crate) struct SeenSources<'a>(HashMap<DuplicateKey, &'a Operand>);

impl<'a> SeenSources<'a> {
    pub(crate) fn check(
        &mut self,
        source: &'a PlannedSource,
        opened: Option<&std::fs::File>,
    ) -> Result<(), IdenteditError> {
        let first = &source.first;
        let key = source.with_source_origin(|| first.binding.duplicate_key(opened))?;
        if let Some(other) = self.0.insert(key, first) {
            let mut operands = [other, first];
            operands.sort_unstable_by_key(|o| o.position);
            return Err(invalid("Distinct paths refer to the same file")
                .with_origins(operands.map(|o| o.origin(FileScope::Source))));
        }
        Ok(())
    }
}

impl FixedPlan {
    pub(crate) fn bind(inputs: Vec<Input>) -> Result<Self, IdenteditError> {
        if inputs.is_empty() {
            return Err(invalid("Expected at least one edit request"));
        }
        let mut groups = BTreeMap::<PathBuf, Group>::new();
        let mut summaries = Vec::with_capacity(inputs.len());
        for (ordinal, input) in inputs.into_iter().enumerate() {
            if ordinal != input.summary.ordinal {
                return Err(invalid("Request ordinal does not match its input position"));
            }
            summaries.push(input.summary);
            for (position, file) in input.files {
                let binding = Binding::resolve(&file.file)
                    .map_err(|e| e.with_origins([position.origin(&file.file, FileScope::Entry)]))?;
                let operand = Operand { binding, position };
                let group = match groups.entry(operand.binding.resolved.clone()) {
                    Entry::Occupied(slot) => slot.into_mut(),
                    Entry::Vacant(slot) => {
                        let bytes = operand
                            .binding
                            .read_bytes()
                            .map_err(|e| operand.source_error(e))?;
                        operand.recheck()?;
                        let original = SourceSnapshot::from_bytes(operand.binding.clone(), bytes);
                        slot.insert(Group {
                            original,
                            operands: Vec::new(),
                            edits: Vec::new(),
                        })
                    }
                };
                if let Base::Observed(expected) = file.base
                    && group.original.base != expected
                {
                    return Err(operand
                        .binding
                        .version_mismatch(expected, group.original.base)
                        .with_origins([operand.origin(FileScope::Entry)]));
                }
                group.operands.push(operand);
                group.edits.extend(file.edits);
            }
        }

        // A destination can sort before its source or send another fragment back.
        let registry = OnceCell::new();
        let mut fragments = Fragments::new();
        let mut bound = Vec::with_capacity(groups.len());
        for group in groups.values_mut() {
            // The first edit can be an incoming move requested in a different file.
            let first = group.operands.remove(0);
            let edits = BoundEdits::resolve(
                &group.original,
                std::mem::take(&mut group.edits),
                &registry,
                &mut fragments,
            )
            .map_err(|e| first.source_error(e))?;
            bound.push((
                first,
                std::mem::take(&mut group.operands),
                group.original.base,
                edits,
            ));
        }

        let mut sources = BTreeMap::new();
        for (first, aliases, base, edits) in bound {
            let action = Action::compose(edits, &fragments).map_err(|e| first.source_error(e))?;
            sources.insert(
                first.binding.resolved.clone(),
                PlannedSource {
                    first,
                    aliases,
                    base,
                    action,
                },
            );
        }
        let plan = Self {
            inputs: summaries,
            sources,
        };
        let mut seen = SeenSources::default();
        for source in plan.sources() {
            seen.check(source, None)?;
        }
        Ok(plan)
    }

    pub(crate) fn sources(&self) -> impl ExactSizeIterator<Item = &PlannedSource> {
        self.sources.values()
    }

    #[cfg(test)]
    pub(crate) fn source(&self, resolved: &std::path::Path) -> &PlannedSource {
        &self.sources[resolved]
    }

    #[cfg_attr(
        not(test),
        expect(
            dead_code,
            reason = "Exercised in memory until inverse publication is available"
        )
    )]
    pub(crate) fn inverse(&self, originals: &[SourceSnapshot]) -> Result<Self, IdenteditError> {
        let mut sources = BTreeMap::new();
        for original in originals {
            let path = &original.binding.resolved;
            let source = self
                .sources
                .get(path)
                .ok_or_else(|| invalid("Unexpected original for inversion"))?;
            if sources
                .insert(path.clone(), source.inverse(original)?)
                .is_some()
            {
                return Err(invalid("Repeated original for inversion"));
            }
        }
        if sources.len() != self.sources.len() {
            return Err(invalid("Missing original for inversion"));
        }
        Ok(Self {
            inputs: self.inputs.clone(),
            sources,
        })
    }
}

impl PlannedSource {
    pub(crate) fn binding(&self) -> &Binding {
        &self.first.binding
    }

    pub(crate) fn recheck(&self) -> Result<(), IdenteditError> {
        self.first.recheck()?;
        self.aliases.iter().try_for_each(Operand::recheck)
    }

    pub(crate) fn with_source_origin<T>(
        &self,
        operation: impl FnOnce() -> Result<T, IdenteditError>,
    ) -> Result<T, IdenteditError> {
        operation().map_err(|e| self.first.source_error(e))
    }

    pub(crate) fn is_check_only(&self) -> bool {
        matches!(self.action, Action::Check)
    }

    pub(super) fn reporting(&self) -> ReportScope {
        match &self.action {
            Action::Check => ReportScope::Plain,
            Action::Text { reporting, .. } => reporting.clone(),
        }
    }

    pub(crate) fn version_mismatch(&self, snapshot: &SourceSnapshot) -> IdenteditError {
        match &self.action {
            Action::Check => self.binding().version_mismatch(self.base, snapshot.base),
            Action::Text { result, .. } => IdenteditError::StaleText {
                path: self.binding().file.clone(),
                expected: self.base,
                actual: snapshot.base,
                matches_proposed: blake3::hash(&snapshot.bytes) == *result,
            },
        }
    }

    pub(crate) fn splices(&self) -> &[Splice] {
        match &self.action {
            Action::Check => &[],
            Action::Text { splices, .. } => splices,
        }
    }

    pub(crate) fn materialize(
        &self,
        snapshot: &SourceSnapshot,
    ) -> Result<Option<String>, IdenteditError> {
        self.replay(snapshot, None)
    }

    fn inverse(&self, snapshot: &SourceSnapshot) -> Result<Self, IdenteditError> {
        let mut splices = Vec::with_capacity(self.splices().len());
        let (base, action) = match self.replay(snapshot, Some(&mut splices))? {
            None => (self.base, Action::Check),
            Some(output) => (
                BaseToken::for_bytes(&self.binding().resolved, output.as_bytes()),
                Action::Text {
                    splices,
                    reporting: self.reporting(),
                    result: blake3::hash(&snapshot.bytes),
                },
            ),
        };
        Ok(Self {
            first: self.first.clone(),
            aliases: self.aliases.clone(),
            base,
            action,
        })
    }

    pub(crate) fn verify_input(&self, snapshot: &SourceSnapshot) -> Result<(), IdenteditError> {
        if snapshot.binding != *self.binding() {
            return Err(IdenteditError::PathChanged {
                path: self.binding().file.display().to_string(),
            });
        }
        if snapshot.base != self.base {
            return Err(self.version_mismatch(snapshot));
        }
        Ok(())
    }

    fn replay(
        &self,
        snapshot: &SourceSnapshot,
        inverse: Option<&mut Vec<Splice>>,
    ) -> Result<Option<String>, IdenteditError> {
        self.verify_input(snapshot)?;
        let Action::Text {
            splices, result, ..
        } = &self.action
        else {
            return Ok(None);
        };
        let output = render(snapshot.text()?, splices, inverse)?;
        if blake3::hash(output.as_bytes()) != *result {
            return Err(invalid("Rendered bytes do not match the planned result"));
        }
        Ok(Some(output))
    }
}

fn render(
    text: &str,
    splices: &[Splice],
    mut inverse: Option<&mut Vec<Splice>>,
) -> Result<String, IdenteditError> {
    render_parts(
        text,
        splices.iter().map(|splice| {
            (
                splice.span.start..splice.span.end,
                splice.replacement.as_str(),
                splice,
            )
        }),
        |splice, span, removed| {
            if let Some(undo) = &mut inverse {
                // Equal output offsets are ordered contributions, not conflicting requests.
                undo.push(Splice {
                    span,
                    replacement: removed.to_owned(),
                    position: splice.position,
                    role: splice.role.inverse(),
                });
            }
        },
    )
}

pub(super) fn render_parts<'a, T>(
    text: &str,
    parts: impl Iterator<Item = (std::ops::Range<usize>, &'a str, T)>,
    mut record: impl FnMut(T, Span, &str),
) -> Result<String, IdenteditError> {
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for (std::ops::Range { start, end }, replacement, part) in parts {
        let untouched = text
            .get(cursor..start)
            .ok_or_else(|| invalid("Invalid splice order or offset"))?;
        let removed = text
            .get(start..end)
            .ok_or_else(|| invalid("Invalid splice extent"))?;
        output.push_str(untouched);
        let offset = output.len();
        output.push_str(replacement);
        record(
            part,
            Span {
                start: offset,
                end: output.len(),
            },
            removed,
        );
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    Ok(output)
}
