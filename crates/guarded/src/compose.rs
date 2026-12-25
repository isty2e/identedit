use std::collections::BTreeMap;
use std::ops::Range;

use super::invalid;
use super::lines::Lines;
use super::nodes::ParsedSource;
use super::plan::{Role, Splice};
use super::provider::ReportScope;
use super::request::{Content, EditPosition, LineGap, NodeOp, TextEdit};
use super::source::SourceSnapshot;
use crate::error::IdenteditError;
use identedit_common::Span;
use identedit_common::provider::Provider;

pub(super) struct ResolvedWrite<T = Content> {
    pub position: EditPosition,
    pub span: Range<usize>,
    pub replacement: T,
    // For line replacements, the offset after the last selected line's terminator (or EOF).
    pub logical_end: Option<usize>,
}

impl<T> ResolvedWrite<T> {
    pub(super) fn is_gap(&self) -> bool {
        // An empty line still has a replacement claim at its content position.
        self.span.is_empty() && self.logical_end.is_none()
    }

    fn insertion_guard_end(&self) -> usize {
        self.logical_end.unwrap_or(self.span.end)
    }

    fn precedes<U>(&self, next: &ResolvedWrite<U>) -> bool {
        if self.is_gap() || next.is_gap() {
            self.insertion_guard_end() < next.span.start
        } else {
            self.span.end <= next.span.start
        }
    }

    fn freeze(self, render: impl FnOnce(T, EditPosition) -> (Role, String)) -> Splice {
        let (role, replacement) = render(self.replacement, self.position);
        Splice {
            span: Span {
                start: self.span.start,
                end: self.span.end,
            },
            replacement,
            position: self.position,
            role,
        }
    }

    pub(super) fn literal(position: EditPosition, span: Range<usize>, replacement: T) -> Self {
        Self {
            position,
            span,
            replacement,
            logical_end: None,
        }
    }
}

pub(super) fn conflict(
    a: EditPosition,
    b: EditPosition,
    gap: usize,
    both_gaps: bool,
) -> IdenteditError {
    if a == b {
        return invalid(format!("Move destination at byte {gap} touches its source; choose a gap that does not touch the source range"))
            .with_origins([a.origin()]);
    }
    write_conflict(vec![a, b], both_gaps)
}

fn write_conflict(positions: Vec<EditPosition>, only_gaps: bool) -> IdenteditError {
    let reason = if only_gaps {
        "Edits share an insertion boundary; combine the insertions in the intended order"
    } else {
        "Edits overlap or touch an insertion boundary; combine the changes or choose separate, non-touching ranges"
    };
    conflicting(positions, reason)
}

pub(super) fn conflicting(mut positions: Vec<EditPosition>, reason: &str) -> IdenteditError {
    positions.sort_unstable();
    positions.dedup();
    invalid(reason).with_origins(
        positions
            .into_iter()
            .map(EditPosition::origin)
            .collect::<Vec<_>>(),
    )
}

pub(super) type Fragments<'a> = BTreeMap<EditPosition, &'a str>;

pub(super) struct BoundEdits<'a> {
    pub text: &'a str,
    reporting: ReportScope,
    lines: Option<Lines<'a>>,
    literal: Vec<ResolvedWrite>,
    config: Vec<ResolvedWrite>,
}

impl<'a> BoundEdits<'a> {
    pub(super) fn resolve(
        source: &'a SourceSnapshot,
        edits: Vec<(EditPosition, TextEdit)>,
        fragments: &mut Fragments<'a>,
    ) -> Result<Option<Self>, IdenteditError> {
        if edits.is_empty() {
            return Ok(None);
        }
        let text = source.text()?;
        let mut lines = None;
        let mut nodes = Vec::new();
        let mut literal = Vec::new();
        let mut config = Vec::new();
        let mut receives_code = false;
        for (position, edit) in edits {
            let path = edit.address_path();
            let locate = |e: IdenteditError| e.with_origins([position.at(path)]);
            match edit {
                TextEdit::Line(edit) => {
                    lines
                        .get_or_insert_with(|| Lines::new(text))
                        .claim(edit, position, fragments)
                        .map_err(locate)?;
                }
                TextEdit::Node(address, op) => {
                    nodes.push((position, address, op));
                }
                TextEdit::Literal(gap, content) => {
                    receives_code |= matches!(content, Content::Paste { .. });
                    let offset = match gap {
                        LineGap::Boundary(edge) => edge.offset(0, text.len()),
                        LineGap::At(..) => lines
                            .get_or_insert_with(|| Lines::new(text))
                            .byte_gap(gap)
                            .map_err(locate)?,
                    };
                    literal.push(ResolvedWrite::literal(position, offset..offset, content));
                }
            }
        }

        let reporting = if !nodes.is_empty() {
            let parsed = ParsedSource::parse(source)?;
            let catalog = parsed.catalog()?;
            if let Some((format, tree)) = catalog.occurrences.config {
                config = super::config::resolve(text, &catalog, format, tree, nodes)?;
            } else {
                for (position, address, op) in nodes {
                    let id = catalog
                        .index(&address)
                        .map_err(|e| e.with_origins([position.at(op.address_path())]))?;
                    expand(
                        text,
                        position,
                        catalog.occurrences.nodes[id].spans[0],
                        op,
                        &mut literal,
                        fragments,
                    )
                    .map_err(|e| e.with_origins([position.origin()]))?;
                }
            }
            ReportScope::structural(Some(parsed.provider))
        } else if receives_code {
            // A line gap or file edge needs no syntax tree for the original destination.
            ReportScope::structural(Provider::for_path(&source.binding.resolved))
        } else {
            ReportScope::Plain
        };
        Ok(Some(Self {
            text,
            reporting,
            lines,
            literal,
            config,
        }))
    }

