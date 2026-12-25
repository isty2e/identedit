use identedit_common::path::PathValue;
use std::fmt::Write;
use std::num::NonZeroUsize;
use std::path::Path;

use serde::Serialize;

use crate::error::IdenteditError;
use crate::invalid;
use crate::request::{Operation, Target};
use crate::source::Binding;

mod parse;
#[cfg(test)]
mod tests;

pub(crate) struct Diff<'a> {
    sections: Vec<Option<&'a Path>>,
    blocks: Vec<Block<'a>>,
}

struct Block<'a> {
    source_hunk_index: usize,
    block_index: usize,
    left: Vec<&'a str>,
    removed: Vec<&'a str>,
    added: Vec<&'a str>,
    right: Vec<&'a str>,
}

impl<'a> Diff<'a> {
    pub(crate) fn target(&self, explicit: Option<&'a Path>) -> Result<&'a Path, IdenteditError> {
        explicit
            .or_else(|| self.sections.first().copied().flatten())
            .ok_or_else(|| invalid("Supply FILE for a diff starting with bare hunks"))
    }

    pub(crate) fn check_headers(&self, target: &Binding) -> Result<(), IdenteditError> {
        let file = &target.file;
        for path in self.sections.iter().flatten() {
            if path.as_os_str() == file.as_os_str() {
                continue;
            }
            let header = Binding::resolve(path).map_err(|e| {
                let hint = if path.is_relative() {
                    format!(
                        "For target {file}, check the diff header relative to the working directory"
                    )
                } else {
                    format!("For target {file}, check the diff header")
                };
                e.with_path_context(&hint, path)
            })?;
            if !target.same_location(&header) {
                return Err(invalid(format!(
                    "Diff header {} does not match {file}; supply a diff for one file",
                    PathValue(path),
                )));
            }
        }
        Ok(())
    }

    pub(crate) fn locate(self, lines: &'a [&'a str]) -> Vec<Change<'a>> {
        self.blocks.into_iter().map(|b| b.locate(lines)).collect()
    }
}

#[derive(Serialize)]
pub(crate) struct Change<'a> {
    source_hunk_index: usize,
    block_index: usize,
    removed: Vec<&'a str>,
    added: Vec<&'a str>,
    #[serde(flatten)]
    handoff: Handoff,
    candidates: Vec<Candidate<'a>>,
}

#[derive(Serialize)]
#[serde(untagged)]
enum Handoff {
    Edit { op: Operation },
    Missing { reason: &'static str },
}

#[derive(Serialize)]
struct Candidate<'a> {
    target: Location,
    context: &'static str,
    before: &'a [&'a str],
    after: &'a [&'a str],
}

#[derive(Clone, Copy, Serialize)]
#[serde(into = "Target")]
enum Location {
    // Zero-based half-open range or number of rows before the gap.
    Range(usize, usize),
    Before(usize),
    After(usize),
}

impl Location {
    fn rows(self) -> std::ops::Range<usize> {
        match self {
            Self::Range(start, end) => start..end,
            Self::Before(gap) | Self::After(gap) => gap..gap,
        }
    }

    fn operation(self, added: &[&str]) -> Operation {
        let text = || added.join("\n");
        match self {
            Self::Range(..) if added.is_empty() => Operation::Delete {},
            Self::Range(..) => Operation::Replace { text: text() },
            Self::Before(_) => Operation::InsertBefore { text: text() },
            Self::After(_) => Operation::InsertAfter { text: text() },
        }
    }
}

impl From<Location> for Target {
    fn from(location: Location) -> Self {
        let lines = match location {
            Location::Range(start, end) => [start + 1, end],
            Location::Before(gap) => [gap + 1; 2],
            Location::After(gap) => [gap; 2],
        };
        Target::Lines(lines.map(|n| NonZeroUsize::new(n).unwrap()))
    }
}

