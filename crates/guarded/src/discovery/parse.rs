use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;

use super::{Block, Diff};
use crate::error::IdenteditError;
use crate::invalid;

// Recognize structure before deciding which operations or paths are supported.
enum Header<'a> {
    Hunk,
    Update(&'a str),
    OtherDirective,
    Git(&'a str),
    Unified(&'a str, &'a str),
}

fn header<'a>(lines: &[&'a str]) -> Option<Header<'a>> {
    let (line, rest) = lines.split_first()?;
    if line.starts_with("@@") {
        Some(Header::Hunk)
    } else if let Some(path) = line.strip_prefix("*** Update File: ") {
        Some(Header::Update(path))
    } else if line.starts_with("***") {
        Some(Header::OtherDirective)
    } else if let Some(paths) = line.strip_prefix("diff --git ") {
        Some(Header::Git(paths))
    } else {
        Some(Header::Unified(
            line.strip_prefix("--- ")?,
            rest.first()?.strip_prefix("+++ ")?,
        ))
    }
}

impl<'a> Diff<'a> {
    pub(crate) fn parse(input: &'a str) -> Result<Self, IdenteditError> {
        // Frame the last record like every other one, even if a shell stripped its LF.
        // Any earlier CR belongs to the payload and still separates logical rows.
        let records: Vec<_> = input
            .strip_prefix('\u{feff}')
            .unwrap_or(input)
            .split_terminator('\n')
            .map(|record| record.strip_suffix('\r').unwrap_or(record))
            .collect();
        let start = match records.as_slice() {
            ["apply_patch failed:", "*** Begin Patch", ..] => 2,
            ["*** Begin Patch", ..] => 1,
            _ => 0,
        };
        let wrapped = start != 0;
        let end = if wrapped {
            let Some(end) = records.iter().position(|&line| line == "*** End Patch") else {
                return Err(invalid("Expected *** End Patch after the update sections"));
            };
            if records[end + 1..].iter().any(|line| !line.is_empty()) {
                return Err(invalid("Unexpected input after *** End Patch"));
            }
            end
        } else {
            records.len()
        };
        let mut lines = &records[start..end];
        if lines.is_empty() {
            return Err(invalid("Empty diff"));
        }

        let mut sections = Vec::new();
        let mut blocks = Vec::new();
        let mut hunk = 0;
        while !lines.is_empty() {
            let file =
                section(&mut lines, wrapped).map_err(|reason| unexpected(lines, end, reason))?;
            sections.push(file);
            let first_hunk = hunk;
            while let [line, rest @ ..] = lines
                && matches!(header(lines), Some(Header::Hunk))
            {
                let bad_hunk = |reason: &str| invalid(format!("Hunk {hunk} ({line}): {reason}"));
                let counts = hunk_counts(line).map_err(bad_hunk)?;
                lines = rest;
                let rows = body(&mut lines, counts)
                    .map_err(|reason| bad_hunk(&format!("{}: {reason}", position(lines, end))))?;
                append_blocks(&rows, hunk, &mut blocks).map_err(bad_hunk)?;
                hunk += 1;
            }
            if hunk == first_hunk {
                return Err(unexpected(lines, end, "Expected @@ after the file header"));
            }
        }
        Ok(Self { sections, blocks })
    }
}

fn position(lines: &[&str], end: usize) -> String {
    if lines.is_empty() {
        "end of diff".to_owned()
    } else {
        format!("diff line {}", end - lines.len() + 1)
    }
}

fn unexpected(lines: &[&str], end: usize, expected: &str) -> IdenteditError {
    let reason = match header(lines) {
        Some(Header::OtherDirective) => {
            "Unsupported patch directive. Only *** Update File: PATH is allowed"
        }
        _ => expected,
    };
    invalid(format!("{}: {reason}", position(lines, end)))
}

