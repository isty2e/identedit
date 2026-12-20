use std::cell::OnceCell;

use glob::Pattern;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;

use super::invalid;
use super::request::{decode_object, object_field};
use super::source::{BaseToken, SourceSnapshot};
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::named_structure::{Entry, QualifiedNames, symbol_matches};
use crate::provider::ProviderRegistry;
use crate::provider::structure::{Occurrence, Subject};

#[derive(Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct NodeRef {
    #[serde(deserialize_with = "span_objects")]
    pub(crate) spans: Vec<Span>,
    #[serde(deserialize_with = "object_field")]
    subject: Subject,
    identity: String,
}

fn span_objects<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Span>, D::Error> {
    Vec::<&RawValue>::deserialize(d)?
        .into_iter()
        .map(|v| decode_object(v.get().as_bytes()).map_err(serde::de::Error::custom))
        .collect()
}

impl NodeRef {
    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, IdenteditError> {
        decode_object(bytes).map_err(|e| invalid(format!("Invalid node reference: {e}")))
    }
}

#[derive(Serialize)]
pub(crate) struct Node {
    pub(crate) reference: NodeRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
}

pub(crate) enum Selection {
    Inventory {
        kind: Option<String>,
        name: Option<Pattern>,
    },
    Symbol(String),
    Reference(NodeRef),
}

pub(crate) struct ReadNodes<'a> {
    pub(crate) text: &'a str,
    pub(crate) nodes: Vec<Node>,
}

impl Selection {
    pub(crate) fn read<'a>(
        &self,
        source: &'a SourceSnapshot,
        registry: &ProviderRegistry,
        base: Option<BaseToken>,
    ) -> Result<ReadNodes<'a>, IdenteditError> {
        if let Some(base) = base {
            source.check(base)?;
        } else if matches!(self, Self::Reference(_)) {
            return Err(invalid("A node reference requires its observed base"));
        }
        let text = source.text()?;
        let path = &source.binding.resolved;
        let provider = registry.occurrence_provider(path)?;
        let mut occurrences = provider
            .parse_source(path, &source.bytes)?
            .into_occurrences()?;
        let scope = OccurrenceScope::new(source.base, provider.name());
        let index = match self {
            Self::Reference(reference) => scope.bind(&occurrences, reference)?,
            Self::Symbol(query) => resolve_symbol(&occurrences, query, source)?,
            Self::Inventory { kind, name } => {
                let nodes = occurrences
                    .into_iter()
                    .enumerate()
                    .filter(|(_, occurrence)| {
                        kind.as_deref()
                            .is_none_or(|k| k == occurrence.subject.kind())
                            && name.as_ref().is_none_or(|pattern| {
                                occurrence
                                    .name
                                    .as_deref()
                                    .is_some_and(|s| pattern.matches(s))
                            })
                    })
                    .map(|(index, occurrence)| scope.expose(index, occurrence))
                    .collect();
                return Ok(ReadNodes { text, nodes });
            }
        };
        let nodes = vec![scope.expose(index, occurrences.swap_remove(index))];
        Ok(ReadNodes { text, nodes })
    }
}

// Ordinals belong to the full provider traversal, before any query or
// window. Even equally named parents with identical spans are distinct.
struct OccurrenceScope(blake3::Hasher);

impl OccurrenceScope {
    fn new(base: BaseToken, provider: &str) -> Self {
        let mut scope = blake3::Hasher::new_derive_key("identedit node occurrence v1");
        scope.update(base.to_string().as_bytes());
        scope.update(provider.as_bytes());
        Self(scope)
    }

    fn identity(&self, index: usize) -> String {
        let mut hash = self.0.clone();
        hash.update(&(index as u64).to_le_bytes());
        hash.finalize().to_hex().to_string()
    }

    fn bind(&self, nodes: &[Occurrence], reference: &NodeRef) -> Result<usize, IdenteditError> {
        let mut matches = nodes.iter().enumerate().filter(|(index, node)| {
            node.subject == reference.subject
                && node.spans == reference.spans
                && self.identity(*index) == reference.identity
        });
        match (matches.next(), matches.next()) {
            (Some((index, _)), None) => Ok(index),
            _ => Err(invalid(
                "Node reference does not match one complete occurrence on this base",
            )),
        }
    }

    fn expose(&self, index: usize, node: Occurrence) -> Node {
        Node {
            reference: NodeRef {
                spans: node.spans,
                subject: node.subject,
                identity: self.identity(index),
            },
            name: node.name,
        }
    }
}

fn named(node: &Occurrence) -> Option<Entry<'_>> {
    let Subject::Syntax { kind } = &node.subject else {
        return None;
    };
    Some(Entry {
        span: node.spans[0],
        kind,
        name: node.name.as_deref()?,
    })
}

fn resolve_symbol(
    nodes: &[Occurrence],
    query: &str,
    source: &SourceSnapshot,
) -> Result<usize, IdenteditError> {
    let names = OnceCell::new();
    let mut matches = nodes.iter().enumerate().filter_map(|(index, node)| {
        let entry = named(node)?;
        symbol_matches(Some(entry.name), query, || {
            let names =
                names.get_or_init(|| QualifiedNames::new(nodes.iter().filter_map(named).collect()));
            Some(names.qualify(entry))
        })
        .then_some(index)
    });
    let selector = format!("symbol='{query}'");
    let file = source.binding.file.display().to_string();
    let Some(first) = matches.next() else {
        return Err(IdenteditError::TargetMissingSelector { selector, file });
    };
    let candidates = 1 + matches.count();
    if candidates > 1 {
        return Err(IdenteditError::AmbiguousTargetSelector {
            selector,
            file,
            candidates,
            candidate_contexts: Vec::new(),
        });
    }
    Ok(first)
}
