use std::cell::OnceCell;
use std::ops::Range;

use super::invalid;
use super::lines::Lines;
use super::nodes::Catalog;
use super::plan::{ReportScope, Role, Splice};
use super::request::{Edge, EditPosition, NodeOp, TextEdit};
use super::source::SourceSnapshot;
use crate::error::IdenteditError;
use crate::handle::Span;
use crate::provider::ProviderRegistry;

pub(super) struct ResolvedWrite {
    pub position: EditPosition,
    pub span: Range<usize>,
    pub replacement: String,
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

    fn freeze(self) -> Splice {
        Splice {
            span: Span {
                start: self.span.start,
                end: self.span.end,
            },
            replacement: self.replacement,
            origin: self.position.origin(),
            role: Role::Edit,
        }
    }
}

pub(super) fn conflict(a: EditPosition, b: EditPosition) -> IdenteditError {
    let mut positions = [a, b];
    positions.sort_unstable();
    invalid("Edits overlap or share an insertion boundary")
        .with_origins(positions.map(EditPosition::origin))
}

pub(super) fn compose(
    source: &SourceSnapshot,
    text: &str,
    edits: Vec<(EditPosition, TextEdit)>,
    registry: &OnceCell<ProviderRegistry>,
) -> Result<(Vec<Splice>, ReportScope), IdenteditError> {
    let mut lines = Vec::new();
    let mut nodes = Vec::new();
    for (position, edit) in edits {
        match edit {
            TextEdit::Line(edit) => lines.push((position, edit)),
            TextEdit::Node(address, op) => nodes.push((position, address, op)),
        }
    }

    let mut writes = if lines.is_empty() {
        Vec::new()
    } else {
        Lines::new(text).compose(lines)?
    };
    let reporting = if let Some((first, ..)) = nodes.first() {
        let catalog = Catalog::parse(source, registry.get_or_init(ProviderRegistry::default))
            .map_err(|e| e.with_origins([first.origin()]))?;
        let reporting = ReportScope::Structural {
            provider: catalog.provider.name(),
            grammar: catalog.provider.grammar_policy(),
        };
        let resolver = catalog.resolver();
        let line_count = writes.len();
        writes.reserve(nodes.len());
        for (position, address, op) in nodes {
            resolver
                .code_span(&address)
                .and_then(|span| expand(text, position, span, op, &mut writes))
                .map_err(|e| e.with_origins([position.origin()]))?;
        }
        combine(&mut writes, line_count)?;
        reporting
    } else {
        ReportScope::Plain
    };
    Ok((
        writes.into_iter().map(ResolvedWrite::freeze).collect(),
        reporting,
    ))
}

fn expand(
    text: &str,
    position: EditPosition,
    span: Span,
    op: NodeOp,
    writes: &mut Vec<ResolvedWrite>,
) -> Result<(), IdenteditError> {
    let selected = text
        .get(span.start..span.end)
        .ok_or_else(|| invalid("Invalid source range for code node"))?;
    let mut emit = |span, replacement| {
        writes.push(ResolvedWrite {
            position,
            span,
            replacement,
            logical_end: None,
        })
    };
    match op {
        NodeOp::Replace(text) => emit(span.start..span.end, text),
        NodeOp::Delete => emit(span.start..span.end, String::new()),
        NodeOp::Insert(edge, text) => {
            let gap = match edge {
                Edge::Start => span.start,
                Edge::End => span.end,
            };
            emit(gap..gap, text);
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
                emit(span.start + hit.start()..span.start + hit.end(), expanded);
            }
        }
    }
    Ok(())
}

fn combine(writes: &mut [ResolvedWrite], line_count: usize) -> Result<(), IdenteditError> {
    let (lines, raw) = writes.split_at_mut(line_count);
    raw.sort_unstable_by_key(|w| (w.span.start, w.position));
    for pair in raw.windows(2) {
        if !pair[0].precedes(&pair[1]) {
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
