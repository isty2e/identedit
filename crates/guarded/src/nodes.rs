use std::cell::OnceCell;
use std::collections::HashMap;
use std::fmt::{self, Write};

use glob::Pattern;
use serde::{Deserialize, Serialize};

use super::invalid;
use super::source::{BaseToken, SourceSnapshot, SourceVersion};
use crate::checksum::{Checksum, ExpectedHash};
use crate::config::path::{PathToken, parse_config_path, path_tokens_display};
use crate::error::IdenteditError;
use crate::structure::{Names, Occurrence, Occurrences, Shape, Subject};
use crate::text::{inline_json, push_single_line};
use identedit_common::Span;
use identedit_common::provider::Provider;

#[derive(Debug, Serialize)]
pub(crate) struct Header {
    pub(crate) reference: NodeReference,
    subject: Subject,
    #[serde(flatten)]
    names: Names,
    #[serde(flatten)]
    ranges: ReportedRanges,
    #[serde(flatten)]
    setting: Option<SettingInfo>,
    first_range: [Position; 2],
    #[serde(skip_serializing_if = "Option::is_none")]
    covering_lines: Option<[usize; 2]>,
}

#[derive(Debug, Serialize)]
#[serde(untagged)]
enum ReportedRanges {
    Summary { span_count: usize },
    Full { spans: Vec<Span> },
}

impl Header {
    fn span_count(&self) -> usize {
        match &self.ranges {
            ReportedRanges::Summary { span_count } => *span_count,
            ReportedRanges::Full { spans } => spans.len(),
        }
    }

    pub(crate) fn write_summary(
        &self,
        output: &mut String,
        marker: &str,
    ) -> serde_json::Result<()> {
        let span_count = self.span_count();
        let [start, end] = &self.first_range;
        write!(
            output,
            "{}:{}..{}:{}",
            start.line, start.byte, end.line, end.byte
        )
        .unwrap();
        if span_count > 1 {
            write!(output, " +{} more", span_count - 1).unwrap();
        }
        output.push_str(marker);
        write!(output, " {}", self.subject.kind()).unwrap();
        match &self.subject {
            Subject::Syntax { .. } => {
                for name in self.names.as_slice() {
                    write!(output, " {}", inline_json(name)?).unwrap();
                }
            }
            Subject::Config { shape, .. } => {
                let setting = self.setting.as_ref().unwrap();
                let shape = match shape {
                    Shape::Mapping => "mapping",
                    Shape::Sequence => "sequence",
                    Shape::Scalar => "scalar",
                };
                write!(output, " {shape}").unwrap();
                if let Some(n) = setting.child_count {
                    write!(output, "[{n}]").unwrap();
                }
                output.push(' ');
                push_single_line(output, &path_tokens_display(&setting.path));
                if setting.path_ambiguous {
                    output.push_str(" (ambiguous path)");
                }
            }
        }
        Ok(())
    }
}

#[derive(Debug, Serialize)]
struct SettingInfo {
    path: Vec<PathToken>,
    path_ambiguous: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    child_count: Option<usize>,
}

#[derive(Debug, Serialize)]
struct Position {
    line: usize,
    byte: usize,
}

pub(crate) fn touched_lines(lines: &[Span], span: &Span) -> std::ops::Range<usize> {
    let first = lines.partition_point(|line| line.end <= span.start);
    if span.start != span.end {
        return first..lines.partition_point(|line| line.start < span.end);
    }
    // A gap belongs to the next byte's line, or the final line at EOF.
    let owner = first.min(lines.len().saturating_sub(1));
    owner..owner + 1
}

fn first_range(lines: &[Span], span: &Span) -> [Position; 2] {
    let rows = touched_lines(lines, span);
    let position = |row: usize, offset: usize| Position {
        line: row + 1,
        byte: offset - lines.get(row).map_or(0, |line| line.start),
    };
    [
        position(rows.start, span.start),
        position(rows.end - 1, span.end),
    ]
}

#[derive(Debug, Serialize)]
pub(crate) struct Candidates {
    base: BaseToken,
    candidates: Vec<Header>,
    candidate_summary: CandidateSummary,
}

