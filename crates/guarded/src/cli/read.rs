use std::fmt::Write;
use std::ops::Range;
use std::path::{Path, PathBuf};

use identedit_common::path::PathValue;
use identedit_common::{Span, source_line_spans};
use serde::Serialize;

use super::address::{self, Addresses};
use super::{InputSource, Output};
use crate::anchor::{compute_line_hash, line_number};
use crate::discovery::{Change, Diff};
use crate::error::IdenteditError;
use crate::invalid;
use crate::nodes::Selection;
use crate::source::{BaseToken, SourceSnapshot};

mod nodes;

#[derive(Debug, clap::Args)]
pub struct Args {
    /// One or more source files. With --from-diff give at most one, required for bare hunks.
    #[arg(value_name = "FILE")]
    files: Vec<PathBuf>,
    /// Find possible locations in a failed diff (use - for stdin); never edit.
    #[arg(long, value_name = "PATH")]
    from_diff: Option<InputSource>,
    /// Only return the path and base, even for binary files.
    #[arg(long)]
    base_only: bool,
    /// Require a previously observed version of a single file.
    #[arg(long, value_name = "TOKEN")]
    base: Option<BaseToken>,
    /// Display one line or an inclusive page per file, e.g. 8, 8-15 or 8-.
    #[arg(long, value_name = "RANGE", value_parser = page)]
    lines: Option<Range<usize>>,
    /// Add LINE:HASH anchors; also show source for lists.
    #[arg(long)]
    show_anchors: bool,
    /// List syntax (--kind, --name or --lines) or JSON/TOML children. Use --json for references.
    #[arg(long)]
    list: bool,
    /// Exclude an exact kind from --list (repeatable).
    #[arg(long, value_name = "KIND", value_parser = address::kind)]
    exclude_kind: Vec<String>,
    /// Include source with N lines on each side of a structural match.
    #[arg(long, value_name = "N")]
    context: Option<usize>,
    #[command(flatten)]
    address: Addresses,
    /// Emit a files array. Copy file (a string or native path object) and base into a request.
    #[arg(long)]
    json: bool,
}

fn page(value: &str) -> Result<Range<usize>, String> {
    if let Some(start) = value.strip_suffix('-') {
        return Ok(line_number(start)?.get() - 1..usize::MAX);
    }
    let [first, last] = address::range(value, line_number, |n| n.get())?;
    Ok(first.get() - 1..last.get())
}

enum Read {
    Diff(InputSource, Option<PathBuf>),
    Bases(Vec<PathBuf>),
    Sources {
        files: Vec<PathBuf>,
        base: Option<BaseToken>,
        page: Range<usize>,
        anchors: bool,
        view: SourceView,
    },
}

enum SourceView {
    Lines,
    Nodes(nodes::Reader),
}

impl Args {
    pub(super) fn run(self) -> Result<Output, String> {
        let json = self.json;
        let read = self.prepare()?;
        Ok(match read.execute(json) {
            Ok(output) => output,
            Err(error) => Output::failure(error, json, false, Default::default()),
        })
    }

    fn prepare(self) -> Result<Read, String> {
        let Self {
            files,
            from_diff,
            base_only,
            base,
            lines,
            show_anchors,
            list,
            exclude_kind,
            context,
            address,
            json: _,
        } = self;
        if files.is_empty() && from_diff.is_none() {
            return Err("Supply at least one file".into());
        }
        if base.is_some() && files.len() != 1 {
            return Err("--base requires exactly one file".into());
        }
        let view = if list {
            SourceView::Nodes(nodes::Reader::new(
                address.inventory(exclude_kind, lines.is_some())?,
                context,
            ))
        } else {
            if !exclude_kind.is_empty() {
                return Err("--exclude-kind requires --list".into());
            }
            match address.single(base.is_some())? {
                Some(query) => {
                    SourceView::Nodes(nodes::Reader::new(Selection::One(query), context))
                }
                None if context.is_some() => {
                    return Err("--context requires a structural address or --list".into());
                }
                None => SourceView::Lines,
            }
        };
        if from_diff.is_some() || base_only {
            if !matches!(view, SourceView::Lines)
                || base.is_some()
                || lines.is_some()
                || show_anchors
            {
                return Err(
                    "--base-only and --from-diff do not accept other selectors, --base or paging"
                        .into(),
                );
            }
            return match from_diff {
                Some(_) if base_only => Err("Choose --base-only or --from-diff".into()),
                Some(_) if files.len() > 1 => Err("--from-diff accepts at most one file".into()),
                Some(source) => Ok(Read::Diff(source, files.into_iter().next())),
                None => Ok(Read::Bases(files)),
            };
        }
        Ok(Read::Sources {
            files,
            base,
            page: lines.unwrap_or(0..usize::MAX),
            anchors: show_anchors,
            view,
        })
    }
}

#[derive(Serialize)]
struct Response<'a> {
    files: Vec<ReadFile<'a>>,
}

