use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Range;

use super::invalid;
use super::lines::Lines;
use super::nodes::Catalog;
use super::plan::{ReportScope, Role, Splice};
use super::request::{Content, EditPosition, LineEdit, NodeOp, TextEdit};
use super::source::SourceSnapshot;
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::patch::compose_move_text;
use crate::provider::ProviderRegistry;

pub(super) struct ResolvedWrite<T = Content> {
    pub position: EditPosition,
    pub span: Range<usize>,
    pub replacement: T,
    // For line replacements, the offset after the last selected line's terminator (or EOF).
    pub logical_end: Option<usize>,
}

impl ResolvedWrite {
    fn is_gap(&self) -> bool {
        // An empty line still has a replacement claim at its content position.
        self.span.is_empty() && self.logical_end.is_none()
    }

    fn insertion_guard_end(&self) -> usize {
        self.logical_end.unwrap_or(self.span.end)
    }

    fn precedes(&self, next: &Self) -> bool {
        if self.is_gap() || next.is_gap() {
            self.insertion_guard_end() < next.span.start
        } else {
            self.span.end <= next.span.start
        }
    }

    fn freeze(self, fragments: &Fragments<'_>) -> Splice {
        let (role, replacement) = match self.replacement {
            Content::Edit(text) => (Role::Edit, text),
            Content::Cut => (Role::Source, String::new()),
            Content::Paste { prefix, suffix } => (
                Role::Destination,
                compose_move_text(fragments[&self.position], &prefix, &suffix),
            ),
        };
        Splice {
            span: Span {
                start: self.span.start,
                end: self.span.end,
            },
            replacement,
            origin: self.position.origin(),
            role,
        }
    }

    fn literal(position: EditPosition, span: Range<usize>, replacement: Content) -> Self {
        Self {
            position,
            span,
            replacement,
            logical_end: None,
        }
    }
}

pub(super) fn conflict(a: EditPosition, b: EditPosition) -> IdenteditError {
    let mut positions = [a, b];
    positions.sort_unstable();
    invalid("Edits overlap or share an insertion boundary")
        .with_origins(positions.map(EditPosition::origin))
}

pub(super) type Fragments<'a> = BTreeMap<EditPosition, &'a str>;

pub(super) struct BoundEdits<'a> {
    pub text: &'a str,
    pub reporting: ReportScope,
    lines: OnceCell<Lines<'a>>,
    logical: Vec<(EditPosition, LineEdit)>,
    literal: Vec<ResolvedWrite>,
}

impl<'a> BoundEdits<'a> {
    pub(super) fn resolve(
        source: &'a SourceSnapshot,
        edits: Vec<(EditPosition, TextEdit)>,
        registry: &OnceCell<ProviderRegistry>,
        fragments: &mut Fragments<'a>,
    ) -> Result<Option<Self>, IdenteditError> {
        let Some((first, _)) = edits.first() else {
            return Ok(None);
        };
        let text = source
            .text()
            .map_err(|e| e.with_origins([first.origin()]))?;
        let lines = OnceCell::new();
        let mut logical = Vec::new();
        let mut nodes = Vec::new();
        let mut literal = Vec::new();
        let mut structural = None;
        for (position, edit) in edits {
            let (gap, content) = match edit {
                TextEdit::Line(edit) => {
                    logical.push((position, edit));
                    continue;
                }
                TextEdit::Node(address, op) => {
                    structural.get_or_insert(position);
                    nodes.push((position, address, op));
                    continue;
                }
                TextEdit::Boundary(edge, content) => (edge.offset(0, text.len()), content),
                TextEdit::LineGap(target, edge, content) => {
                    let gap = lines
                        .get_or_init(|| Lines::new(text))
                        .gap(&target, edge)
                        .map_err(|e| e.with_origins([position.origin()]))?;
                    (gap, content)
                }
            };
            if matches!(content, Content::Paste { .. }) {
                structural.get_or_insert(position);
            }
            literal.push(ResolvedWrite::literal(position, gap..gap, content));
        }

        let reporting = if let Some(first) = structural {
            let provider = registry
                .get_or_init(ProviderRegistry::default)
                .occurrence_provider(&source.binding.resolved)
                .map_err(|e| e.with_origins([first.origin()]))?;
            if let Some((first_node, ..)) = nodes.first() {
                let catalog = Catalog::parse(source, provider)
                    .map_err(|e| e.with_origins([first_node.origin()]))?;
                let resolver = catalog.resolver();
                for (position, address, op) in nodes {
                    resolver
                        .code_span(&address)
                        .and_then(|span| expand(text, position, span, op, &mut literal, fragments))
                        .map_err(|e| e.with_origins([position.origin()]))?;
                }
            }
            ReportScope::Structural {
                provider: provider.name(),
                grammar: provider.grammar_policy(),
            }
        } else {
            ReportScope::Plain
        };
        Ok(Some(Self {
            text,
            reporting,
            lines,
            logical,
            literal,
        }))
    }

    pub(super) fn compose(self, fragments: &Fragments<'_>) -> Result<Vec<Splice>, IdenteditError> {
        let mut writes = self.literal;
        let raw_count = writes.len();
        if !self.logical.is_empty() {
            let lines = self.lines.get_or_init(|| Lines::new(self.text));
            writes.extend(lines.compose(self.logical)?);
        }
        if raw_count > 0 {
            combine(&mut writes, raw_count)?;
        }
        Ok(writes.into_iter().map(|w| w.freeze(fragments)).collect())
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
        NodeOp::Replace(content) => {
            if matches!(content, Content::Cut) {
                if selected.is_empty() {
                    return Err(invalid("Cannot move an empty code span"));
                }
                fragments.insert(position, selected);
            }
            emit(span.start..span.end, content);
        }
        NodeOp::Insert(edge, content) => {
            let gap = edge.offset(span.start, span.end);
            emit(gap..gap, content);
        }
        NodeOp::ScopedRegex(regex, replacement) => {
            let mut matches = regex.captures_iter(selected).peekable();
            if matches.peek().is_none() {
                return Err(invalid("Scoped regex did not match the selected node"));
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

fn combine(writes: &mut [ResolvedWrite], raw_count: usize) -> Result<(), IdenteditError> {
    let (raw, lines) = writes.split_at_mut(raw_count);
    raw.sort_unstable_by_key(|w| (w.span.start, w.position));
    for pair in raw.windows(2) {
        if !pair[0].precedes(&pair[1]) {
            if pair[0].position == pair[1].position {
                return Err(invalid(format!(
                    "Move destination at byte {} touches its source",
                    pair[1].span.start
                ))
                .with_origins([pair[0].position.origin()]));
            }
            return Err(conflict(pair[0].position, pair[1].position));
        }
    }

    // Line contributions already compose in row order. Only compare them
    // with independent writes, not with one another a second time.
    for line in lines.iter() {
        let next = raw.partition_point(|w| w.precedes(line));
        let end = line.insertion_guard_end();
        for w in raw[next..].iter().take_while(|w| w.span.start <= end) {
            if !line.precedes(w) {
                return Err(conflict(line.position, w.position));
            }
        }
    }
    if !lines.is_empty() {
        writes.sort_by_key(|w| (w.span.start, w.span.end));
    }
    Ok(())
}