fn section<'a>(lines: &mut &[&'a str], wrapped: bool) -> Result<Option<&'a Path>, &'static str> {
    let mut marker = header(lines);
    match marker {
        Some(Header::Update(path)) => {
            let name = file_name(path)?;
            *lines = &lines[1..];
            return Ok(Some(Path::new(name)));
        }
        _ if wrapped => return Err("Expected *** Update File: PATH"),
        // A later header cannot supply the file for earlier bare hunks.
        Some(Header::Hunk) => return Ok(None),
        Some(Header::Git(_) | Header::Unified(..)) => {}
        _ => return Err("Expected @@ or a file header"),
    }

    let mut git_paths = None;
    if let Some(Header::Git(paths)) = marker {
        git_paths = Some(paths);
        *lines = &lines[1..];
        if let [index, rest @ ..] = *lines
            && index.starts_with("index ")
        {
            static INDEX: LazyLock<Regex> = LazyLock::new(|| {
                Regex::new(r"^index [[:xdigit:]]+\.\.[[:xdigit:]]+(?: [0-7]{6})?$").unwrap()
            });
            if !INDEX.is_match(index) {
                return Err("Malformed Git index header");
            }
            *lines = rest;
        }
        marker = header(lines);
    }
    let Some(Header::Unified(old, new)) = marker else {
        return Err("Expected --- and +++ headers for an existing file");
    };
    let old = unified_path(old)?;
    let new = unified_path(new)?;
    // Git leaves spaces in unquoted paths. The two headers give the split.
    if let Some(pair) = git_paths
        && pair.strip_prefix(old).and_then(|s| s.strip_prefix(' ')) != Some(new)
    {
        return Err("Git paths disagree with the unified diff headers");
    }
    // Git swaps its prefixes for a reverse diff. A real directory named a or b
    // survives when the headers are identical or it belongs to the shared suffix.
    let name = if old == new {
        old
    } else if let (Some((from, a)), Some((to, b))) = (old.split_once('/'), new.split_once('/'))
        && matches!((from, to), ("a", "b") | ("b", "a"))
        && a == b
    {
        file_name(a)?
    } else {
        return Err(
            "Cannot match the --- and +++ paths to one file. For a single-file update, \
             pass only the @@ hunks with an explicit FILE",
        );
    };
    *lines = &lines[2..];
    Ok(Some(Path::new(name)))
}

fn unified_path(field: &str) -> Result<&str, &'static str> {
    // External unified headers may include a timestamp. Its format is producer-specific.
    match field.split_once('\t') {
        Some((_, timestamp)) if timestamp.contains('\t') => {
            Err("Extra tab in unified header; supply bare hunks and an explicit FILE")
        }
        Some((path, _)) => file_name(path),
        None => file_name(field),
    }
}

fn file_name(name: &str) -> Result<&str, &'static str> {
    if name.starts_with('"') || name.ends_with('"') {
        return Err("Quoted diff paths are unsupported; supply bare hunks and an explicit FILE");
    }
    if name.is_empty() || name == "/dev/null" {
        return Err("Expected a path to an existing file");
    }
    Ok(name)
}

// Reserve the range prefix before parsing it. A label can contain any later
// text, including @@, and a malformed range must not fall back to a label.
fn range_prefix(text: &str) -> bool {
    let mut words = text.split_ascii_whitespace();
    let Some(first) = words.next() else {
        return false;
    };
    if matches!(first.as_bytes(), [b'-' | b'+', b'0'..=b'9', ..]) {
        return true;
    }

    let field = |word: &str, sign: char| {
        let unsigned = word.strip_prefix(['-', '+']).unwrap_or(word);
        word.starts_with(sign)
            || !unsigned.is_empty() && unsigned.bytes().all(|b| b.is_ascii_digit() || b == b',')
    };
    field(first, '-') && words.next().is_some_and(|second| field(second, '+'))
}

fn hunk_counts(header: &str) -> Result<Option<[usize; 2]>, &'static str> {
    if header == "@@" {
        return Ok(None);
    }
    let text = header
        .strip_prefix("@@ ")
        .ok_or("Expected a space after @@")?;
    if !range_prefix(text) {
        return Ok(None);
    }

    static NUMBERED: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"^-([0-9]+)(?:,([0-9]+))? \+([0-9]+)(?:,([0-9]+))? @@(?:[ \t].*)?$").unwrap()
    });
    let fields = NUMBERED
        .captures(text)
        .ok_or("Expected ranges like @@ -1,2 +1,3 @@ or bare @@ for an unnumbered hunk")?;
    let count = |i: usize| {
        let start = fields[i]
            .parse::<usize>()
            .map_err(|_| "Line number too large")?;
        let n = fields
            .get(i + 1)
            .map_or(Ok(1), |m| m.as_str().parse::<usize>())
            .map_err(|_| "Line count too large")?;
        if start == 0 && n != 0 {
            return Err("Line zero requires a zero count");
        }
        Ok(n)
    };
    Ok(Some([count(1)?, count(3)?]))
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Context,
    Removed,
    Added,
}

