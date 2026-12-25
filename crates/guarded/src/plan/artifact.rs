use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};

use super::{Action, EditPosition, FilePosition, FixedPlan, InputSummary, PlannedSource, Role};
use crate::error::IdenteditError;
use crate::{invalid, request::decode_object};

const VERSION: u32 = 1;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Artifact<I, S> {
    version: u32,
    inputs: I,
    sources: S,
}

impl FixedPlan {
    pub(crate) fn encode(&self) -> Result<Vec<u8>, IdenteditError> {
        let artifact = Artifact {
            version: VERSION,
            inputs: &self.inputs,
            sources: self.sources().collect::<Vec<_>>(),
        };
        serde_json::to_vec(&artifact).map_err(|e| invalid(format!("Cannot encode plan: {e}")))
    }
}

#[derive(Debug)]
pub(crate) struct LoadedPlan {
    pub(crate) plan: FixedPlan,
    pub(crate) digest: blake3::Hash,
}

impl LoadedPlan {
    pub(crate) fn decode(
        bytes: &[u8],
        expected: Option<blake3::Hash>,
    ) -> Result<Self, IdenteditError> {
        let digest = blake3::hash(bytes);
        if let Some(expected) = expected
            && expected != digest
        {
            return Err(invalid(
                "Plan digest mismatch: --expect does not match this input. Check the trusted plan and reviewed digest; review any replacement before applying it",
            ));
        }

        let plan = Self::validate(bytes).map_err(|mut cause| {
            if let IdenteditError::InvalidRequest { message } = &mut cause {
                message.push_str(
                    ". Check the trusted input or create and review a new plan from requests",
                );
            }
            cause
        })?;
        Ok(Self { plan, digest })
    }

    fn validate(bytes: &[u8]) -> Result<FixedPlan, IdenteditError> {
        let artifact: Artifact<Vec<InputSummary>, Vec<PlannedSource>> =
            decode_object(bytes).map_err(|e| invalid(format!("Invalid plan: {e}")))?;
        if artifact.version != VERSION {
            return Err(invalid("Unsupported plan version"));
        }

        let mut sources = BTreeMap::new();
        let mut coverage = Coverage::default();
        for source in artifact.sources {
            coverage.record(&source)?;
            let path = source.binding().resolved.clone();
            if sources.insert(path, source).is_some() {
                return Err(invalid("Duplicate source path in plan"));
            }
        }
        coverage.check(&artifact.inputs)?;
        Ok(FixedPlan {
            inputs: artifact.inputs,
            sources,
        })
    }
}

#[derive(Default)]
struct Coverage {
    files: BTreeSet<FilePosition>,
    edits: BTreeMap<EditPosition, Contribution>,
}

#[derive(Clone, Copy)]
enum Contribution {
    Edits,
    Leg { role: Role, local: bool },
    Move,
}

impl Coverage {
    fn record(&mut self, source: &PlannedSource) -> Result<(), IdenteditError> {
        let mut positions = Vec::with_capacity(1 + source.aliases.len());
        for operand in std::iter::once(&source.first).chain(&source.aliases) {
            operand.binding.validate()?;
            if !operand.binding.same_location(source.binding())
                || !self.files.insert(operand.position)
            {
                return Err(invalid("Inconsistent operand bindings in plan"));
            }
            positions.push(operand.position);
        }
        if !positions.is_sorted() {
            return Err(invalid("Plan operands are not in request order"));
        }

        let Action::Text {
            splices, reporting, ..
        } = &source.action
        else {
            return Ok(());
        };
        if splices.is_empty() {
            return Err(invalid("A text action requires at least one splice"));
        }
        reporting.validate()?;

        let mut end = 0;
        for splice in splices {
            if splice.span.start < end || splice.span.end < splice.span.start {
                return Err(invalid("Invalid plan splice order or extent"));
            }
            end = splice.span.end;

            let file = splice.position.file;
            let local = positions.binary_search(&file).is_ok();
            if !local
                && positions
                    .binary_search_by_key(&file.input, |p| p.input)
                    .is_err()
            {
                return Err(invalid("Splice refers to an unrelated request"));
            }
            // Inversion swaps the legs, not the edit's original file position.
            use Contribution::{Edits, Leg, Move};
            let next = match (self.edits.get(&splice.position).copied(), splice.role) {
                (None | Some(Edits), Role::Edit) if local => Edits,
                (None, role @ (Role::Source | Role::Destination)) => Leg { role, local },
                (Some(Leg { role, local: other }), second)
                    if role.inverse() == second && (local || other) =>
                {
                    Move
                }
                _ => return Err(invalid("Inconsistent splice roles or origin in plan")),
            };
            self.edits.insert(splice.position, next);
        }
        Ok(())
    }

    fn check(self, inputs: &[InputSummary]) -> Result<(), IdenteditError> {
        let mut files = self.files.into_iter();
        let mut edits = self.edits.into_iter();
        for (input, summary) in inputs.iter().enumerate() {
            if summary.ordinal != input || summary.edit_counts.is_empty() {
                return Err(invalid("Invalid input table in plan"));
            }
            for (index, &count) in summary.edit_counts.iter().enumerate() {
                let file = FilePosition { input, index };
                if files.next() != Some(file) {
                    return Err(invalid("Missing or unexpected file position in plan"));
                }
                for i in 0..count {
                    if !matches!(edits.next(), Some((pos, Contribution::Edits | Contribution::Move)) if pos == file.edit(i))
                    {
                        return Err(invalid("Missing or inconsistent edit in plan"));
                    }
                }
            }
        }
        if inputs.is_empty() || files.next().is_some() || edits.next().is_some() {
            return Err(invalid("Plan does not match its input table"));
        }
        Ok(())
    }
}
