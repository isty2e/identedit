# Spec Delta

## Purpose

Find where each change in a failed patch could go in the current file. Let the caller inspect those locations and decide what to edit.

> This delta records the original proposal. See the [current specification](../../../../specs/failed-diff-discovery/spec.md) for options that conflict with failed-diff discovery.

## ADDED Requirements

### Requirement: Read a diff without executing it
`read --from-diff PATH [FILE]` SHALL read one UTF-8 diff from a file or `-` for stdin. It SHALL ignore one optional BOM at the start of the diff and preserve BOMs in row content. It SHALL reject any option other than `--json` alongside `--from-diff`, and extra file operands before consuming stdin. Discovery SHALL NOT select an edit, write a target, publish a plan or report an execution outcome.

#### Scenario: One match from stdin
- **WHEN** a caller pipes a bare hunk to `read --from-diff - f` and its removed line occurs once
- **THEN** the caller sees the match and the file version, with no plan or write even for this single candidate
- **AND** adding `--list`, `--lines 1-20` or `--reference -` rejects the invocation before reading either input

### Requirement: Separate unified input paths from timestamps
In `---` and `+++` headers the reader SHALL interpret a tab as the separator before an optional timestamp field, which may be empty. A second tab SHALL invalidate the diff. This delimiter rule SHALL NOT apply to `*** Update File:` or an explicit `FILE`.

#### Scenario: External timestamps and ambiguous extra fields
- **WHEN** `---` and `+++` each name `a file` followed by a tab and a timestamp
- **THEN** the reader searches `a file` even if the timestamps differ
- **AND** it rejects `a file<TAB>other<TAB>` in either header instead of searching the prefix

### Requirement: Decode the diff separately from the operand
The UTF-8 requirement SHALL apply to the diff and target contents, not to the explicit `FILE` argument. The reader SHALL treat path text in a header as part of the diff grammar, never as a JSON path value.

#### Scenario: Only the operand supplies the path
- **WHEN** a bare hunk matches a text file named by a non-Unicode `FILE` argument
- **THEN** `read --from-diff - FILE --json` reports that spelling as a native `file` value with the searched base and matches

#### Scenario: A header resembles a native object
- **WHEN** the two unified headers on Unix both name the literal file `{"Unix":[97]}` and a sibling `a` also exists
- **THEN** the reader searches the file named by the header text, not `a`

### Requirement: Identify one existing source
The reader SHALL accept numbered and unnumbered unified hunks, including Git file headers, `*** Update File:` sections and bare hunks with an explicit file. All sections SHALL describe updates to one existing UTF-8 file. A header can supply the operand. When the caller supplies `FILE` too, both SHALL resolve to the same guarded path and the response SHALL use the caller's spelling.

#### Scenario: Distinguish a Git prefix from a directory
- **WHEN** the unified headers are `--- a/a/f` and `+++ b/a/f`, both naming `a/f` after removing the paired prefixes
- **THEN** the reader searches `a/f`, as it does for the reverse Git pair, two identical `a/f` headers or `*** Update File: a/f`
- **AND** an explicit `f` at another resolved path fails even if the bytes are identical

#### Scenario: Unrecognized path prefixes
- **WHEN** the headers name `i/f` and `w/f`, even with an explicit `FILE`
- **THEN** the reader identifies the unmatched header pair without inferring a rename
- **AND** for a single-file update it suggests passing just the hunks with an explicit `FILE`

### Requirement: Distinguish range headers from labels
After `@@ `, inspect the first two words separated by ASCII whitespace. A sign followed by an ASCII digit at the start of the first word, or an old field followed by a new field, SHALL require a complete `@@ -old +new @@` header. The old field starts with `-`, the new with `+`. Digits and commas with an optional sign occupy either field. Otherwise the reader SHALL treat the suffix as a label. Bare `@@` needs no label.

#### Scenario: The label does not set counts
- **WHEN** the same change follows `@@`, `@@ ... @@`, `@@ - name: build @@`, `@@ + (void)run` or `@@ fn() { /* @@ */ }`
- **THEN** the reader returns identical blocks, locations and context comparisons
- **AND** a later `@@` in the text after a valid numbered header does not alter its counts

#### Scenario: A broken range cannot become a label
- **WHEN** a hunk starts with `@@ -2, +1 @@`, `@@ 1 +1 @@`, `@@ -x +1 @@` or `@@ -1 +1`
- **THEN** the reader rejects the entire diff even if the body would work without counts

### Requirement: Validate the complete input
The reader SHALL reject malformed headers, bodies or counts, quoted paths, multiple files, file creation, deletion or rename, and misplaced or one-sided no-final-newline markers. The diff SHALL contain at least one section, each section at least one hunk and each hunk at least one changed block. Every block SHALL change logical line content or count. Invalid or unsupported input and source read failures SHALL fail the whole request without partial results or false misses.