    pub(super) fn compose(
        self,
        fragments: &Fragments<'_>,
    ) -> Result<(Vec<Splice>, ReportScope), IdenteditError> {
        let mut raw = self.literal;
        let lines = match self.lines {
            Some(index) => index.compose(fragments)?,
            None => Vec::new(),
        };
        order_writes(&mut raw)?;
        // Lines and configuration edits each arrive in their own checked order.
        // Only compare claims across streams, then preserve ties when merging.
        for line in &lines {
            if let Some(w) = touching(&raw, line).next() {
                return Err(conflict(
                    line.position,
                    w.position,
                    line.span.start.max(w.span.start),
                    line.is_gap() && w.is_gap(),
                ));
            }
        }
        let config = self.config;
        if !config.is_empty() {
            check_config(&config, &raw)?;
            check_config(&config, &lines)?;
        }
        let mixed = (!raw.is_empty() && !lines.is_empty())
            || (!config.is_empty() && (!raw.is_empty() || !lines.is_empty()));
        let mut splices = Vec::with_capacity(raw.len() + config.len() + lines.len());
        for write in raw.into_iter().chain(config) {
            splices.push(write.freeze(|content, position| match content {
                Content::Edit(text) => (Role::Edit, text),
                Content::Cut => (Role::Source, String::new()),
                Content::Paste { prefix, suffix } => (
                    Role::Destination,
                    [prefix.as_str(), fragments[&position], suffix.as_str()].concat(),
                ),
            }));
        }
        splices.extend(
            lines
                .into_iter()
                .map(|write| write.freeze(|payload, _| payload)),
        );
        if mixed {
            splices.sort_by_key(|w| (w.span.start, w.span.end));
        }
        Ok((splices, self.reporting))
    }
}

fn expand<'a>(
    text: &'a str,
    position: EditPosition,
    span: Span,
    op: NodeOp,
    writes: &mut Vec<ResolvedWrite>,
    fragments: &mut Fragments<'a>,
) -> Result<(), IdenteditError> {
    let selected = text
        .get(span.start..span.end)
        .ok_or_else(|| invalid("Invalid source range for code node"))?;
    let mut emit = |span, content| writes.push(ResolvedWrite::literal(position, span, content));
    match op {
        NodeOp::Replace(text) => emit(span.start..span.end, Content::Edit(text)),
        NodeOp::Delete => emit(span.start..span.end, Content::Edit(String::new())),
        NodeOp::Append(_) | NodeOp::ReplaceOrCreate(_) => {
            return Err(invalid(
                "This operation requires a configuration target; select an entry in JSON or TOML",
            ));
        }
        NodeOp::Cut => {
            if selected.is_empty() {
                return Err(invalid(
                    "Cannot move an empty code span; inspect the ranges with read --list --lines and select a nonempty node",
                ));
            }
            fragments.insert(position, selected);
            emit(span.start..span.end, Content::Cut);
        }
        NodeOp::Insert(edge, content) => {
            let gap = edge.offset(span.start, span.end);
            emit(gap..gap, content);
        }
        NodeOp::ScopedRegex(regex, replacement) => {
            let mut matches = regex.captures_iter(selected).peekable();
            if matches.peek().is_none() {
                return Err(invalid(
                    "Scoped regex did not match the selected node; read that node and check the pattern against its text",
                ));
            }
            for captures in matches {
                let hit = captures.get(0).unwrap();
                let mut expanded = String::new();
                captures.expand(&replacement, &mut expanded);
                emit(
                    span.start + hit.start()..span.start + hit.end(),
                    Content::Edit(expanded),
                );
            }
        }
    }
    Ok(())
}

pub(super) fn order_writes<T>(raw: &mut [ResolvedWrite<T>]) -> Result<(), IdenteditError> {
    raw.sort_unstable_by_key(|w| (w.span.start, w.position));
    for pair in raw.windows(2) {
        if !pair[0].precedes(&pair[1]) {
            return Err(conflict(
                pair[0].position,
                pair[1].position,
                pair[1].span.start,
                pair[0].is_gap() && pair[1].is_gap(),
            ));
        }
    }

    Ok(())
}

fn touching<'a, T>(
    ordered: &'a [ResolvedWrite],
    other: &'a ResolvedWrite<T>,
) -> impl Iterator<Item = &'a ResolvedWrite> {
    let next = ordered.partition_point(|w| w.precedes(other));
    ordered[next..]
        .iter()
        .take_while(|w| w.span.start <= other.insertion_guard_end())
        .filter(|w| !other.precedes(w))
}

fn check_config<T>(
    config: &[ResolvedWrite],
    external: &[ResolvedWrite<T>],
) -> Result<(), IdenteditError> {
    for other in external {
        let mut positions = Vec::new();
        let mut only_gaps = other.is_gap();
        for write in touching(config, other) {
            positions.push(write.position);
            only_gaps &= write.is_gap();
        }
        if !positions.is_empty() {
            positions.push(other.position);
            return Err(write_conflict(positions, only_gaps));
        }
    }
    Ok(())
}
