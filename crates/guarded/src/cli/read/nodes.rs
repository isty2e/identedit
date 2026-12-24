use std::fmt::Write;
use std::ops::Range;

use super::{LineWindow, View};
use crate::error::IdenteditError;
use crate::nodes::{Header, ReadNodes, Selection, line_range};
use crate::source::{BaseToken, SourceSnapshot};
use identedit_common::Span;
use identedit_common::provider::ProviderRegistry;
use identedit_common::source_line_spans;
use serde::Serialize;

pub(super) struct Reader {
    registry: ProviderRegistry,
    selection: Selection,
    context: Option<usize>,
}

#[derive(Serialize)]
pub(super) struct Hit {
    #[serde(flatten)]
    header: Header,
    windows: Vec<LineWindow>,
}

impl Reader {
    pub(super) fn new(selection: Selection, context: Option<usize>) -> Self {
        Self {
            registry: ProviderRegistry::default(),
            selection,
            context,
        }
    }

    pub(super) fn read(
        &self,
        source: &SourceSnapshot,
        page: &Range<usize>,
        anchors: bool,
        base: Option<BaseToken>,
    ) -> Result<View<'static>, IdenteditError> {
        let ReadNodes { text, nodes } = self.selection.read(source, &self.registry, base)?;
        let inventory = matches!(self.selection, Selection::Inventory { .. });
        let paged = *page != (0..usize::MAX);
        let show_source = !inventory || self.context.is_some() || anchors;
        let lines: Vec<_> = source_line_spans(text).collect();
        let match_count = inventory.then_some(nodes.len());
        let line_start = |index| {
            lines
                .get(index)
                .map_or(text.len(), |line: &Span| line.start)
        };
        let bytes = line_start(page.start)..line_start(page.end);
        let on_page = |span: &Span| {
            if span.start == span.end {
                // Assign a gap to the line containing the next byte. At EOF
                // use the final line, or the first page of an empty file.
                return bytes.contains(&span.start)
                    || (span.start == text.len() && page.contains(&lines.len().saturating_sub(1)));
            }
            span.start < bytes.end && bytes.start < span.end
        };
        let mut hits = Vec::new();
        for node in nodes {
            // Context can overlap the page even when the occurrence does not.
            if inventory && paged && !node.reference.spans.iter().any(on_page) {
                continue;
            }
            let windows = if show_source {
                let rows = node
                    .reference
                    .spans
                    .iter()
                    .map(|span| line_range(&lines, span));
                context_ranges(rows, page, self.context.unwrap_or(0), lines.len())
                    .into_iter()
                    .map(|range| {
                        let mut window = LineWindow::new(anchors);
                        for index in range {
                            window.push(text, lines[index], index);
                        }
                        window
                    })
                    .collect()
            } else {
                Vec::new()
            };
            hits.push(Hit {
                header: Header::new(node, &lines),
                windows,
            });
        }
        Ok(View::Nodes {
            total: lines.len(),
            match_count,
            nodes: hits,
        })
    }
}

fn context_ranges(
    rows: impl Iterator<Item = Range<usize>>,
    page: &Range<usize>,
    context: usize,
    total: usize,
) -> Vec<Range<usize>> {
    let mut windows: Vec<Range<usize>> = Vec::new();
    for range in rows {
        let start = range.start.saturating_sub(context).max(page.start);
        let stop = range.end.saturating_add(context).min(page.end).min(total);
        if start >= stop {
            continue;
        }
        if let Some(previous) = windows.last_mut()
            && start <= previous.end
        {
            previous.end = previous.end.max(stop);
        } else {
            windows.push(start..stop);
        }
    }
    windows
}

impl Hit {
    pub(super) fn write_text(self, output: &mut String) -> serde_json::Result<()> {
        let node = serde_json::to_string(&self.header)?;
        writeln!(output, "# node {node}").unwrap();
        for window in self.windows {
            window.write_text(output);
        }
        Ok(())
    }
}