#### Scenario: A hunk contains only context
- **WHEN** one hunk contains only unchanged lines and another hunk in the same section contains a change
- **THEN** the reader identifies the hunk without a change and rejects the whole request, regardless of their order

#### Scenario: A header is missing
- **WHEN** a body row immediately follows a unified header pair or `*** Update File:`
- **THEN** the error points to that input line and asks for `@@`
- **AND** for an unrecognized first line of a plain diff, the error identifies line 1 and asks for `@@` or a file header
- **AND** an empty diff is reported as empty

#### Scenario: A body row lacks its prefix
- **WHEN** a line such as `}` occurs in a hunk without a space, `+` or `-` prefix
- **THEN** the error identifies the missing row prefix and the one-based input line, counting any wrapper and file headers
- **AND** the reader returns no candidates for earlier changes

#### Scenario: A patch directive after a change
- **WHEN** an update is followed by an unsupported `***` directive such as `*** Delete File: g`
- **THEN** the reader rejects the whole diff and identifies the unsupported directive at its input line, without suggesting a body prefix
- **AND** a row such as `+*** Delete File: g` adds literal text instead

#### Scenario: Only the separators change
- **WHEN** the old and new rows of one block contain the same text but the diff switches CRLF to LF
- **THEN** the request fails without returning candidates, even for other blocks
- **AND** for a content change the source file supplies the separators under the [line edit rules](../edit-composition/spec.md#requirement-preserve-the-composed-logical-lines)

#### Scenario: The shell strips the last LF
- **WHEN** a CRLF diff ends with `-x\r` instead of `-x\r\n`
- **THEN** both spellings remove only the row `x`, even if a blank line follows it in the source
- **AND** `-x\r\r\n` still removes two rows: `x` and a blank row

#### Scenario: A second section invalidates the first
- **WHEN** a valid update is followed by another file's creation, even a Git section for an empty file without hunks
- **THEN** the caller gets an error and no results for the first section
- **AND** the same holds if a section for the original file contains only context, even when another update follows

#### Scenario: Counts and end markers
- **WHEN** a numbered hunk declares one row on each side but supplies two added rows
- **THEN** the reader rejects it
- **AND** a replacement with one row on each side and a `\ No newline at end of file` marker on both rows is valid, but marking only one side is not
- **AND** the same rules apply in any language: a marker consists of `\` followed by a space and a nonblank message immediately after the row

#### Scenario: Blank context and a blank addition
- **WHEN** a numbered hunk has a bare empty record within both counts, followed by `+`
- **THEN** the first row is unchanged blank context and the second adds one blank line
- **AND** an unnumbered hunk must mark the context with a space or the reader rejects it
- **AND** when either count is exhausted, the reader identifies a bare blank line and explains how to remove it or mark intentional context

#### Scenario: Header text inside a change
- **WHEN** the last two body rows of `@@ -1 +1 @@` are `--- old` and `+++ new`
- **THEN** the reader searches for `-- old` and proposes `++ new` on a match, without treating either row as a file path
- **AND** after both counts are exhausted, a `--- ` / `+++ ` pair starts a new section that must have its own changed hunk

#### Scenario: A possible file header in an unnumbered body
- **WHEN** an unnumbered body contains consecutive records starting with `--- ` and `+++ `, even at the end of the input
- **THEN** the reader rejects the whole diff as ambiguous and asks for line counts
- **AND** a lone `--- comment` still removes the line `-- comment`

### Requirement: Search for each changed block independently
The reader SHALL split hunks at unchanged lines and keep each maximal run of changes in input order, including duplicates. It SHALL report zero-based `source_hunk_index` and `block_index` within the diff and hunk respectively. It SHALL search the same original file for every block. Neither hunk coordinates nor any other match SHALL select, rank or suppress a candidate.

#### Scenario: Three different answers in one hunk
- **WHEN** a hunk changes `x`, `y` and `z` in runs separated by context, and the file contains two `x` lines, one `y` and no `z`
- **THEN** blocks 0, 1 and 2 of that hunk have two, one and zero candidates respectively
- **AND** all three results remain available even if the proposed replacement for `y` would introduce `z`

### Requirement: Locate removed rows or a gap
For replacement or deletion, the reader SHALL match all removed lines together, regardless of stale context. For insertion, it SHALL match the adjacent unchanged rows on every supplied side of the same gap. Without any such rows, it SHALL return no candidates and `no_context`, even for an empty file. Compare logical line contents exactly, including whitespace and any byte order mark, without line terminators or Unicode normalization.

#### Scenario: Overlapping ranges
- **WHEN** the hunk removes two consecutive `x` lines and the file is `"x\r\nx\rx\n"`
- **THEN** both inclusive ranges `[1,2]` and `[2,3]` match, even if the hunk header points to only one

#### Scenario: Both sides must meet
- **WHEN** a block inserts between `left` and `right` in `"left\nother\nright\nleft\nright"`
- **THEN** the only candidate is the gap after line 4
- **AND** with only `right` as context the candidates are before lines 3 and 5

#### Scenario: A context row between two insertions
- **WHEN** a hunk adds `first`, keeps `tag` unchanged and adds `last`
- **THEN** every occurrence of `tag` contributes to both blocks, once before the row and once after it

#### Scenario: No context
- **WHEN** a hunk only adds lines and supplies no unchanged rows
- **THEN** the block has `candidates: []`, `reason: "no_context"` and no `op`, even if the coordinates point to a valid gap or the file has zero bytes

#### Scenario: A blank row is context
- **WHEN** a hunk inserts `new` immediately after one unchanged blank row with no other context
- **THEN** a zero-byte file gives `not_found`, while `"\n"` gives one candidate after line 1

### Requirement: Compare the supplied context at each location
The reader SHALL report `context` as `none` when the block has no adjacent unchanged rows, `matches` when all supplied rows occur immediately beside the range or gap on their respective sides, and `differs` otherwise. Compare the complete adjacent runs, including rows outside the display window. Hunk labels and coordinates are not context. The result SHALL NOT imply that an edit is intended or has not already been made.

#### Scenario: The only matching line is in another function
- **WHEN** the hunk removes `    return None` just below the unchanged row `def f():` but the only such return now follows `def g():`
- **THEN** the reader shows that line and `differs`, rather than choosing it or hiding it
- **AND** `def f():` in a hunk label alone would leave `context` as `none`

#### Scenario: A one-sided insertion may already be present
- **WHEN** the hunk adds `new` immediately after `left`, with no following context, and the source is `"left\nnew\n"`
- **THEN** the reader shows one gap after line 1 with `matches` and the existing `new` on the other side

### Requirement: Keep all locations under the searched version
Text and `--json` SHALL show the same blocks, all candidates in source order, each context comparison and up to two actual lines on either side. Text SHALL show the count and the actual range or insertion side and line number. It SHALL distinguish blank additions and removals and make a leading byte order mark visible.

JSON SHALL group `changes` under one `files` entry with `file` and the base of the complete bytes searched.

#### Scenario: Two changes compete for the same line
- **WHEN** two hunks each replace the only `x` in a file with different text
- **THEN** each block lists the same line as its only candidate and neither block is dropped
- **AND** submitting both replacements together fails the ordinary conflict check

### Requirement: Explain an empty candidate list
Each block SHALL carry `removed`, `added` and `candidates` arrays. The length of `candidates` gives the count. Only a block without candidates SHALL carry `reason`: `no_context` when insertion lacks a search pattern, `not_found` when a pattern has no match.

#### Scenario: An insertion without a location
- **WHEN** the diff adds `new` and a blank row without supplying context
- **THEN** JSON keeps `removed: []` and `added: ["new", ""]` alongside `reason: "no_context"`, without an operation

#### Scenario: Requested lines do not occur
- **WHEN** a hunk removes `x` with no surrounding context and the file contains only `y`
- **THEN** the block has `candidates: []` and `reason: "not_found"` because the removed line itself is the pattern

### Requirement: Reuse a location without repeating the search
For each block with candidates, JSON SHALL supply one `op` and a `target` per candidate. Each target SHALL identify the matching range or gap and claim no neighboring line for an insertion. A block without candidates SHALL omit `op`. A caller SHALL be able to combine one selected target with that operation, file and observed base in a versioned request. Discovery SHALL NOT refresh a stale base or skip the planner's checks.

#### Scenario: Insert before the first or a later occurrence
- **WHEN** an insertion of `new` precedes `tag` and the file is `"tag\r\nx\r\ntag\r\n"`
- **THEN** the same `insert_before` operation refers to `[1,1]` and `[3,3]` as alternatives
- **AND** choosing the first gives `"new\r\ntag\r\nx\r\ntag\r\n"`, not a literal prefix on the first line

#### Scenario: Deletion and a blank replacement
- **WHEN** one block removes `x` and another replaces it with a single blank row
- **THEN** the same candidate ranges carry different proposals: `delete` for the first block and `replace` with `text: ""` for the second

#### Scenario: Insert blank lines without claiming a neighbor
- **WHEN** an unchanged `tag` is followed by one `+` row with no content
- **THEN** the operation is `insert_after` with `text: ""` and adds one blank line after the selected `tag`
- **AND** two such rows give `text: "\n"` and add two blank lines

#### Scenario: The file changes after discovery
- **WHEN** the caller selects a location but an undisplayed line ending changes before planning
- **THEN** the request using the returned base fails without a plan or target write, even if the same location still matches