#[derive(Debug, Serialize)]
struct CandidateSummary {
    total: usize,
    omitted: usize,
}

impl Candidates {
    pub(crate) fn write_text(&self, output: &mut String) -> serde_json::Result<()> {
        writeln!(output, "base={}", self.base).unwrap();
        for candidate in &self.candidates {
            candidate.write_summary(output, "")?;
            writeln!(output, " ref={}", candidate.reference).unwrap();
        }
        if self.candidate_summary.omitted > 0 {
            writeln!(
                output,
                "{} omitted. List all matches: read FILE --base B --list --kind K --name GLOB --json",
                self.candidate_summary.omitted
            )
            .unwrap();
        }
        Ok(())
    }
}

pub(crate) enum Selection {
    List { scope: Scope, exclude: Vec<String> },
    One(Address),
}

pub(crate) enum Scope {
    Default {
        paged: bool,
    },
    Children(ConfigPath),
    Search {
        kind: Option<String>,
        name: Option<Pattern>,
    },
}

#[derive(Debug)]
pub(crate) enum Address {
    ConfigPath(ConfigPath),
    Reference(ReferenceInput),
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

pub(crate) struct Matches {
    pub(crate) view: &'static str,
    pub(crate) indices: Vec<usize>,
}

impl Selection {
    pub(crate) fn select(&self, catalog: &Catalog<'_>) -> Result<Matches, IdenteditError> {
        let tree = &catalog.occurrences;
        let (scope, exclude) = match self {
            Self::One(address) => {
                return Ok(Matches {
                    view: "single",
                    indices: vec![catalog.index(address)?],
                });
            }
            Self::List { scope, exclude } => (scope, exclude),
        };
        let (view, mut indices) = match scope {
            Scope::Search { kind, name } => {
                let view = if tree.config.is_some() {
                    "config_search"
                } else {
                    "syntax"
                };
                let matches = matching_indices(&tree.nodes, kind.as_deref(), name.as_ref());
                (view, matches.collect())
            }
            Scope::Children(path) => {
                let id = catalog.config_index(path)?;
                ("config_children", tree.children(id).to_vec())
            }
            Scope::Default { .. } if tree.config.is_some() => {
                let ids = match tree.root()? {
                    Some(root)
                        if matches!(
                            tree.nodes[root].subject,
                            Subject::Config {
                                shape: Shape::Mapping,
                                ..
                            }
                        ) && !tree.children(root).is_empty() =>
                    {
                        tree.children(root).to_vec()
                    }
                    Some(root) => vec![root],
                    None => Vec::new(),
                };
                ("config_top", ids)
            }
            Scope::Default { paged: true } => ("syntax", (0..tree.nodes.len()).collect()),
            Scope::Default { paged: false } => {
                return Err(invalid(
                    "Listing syntax requires --kind, --name or --lines (use --lines 1- for all nodes)",
                ));
            }
        };
        indices.retain(|&id| !exclude.iter().any(|k| k == tree.nodes[id].subject.kind()));
        Ok(Matches { view, indices })
    }
}

fn matching_indices<'a>(
    nodes: &'a [Occurrence],
    kind: Option<&'a str>,
    name: Option<&'a Pattern>,
) -> impl Iterator<Item = usize> + 'a {
    nodes.iter().enumerate().filter_map(move |(id, node)| {
        let matches = kind.is_none_or(|k| k == node.subject.kind())
            && name.is_none_or(|pattern| node.names.as_slice().iter().any(|s| pattern.matches(s)));
        matches.then_some(id)
    })
}

pub(super) struct Catalog<'a> {
    source: &'a SourceSnapshot,
    scope: OccurrenceScope,
    steps: OnceCell<Vec<PathStep>>,
    pub(super) occurrences: Occurrences<'a>,
}

pub(super) struct ParsedSource<'a> {
    source: &'a SourceSnapshot,
    pub(super) provider: Provider,
    tree: tree_sitter::Tree,
}

