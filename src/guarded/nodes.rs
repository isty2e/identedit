use std::cell::OnceCell;

use glob::Pattern;
use serde::{Deserialize, Serialize};

use super::invalid;
use super::request::{decode_object, object_field};
use super::source::{BaseToken, SourceSnapshot};
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::named_structure::{Entry, QualifiedNames, symbol_matches};
use crate::provider::structure::{Occurrence, Subject};
use crate::provider::{ProviderRegistry, StructureProvider};

#[derive(Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub(crate) struct NodeRef {
    #[serde(deserialize_with = "span_objects")]
    pub(crate) spans: Vec<Span>,
    #[serde(deserialize_with = "object_field")]
    subject: Subject,
    identity: String,
}

fn span_objects<'de, D: serde::Deserializer<'de>>(d: D) -> Result<Vec<Span>, D::Error> {
    #[derive(Deserialize)]
    struct ObjectSpan(#[serde(deserialize_with = "object_field")] Span);
    Ok(Vec::<ObjectSpan>::deserialize(d)?
        .into_iter()
        .map(|s| s.0)
        .collect())
}

impl NodeRef {
    pub(crate) fn has_code_bytes(&self) -> bool {
        matches!(self.subject, Subject::Syntax { .. })
            && matches!(self.spans.as_slice(), [span] if span.start < span.end)
    }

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
    One(Address),
}

#[derive(Debug)]
pub(crate) enum Address {
    Symbol(String),
    Reference(NodeRef),
    Selector { kind: String, name: Pattern },
}

impl Address {
    pub(crate) fn symbol(query: &str) -> Result<Self, IdenteditError> {
        let query = query.trim();
        if query.is_empty() {
            return Err(invalid("Expected a nonempty symbol"));
        }
        Ok(Self::Symbol(query.to_owned()))
    }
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
        } else if matches!(self, Self::One(Address::Reference(_))) {
            return Err(invalid("A node reference requires its observed base"));
        }
        let text = source.text()?;
        let provider = registry.occurrence_provider(&source.binding.resolved)?;
        let mut catalog = Catalog::parse(source, provider)?;
        let nodes = match self {
            Self::One(address) => {
                let index = catalog.resolver().index(address)?;
                vec![
                    catalog
                        .scope
                        .expose(index, catalog.nodes.swap_remove(index)),
                ]
            }
            Self::Inventory { kind, name } => catalog
                .nodes
                .into_iter()
                .enumerate()
                .filter(|(_, node)| matches_filter(node, kind.as_deref(), name.as_ref()))
                .map(|(index, node)| catalog.scope.expose(index, node))
                .collect(),
        };
        Ok(ReadNodes { text, nodes })
    }
}

fn matches_filter(node: &Occurrence, kind: Option<&str>, name: Option<&Pattern>) -> bool {
    kind.is_none_or(|k| k == node.subject.kind())
        && name.is_none_or(|pattern| node.name.as_deref().is_some_and(|s| pattern.matches(s)))
}

pub(super) struct Catalog<'a> {
    source: &'a SourceSnapshot,
    scope: OccurrenceScope,
    nodes: Vec<Occurrence>,
}

impl<'a> Catalog<'a> {
    pub(super) fn parse(
        source: &'a SourceSnapshot,
        provider: &dyn StructureProvider,
    ) -> Result<Self, IdenteditError> {
        let path = &source.binding.resolved;
        let nodes = provider
            .parse_source(path, &source.bytes)?
            .into_occurrences()?;
        Ok(Self {
            source,
            scope: OccurrenceScope::new(source.base, provider.name()),
            nodes,
        })
    }

    pub(super) fn resolver(&self) -> Resolver<'_> {
        Resolver {
            catalog: self,
            names: OnceCell::new(),
        }
    }
}

pub(super) struct Resolver<'a> {
    catalog: &'a Catalog<'a>,
    names: OnceCell<QualifiedNames<'a>>,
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

impl Resolver<'_> {
    pub(super) fn code_span(&self, address: &Address) -> Result<Span, IdenteditError> {
        let node = &self.catalog.nodes[self.index(address)?];
        match node.subject {
            Subject::Syntax { .. } => Ok(node.spans[0]),
            Subject::Config { .. } => Err(invalid("A configuration entry is not a code node")),
        }
    }

    fn index(&self, address: &Address) -> Result<usize, IdenteditError> {
        let nodes = &self.catalog.nodes;
        let source = self.catalog.source;
        match address {
            Address::Reference(reference) => self.catalog.scope.bind(nodes, reference),
            Address::Symbol(query) => {
                let matches = nodes.iter().enumerate().filter_map(|(index, node)| {
                    let entry = named(node)?;
                    symbol_matches(Some(entry.name), query, || {
                        let names = self.names.get_or_init(|| {
                            QualifiedNames::new(nodes.iter().filter_map(named).collect())
                        });
                        Some(names.qualify(entry))
                    })
                    .then_some(index)
                });
                unique(matches, format!("symbol='{query}'"), source)
            }
            Address::Selector { kind, name } => {
                let matches = nodes.iter().enumerate().filter_map(|(index, node)| {
                    matches_filter(node, Some(kind), Some(name)).then_some(index)
                });
                unique(matches, format!("kind='{kind}', name='{name}'"), source)
            }
        }
    }
}

fn unique(
    mut matches: impl Iterator<Item = usize>,
    selector: String,
    source: &SourceSnapshot,
) -> Result<usize, IdenteditError> {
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
