use std::cell::OnceCell;
use std::collections::BTreeMap;
use std::ops::Range;

use super::invalid;
use super::lines::Lines;
use super::nodes::Catalog;
use super::plan::{ReportScope, Role, Splice};
use super::request::{Content, EditPosition, LineGap, NodeOp, TextEdit};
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

impl<T> ResolvedWrite<T> {
    fn is_gap(&self) -> bool {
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

pub(super) fn conflict(a: EditPosition, b: EditPosition, gap: usize) -> IdenteditError {
    if a == b {
        return invalid(format!("Move destination at byte {gap} touches its source"))
            .with_origins([a.origin()]);
    }
    let mut positions = [a, b];
    positions.sort_unstable();
    invalid("Edits overlap or share an insertion boundary")
        .with_origins(positions.map(EditPosition::origin))
}

pub(super) type Fragments<'a> = BTreeMap<EditPosition, &'a str>;

pub(super) struct BoundEdits<'a> {
    pub text: &'a str,
    reporting: ReportScope,
    lines: Option<Lines<'a>>,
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
        let mut lines = None;
        let mut nodes = Vec::new();
        let mut literal = Vec::new();
        let mut structural = None;
        for (position, edit) in edits {
            let locate = |e: IdenteditError| e.with_origins([position.origin()]);
            match edit {
                TextEdit::Line(edit) => {
                    lines
                        .get_or_insert_with(|| Lines::new(text))
                        .claim(edit, position, fragments)
                        .map_err(locate)?;
                }
                TextEdit::Node(address, op) => {
                    structural.get_or_insert(position);
                    nodes.push((position, address, op));
                }
                TextEdit::Literal(gap, content) => {
                    if matches!(content, Content::Paste { .. }) {
                        structural.get_or_insert(position);
                    }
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

        let reporting = if let Some(first) = structural {
            let locate = |e: IdenteditError| e.with_origins([first.origin()]);
            let provider = registry
                .get_or_init(ProviderRegistry::default)
                .occurrence_provider(&source.binding.resolved)
                .map_err(locate)?;
            let grammar = provider.grammar_policy();
            grammar.validate(provider.name()).map_err(locate)?;
            if let Some((first_node, ..)) = nodes.first() {
                let locate = |e: IdenteditError| e.with_origins([first_node.origin()]);
                let parsed = provider
                    .parse_source(&source.binding.resolved, &source.bytes)
                    .map_err(locate)?;
                let catalog = Catalog::new(source, provider.name(), &parsed).map_err(locate)?;
                if let Some((format, tree)) = catalog.occurrences.config {
                    let writes = super::config::resolve(text, &catalog, format, tree, nodes)
                        .map_err(|e| match e {
                            IdenteditError::GuardedInput { .. } => e,
                            _ => invalid(format!(
                                "Cannot combine settings in '{}': {e}",
                                source.binding.file.display()
                            )),
                        })?;
                    literal.extend(writes);
                } else {
                    let resolver = catalog.resolver();
                    for (position, address, op) in nodes {
                        resolver
                            .index(&address)
                            .and_then(|id| {
                                expand(
                                    text,
                                    position,
                                    catalog.occurrences.nodes[id].spans[0],
                                    op,
                                    &mut literal,
                                    fragments,
                                )
                            })
                            .map_err(|e| e.with_origins([position.origin()]))?;
                    }
                }
            }
            ReportScope::Structural {
                provider: provider.name().to_owned(),
                grammar,
            }
        } else {
            ReportScope::Plain
        };
        Ok(Some(Self {
            text,
            reporting,
            lines,
            literal,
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
        check_conflicts(&mut raw, &lines)?;
        let mixed = !raw.is_empty() && !lines.is_empty();
        let mut splices = Vec::with_capacity(raw.len() + lines.len());
        for write in raw {
            splices.push(write.freeze(|content, position| match content {
                Content::Edit(text) => (Role::Edit, text),
                Content::Cut => (Role::Source, String::new()),
                Content::Paste { prefix, suffix } => (
                    Role::Destination,
                    compose_move_text(fragments[&position], &prefix, &suffix),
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
            return Err(invalid("This operation requires a configuration target"));
        }
        NodeOp::Cut => {
            if selected.is_empty() {
                return Err(invalid("Cannot move an empty code span"));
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

pub(super) fn order_writes<T>(raw: &mut [ResolvedWrite<T>]) -> Result<(), IdenteditError> {
    raw.sort_unstable_by_key(|w| (w.span.start, w.position));
    for pair in raw.windows(2) {
        if !pair[0].precedes(&pair[1]) {
            return Err(conflict(
                pair[0].position,
                pair[1].position,
                pair[1].span.start,
            ));
        }
    }

    Ok(())
}

fn check_conflicts(
    raw: &mut [ResolvedWrite],
    lines: &[ResolvedWrite<(Role, String)>],
) -> Result<(), IdenteditError> {
    order_writes(raw)?;
    // Line contributions already compose in row order. Only compare them
    // with independent writes, not with one another a second time.
    for line in lines {
        let next = raw.partition_point(|w| w.precedes(line));
        let end = line.insertion_guard_end();
        for w in raw[next..].iter().take_while(|w| w.span.start <= end) {
            if !line.precedes(w) {
                return Err(conflict(
                    line.position,
                    w.position,
                    line.span.start.max(w.span.start),
                ));
            }
        }
    }
    Ok(())
}