impl<'a> ParsedSource<'a> {
    pub(super) fn parse(source: &'a SourceSnapshot) -> Result<Self, IdenteditError> {
        let provider =
            Provider::for_path(&source.binding.resolved).ok_or(IdenteditError::NoProvider)?;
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
            steps: OnceCell::new(),
            occurrences: crate::structure::from_tree(&self.tree, &self.source.bytes)?,
        })
    }
}

// The ordinal is part of the verified token, not a selector on its own.
// It identifies the only possible match without hashing the tree for every edit.
struct OccurrenceScope(blake3::Hasher);

#[derive(Debug)]
pub(crate) struct NodeReference {
    index: usize,
    expected: ExpectedHash,
}

impl NodeReference {
    fn parse(value: &str) -> Option<Self> {
        let (ordinal, hex) = value.split_once('.')?;
        let index = ordinal.parse::<usize>().ok()?;
        if ordinal != index.to_string() || hex.bytes().any(|b| b.is_ascii_uppercase()) {
            return None;
        }
        let expected =
            ExpectedHash::parse_compact(hex).or_else(|| ExpectedHash::parse_full(hex))?;
        Some(Self { index, expected })
    }
}

impl fmt::Display for NodeReference {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}.{}", self.index, self.expected.compact())
    }
}

impl Serialize for NodeReference {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

// Normalize before hashing flag requests, but report malformed references only
// at binding so a stale base still takes precedence.
#[derive(Debug, Serialize, Deserialize)]
#[serde(untagged, from = "String")]
pub(crate) enum ReferenceInput {
    Parsed(NodeReference),
    Malformed(String),
}

impl From<String> for ReferenceInput {
    fn from(value: String) -> Self {
        match NodeReference::parse(&value) {
            Some(reference) => Self::Parsed(reference),
            None => Self::Malformed(value),
        }
    }
}

fn selection(node: &Occurrence) -> &'static str {
    match node.subject {
        Subject::Syntax { .. } => "syntax",
        Subject::Config { .. } => "config",
    }
}

impl OccurrenceScope {
    fn new(base: SourceVersion, provider: &str) -> Self {
        let mut hash = blake3::Hasher::new_derive_key("identedit structural selection v2");
        serde_json::to_writer(&mut hash, &(base.reference_input(), provider)).unwrap();
        Self(hash)
    }

    fn digest(&self, index: usize, node: &Occurrence) -> blake3::Hash {
        let mut hash = self.0.clone();
        serde_json::to_writer(
            &mut hash,
            &(index, selection(node), &node.subject, &node.spans),
        )
        .unwrap();
        hash.finalize()
    }

    fn reference(&self, index: usize, node: &Occurrence) -> NodeReference {
        NodeReference {
            index,
            expected: ExpectedHash::Compact(Checksum::of(self.digest(index, node))),
        }
    }

    fn bind(&self, nodes: &[Occurrence], input: &ReferenceInput) -> Result<usize, IdenteditError> {
        if let ReferenceInput::Parsed(reference) = input
            && let Some(node) = nodes.get(reference.index)
            && reference
                .expected
                .matches(self.digest(reference.index, node))
        {
            return Ok(reference.index);
        }
        Err(invalid(
            "Node reference does not match one complete occurrence on this base. Read again with --json and choose the reference and base from the same file version",
        ))
    }
}

#[derive(Default, Clone)]
struct PathStep {
    index: usize,
    ambiguous: bool,
}

// Mark duplicate siblings before filtering. Build only the paths that we show.
fn path_steps(tree: &Occurrences<'_>) -> Vec<PathStep> {
    let mut steps = vec![PathStep::default(); tree.settings.len()];
    let mut seen = HashMap::new();
    for (id, setting) in tree.settings.iter().enumerate() {
        for (index, &child) in tree.children(id).iter().enumerate() {
            steps[child].index = index;
        }
        let name = tree.nodes[id].names.key();
        if setting.parent.is_some() && name.is_none() {
            continue;
        }
        let key = (setting.parent, name);
        if let Some(previous) = seen.insert(key, id) {
            steps[previous].ambiguous = true;
            steps[id].ambiguous = true;
        }
    }
    steps
}

