use std::fmt::Write;
use std::num::NonZeroUsize;
use std::path::PathBuf;

use clap::ValueEnum;
use serde::Serialize;

use crate::error::IdenteditError;
use crate::guarded::source::SourceSnapshot;
use crate::hashline::{compute_line_hash, source_line_spans};

#[derive(Debug, Clone, Copy, ValueEnum)]
enum Mode {
    /// Return numbered text and a base for the whole file.
    Line,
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
    /// Maximum number of lines per file.
    #[arg(long)]
    limit: Option<NonZeroUsize>,
    /// Include LINE:HASH anchors alongside the selected lines.
    #[arg(long)]
    anchors: bool,
    /// Emit files with a base token and, in line mode, first, total and lines.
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
    window: Option<LineWindow>,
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
    pub(super) fn run(&self) -> Result<String, IdenteditError> {
        if matches!(self.mode, Mode::Base)
            && (self.offset.is_some() || self.limit.is_some() || self.anchors)
        {
            return Err(IdenteditError::InvalidRequest {
                message: "Only line mode accepts --offset, --limit and --anchors".into(),
            });
        }
        let mut files = Vec::new();
        for file in &self.files {
            let source = SourceSnapshot::read(file)?;
            let window = match self.mode {
                Mode::Base => None,
                Mode::Line => Some(self.window(source.text()?)),
            };
            files.push(ReadFile {
                file: source.binding.file,
                base: source.base.to_string(),
                window,
            });
        }
        if self.json {
            return serde_json::to_string(&Response { files })
                .map_err(|source| IdenteditError::ResponseSerialization { source });
        }
        let mut output = String::new();
        for file in files {
            writeln!(output, "# {} base={}", file.file.display(), file.base).unwrap();
            if let Some(window) = file.window {
                window.write_text(&mut output);
            }
        }
        Ok(output)
    }

    fn window(&self, text: &str) -> LineWindow {
        let start = self.offset.map_or(0, |n| n.get() - 1);
        let limit = self.limit.map_or(usize::MAX, NonZeroUsize::get);
        let mut window = LineWindow {
            total: 0,
            first: None,
            lines: Vec::new(),
            anchors: self.anchors.then(Vec::new),
        };
        for (index, span) in source_line_spans(text).enumerate() {
            window.total += 1;
            if index < start || window.lines.len() == limit {
                continue;
            }
            let line = text[span.start..span.end].trim_end_matches(['\r', '\n']);
            let number = index + 1;
            window.first.get_or_insert(number);
            if let Some(anchors) = &mut window.anchors {
                anchors.push(format!("{number}:{}", compute_line_hash(line)));
            }
            window.lines.push(line.to_owned());
        }
        window
    }
}

impl LineWindow {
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
