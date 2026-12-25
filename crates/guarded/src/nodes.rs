use std::cell::OnceCell;

use glob::Pattern;
use serde::{Deserialize, Serialize};

use super::invalid;
use super::request::{decode_object, object_field};
use super::source::{BaseToken, SourceSnapshot};
use crate::config::path::{PathToken, parse_config_path, path_tokens_display};
use crate::error::IdenteditError;
use crate::structure::{Occurrence, Occurrences, Shape, Subject};
use crate::symbols::{Entry, QualifiedNames, symbol_matches};
use identedit_common::Span;
use identedit_common::path::PathValue;
use identedit_common::provider::Provider;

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

#[derive(Debug, Serialize)]
pub(crate) struct Node {
    pub(crate) reference: NodeRef,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) name: Option<String>,
}

#[derive(Debug, Serialize)]
pub(crate) struct Header {
    #[serde(flatten)]
    node: Node,
    #[serde(skip_serializing_if = "Option::is_none")]
    covering_lines: Option<[usize; 2]>,
}

pub(crate) fn line_range(lines: &[Span], span: &Span) -> std::ops::Range<usize> {
    let first = lines.partition_point(|line| line.end <= span.start);
    let end = lines.partition_point(|line| line.start < span.end);
    first..end
}

impl Header {
    pub(crate) fn new(node: Node, lines: &[Span]) -> Self {
        let covering_lines = node.reference.has_code_bytes().then(|| {
            let rows = line_range(lines, &node.reference.spans[0]);
            [rows.start + 1, rows.end]
        });
        Self {
            node,
            covering_lines,
        }
    }
}

#[derive(Debug, Serialize)]
pub(crate) struct Candidates {
    file: PathValue,
    base: String,
    candidates: Vec<Header>,
    candidate_summary: CandidateSummary,
}

#[derive(Debug, Serialize)]
struct CandidateSummary {
    total: usize,
    omitted: usize,
}

pub(crate) enum Selection {
    Inventory {
        kind: Option<String>,
        name: Option<Pattern>,
        exclude: Vec<String>,
    },
    One(Address),
}

#[derive(Debug)]
pub(crate) enum Address {
    Symbol(String),
    ConfigPath(ConfigPath),
    Reference(NodeRef),
    Selector { kind: String, name: Pattern },
}

#[derive(Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ConfigPath {
    pub(super) path: Vec<PathToken>,
}

impl std::fmt::Display for ConfigPath {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&path_tokens_display(&self.path))
    }
}

impl ConfigPath {
    pub(crate) fn parse(query: &str) -> Result<Self, IdenteditError> {
        let path = if query.trim() == "[]" {
            Vec::new()
        } else {
            parse_config_path(query)?
        };
        Ok(Self { path })
    }
}

pub(crate) fn symbol_name(query: &str) -> Result<String, IdenteditError> {
    let query = query.trim();
    if query.is_empty() {
        return Err(invalid("Expected a nonempty symbol"));
    }
    Ok(query.to_owned())
}

impl Address {
    pub(crate) fn symbol(query: &str) -> Result<Self, IdenteditError> {
        symbol_name(query).map(Self::Symbol)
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
        base: Option<BaseToken>,
    ) -> Result<ReadNodes<'a>, IdenteditError> {
        if let Some(base) = base {
            source.check(base)?;
        } else if matches!(self, Self::One(Address::Reference(_))) {
            return Err(invalid("A node reference requires its observed base"));
        }
        let text = source.text()?;
        let parsed = ParsedSource::parse(source)?;
        let mut catalog = parsed.catalog()?;
        let nodes = match self {
            Self::One(address) => {
                let index = catalog.resolver().index(address)?;
                vec![
                    catalog
                        .scope
                        .expose(index, catalog.occurrences.nodes.swap_remove(index)),
                ]
            }
            Self::Inventory {
                kind,
                name,
                exclude,
            } => catalog
                .occurrences
                .nodes
                .into_iter()
                .enumerate()
                .filter(|(_, node)| {
                    !exclude.iter().any(|k| k == node.subject.kind())
                        && matches_filter(node, kind.as_deref(), name.as_ref())
                })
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
    pub(super) occurrences: Occurrences<'a>,
}

pub(super) struct ParsedSource<'a> {
    source: &'a SourceSnapshot,
    pub(super) provider: Provider,
    tree: tree_sitter::Tree,
}

impl<'a> ParsedSource<'a> {
    pub(super) fn parse(source: &'a SourceSnapshot) -> Result<Self, IdenteditError> {
        let provider = Provider::for_path(&source.binding.resolved).ok_or_else(|| {
            IdenteditError::NoProvider {
                file: source.binding.file.clone(),
            }
        })?;
        let tree = provider.parse_source(&source.bytes)?;
        Ok(Self {
            source,
            provider,
            tree,
        })
    }