pub(super) enum Lookup {
    Hit(usize),
    Missing { parent: Option<usize>, first: usize },
}

impl Catalog<'_> {
    fn setting(&self, id: usize) -> Option<SettingInfo> {
        let tree = &self.occurrences;
        let Subject::Config { shape, .. } = tree.nodes[id].subject else {
            return None;
        };
        let steps = self.steps.get_or_init(|| path_steps(tree));
        let mut path = Vec::new();
        let mut path_ambiguous = false;
        for part in std::iter::once(id).chain(tree.ancestors(id)) {
            path_ambiguous |= steps[part].ambiguous;
            if tree.settings[part].parent.is_some() {
                path.push(match tree.nodes[part].names.key() {
                    Some(name) => PathToken::Key(name.to_owned()),
                    None => PathToken::Index(steps[part].index),
                });
            }
        }
        path.reverse();
        Some(SettingInfo {
            path,
            path_ambiguous,
            child_count: (shape != Shape::Scalar).then(|| tree.children(id).len()),
        })
    }

    pub(crate) fn describe(&self, id: usize, lines: &[Span], summarize: bool) -> Header {
        let node = &self.occurrences.nodes[id];
        let range = first_range(lines, &node.spans[0]);
        let covering_lines = (matches!(node.subject, Subject::Syntax { .. })
            && node.spans[0].start != node.spans[0].end)
            .then(|| [range[0].line, range[1].line]);
        Header {
            reference: self.scope.reference(id, node),
            subject: node.subject.clone(),
            names: node.names.clone(),
            ranges: if summarize {
                ReportedRanges::Summary {
                    span_count: node.spans.len(),
                }
            } else {
                ReportedRanges::Full {
                    spans: node.spans.clone(),
                }
            },
            setting: self.setting(id),
            first_range: range,
            covering_lines,
        }
    }

    fn dotted_alternative(&self, query: &ConfigPath) -> Option<ConfigPath> {
        let tree = &self.occurrences;
        let path = &query.path;
        if !path
            .windows(2)
            .any(|pair| matches!(pair, [PathToken::Key(_), PathToken::Key(_)]))
        {
            return None;
        }

        // Follow only existing children. Different ways of grouping keys can lead
        // to different entries, even if each path on its own is unambiguous.
        let mut pending = vec![(tree.root().ok()??, path.as_slice())];
        let mut found = None;
        while let Some((id, remaining)) = pending.pop() {
            let children = tree.children(id);
            match remaining {
                [] => {
                    if found.replace(id).is_some() {
                        return None;
                    }
                }
                [PathToken::Index(index), rest @ ..] => {
                    if let Some(&child) = children.get(*index)
                        && tree.nodes[child].names.key().is_none()
                    {
                        pending.push((child, rest));
                    }
                }
                [PathToken::Key(_), ..] => {
                    for &child in children {
                        if let Some(key) = tree.nodes[child].names.key()
                            && let Some(rest) = after_dotted_key(remaining, key)
                        {
                            pending.push((child, rest));
                        }
                    }
                }
            }
        }
        let setting = self.setting(found?)?;
        (!setting.path_ambiguous).then_some(ConfigPath { path: setting.path })
    }

    fn missing_config_path(&self, query: &ConfigPath) -> IdenteditError {
        IdenteditError::TargetMissingSelector {
            selector: format!("config-path={query}"),
            literal_path: self.dotted_alternative(query),
        }
    }

    fn config_index(&self, path: &ConfigPath) -> Result<usize, IdenteditError> {
        match self.config_lookup(path)? {
            Lookup::Hit(id) => Ok(id),
            Lookup::Missing { .. } => Err(self.missing_config_path(path)),
        }
    }

    pub(super) fn index(&self, address: &Address) -> Result<usize, IdenteditError> {
        let nodes = &self.occurrences.nodes;
        match address {
            Address::Reference(reference) => self.scope.bind(nodes, reference),
            Address::ConfigPath(query) => self.config_index(query),
            Address::Selector { kind, name } => {
                let matches = matching_indices(nodes, Some(kind), Some(name));
                self.unique_match(matches, || format!("kind='{kind}', name='{name}'"))
            }
        }
    }

    fn unique_match(
        &self,
        mut matches: impl Iterator<Item = usize>,
        selector: impl Fn() -> String,
    ) -> Result<usize, IdenteditError> {
        let source = self.source;
        let Some(first) = matches.next() else {
            return Err(IdenteditError::TargetMissingSelector {
                selector: selector(),
                literal_path: None,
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
            .map(|index| self.describe(index, &lines, true))
            .collect();
        Err(IdenteditError::AmbiguousTargetSelector {
            selector: selector(),
            candidates: total,
            details: Some(Box::new(Candidates {
                base: source.base.token(),
                candidates,
                candidate_summary: CandidateSummary { total, omitted },
            })),
        })
    }

    pub(super) fn config_lookup(&self, query: &ConfigPath) -> Result<Lookup, IdenteditError> {
        use Shape::{Mapping, Sequence};
        use Subject::Config;

        let tree = &self.occurrences;
        let path = &query.path;
        let missing = || self.missing_config_path(query);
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
                            .filter(|&id| tree.nodes[id].names.key() == Some(key)),
                        || format!("config-path={}", path_tokens_display(&path[..=step])),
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

fn after_dotted_key<'a>(mut path: &'a [PathToken], mut key: &str) -> Option<&'a [PathToken]> {
    while let [PathToken::Key(part), rest @ ..] = path {
        key = key.strip_prefix(part)?;
        if key.is_empty() {
            return Some(rest);
        }
        key = key.strip_prefix('.')?;
        path = rest;
    }
    None
}

fn one_or_none(
    mut matches: impl Iterator<Item = usize>,
    selector: impl FnOnce() -> String,
) -> Result<Option<usize>, IdenteditError> {
    let first = matches.next();
    let rest = matches.count();
    if rest > 0 {
        return Err(IdenteditError::AmbiguousTargetSelector {
            selector: selector(),
            candidates: 1 + rest,
            details: None,
        });
    }
    Ok(first)
}

#[cfg(test)]
#[test]
fn reference_verification_requires_the_entire_original_selection() {
    use crate::structure::Role;

    let base = SourceVersion::for_bytes(std::path::Path::new("s.toml"), b"a.x=1\na.y=2");
    let scope = OccurrenceScope::new(base, "toml");
    let node = Occurrence {
        subject: Subject::Config {
            role: Role::Member,
            shape: Shape::Mapping,
        },
        names: Names::Config {
            name: Some("a".into()),
        },
        spans: vec![Span { start: 0, end: 5 }, Span { start: 6, end: 11 }],
    };
    let token = ReferenceInput::Parsed(scope.reference(0, &node));
    let original = std::slice::from_ref(&node);
    assert_eq!(scope.bind(original, &token).unwrap(), 0);
    let mut bytes = serde_json::to_value(base).unwrap();
    bytes[31] = serde_json::json!(bytes[31].as_u64().unwrap() ^ 1);
    let other: SourceVersion = serde_json::from_value(bytes).unwrap();
    assert_eq!(base.token(), other.token());
    assert!(
        OccurrenceScope::new(other, "toml")
            .bind(original, &token)
            .is_err()
    );
    assert!(
        OccurrenceScope::new(base, "other")
            .bind(original, &token)
            .is_err()
    );

    // Simulate a changed provider traversal on the same file version.
    let mut shorter = node.clone();
    shorter.spans.pop();
    let mut reordered = node.clone();
    reordered.spans.reverse();
    let mut merged = node.clone();
    merged.spans = vec![Span { start: 0, end: 11 }];
    let mut root = node.clone();
    root.subject = Subject::Config {
        role: Role::Root,
        shape: Shape::Mapping,
    };
    for changed in [shorter, reordered, merged, root] {
        assert!(scope.bind(&[changed, node.clone()], &token).is_err());
    }
}
