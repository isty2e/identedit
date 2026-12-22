use std::fmt::Write;
use std::ops::Range;

use glob::Pattern;
use serde::Serialize;

use super::{LineWindow, Mode};
use crate::cli::InputSource;
use crate::error::IdenteditError;
use crate::invalid;
use crate::nodes::{Address, ConfigPath, Node, NodeRef, ReadNodes, Selection};
use crate::source::{BaseToken, SourceSnapshot};
use identedit_common::Span;
use identedit_common::provider::ProviderRegistry;
use identedit_common::source_line_spans;

#[derive(Debug, clap::Args)]
#[group(id = "node_options", multiple = true)]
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
    /// Inspect a configuration entry by path (e.g. services[0].name) or [] for the root.
    #[arg(long, value_name = "PATH", conflicts_with_all = ["kind", "name", "reference", "symbol"])]
    config_path: Option<String>,
    /// Select a YAML document by zero-based index in each file.
    #[arg(long, requires = "config_path", value_name = "N")]
    document_index: Option<usize>,
    /// Require this file version for a node read.
    #[arg(long)]
    base: Option<BaseToken>,
    /// Inspect a complete node reference from a JSON file or '-' (stdin).
    #[arg(long, requires = "base", conflicts_with_all = ["kind", "name", "symbol"], value_name = "PATH")]
    reference: Option<InputSource>,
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
                || self.config_path.is_some()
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
        let selection = if let Some(source) = self.reference {
            Selection::One(Address::Reference(NodeRef::decode(&source.read()?)?))
        } else if let Some(symbol) = self.symbol {
            Selection::One(Address::symbol(&symbol)?)
        } else if let Some(path) = self.config_path {
            Selection::One(Address::ConfigPath(ConfigPath::parse(
                &path,
                self.document_index,
            )?))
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
    header: Header,
    windows: Vec<LineWindow>,
}

#[derive(Serialize)]
struct Header {
    #[serde(flatten)]
    node: Node,
    #[serde(skip_serializing_if = "Option::is_none")]
    covering_lines: Option<[usize; 2]>,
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
        let lines: Vec<_> =
            if paged || show_source || nodes.iter().any(|n| n.reference.has_code_bytes()) {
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
            let mut rows = node
                .reference
                .spans
                .iter()
                .map(|span| {
                    let first = lines.partition_point(|line| line.end <= span.start);
                    let end = lines.partition_point(|line| line.start < span.end);
                    first..end
                })
                .peekable();
            let covering_lines = node.reference.has_code_bytes().then(|| {
                let range = rows.peek().unwrap();
                [range.start + 1, range.end]
            });
            let windows = if show_source {
                context_ranges(rows, page, self.context.unwrap_or(0), lines.len())
                    .into_iter()
                    .map(|range| {
                        let mut window = LineWindow::new(lines.len(), anchors);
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
                header: Header {
                    node,
                    covering_lines,
                },
                windows,
            });
        }
        Ok(hits)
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
    pub(super) fn write_text(self, output: &mut String) -> Result<(), IdenteditError> {
        let node = serde_json::to_string(&self.header)
            .map_err(|source| IdenteditError::ResponseSerialization { source })?;
        writeln!(output, "# node {node}").unwrap();
        for window in self.windows {
            window.write_text(output);
        }
        Ok(())
    }
}