    pub(super) fn catalog(&self) -> Result<Catalog<'_>, IdenteditError> {
        Ok(Catalog {
            source: self.source,
            scope: OccurrenceScope::new(self.source.base, self.provider.name()),
            occurrences: crate::structure::from_tree(&self.tree, &self.source.bytes)?,
        })
    }
}

impl Catalog<'_> {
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

pub(super) enum Lookup {
    Hit(usize),
    Missing { parent: Option<usize>, first: usize },
}

impl Resolver<'_> {
    pub(super) fn index(&self, address: &Address) -> Result<usize, IdenteditError> {
        let nodes = &self.catalog.occurrences.nodes;
        let source = self.catalog.source;
        match address {
            Address::Reference(reference) => self.catalog.scope.bind(nodes, reference),
            Address::ConfigPath(query) => match self.config_lookup(query)? {
                Lookup::Hit(id) => Ok(id),
                Lookup::Missing { .. } => Err(IdenteditError::TargetMissingSelector {
                    selector: format!("config-path={query}"),
                    file: source.binding.file.clone(),
                }),
            },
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
                self.unique_match(matches, || format!("symbol='{query}'"))
            }
            Address::Selector { kind, name } => {
                let matches = nodes.iter().enumerate().filter_map(|(index, node)| {
                    matches_filter(node, Some(kind), Some(name)).then_some(index)
                });
                self.unique_match(matches, || format!("kind='{kind}', name='{name}'"))
            }
        }
    }

    fn unique_match(
        &self,
        mut matches: impl Iterator<Item = usize>,
        selector: impl Fn() -> String,
    ) -> Result<usize, IdenteditError> {
        let catalog = self.catalog;
        let source = catalog.source;
        let Some(first) = matches.next() else {
            return Err(IdenteditError::TargetMissingSelector {
                selector: selector(),
                file: source.binding.file.clone(),
            });
        };
        let Some(second) = matches.next() else {
            return Ok(first);
        };
        const LIMIT: usize = 16;
        let indices = [first, second]
            .into_iter()
            .chain(matches.by_ref())
            .take(LIMIT)
            .collect::<Vec<_>>();
        let omitted = matches.count();
        let total = indices.len() + omitted;
        let lines = identedit_common::source_line_spans(source.text()?).collect::<Vec<_>>();
        let candidates = indices
            .into_iter()
            .map(|index| {
                let node = catalog
                    .scope
                    .expose(index, catalog.occurrences.nodes[index].clone());
                Header::new(node, &lines)
            })
            .collect();
        Err(IdenteditError::AmbiguousTargetSelector {
            selector: selector(),
            file: source.binding.file.clone(),
            candidates: total,
            details: Some(Box::new(Candidates {
                file: source.binding.file.clone(),
                base: source.base.to_string(),
                candidates,
                candidate_summary: CandidateSummary { total, omitted },
            })),
        })
    }

    pub(super) fn config_lookup(&self, query: &ConfigPath) -> Result<Lookup, IdenteditError> {
        use Shape::{Mapping, Sequence};
        use Subject::Config;

        let tree = &self.catalog.occurrences;
        let source = self.catalog.source;
        let path = &query.path;
        let missing = || IdenteditError::TargetMissingSelector {
            selector: format!("config-path={query}"),
            file: source.binding.file.clone(),
        };
        let Some(mut current) = tree.root()? else {
            if path.is_empty() {
                return Err(missing());
            }
            return Ok(Lookup::Missing {
                parent: None,
                first: 0,
            });
        };

        for (step, token) in path.iter().enumerate() {
            let children = tree.children(current);
            current = match (token, &tree.nodes[current].subject) {
                (
                    PathToken::Index(index),
                    Config {
                        shape: Sequence, ..
                    },
                ) => *children.get(*index).ok_or_else(missing)?,
                (PathToken::Key(key), Config { shape: Mapping, .. }) => {
                    let Some(id) = one_or_none(
                        children
                            .iter()
                            .copied()
                            .filter(|&id| tree.nodes[id].name.as_ref() == Some(key)),
                        || format!("config-path={}", path_tokens_display(&path[..=step])),
                        source,
                    )?
                    else {
                        return Ok(Lookup::Missing {
                            parent: Some(current),
                            first: step,
                        });
                    };
                    id
                }
                _ => return Err(missing()),
            };
        }
        Ok(Lookup::Hit(current))
    }
}

fn one_or_none(
    mut matches: impl Iterator<Item = usize>,
    selector: impl FnOnce() -> String,
    source: &SourceSnapshot,
) -> Result<Option<usize>, IdenteditError> {
    let first = matches.next();
    let rest = matches.count();
    if rest > 0 {
        return Err(IdenteditError::AmbiguousTargetSelector {
            selector: selector(),
            file: source.binding.file.clone(),
            candidates: 1 + rest,
            details: None,
        });
    }
    Ok(first)
}
