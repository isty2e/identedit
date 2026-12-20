use crate::error::IdenteditError;
use crate::handle::Span;
use crate::hashline::{compute_line_hash, source_line_spans};

use super::invalid;
use super::plan::{Origin, Role, Splice};
use super::request::{Edge, LineRange, TextEdit};

struct Claim {
    // Half-open ranges between original line boundaries. An insertion occupies one gap.
    rows: std::ops::Range<usize>,
    index: usize,
    origin: Origin,
    write: Write,
}

enum Write {
    Replace(String),
    Delete,
    InsertLines(String),
    InsertLiteral(String),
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
}

impl<'a> Lines<'a> {
    pub(super) fn new(text: &'a str) -> Self {
        Self {
            text,
            spans: source_line_spans(text).collect(),
        }
    }

    fn content(&self, index: usize) -> &'a str {
        let span = self.spans[index];
        self.text[span.start..span.end].trim_end_matches(['\r', '\n'])
    }

    fn resolve(&self, target: &LineRange) -> Result<std::ops::Range<usize>, IdenteditError> {
        let [first, last] = target.endpoints();
        if last > self.spans.len() {
            return Err(invalid(format!("Line {last} is outside the file")));
        }
        if let LineRange::Anchors(anchors) = target {
            for anchor in anchors {
                if compute_line_hash(self.content(anchor.line() - 1)) != *anchor.hash() {
                    return Err(invalid(format!(
                        "Anchor {anchor} does not match the original line"
                    )));
                }
            }
        }
        Ok(first - 1..last)
    }

    fn claim(&self, edit: TextEdit, index: usize, origin: Origin) -> Result<Claim, IdenteditError> {
        let resolve = |lines: &LineRange| {
            self.resolve(lines)
                .map_err(|e| e.with_origins([origin.clone()]))
        };
        let (rows, write) = match edit {
            TextEdit::Replace(lines, text) => (resolve(&lines)?, Write::Replace(text)),
            TextEdit::Delete(lines) => (resolve(&lines)?, Write::Delete),
            TextEdit::InsertLines(lines, edge, text) => {
                let line = resolve(&lines)?;
                let gap = match edge {
                    Edge::Start => line.start,
                    Edge::End => line.end,
                };
                (gap..gap, Write::InsertLines(text))
            }
            TextEdit::InsertLiteral(edge, text) => {
                let gap = match edge {
                    Edge::Start => 0,
                    Edge::End => self.spans.len(),
                };
                (gap..gap, Write::InsertLiteral(text))
            }
        };
        Ok(Claim {
            rows,
            index,
            origin,
            write,
        })
    }

    fn content_end(&self, index: usize) -> usize {
        self.spans[index].start + self.content(index).len()
    }

    fn ending(&self, index: usize) -> &'a str {
        &self.text[self.content_end(index)..self.spans[index].end]
    }

    pub(super) fn compose(
        &self,
        edits: Vec<(Origin, TextEdit)>,
    ) -> Result<Vec<Splice>, IdenteditError> {
        let mut claims = edits
            .into_iter()
            .enumerate()
            .map(|(index, (origin, edit))| self.claim(edit, index, origin))
            .collect::<Result<Vec<_>, _>>()?;
        claims.sort_unstable_by_key(|claim| (claim.rows.start, claim.index));
        for pair in claims.windows(2) {
            if pair[0].conflicts(&pair[1]) {
                let mut conflict = [&pair[0], &pair[1]];
                conflict.sort_unstable_by_key(|claim| claim.index);
                return Err(invalid("Edits overlap or share an insertion boundary")
                    .with_origins(conflict.map(|claim| claim.origin.clone())));
            }
        }

        let suffix = self.unterminated_suffix(&claims);
        let mut previous = None;
        let mut next = 0;
        let mut splices = Vec::with_capacity(claims.len());
        let mut prefix = None;
        let mut tail = None;
        for Claim {
            rows,
            origin,
            write,
            ..
        } in claims
        {
            let first = rows.start;
            let offset = self.spans.get(first).map_or(self.text.len(), |s| s.start);
            let mut span = Span {
                start: offset,
                end: offset,
            };
            if next < first {
                previous = Some(Survivor {
                    ending: self.ending(first - 1),
                    blank: self.content(first - 1).is_empty(),
                });
            }
            next = rows.end;
            let replacement = match write {
                Write::Replace(text) => {
                    let last = rows.end - 1;
                    span.end = self.content_end(last);
                    let fallback = previous.as_ref().map_or("\n", |line| line.ending);
                    let separator = match self.ending(first) {
                        "" => fallback,
                        ending => ending,
                    };
                    let mut replacement = normalize_breaks(text, separator);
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
                    replacement
                }
                Write::Delete => {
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
                    String::new()
                }
                Write::InsertLines(text) => self.insert_lines(first, text),
                Write::InsertLiteral(replacement) => {
                    let splice = Splice {
                        span,
                        replacement,
                        origin,
                        role: Role::Edit,
                    };
                    if first == 0 {
                        prefix = Some(splice);
                    } else {
                        tail = Some(splice);
                    }
                    continue;
                }
            };
            splices.push(Splice {
                span,
                replacement,
                origin,
                role: Role::Edit,
            });
        }
        self.separate_breaks(&mut splices);
        if let Some(prefix) = prefix {
            splices.insert(0, prefix);
        }
        splices.extend(tail);
        Ok(splices)
    }

    fn insert_lines(&self, gap: usize, text: String) -> String {
        // A line target guarantees a nonempty source. Only its final line can lack an ending.
        let left = gap.saturating_sub(1);
        let separator = match self.ending(left) {
            "" => left.checked_sub(1).map_or("\n", |i| self.ending(i)),
            ending => ending,
        };
        let at_unterminated_end = gap == self.spans.len() && self.ending(left).is_empty();
        let mut payload = normalize_breaks(text, separator);
        if !at_unterminated_end || payload.ends_with(['\r', '\n']) {
            payload.push_str(separator);
        }
        if at_unterminated_end {
            payload.insert_str(0, separator);
        }
        payload
    }

    fn unterminated_suffix(&self, claims: &[Claim]) -> usize {
        let mut start = self.spans.len();
        if !self.text.ends_with(['\r', '\n']) {
            for claim in claims.iter().rev() {
                if claim.rows.end != start || !matches!(claim.write, Write::Delete) {
                    break;
                }
                start = claim.rows.start;
            }
        }
        start
    }

    // CRLF is one break inside a fragment. Across fragments it would swallow a row.
    fn separate_breaks(&self, splices: &mut [Splice]) {
        let mut edits = splices.iter_mut().peekable();
        let mut cursor = 0;
        let mut ends_cr = false;
        while let Some(edit) = edits.next() {
            if cursor < edit.span.start {
                ends_cr = self.text[..edit.span.start].ends_with('\r');
            }
            if ends_cr && edit.replacement.starts_with('\n') {
                edit.replacement.insert(0, '\r');
            }
            if !edit.replacement.is_empty() {
                ends_cr = edit.replacement.ends_with('\r');
            }
            cursor = edit.span.end;
            let next = edits.peek().map_or(self.text.len(), |e| e.span.start);
            if ends_cr && self.text[cursor..next].starts_with('\n') {
                edit.replacement.push('\r');
            }
        }
    }
}

