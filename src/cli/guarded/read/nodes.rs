use std::fmt::Write;
use std::ops::Range;
use std::path::PathBuf;

use glob::Pattern;
use serde::Serialize;

use super::{LineWindow, Mode};
use crate::cli::guarded::read_input;
use crate::error::IdenteditError;
use crate::guarded::invalid;
use crate::guarded::nodes::{Node, NodeRef, ReadNodes, Selection};
use crate::guarded::source::{BaseToken, SourceSnapshot};
use crate::handle::Span;
use crate::hashline::source_line_spans;
use crate::provider::ProviderRegistry;

#[derive(Debug, clap::Args)]
pub(super) struct Options {
    /// Filter the node list by syntax kind or configuration role (root, member, element).
    #[arg(long)]
    kind: Option<String>,
    /// Filter named nodes by glob.
    #[arg(long, value_name = "GLOB")]
    name: Option<Pattern>,
    /// Inspect one code symbol per file, by local or qualified name.
    #[arg(long, conflicts_with_all = ["kind", "name"])]
    symbol: Option<String>,
    /// Require this file version for a node read.
    #[arg(long)]
    base: Option<BaseToken>,
    /// Inspect a complete node reference from a JSON file or '-' (stdin).
    #[arg(long, requires = "base", conflicts_with_all = ["kind", "name", "symbol"], value_name = "PATH")]
    reference: Option<PathBuf>,
    /// Include node source with N lines on each side. Lists omit source by default.
    #[arg(long, value_name = "N")]
    context: Option<usize>,
}

pub(super) struct Reader {
    registry: ProviderRegistry,
    selection: Selection,
    base: Option<BaseToken>,
    context: Option<usize>,
}

impl Options {
    pub(super) fn prepare(
        self,
        mode: Mode,
        files: usize,
    ) -> Result<Option<Reader>, IdenteditError> {
        if !matches!(mode, Mode::Node) {
            if self.kind.is_some()
                || self.name.is_some()
                || self.symbol.is_some()
                || self.base.is_some()
                || self.reference.is_some()
                || self.context.is_some()
            {
                return Err(invalid("Node options require --mode node"));
            }
            return Ok(None);
        }
        if self.base.is_some() && files != 1 {
            return Err(invalid("--base requires exactly one file"));
        }
        let selection = if let Some(path) = self.reference {
            Selection::Reference(NodeRef::decode(&read_input(&path)?)?)
        } else if let Some(symbol) = self.symbol {
            let symbol = symbol.trim();
            if symbol.is_empty() {
                return Err(invalid("--symbol must not be empty"));
            }
            Selection::Symbol(symbol.to_owned())
        } else {
            if self.kind.as_deref().is_some_and(|k| k.trim().is_empty()) {
                return Err(invalid("--kind must not be empty"));
            }
            Selection::Inventory {
                kind: self.kind,
                name: self.name,
            }
        };
        Ok(Some(Reader {
            registry: ProviderRegistry::default(),
            selection,
            base: self.base,
            context: self.context,
        }))
    }
}

#[derive(Serialize)]
pub(super) struct Hit {
    #[serde(flatten)]
    node: Node,
    windows: Vec<LineWindow>,
}

impl Reader {
    pub(super) fn read(
        &self,
        source: &SourceSnapshot,
        page: &Range<usize>,
        anchors: bool,
    ) -> Result<Vec<Hit>, IdenteditError> {
        let ReadNodes { text, nodes } = self.selection.read(source, &self.registry, self.base)?;
        let inventory = matches!(self.selection, Selection::Inventory { .. });
        let paged = *page != (0..usize::MAX);
        let show_source = !inventory || self.context.is_some() || anchors;
        let lines: Vec<_> = if paged || show_source {
            source_line_spans(text).collect()
        } else {
            Vec::new()
        };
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
            if !show_source {
                hits.push(Hit {
                    node,
                    windows: Vec::new(),
                });
                continue;
            }
            let ranges = context_ranges(
                &lines,
                &node.reference.spans,
                page,
                self.context.unwrap_or(0),
            );
            let windows = ranges
                .into_iter()
                .map(|range| {
                    let mut window = LineWindow::new(lines.len(), anchors);
                    for index in range {
                        window.push(text, lines[index], index);
                    }
                    window
                })
                .collect();
            hits.push(Hit { node, windows });
        }
        Ok(hits)
    }
}

fn context_ranges(
    lines: &[Span],
    spans: &[Span],
    page: &Range<usize>,
    context: usize,
) -> Vec<Range<usize>> {
    let mut windows: Vec<Range<usize>> = Vec::new();
    for span in spans {
        let first = lines.partition_point(|line| line.end <= span.start);
        let end = lines.partition_point(|line| line.start < span.end);
        let start = first.saturating_sub(context).max(page.start);
        let stop = end.saturating_add(context).min(page.end).min(lines.len());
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
    pub(super) fn write_text(self, output: &mut String) -> Result<(), IdenteditError> {
        let node = serde_json::to_string(&self.node)
            .map_err(|source| IdenteditError::ResponseSerialization { source })?;
        writeln!(output, "# node {node}").unwrap();
        for window in self.windows {
            window.write_text(output);
        }
        Ok(())
    }
}