fn body<'a>(
    lines: &mut &[&'a str],
    mut remaining: Option<[usize; 2]>,
) -> Result<Vec<(Kind, &'a str)>, &'static str> {
    let mut rows = Vec::new();
    let mut ended = [false; 2];
    while let [line, rest @ ..] = *lines {
        match header(lines) {
            Some(Header::Unified(..)) => match remaining {
                None => return Err("Ambiguous file headers inside a hunk; supply line counts"),
                Some([0, 0]) => break,
                Some(_) => {} // The pair belongs to the counted rows.
            },
            Some(Header::Hunk) if ended == [true; 2] => {
                return Err("Unexpected hunk after a no-newline marker");
            }
            Some(_) => break,
            None => {}
        }
        let (kind, text) = match line.as_bytes().first() {
            Some(b' ') => (Kind::Context, &line[1..]),
            Some(b'-') => (Kind::Removed, &line[1..]),
            Some(b'+') => (Kind::Added, &line[1..]),
            None if remaining.is_some_and(|[old, new]| old > 0 && new > 0) => (Kind::Context, ""),
            None => {
                return Err(
                    "Remove the blank line unless it is context. For blank context, \
                     prefix it with a space and check any hunk counts",
                );
            }
            Some(b'\\') => {
                return Err(
                    r"Use \ MESSAGE once, immediately after a row, with a nonblank message",
                );
            }
            _ => return Err("Expected a row prefix: space, '-' or '+'"),
        };
        // The diff producer may translate the message after the marker prefix.
        let marked = rest
            .first()
            .and_then(|line| line.strip_prefix(r"\ "))
            .is_some_and(|message| !message.trim().is_empty());
        for (side, present) in [kind != Kind::Added, kind != Kind::Removed]
            .into_iter()
            .enumerate()
        {
            if !present {
                continue;
            }
            if ended[side] {
                return Err("Unexpected row after a no-newline marker");
            }
            ended[side] = marked;
            if let Some(counts) = &mut remaining {
                counts[side] = counts[side]
                    .checked_sub(1)
                    .ok_or("Too many rows for the hunk header")?;
            }
        }
        // Keep the cursor on a rejected record so diagnostics use its physical line.
        *lines = if marked { &rest[1..] } else { rest };
        // Unified counts use LF records. Guarded line numbers also count bare CR.
        rows.extend(text.split('\r').map(|content| (kind, content)));
    }
    if remaining.is_some_and(|counts| counts != [0, 0]) || rows.is_empty() {
        return Err("Missing rows in diff hunk");
    }
    if ended[0] != ended[1] {
        return Err("Cannot change the final newline through discovery");
    }
    Ok(rows)
}

fn append_blocks<'a>(
    rows: &[(Kind, &'a str)],
    hunk: usize,
    blocks: &mut Vec<Block<'a>>,
) -> Result<(), &'static str> {
    let start = blocks.len();
    let mut left = Vec::new();
    for run in rows.chunk_by(|a, b| (a.0 == Kind::Context) == (b.0 == Kind::Context)) {
        if run[0].0 == Kind::Context {
            left = run.iter().map(|&(_, text)| text).collect();
            if let Some(previous) = blocks[start..].last_mut() {
                previous.right = left.clone();
            }
        } else {
            let rows_of = |kind| {
                run.iter()
                    .filter_map(|&(k, text)| (k == kind).then_some(text))
                    .collect()
            };
            let removed = rows_of(Kind::Removed);
            let added = rows_of(Kind::Added);
            if removed == added {
                return Err("No logical line change; line edits cannot convert line endings");
            }
            blocks.push(Block {
                source_hunk_index: hunk,
                block_index: blocks.len() - start,
                left: std::mem::take(&mut left),
                removed,
                added,
                right: Vec::new(),
            });
        }
    }
    if blocks.len() == start {
        return Err("Expected a change, found only context");
    }
    Ok(())
}