#[derive(Serialize)]
struct ReadFile<'a> {
    file: PathValue,
    base: String,
    #[serde(flatten)]
    view: View<'a>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum View<'a> {
    Base {},
    Lines {
        total: usize,
        #[serde(flatten)]
        window: LineWindow,
    },
    Nodes {
        total: usize,
        view: &'static str,
        match_count: usize,
        displayed_count: usize,
        nodes: Vec<nodes::Hit>,
        windows: Vec<LineWindow>,
    },
    Changes {
        changes: Vec<Change<'a>>,
    },
}

#[derive(Serialize)]
struct LineWindow {
    first: Option<usize>,
    lines: Vec<String>,
    #[serde(skip_serializing_if = "Option::is_none")]
    anchors: Option<Vec<String>>,
}

impl Read {
    fn execute(self, json: bool) -> Result<Output, IdenteditError> {
        match self {
            Self::Diff(diff_input, file) => {
                let locate = |error| diff_input.context("--from-diff", error);
                let bytes = diff_input.read().map_err(locate)?;
                let input = std::str::from_utf8(&bytes)
                    .map_err(|_| locate(invalid("Expected a UTF-8 diff")))?;
                let diff = Diff::parse(input).map_err(locate)?;
                let file = diff.target(file.as_deref()).map_err(locate)?;
                let source = read_source(file)?;
                diff.check_headers(&source.binding).map_err(locate)?;
                let text = source.text().map_err(|e| e.at_file(&source.binding.file))?;
                let lines: Vec<_> = source_line_spans(text)
                    .map(|span| line_text(text, span))
                    .collect();
                let file = ReadFile {
                    file: source.binding.file.clone(),
                    base: source.base.to_string(),
                    view: View::Changes {
                        changes: diff.locate(&lines),
                    },
                };
                Ok(Response { files: vec![file] }.render(json))
            }
            Self::Bases(files) => read_files(files, json, |_| Ok(View::Base {})),
            Self::Sources {
                files,
                base,
                page,
                anchors,
                view,
            } => read_files(files, json, |source| {
                if let Some(base) = base {
                    source.check(base).map_err(|e| e.with_context("--base"))?;
                }
                if let SourceView::Nodes(reader) = &view {
                    return reader.read(source, &page, anchors);
                }
                let text = source.text()?;
                let mut window = LineWindow::new(anchors);
                let mut total = 0;
                for (index, span) in source_line_spans(text).enumerate() {
                    total += 1;
                    if page.contains(&index) {
                        window.push(text, span, index);
                    }
                }
                Ok(View::Lines { total, window })
            }),
        }
    }
}

fn read_source(path: &Path) -> Result<SourceSnapshot, IdenteditError> {
    SourceSnapshot::read(path).map_err(|e| e.at_file(path))
}

fn read_files(
    paths: Vec<PathBuf>,
    json: bool,
    view: impl Fn(&SourceSnapshot) -> Result<View<'static>, IdenteditError>,
) -> Result<Output, IdenteditError> {
    let mut files = Vec::with_capacity(paths.len());
    for path in paths {
        let source = read_source(&path)?;
        files.push(ReadFile {
            view: view(&source).map_err(|e| e.at_file(&path))?,
            file: source.binding.file,
            base: source.base.to_string(),
        });
    }
    Ok(Response { files }.render(json))
}

impl Response<'_> {
    fn render(self, json: bool) -> Output {
        if json {
            return Output::json("read", false, &self);
        }
        Output::text("read", false, self.text(), Ok(String::new()))
    }

    fn text(self) -> serde_json::Result<String> {
        let mut output = String::new();
        for file in self.files {
            write!(
                output,
                "# {} base={}",
                serde_json::to_string(&file.file)?,
                file.base
            )
            .unwrap();
            match file.view {
                View::Base {} => output.push('\n'),
                View::Lines { total, window } => {
                    writeln!(output, " total={total}").unwrap();
                    window.write_text(&mut output);
                }
                View::Changes { changes } => {
                    output.push('\n');
                    for change in changes {
                        change.write_text(&mut output);
                    }
                }
                View::Nodes {
                    total,
                    view,
                    match_count,
                    displayed_count,
                    nodes,
                    windows,
                } => {
                    writeln!(output, " total={total} view={view} match_count={match_count} displayed_count={displayed_count}").unwrap();
                    for hit in nodes {
                        hit.write_text(&mut output)?;
                    }
                    for window in windows {
                        window.write_text(&mut output);
                    }
                }
            }
        }
        Ok(output)
    }
}

fn line_text(text: &str, span: Span) -> &str {
    text[span.start..span.end].trim_end_matches(['\r', '\n'])
}

impl LineWindow {
    fn new(anchors: bool) -> Self {
        Self {
            first: None,
            lines: Vec::new(),
            anchors: anchors.then(Vec::new),
        }
    }

    fn push(&mut self, text: &str, span: Span, index: usize) {
        let line = line_text(text, span);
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
