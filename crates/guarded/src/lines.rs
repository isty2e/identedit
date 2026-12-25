use std::borrow::Cow;

use crate::anchor::compute_line_hash;
use crate::error::IdenteditError;
use identedit_common::Span;
use identedit_common::source_line_spans;

use super::compose::{Fragments, ResolvedWrite, conflict};
use super::invalid;
use super::plan::Role;
use super::request::{EditPosition, LineEdit, LineGap, LineRange};

struct Claim {
    // Half-open ranges between original line boundaries. An insertion occupies one gap.
    rows: std::ops::Range<usize>,
    position: EditPosition,
    write: Write,
}

enum Write {
    Replace(String),
    Delete(Role),
    Insert(String),
    Paste,
}

impl Claim {
    fn conflicts(&self, next: &Self) -> bool {
        self.rows.end > next.rows.start
            || (self.rows.end == next.rows.start && (self.rows.is_empty() || next.rows.is_empty()))
    }
}

struct Survivor<'a> {
    ending: &'a str,
    blank: bool,
}

pub(super) struct Lines<'a> {
    text: &'a str,
    spans: Vec<Span>,
    claims: Vec<Claim>,
}

impl<'a> Lines<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            spans: source_line_spans(text).collect(),
            claims: Vec::new(),
        }
    }

    fn content(&self, index: usize) -> &'a str {
        let span = self.spans[index];
        self.text[span.start..span.end].trim_end_matches(['\r', '\n'])
    }

    fn resolve(
        &self,
        target: &LineRange,
        role: &str,
    ) -> Result<std::ops::Range<usize>, IdenteditError> {
        let [first, last] = target.endpoints();
        if last > self.spans.len() {
            return Err(invalid(format!(
                "{role}Line {last} is outside the file ({} lines). Read the numbered lines again and confirm the range",
                self.spans.len()
            )));
        }
        if let LineRange::Anchors(anchors) = target {
            for anchor in anchors {
                if compute_line_hash(self.content(anchor.line() - 1)) != *anchor.hash() {
                    return Err(invalid(format!(
                        "{role}Anchor {anchor} does not match the original line. Use read --show-anchors and confirm the target before taking fresh anchors"
                    )));
                }
            }
        }
        Ok(first - 1..last)
    }

    fn gap(&self, gap: LineGap) -> Result<usize, IdenteditError> {
        Ok(match gap {
            LineGap::Boundary(edge) => edge.offset(0, self.spans.len()),
            LineGap::At(lines, edge) => {
                let row = self.resolve(&lines, "Insertion point: ")?;
                edge.offset(row.start, row.end)
            }
        })
    }

    fn offset(&self, row: usize) -> usize {
        self.spans.get(row).map_or(self.text.len(), |s| s.start)
    }

    pub(super) fn byte_gap(&self, gap: LineGap) -> Result<usize, IdenteditError> {
        Ok(self.offset(self.gap(gap)?))
    }

    pub(super) fn claim(
        &mut self,
        edit: LineEdit,
        position: EditPosition,
        fragments: &mut Fragments<'a>,
    ) -> Result<(), IdenteditError> {
        let at = |gap| self.gap(gap).map(|i| i..i);
        let (rows, write) = match edit {
            LineEdit::Replace(lines, text) => (self.resolve(&lines, "")?, Write::Replace(text)),
            LineEdit::Delete(lines) => (self.resolve(&lines, "")?, Write::Delete(Role::Edit)),
            LineEdit::Cut(lines) => {
                let rows = self.resolve(&lines, "Move source: ")?;
                // Exclude the last terminator and any separator the deletion may consume.
                let block = &self.text[self.offset(rows.start)..self.content_end(rows.end - 1)];
                fragments.insert(position, block);
                (rows, Write::Delete(Role::Source))
            }
            LineEdit::Insert(gap, text) => (at(gap)?, Write::Insert(text)),
            LineEdit::Paste(gap) => (at(gap)?, Write::Paste),
        };
        self.claims.push(Claim {
            rows,
            position,
            write,
        });
        Ok(())
    }

    fn content_end(&self, index: usize) -> usize {
        self.spans[index].start + self.content(index).len()
    }

    fn ending(&self, index: usize) -> &'a str {
        &self.text[self.content_end(index)..self.spans[index].end]
    }

    pub(super) fn compose(
        mut self,
        fragments: &Fragments<'_>,
    ) -> Result<Vec<ResolvedWrite<(Role, String)>>, IdenteditError> {
        let mut claims = std::mem::take(&mut self.claims);
        claims.sort_unstable_by_key(|claim| (claim.rows.start, claim.position));
        for pair in claims.windows(2) {
            if pair[0].conflicts(&pair[1]) {
                return Err(conflict(
                    pair[0].position,
                    pair[1].position,
                    self.offset(pair[1].rows.start),
                    pair[0].rows.is_empty() && pair[1].rows.is_empty(),
                ));
            }
        }

        let suffix = self.unterminated_suffix(&claims);
        let mut previous = None;
        let mut next = 0;
        let mut splices = Vec::with_capacity(claims.len());
        for Claim {
            rows,
            position,
            write,
        } in claims
        {
            let first = rows.start;
            let offset = self.offset(first);
            let mut span = offset..offset;
            if next < first {
                previous = Some(Survivor {
                    ending: self.ending(first - 1),
                    blank: self.content(first - 1).is_empty(),
                });
            }
            next = rows.end;
            let mut logical_end = None;
            let (role, text) = match write {
                Write::Replace(text) => {
                    let last = rows.end - 1;
                    span.end = self.content_end(last);
                    logical_end = Some(self.spans[last].end);
                    let fallback = previous.as_ref().map_or("\n", |line| line.ending);
                    let separator = match self.ending(first) {
                        "" => fallback,
                        ending => ending,
                    };
                    let mut replacement = normalize_breaks(text.into(), separator);
                    let ending = self.ending(last);
                    let blank = replacement.is_empty() || replacement.ends_with(['\r', '\n']);
                    if blank && ending.is_empty() {
                        replacement.push_str(if replacement.is_empty() {
                            fallback
                        } else {
                            separator
                        });
                    }
                    previous = Some(Survivor { ending, blank });
                    (Role::Edit, replacement)
                }
                Write::Delete(role) => {
                    span.end = self.spans[rows.end - 1].end;
                    // Keep a blank survivor's terminator: without it that row disappears.
                    if first == suffix
                        && let Some(Survivor {
                            ending,
                            blank: false,
                        }) = &previous
                    {
                        span.start -= ending.len();
                    }
                    (role, String::new())
                }
                Write::Insert(text) => (Role::Edit, self.insert_lines(first, text.into())),
                Write::Paste => (
                    Role::Destination,
                    self.insert_lines(first, fragments[&position].into()),
                ),
            };
            splices.push(ResolvedWrite {
                span,
                replacement: (role, text),
                position,
                logical_end,
            });
        }
        self.separate_breaks(&mut splices);
        Ok(splices)
    }

    fn insert_lines(&self, gap: usize, text: Cow<'_, str>) -> String {
        let left = gap.saturating_sub(1);
        let separator = if self.spans.is_empty() {
            "\n"
        } else {
            match self.ending(left) {
                "" => left.checked_sub(1).map_or("\n", |i| self.ending(i)),
                ending => ending,
            }
        };
        let unterminated = gap == self.spans.len() && !self.text.ends_with(['\r', '\n']);
        let mut payload = normalize_breaks(text, separator);
        if !unterminated || payload.is_empty() || payload.ends_with(['\r', '\n']) {
            payload.push_str(separator);
        }
        if unterminated && gap > 0 {
            payload.insert_str(0, separator);
        }
        payload
    }

    fn unterminated_suffix(&self, claims: &[Claim]) -> usize {
        let mut start = self.spans.len();
        if !self.text.ends_with(['\r', '\n']) {
            for claim in claims.iter().rev() {
                if claim.rows.end != start || !matches!(claim.write, Write::Delete(_)) {
                    break;
                }
                start = claim.rows.start;
            }
        }
        start
    }

    // CRLF is one break inside a fragment. Across fragments it would swallow a row.
    fn separate_breaks(&self, splices: &mut [ResolvedWrite<(Role, String)>]) {
        let mut edits = splices.iter_mut().peekable();
        let mut cursor = 0;
        let mut ends_cr = false;
        while let Some(edit) = edits.next() {
            if cursor < edit.span.start {
                ends_cr = self.text[..edit.span.start].ends_with('\r');
            }
            let (_, text) = &mut edit.replacement;
            if ends_cr && text.starts_with('\n') {
                text.insert(0, '\r');
            }
            if !text.is_empty() {
                ends_cr = text.ends_with('\r');
            }
            cursor = edit.span.end;
            let next = edits.peek().map_or(self.text.len(), |e| e.span.start);
            if ends_cr && self.text[cursor..next].starts_with('\n') {
                text.push('\r');
            }
        }
    }
}

fn normalize_breaks(text: Cow<'_, str>, separator: &str) -> String {
    if !text.contains(['\r', '\n']) {
        return text.into_owned();
    }
    let mut output = String::with_capacity(text.len());
    for span in source_line_spans(&text) {
        let line = &text[span.start..span.end];
        let content = line.trim_end_matches(['\r', '\n']);
        output.push_str(content);
        if content.len() < line.len() {
            output.push_str(separator);
        }
    }
    output
}
