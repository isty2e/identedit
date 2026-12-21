use std::fmt::Write;
use std::num::NonZeroUsize;
use std::ops::Range;
use std::path::PathBuf;

use clap::ValueEnum;
use serde::Serialize;

use crate::error::IdenteditError;
use crate::guarded::invalid;
use crate::guarded::source::SourceSnapshot;
use crate::handle::Span;
use crate::hashline::{compute_line_hash, source_line_spans};

mod nodes;

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Mode {
    /// Return numbered text and a base for the whole file.
    Line,
    /// List structural references or inspect a symbol, configuration path or observed node.
    Node,
    /// Return only the file and base, without decoding the bytes.
    Base,
}

#[derive(Debug, clap::Args)]
pub(in crate::cli) struct Args {
    #[arg(long, value_enum)]
    mode: Mode,
    /// First original line to display (one-based, per file).
    #[arg(long)]
    offset: Option<NonZeroUsize>,
    /// Limit the page to this many original lines per file.
    #[arg(long)]
    limit: Option<NonZeroUsize>,
    /// Include LINE:HASH anchors with the selected lines. Node lists also show source.
    #[arg(long)]
    anchors: bool,
    #[command(flatten)]
    nodes: nodes::Options,
    /// Emit each file with one base token and its selected view.
    #[arg(long)]
    json: bool,
    #[arg(required = true, value_name = "FILE")]
    files: Vec<PathBuf>,
}

#[derive(Serialize)]
struct Response {
    files: Vec<ReadFile>,
}

#[derive(Serialize)]
struct ReadFile {
    file: PathBuf,
    base: String,
    #[serde(flatten)]
    view: View,
}

#[derive(Serialize)]
#[serde(untagged)]
enum View {
    Base {},
    Lines(LineWindow),
    Nodes { nodes: Vec<nodes::Hit> },
}

#[derive(Serialize)]
struct LineWindow {
    total: usize,
    first: Option<usize>,
    lines: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchors: Option<Vec<String>>,
}

impl Args {
    pub(super) fn run(self) -> Result<String, IdenteditError> {
        if matches!(self.mode, Mode::Base)
            && (self.offset.is_some() || self.limit.is_some() || self.anchors)
        {
            return Err(invalid(
                "Base mode does not accept --offset, --limit or --anchors",
            ));
        }
        let start = self.offset.map_or(0, |n| n.get() - 1);
        let end = start.saturating_add(self.limit.map_or(usize::MAX, NonZeroUsize::get));
        let page = start..end;
        let nodes = self.nodes.prepare(self.mode, self.files.len())?;
        let mut files = Vec::new();
        for file in &self.files {
            let source = SourceSnapshot::read(file)?;
            let view = if let Some(reader) = &nodes {
                View::Nodes {
                    nodes: reader.read(&source, &page, self.anchors)?,
                }
            } else if matches!(self.mode, Mode::Base) {
                View::Base {}
            } else {
                View::Lines(LineWindow::page(source.text()?, &page, self.anchors))
            };
            files.push(ReadFile {
                file: source.binding.file,
                base: source.base.to_string(),
                view,
            });
        }
        if self.json {
            return serde_json::to_string(&Response { files })
                .map_err(|source| IdenteditError::ResponseSerialization { source });
        }
        let mut output = String::new();
        for file in files {
            writeln!(output, "# {} base={}", file.file.display(), file.base).unwrap();
            match file.view {
                View::Base {} => {}
                View::Lines(window) => window.write_text(&mut output),
                View::Nodes { nodes } => {
                    for hit in nodes {
                        hit.write_text(&mut output)?;
                    }
                }
            }
        }
        Ok(output)
    }
}

impl LineWindow {
    fn new(total: usize, anchors: bool) -> Self {
        Self {
            total,
            first: None,
            lines: Vec::new(),
            anchors: anchors.then(Vec::new),
        }
    }

    fn page(text: &str, page: &Range<usize>, anchors: bool) -> Self {
        let mut window = Self::new(0, anchors);
        for (index, span) in source_line_spans(text).enumerate() {
            window.total += 1;
            if page.contains(&index) {
                window.push(text, span, index);
            }
        }
        window
    }

    fn push(&mut self, text: &str, span: Span, index: usize) {
        let line = text[span.start..span.end].trim_end_matches(['\r', '\n']);
        let number = index + 1;
        self.first.get_or_insert(number);
        if let Some(anchors) = &mut self.anchors {
            anchors.push(format!("{number}:{}", compute_line_hash(line)));
        }
        self.lines.push(line.to_owned());
    }

    fn write_text(self, output: &mut String) {
        if let Some(first) = self.first {
            for (i, line) in self.lines.iter().enumerate() {
                if let Some(anchors) = &self.anchors {
                    writeln!(output, "{}|{line}", anchors[i]).unwrap();
                } else {
                    writeln!(output, "{}|{line}", first + i).unwrap();
                }
            }
        }
    }
}