fn normalize_breaks(text: String, separator: &str) -> String {
    if !text.contains(['\r', '\n']) {
        return text;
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::guarded::request::Input;
    use serde_json::json;

    #[test]
    fn current_accepts_a_changed_interior_but_checks_both_endpoints() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("test");
        std::fs::write(&file, "one\nold\nthree").unwrap();
        let old = crate::guarded::source::SourceSnapshot::read(&file).unwrap();
        let request = |base: &str| {
            let json = json!({"version":1,"files":[{"file":file,"base":base,"edits":[{
                "target":{"anchors":[format!("1:{}", compute_line_hash("one")),format!("3:{}",compute_line_hash("three"))]},
                "op":{"type":"delete"}
            }]}]});
            crate::guarded::plan::FixedPlan::bind(vec![
                Input::decode(0, json.to_string().as_bytes()).unwrap(),
            ])
        };
        std::fs::write(&file, "one\nnew\nthree").unwrap();
        assert!(request(&old.base.to_string()).is_err());
        let plan = request("current").unwrap();
        let source = crate::guarded::source::SourceSnapshot::read(&file).unwrap();
        assert_eq!(
            plan.source(&source.binding.resolved)
                .materialize(&source)
                .unwrap()
                .unwrap(),
            ""
        );
        for mismatch in ["x\nnew\nthree", "one\nnew\nx"] {
            std::fs::write(&file, mismatch).unwrap();
            assert!(request("current").is_err());
        }
    }
}