impl<'a> Block<'a> {
    fn locate(self, lines: &'a [&'a str]) -> Change<'a> {
        let contextual = !self.left.is_empty() || !self.right.is_empty();
        let insertion = self.removed.is_empty();
        let mut candidates = Vec::new();
        let mut record = |target: Location, agreement| {
            let rows = target.rows();
            candidates.push(Candidate {
                target,
                context: match agreement {
                    None => "none",
                    Some(true) => "matches",
                    Some(false) => "differs",
                },
                before: &lines[rows.start.saturating_sub(2)..rows.start],
                after: &lines[rows.end..(rows.end + 2).min(lines.len())],
            });
        };

        // Full-context hits are a sorted subset of the removed-row hits.
        // Compare long context once per search, not once per candidate.
        let aligned = if contextual {
            let pattern = [self.left.as_slice(), &self.removed, &self.right].concat();
            find_overlapping_sequences(lines, &pattern)
        } else {
            Vec::new()
        };
        let mut aligned = aligned
            .into_iter()
            .map(|start| start + self.left.len())
            .peekable();
        if insertion {
            for gap in aligned {
                let target = if self.left.is_empty() {
                    Location::Before(gap)
                } else {
                    Location::After(gap)
                };
                record(target, Some(true));
            }
        } else {
            for start in find_overlapping_sequences(lines, &self.removed) {
                let end = start + self.removed.len();
                let agreement = contextual.then(|| aligned.next_if_eq(&start).is_some());
                record(Location::Range(start, end), agreement);
            }
        }

        let handoff = match candidates.first() {
            // Every hit for the block uses the same operation, including its insertion side.
            Some(hit) => Handoff::Edit {
                op: hit.target.operation(&self.added),
            },
            None if insertion && !contextual => Handoff::Missing {
                reason: "no_context",
            },
            None => Handoff::Missing {
                reason: "not_found",
            },
        };
        Change {
            source_hunk_index: self.source_hunk_index,
            block_index: self.block_index,
            removed: self.removed,
            added: self.added,
            handoff,
            candidates,
        }
    }
}

impl Change<'_> {
    pub(crate) fn write_text(&self, out: &mut String) {
        writeln!(
            out,
            "Hunk {}, block {}: {} candidate{}",
            self.source_hunk_index,
            self.block_index,
            self.candidates.len(),
            if self.candidates.len() == 1 { "" } else { "s" }
        )
        .unwrap();
        for (sign, rows) in [('-', &self.removed), ('+', &self.added)] {
            for row in rows {
                write!(out, "{sign}").unwrap();
                write_row(out, row);
            }
        }
        if let Handoff::Missing { reason } = self.handoff {
            writeln!(out, "  {reason}").unwrap();
        }
        for hit in &self.candidates {
            match hit.target {
                Location::Before(gap) => write!(out, "  before line {}", gap + 1),
                Location::After(gap) => write!(out, "  after line {gap}"),
                Location::Range(start, end) if start + 1 == end => write!(out, "  line {end}"),
                Location::Range(start, end) => write!(out, "  lines {}–{end}", start + 1),
            }
            .unwrap();
            writeln!(out, " (context: {})", hit.context).unwrap();
            let range = hit.target.rows();
            for (offset, rows) in [
                (range.start - hit.before.len(), hit.before),
                (range.end, hit.after),
            ] {
                for (i, row) in rows.iter().enumerate() {
                    write!(out, "{}|", offset + i + 1).unwrap();
                    write_row(out, row);
                }
            }
        }
    }
}

fn write_row(out: &mut String, row: &str) {
    if let Some(text) = row.strip_prefix('\u{feff}') {
        out.push_str("[BOM]");
        out.push_str(text);
    } else {
        out.push_str(row);
    }
    out.push('\n');
}

/// Zero-based starts of all exact, possibly overlapping matches in source order.
/// An empty pattern supplies no search evidence.
pub fn find_overlapping_sequences(source: &[&str], pattern: &[&str]) -> Vec<usize> {
    if pattern.is_empty() || source.len() < pattern.len() {
        return Vec::new();
    }

    let prefix = build_prefix_table(pattern);
    let mut matches = Vec::new();
    let mut matched = 0usize;

    for (index, line) in source.iter().enumerate() {
        while matched > 0 && pattern[matched] != *line {
            matched = prefix[matched - 1];
        }
        if pattern[matched] == *line {
            matched += 1;
        }
        if matched == pattern.len() {
            matches.push(index + 1 - pattern.len());
            matched = prefix[matched - 1];
        }
    }

    matches
}

fn build_prefix_table(pattern: &[&str]) -> Vec<usize> {
    let mut prefix = vec![0usize; pattern.len()];
    let mut matched = 0usize;

    for index in 1..pattern.len() {
        while matched > 0 && pattern[index] != pattern[matched] {
            matched = prefix[matched - 1];
        }
        if pattern[index] == pattern[matched] {
            matched += 1;
            prefix[index] = matched;
        }
    }

    prefix
}
