use std::cell::OnceCell;
use std::collections::{BTreeMap, HashMap};
use std::path::{Path, PathBuf};

use serde::Serialize;

use super::compose::compose;
use super::invalid;
pub(crate) use super::request::Origin;
use super::request::{Base, FilePosition, Input, InputId, TextEdit};
use super::source::{BaseToken, Binding, FileIdentity, SourceSnapshot};
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::provider::{GrammarPolicy, ProviderRegistry};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Edit,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Splice {
    pub span: Span,
    pub replacement: String,
    pub origin: Origin,
    pub role: Role,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum ReportScope {
    Plain,
    Structural {
        provider: &'static str,
        grammar: GrammarPolicy,
    },
}

#[derive(Debug, PartialEq, Eq)]
enum Action {
    Check,
    Text {
        splices: Vec<Splice>,
        reporting: ReportScope,
        result: blake3::Hash,
    },
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct FixedPlan {
    inputs: Vec<InputId>,
    sources: BTreeMap<PathBuf, PlannedSource>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct Operand {
    binding: Binding,
    position: FilePosition,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct PlannedSource {
    first: Operand,
    aliases: Vec<Operand>,
    base: BaseToken,
    action: Action,
}

struct Entry {
    operand: Operand,
    base: Base,
    edits: Vec<TextEdit>,
}

#[derive(Default)]
pub(crate) struct SeenSources(HashMap<FileIdentity, FilePosition>);

impl SeenSources {
    pub(crate) fn check(
        &mut self,
        source: &PlannedSource,
        opened: Option<&std::fs::File>,
    ) -> Result<(), IdenteditError> {
        let first = &source.first;
        let key = first
            .binding
            .duplicate_key(opened)
            .map_err(|e| e.with_origins([first.position.origin()]))?;
        if let Some(other) = self.0.insert(key, first.position) {
            let mut positions = [other, first.position];
            positions.sort_unstable();
            return Err(invalid("Distinct paths refer to the same file")
                .with_origins(positions.map(FilePosition::origin)));
        }
        Ok(())
    }
}

impl FixedPlan {
    pub(crate) fn bind(inputs: Vec<Input>) -> Result<Self, IdenteditError> {
        if inputs.is_empty() {
            return Err(invalid("A patch needs at least one request"));
        }
        let mut groups = BTreeMap::<PathBuf, Vec<Entry>>::new();
        let mut ids = Vec::with_capacity(inputs.len());
        for (ordinal, input) in inputs.into_iter().enumerate() {
            if ordinal != input.id.ordinal {
                return Err(invalid("Request ordinal does not match its input position"));
            }
            ids.push(input.id);
            for (position, file) in input.files {
                let binding = Binding::resolve(&file.file)
                    .map_err(|e| e.with_origins([position.origin()]))?;
                groups
                    .entry(binding.resolved.clone())
                    .or_default()
                    .push(Entry {
                        operand: Operand { binding, position },
                        base: file.base,
                        edits: file.edits,
                    });
            }
        }

        let registry = OnceCell::new();
        let sources = groups
            .into_iter()
            .map(|(path, entries)| Ok((path, PlannedSource::bind(entries, &registry)?)))
            .collect::<Result<_, IdenteditError>>()?;
        let plan = Self {
            inputs: ids,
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

    pub(crate) fn source(&self, resolved: &Path) -> &PlannedSource {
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
    fn bind(
        entries: Vec<Entry>,
        registry: &OnceCell<ProviderRegistry>,
    ) -> Result<Self, IdenteditError> {
        let first = &entries[0].operand;
        let snapshot = SourceSnapshot::read_bound(first.binding.clone())
            .map_err(|e| e.with_origins([first.position.origin()]))?;
        let mut operands = Vec::with_capacity(entries.len());
        let mut edits = Vec::new();
        for entry in entries {
            let Operand { binding, position } = &entry.operand;
            if let Base::Observed(expected) = entry.base
                && snapshot.base != expected
            {
                return Err(binding
                    .version_mismatch(expected, snapshot.base)
                    .with_origins([position.origin()]));
            }
            edits.extend(
                entry
                    .edits
                    .into_iter()
                    .enumerate()
                    .map(|(index, edit)| (position.edit(index), edit)),
            );
            operands.push(entry.operand);
        }
        let first = operands.remove(0);
        let action = if edits.is_empty() {
            Action::Check
        } else {
            let text = snapshot
                .text()
                .map_err(|e| e.with_origins([edits[0].0.origin()]))?;
            let (splices, reporting) = compose(&snapshot, text, edits, registry)?;
            let result = blake3::hash(render(text, &splices, None)?.as_bytes());
            Action::Text {
                splices,
                reporting,
                result,
            }
        };
        Ok(Self {
            first,
            aliases: operands,
            base: snapshot.base,
            action,
        })
    }

    pub(crate) fn binding(&self) -> &Binding {
        &self.first.binding
    }

    pub(crate) fn recheck(&self) -> Result<(), IdenteditError> {
        self.binding().recheck()?;
        for alias in &self.aliases {
            alias
                .binding
                .recheck()
                .map_err(|e| e.with_origins([alias.position.origin()]))?;
        }
        Ok(())
    }

    pub(crate) fn is_check_only(&self) -> bool {
        matches!(self.action, Action::Check)
    }

    pub(super) fn reporting(&self) -> ReportScope {
        match self.action {
            Action::Check => ReportScope::Plain,
            Action::Text { reporting, .. } => reporting,
        }
    }

    pub(crate) fn matches_result(&self, bytes: &[u8]) -> bool {
        matches!(&self.action, Action::Text { result, .. } if blake3::hash(bytes) == *result)
    }

    pub(crate) fn version_mismatch(&self, bytes: &[u8]) -> IdenteditError {
        let actual = BaseToken::for_bytes(&self.binding().resolved, bytes);
        self.binding().version_mismatch(self.base, actual)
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

    fn replay(
        &self,
        snapshot: &SourceSnapshot,
        inverse: Option<&mut Vec<Splice>>,
    ) -> Result<Option<String>, IdenteditError> {
        if snapshot.binding != *self.binding() {
            return Err(IdenteditError::PathChanged {
                path: self.binding().file.display().to_string(),
            });
        }
        snapshot.check(self.base)?;
        let Action::Text { splices, .. } = &self.action else {
            return Ok(None);
        };
        let output = render(snapshot.text()?, splices, inverse)?;
        if !self.matches_result(output.as_bytes()) {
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
    let mut output = String::with_capacity(text.len());
    let mut cursor = 0;
    for splice in splices {
        let Span { start, end } = splice.span;
        let untouched = text
            .get(cursor..start)
            .ok_or_else(|| invalid("Invalid splice order or offset"))?;
        let removed = text
            .get(start..end)
            .ok_or_else(|| invalid("Invalid splice extent"))?;
        output.push_str(untouched);
        let offset = output.len();
        output.push_str(&splice.replacement);
        if let Some(undo) = &mut inverse {
            // Equal output offsets are ordered contributions, not conflicting requests.
            undo.push(Splice {
                span: Span {
                    start: offset,
                    end: output.len(),
                },
                replacement: removed.to_owned(),
                origin: splice.origin.clone(),
                role: splice.role,
            });
        }
        cursor = end;
    }
    output.push_str(&text[cursor..]);
    Ok(output)
}
