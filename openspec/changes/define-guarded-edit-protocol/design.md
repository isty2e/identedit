# Design

> Section 7 describes the original output format. The CLI now defaults to text. See [how to request JSON](../../specs/edit-execution/spec.md#requirement-select-the-output-on-each-command) and [where errors go](../../specs/edit-execution/spec.md#requirement-route-command-results-by-the-chosen-view).

> The [current source contract](../../specs/source-references/spec.md) supersedes the original symbol lookup, list defaults, per-hit windows and object references below. See [code addresses](../../specs/edit-composition/spec.md#requirement-select-raw-syntax-without-resolving-declarations) for edits and move destinations.

## Context

This design covers the source checkout. Installed 0.9.0 binaries use the previous protocol. See [the proposal](proposal.md) for scope. Three observations drive the design:

- The line patch path and saved-plan path report different success fields. A caller can mistake a completed edit for failure and repeat it.
- A file hash alone let a relative plan edit a different checkout with the same bytes. A node guard alone let a plan for `A.f` edit `B.f` after a class rename.
- Setting `x` and also assigning `y` its old value produced the same saved change as setting `x` alone. A later assignment to `y` conflicts only with the first request. The rendered change cannot answer the composition question.

## Goals / Non-Goals

**Goals:** An agent can read once, address several changes in the original, review exactly what will be attempted, and determine the outcome without interpreting prose or counting hunks. A caller that wants a fresh lookup can still edit in one invocation.

**Non-Goals:** This proposal excludes automatic rebasing, sequential edits against a virtual document, combining saved plans, cross-checkout replay and user-defined postconditions. A provider can report what it found, not establish compiler validity or intended nesting. VCS tools own integration across versions. A local transaction does not provide a global snapshot, crash recovery, exactly-once delivery or protection against arbitrary concurrent filesystem changes.

### File path changes

In 0.10.0, Identedit checks files and edits their contents at existing paths. Moving lines or code between files takes two text edits. Moving the files themselves would require ordering renames, tracking which paths must be vacant and reversing partial chains. Reconsider whole-file moves if a workflow needs to review and recover a rename and a content edit as one batch.

## Decisions

The [LikeC4 model](../../../architecture/) shows the owners and field types. Run `likec4 start architecture` from the repository root. Start with **00** for responsibilities or **07** to trace a request across owners. Use **Open details** on a model for its fields and constraints. The types describe the information each stage needs, not a second wire format.

### 1. Keep requests, plans and receipts distinct

```text
read → observation ─┐
                    ├→ requests → bind and compose → fixed plan → preflight ┬→ preview
explicit current ───┘                                                       └→ commit → receipt
```

Use `preview` for both a fresh request and a saved plan. Both answer the same question: what would change on the checked inputs? A separate `check` command would suggest that success certifies the proposed syntax or guarantees write access. Neither follows from a preview.

| Input | Inspect without writing | Commit |
| --- | --- | --- |
| Edit flags or requests | `preview --request edits.json` | `write --request edits.json` |
| Saved plan or inverse | `preview --plan change.plan` | `apply change.plan --expect DIGEST` |

To try an edit, preview the request directly. Each invocation reads its inputs anew. A target’s `base` covers its resolved path and bytes, not a replacement file or a stream. If two commands share a pipe, the first can consume the entire payload. To apply exactly what you review, start with `plan --request edits.json -o change.plan`, then preview and apply that plan with the same `--expect DIGEST` from the save receipt.

Bind a fresh request once. `preview` and `write` keep the fixed plan in memory. `plan` saves it instead. Saving and loading must preserve paths, guards, proposed bytes, splice order, attribution and which files need syntax checks. Compare findings only under the same checkers.

Use one strict JSON request shape for one file or many. The CLI adapts single-target flags to the same shape. This example replaces three original lines:

```json
{"version":1,"files":[{"file":"task.go","base":"<read token>","edits":[
  {"target":{"lines":[104,106]},"op":{"type":"replace","text":"return ctx.Err()"}}
]}]}
```

#### Decode a complete command before opening inputs

Use the following command forms at cutover. `REQUEST` means either one flag edit or one or more `--request PATH` inputs in order. Brackets mark optional arguments.

```text
preview REQUEST                  [--diff [--color WHEN] | --no-diff]
preview --plan PATH [--expect D] [--diff [--color WHEN] | --no-diff]
write   REQUEST                  [--save-inverse PATH] [--no-diff]
plan    REQUEST -o PATH
apply   PATH --expect D          [--save-inverse PATH] [--no-diff]
```

`-o` is short for `--output`. The command determines whether targets can change. `--json` selects a [read format](#2-carry-the-version-once-per-file), never an edit input. Never choose an input form from a bare path after `preview` or the contents of a file.

In `guarded::cli`, first construct one complete command from argv, with input sources still unopened. Use `clap` for spelling, arity and help. An option group can waive a required companion when another option conflicts with it. Instead of relying on those relationships, consume each argument in its selected variant. Reject leftovers, mixed forms, invalid qualifiers, incompatible flags and duplicate singletons [before I/O](specs/edit-execution/spec.md#requirement-reject-invalid-command-forms-before-input). For example, only a text diff owns a color choice.

Parse ranges, anchors, globs, path expressions, regex patterns, tokens and digests before I/O. Validate the binding, target, operation and body source together, including both ends of a move. Only then read the declared inputs. Check the reference’s subject, replacement semantics and target uniqueness when those facts become available.

#### Map one flag edit to one request

Use `FILE (--base TOKEN | --current) TARGET OPERATION` with any required body. Targets are `--lines RANGE`, `--anchors RANGE`, `--boundary start|end` or a single [structural address](#2-carry-the-version-once-per-file). Use the same constructors and [subject rules](#3-compose-before-lowering-to-effects) for flags and JSON. Inputs from `--request` must reject duplicate, unknown, null or incompatible fields.

| Operation flag | Request `op.type` | Other input |
| --- | --- | --- |
| `--replace`, `--insert-before`, `--insert-after` | `replace`, `insert_before`, `insert_after` | Body → `text` |
| `--insert` | `insert` | File boundary only. Body → `text` |
| `--append`, `--replace-or-create` | `append`, `replace_or_create` | One encoded value → `text`. Creation requires a path |
| `--scoped-regex PATTERN` | `scoped_regex` | `pattern` from the flag, body → `replacement` |
| `--delete` | `delete` | None |
| `--move-before LINE`, `--move-after LINE` | `move` | One destination number or anchor, no body |

Keep arguments with their operation. `--move-after 30` needs no separate `--op`, direction or destination option that could accidentally accompany a deletion. The flag names are not a second set of edit rules. After decoding, both input forms use the same typed operations and preserve the original positions for errors.

**Separate the operation from its [text source](specs/edit-composition/spec.md#requirement-choose-one-source-of-edit-text).** For flags, parse one of `--text TEXT`, `--text-file PATH` or `--empty-text` when the operation takes a body, and none otherwise. Treat `--empty-text` as a source in its own right. Reject combinations rather than letting one option disable the empty-input check on another.

The shell passes the same argument for `--text ""` and `--text "$value"` when `value` is empty. Reject both as usage errors before reading any input. Accept `--text=-value` for option-like text. If an option follows `--text`, keep the usage error and suggest the attached form. The `--` separator only helps with positional arguments. Treat `--text -` as literal text. `--text-file` requires UTF-8. Invalid encoding or zero bytes, including immediate EOF on stdin, is an input failure before binding. Do not trim spaces or line breaks.

Translate `--empty-text` to `""` in the ordinary request field: `replacement` for `scoped_regex`, `text` otherwise. JSON already expresses intent with the string itself. Reject a missing or null required field. Once the request is built, validate the text against the operation and target, regardless of its source. Do not reapply the CLI check to regex expansions, move affixes or splices in a plan or inverse.

Classify each plan, request, reference, text file or diff input once in the CLI. Only the exact native token `-` means stdin. Path equality ignores trailing separators and dots, so it cannot distinguish that token from `-/` or `-/.`. Check for duplicate stdin inputs and read from the same parsed sources. A failed file read never falls back to stdin. Target operands always name files.

Keep request files when replanning or combining work. Retain the digest of each original request buffer (the versioned serialization for flags), input ordinal and JSON Pointers through grouping, expansion and errors. An ordinal distinguishes two identical inputs. A digest identifies input bytes; it cannot reconstruct the request. Do not embed a second executable form in the plan.

#### Preserve path spellings across commands

Use `identedit_common::path::PathValue` for a [filesystem path that crosses the command boundary](specs/edit-execution/spec.md#requirement-preserve-native-filesystem-paths). Keep just the native path. Borrow it for I/O and for reports; never recover it from a message. A caller can copy `file` and `base` from a read into a request. The spelling tells Identedit where to look. The base still has to match the resolved path and complete bytes.

Decode a string or a single native tag directly from the input, before a generic JSON map can discard duplicate keys. Choose the decoder by JSON type so a native decoding error reaches the caller. Use the OS string conversions already used for plan paths: bytes on Unix, 16-bit units on Windows. Validate the unit type and range, platform, nonempty spelling and absence of NUL. On Windows check for a zero **unit**, not a zero byte. A malformed request path is a shape error at its file entry, without a fabricated file origin. A well-formed path that cannot be opened is a file error.

Encode from the spelling alone. On Unix `{"Unix":[46,47,97]}` and `"./a"` both yield `"./a"`. Compare spellings as OS strings, not as `Path` components. Never strip `./`, collapse separators or normalize Unicode. Keep each JSON input digest over the original request bytes, even when two encodings name the same file. Hash the equivalent request for flags using the same encoder. `InputSource` still decides when `-` means stdin. Neither configuration paths nor text inside a diff use this decoder.

Use this format for read results, ambiguity details, file effects, locations, error origins, publication results and recovery lists. The [role of the path](specs/edit-execution/spec.md#requirement-distinguish-displayed-and-bound-paths) determines which spelling to pass. A read reports its own operand. A grouped edit can report a source by its first spelling and still point to an edit under a later alias. If that alias fails a recheck, report the failing spelling. If recovery cannot restore a replacement, report the bound path even if the alias now points elsewhere.

In the five read and edit commands, carry native paths through `common` I/O errors and `guarded` selection, version and publication errors. For [text reports](specs/edit-execution/spec.md#requirement-quote-paths-in-text-reports), render each path once as compact JSON. Remove surrounding quotes from message templates. Do not parse OS or library messages for paths. Grammar installation has its own error reporting.

Always quote string paths. A line feed in a raw name breaks a read header. Lossy conversion makes the Unix bytes `FE` and `FF` indistinguishable from a literal replacement character. Quoting only exceptional names would also need a rule for literal names that resemble the escape syntax.

Rejecting non-Unicode operands would keep `file` a string, but callers could not read, edit or undo changes to those files. Reuse the encoding that already preserves bound paths in recovery lists. Convert all reports, including errors and notices, before enabling new edit operands: a commit can precede receipt encoding.

### 2. Carry the version once per file

Use `read FILE... [VIEW] [--json]` or `read --from-diff PATH [FILE] [--json]`. The default output is text. Select one [read view](specs/source-references/spec.md#requirement-choose-a-read-view-explicitly):

| View | Selection |
| --- | --- |
| No selector | Numbered source lines |
| `--list` | All occurrences, optionally filtered by `--kind K`, `--name GLOB` and repeatable `--exclude-kind K` |
| `--kind K --name GLOB` | One occurrence matching both fields |
| `--symbol NAME` | One code symbol by exact bare or qualified name |
| `--config-path PATH` | One existing JSON or TOML entry |
| `--reference PATH` | One complete JSON reference from a file or `-`, with `--base TOKEN` |
| `--base-only` | Path and token only, without text decoding |
| `--from-diff PATH` | [Possible locations](#locate-changed-blocks-before-choosing-edits) for one diff |

Use `--list` to ask for all matches. Without it, `--kind` and `--name` together must identify one occurrence. Suggest `--list` for a lone filter. Match exact kinds and role names, exclude any listed kinds, and apply a name glob only to named occurrences. `--name ''` matches an empty name, not an absent name.

Apply the view to each file in order. Return all results or one failure, not partial successes. A line or structural read of one file can require its earlier version with `--base TOKEN`. Only a reference requires the token. Neither `--base-only` nor discovery accepts a base, paging or other selectors. A read does not take `--current`.

#### Keep display ranges separate from edit targets

One argument describes a one-based inclusive range: `--lines 8` or `--lines 8-15`. A read also accepts `--lines 8-` through EOF. Reject zero, reversed or malformed ranges. Reads clip at EOF. Edits require both ends to exist and use the range as the target, never as a filter on another target. In a flag edit, `--anchors 8:0123abcd-15:4567efab` works the same way with checked endpoints. A single anchor selects one line. Keep JSON’s two-element endpoint arrays. Parse each [anchor token](specs/edit-composition/spec.md#requirement-parse-one-anchor-syntax-for-flags-and-json) in `guarded::anchor`, whether it came from a flag or a request. Only after parsing can the editor check the hash against the original line.

For line and structural views, put `file`, `base` and `total` (all logical lines) on the JSON file entry and show `base=… total=N` in its text header even when nothing follows. A line view adds `first` and `lines` directly. Each node window has its own `first` and `lines`, not another copy of the file fields. Use `first: null` for an empty line page. Array index `i` addresses `first + i`. `--show-anchors` adds one anchor per displayed line in either view.

For example, `read task.go --lines 104-106 --json` returns a file entry like this:

```json
{"file":"task.go","base":"<read token>","total":180,"first":104,"lines":["\t\t}","\t\treturn ctx.Err()","\t}"]}
```

Use the same `files` array for one file or many. For `--list`, report the count after filtering the whole file as `match_count` in JSON and `match_count=N` in text. [Select occurrences by page](specs/source-references/spec.md#requirement-page-the-occurrences-before-adding-context) before adding context. A page with no hits and a positive count has matches elsewhere. A gap has a place in the list even if it contributes no text. A trailing terminator does not create an extra line.

Single lookups must succeed uniquely on the full file. Never discard the reference when only the windows fall outside the page. Single lookups include source by default. Lists return `windows: []` unless `--context N` (including zero) or `--show-anchors` requests source. Only structural reads accept `--context N`. Extend each span by N lines on each side (nonnegative, default zero), clip to the page and merge overlapping windows within that hit only.

For ambiguous symbols and kind/name pairs, preserve the resolver’s full match count and up to the first 16 occurrence indices. Return `error.file`, `error.base`, `error.candidates` (the same hit headers as a list, without windows) and `error.candidate_summary: {total, omitted}`. This keeps the 0.9.0 display bound without capping the search. To inspect the rest, run `read FILE --base TOKEN --list` without paging. A duplicate key during path traversal need not identify any complete target; do not turn partial paths into candidates.

For each nonempty code hit, show `covering_lines: [first, last]` beside `reference`. Use the paging index to find the one-based lines of bytes `s` and `e-1` for `[s,e)`, counting CRLF once. Build the index once even for a compact code inventory without windows. Context and truncation do not change the range. Omit it for gaps and configuration entries: a single enclosing range can include unrelated settings.

`read` and the binder share one source observation: resolved path, raw bytes and a versioned, domain-separated BLAKE3 token over the length-delimited path and full bytes. Derive displayed text, line boundaries, provider input and the token from that buffer. Do not hash normalized newlines or re-open the path to populate a reference. A page from another version cannot extend this observation.

Require `base` (`--base TOKEN` or `--current`) for every edit source, including text move destinations. A token can accompany a query as well as a reference. `current` explicitly chooses the source at binding; it cannot qualify bare line numbers or an observed node. Resolve references by the exact ordered span list, subject and identity on the matching version. Check queries for uniqueness and every provided anchor at its original line. `LINE:HASH` uses the existing eight hex digits excluding the terminator; it cannot attest to earlier interior text. Never infer `current` from a missing or failed guard.

#### Locate changed blocks before choosing edits

Use `read --from-diff PATH [FILE] [--json]` for [failed-diff discovery](specs/failed-diff-discovery/spec.md). Validate the view and operand count in `guarded::cli::read` before consuming stdin. No writer accepts this input.

**Parse the whole diff first.** Choose the hunk grammar from the start of the header, before validating numbers or reading rows. Use the [reserved range prefix](specs/failed-diff-discovery/spec.md#requirement-distinguish-range-headers-from-labels) in every section. It takes at most two words to decide. A closing `@@` cannot distinguish `@@ ... @@` from `@@ -x +1 @@`. Trying the numbered grammar and falling back on failure would lose the obligation to validate counts.

For a reserved prefix require `@@ -old +new @@`, optionally followed by a label. Each range is a decimal start with an optional `,count`. The count defaults to one. Zero is a valid start only with a zero count. Pass just the two checked counts to the body. Otherwise pass no counts and ignore the label, including any further `@@`. Neither branch uses a label or a start line to narrow the search.

Distinguish boundaries from supported operations. A hunk header, a Git preamble or a patch directive (`***`) ends the body. The section parser decides whether the directive is supported. A prefixed row such as `+*** Delete File: g` is data. Diagnose an unprefixed body row before consuming it. Report the original diff line, not a source coordinate or a logical row after splitting embedded CRs.

Strip one optional UTF-8 BOM from the start of the diff, before recognizing the wrapper or first header. Split records at LF. Remove exactly one trailing CR from each record, including the last when shell substitution has stripped its LF. Count records before splitting the remaining embedded CRs into logical rows. Preserve all row content, including a BOM after a row prefix. A `+` or `-` with no content still contributes a row.

An end marker annotates the preceding record without consuming a row. Recognize the [marker syntax](specs/failed-diff-discovery/spec.md#scenario-counts-and-end-markers), since diff tools can translate the message. Check the last record on each side: allow a shared final context marker or matched old and new markers, never a one-sided marker. Once both sides end, a new hunk requires a new file header.

Read each file section as one or more `@@` hunks. Only the first section can omit its file header, and never inside a patch wrapper. At the start of a plain diff accept a file header or `@@`. After a file header require `@@`. Report the unexpected input line or end of input and what can appear there. An unsupported directive keeps its own diagnostic.

Require at least one changed block before finishing each hunk. Checking only the whole section would silently drop a context-only hunk next to a valid one. Repeating the file header between the two must not change whether the reader accepts them.

Compare removed and added rows for each block before searching. If they are identical, reject the diff. Replacing those rows with a copy cannot express an ending-only change and can rewrite mixed separators in a different way. Discovery locates logical edits; it does not replay bytes.

Git can omit the space prefix on an unchanged blank row (`diff.suppressBlankEmpty`). Count a bare empty record as context only when both counts still need a row. Otherwise ask the caller to remove the blank line unless it represents context. A final LF ends a record. It does not start another one.

A consecutive `--- ` / `+++ ` pair can mean either a file header or two changed rows. Within the declared counts, read the two rows as data and check each count. After both counts reach zero, parse the pair as the next section. Without counts, [reject the ambiguity](specs/failed-diff-discovery/spec.md#scenario-a-possible-file-header-in-an-unnumbered-body). A missing or truncated next hunk cannot turn a file header into an edit. A single `--- comment` can still delete a SQL comment.

Check each Git preamble against its unified header pair and each patch wrapper against its update sections. Do not scan past unsupported metadata looking for the next `@@`: a creation or rename can have no hunk. In unified input only, a tab separates the path from an optional timestamp. Ignore the timestamp, but reject a second tab rather than mistaking a truncated path for a file. Keep tabs literal in update directives and explicit operands. Remove `a/` and `b/` only as a matching pair. Git swaps the prefixes for a reverse diff. Never strip a real `a/` from an update path. Other prefixes can be real directories. Report unmatched paths at the header pair rather than guessing a prefix or inferring a rename.

Resolve all source paths with `guarded::source`. Relative paths start at the caller's working directory, not the diff directory. Reject conflicting paths and leaf links. Use the explicit operand if present. Compare the resolved paths. A failed lookup cannot establish agreement. Search one `SourceSnapshot` and take the base and display text from it. `-` selects stdin only in the diff input position; `./-` opens a file.

**Match a range or locate a gap.** Index the source once with `common::source_line_spans`. Keep each block's position in the diff, removed and added rows, and adjacent context up to the next change or hunk boundary. A context row can guide two insertions. Never search the result of another block.

- With removals, find every occurrence of those rows, even when nearby lines have changed. To check context, also search for `left + removed + right` if either side was supplied. Offset those hits by the length of `left` and merge the two ordered lists. This avoids comparing a long run of context again at every hit.
- With additions alone, first check whether either side supplies an unchanged row. If neither does, report [no context](specs/failed-diff-discovery/spec.md#scenario-no-context) without searching for an empty sequence. Otherwise search for the concatenation of the left and right context. A match starting at zero-based row `i` puts the gap after `i + len(left)` rows.

An empty context row is still a row. For any candidate, report `context: "none"` if neither side was supplied, `"matches"` if all supplied context matches in full, and `"differs"` otherwise. A missing row at a file edge counts as a difference. Do not compare just the visible excerpt. A hunk label like `def f():` is not an unchanged line.

**An empty file is no exception.** Its sole gap tells us where a caller can insert text, not where a failed change belonged. A hunk intended for line 6 before truncation would otherwise suggest the entire contents of the file. The 0.9.0 exception for empty files does not apply.

`guarded::discovery` owns the strict input checks, overlapping sequence search and projection to request types. The matcher is internal to the reader.

**Return alternatives, not a batch.** A single occurrence of `return None` might belong to `g` after `f` was fixed. Even matching context cannot tell whether an insertion has already happened: `left` still matches after someone inserts `new` below it. Show the actual source on both sides (up to two rows each), even on a side the diff did not supply. Never rank or preselect a location.

Text shows the file and base, hunk and block numbers, candidate count, context comparison and actual locations such as `before line 3`. Show the change once per block with `-` and `+` prefixes, even for blank rows. Mark a leading BOM visibly: it belongs to the first row and inserting before that row moves the BOM away from the start. Preserve the exact strings in JSON. Count `candidates` instead of returning a second status field:

```json
{"files":[{"file":"f","base":"<read token>","changes":[
  {"source_hunk_index":0,"block_index":0,"removed":[],
   "added":["new"],"op":{"type":"insert_before","text":"new"},
   "candidates":[
     {"target":{"lines":[1,1]},"context":"matches","before":[],"after":["tag","x"]},
     {"target":{"lines":[3,3]},"context":"matches","before":["tag","x"],"after":["tag"]}
   ]}
]}]}
```

Here `f` contains `"tag\r\nx\r\ntag\r\n"` and `tag` is the only context, following the insertion. Derive one operation per matched block. The same side has a real line at every match of that context:

| Change | Target at the chosen location | Operation |
| --- | --- | --- |
| Remove rows | Inclusive `lines` | `delete` with no added rows, otherwise `replace` |
| Insert with left context | Last line on the left | `insert_after` |
| Insert with right context only | First line on the right | `insert_before`, even at line 1 |

**Use the ordinary line operations.** Choose deletion if and only if the block adds no rows. Then join the added rows for replacements and insertions. Both `[]` and `[""]` would join to `""`, but only the latter supplies a blank line. For a nonempty list, joining with LF and [splitting the payload](specs/edit-composition/spec.md#requirement-preserve-the-composed-logical-lines) recovers every row. Never replace a neighbor to simulate insertion: that would also claim the line and could block an edit on its other side. A literal prefix would join `new` to `tag`.

**Hand off the selection.** For the second alternative, copy `file` and `base`, and pair its `target` with the block's `op` in an ordinary request:

```json
{"version":1,"files":[{"file":"f","base":"<read token>","edits":[
  {"target":{"lines":[3,3]},"op":{"type":"insert_before","text":"new"}}
]}]}
```

Keep both `removed` and `added` on every block, even if the caller can no longer reread the input. With no candidates, return `candidates: []`, no `op` and a `reason`: `no_context` for an insertion without a search pattern or `not_found` for a pattern absent from the file. The input hunk and block numbers identify the change. An array index is not an edit address.

Two blocks with one match each may claim the same line. Submit the chosen edits together to `preview`, `write` or `plan` so the ordinary binder checks the base and all conflicts. On a stale base, repeat discovery and review the new alternatives. Never substitute `current` or a token from another read.

### 3. Compose before lowering to effects

Use [edit composition](specs/edit-composition/spec.md). Combine inputs by concatenation, preserving order, duplicates and origins. A text move's `destination` is a zero-based index into its own request's `files` array. Resolve that reference and check the address form against the referenced entry's base before grouping. Keep the input ordinal with the index. An alias in another entry cannot supply a missing base or authorize a bare line number under `current`.

Group by resolved path, conjoin all conditions and bind one snapshot per file. Expand both ends of each text move on those originals. An empty edits list contributes a check. Only after expansion can a file with no edits be classified as check-only and skip decoding. A text operation with no net change still has claims, locations and reporting scope. Reject an empty batch. Regrouping inputs cannot change acceptance; permuting independent edits can change provenance but not effect. Do not deduplicate repeated writes.

Separate **what was read** from **what is claimed** and **what changed**. For example, the class name helps locate `A.f`, but changing just that name does not write the method. Conversely, replacing a line with identical bytes claims the line without changing it. Preserve the claim until all conflicts have been decided. Report a real witness, or the file for a combined failure with no attributable pair.

#### Select once, then interpret the operation

Resolve a code name, configuration path, kind/name query or observed reference on the bound original. The provider first identifies **which occurrence** the address selects, or where explicit creation could add a missing key. It then checks the operation on that subject. With the same source and provider, substituting another address for the same subject must preserve support, refusal, claimed writes and output bytes. The input position in an error still belongs to the actual request.

For each file, use the same provider for structural reads and edits. A `NodeRef` carries `{spans, subject, identity}` under the file's base. The subject is `Syntax(kind)` for ordinary syntax (including YAML) or `Config(role, shape)` for JSON and TOML. A `Member` is a key–value entry, an `Element` a sequence item and a `Root` a document. Each can hold a scalar, mapping or sequence. Only members have key names.

**Scope decision.** The project owner chose to exclude YAML configuration lookup and editing together. A path hit alone cannot tell the caller which other values a YAML alias shares or how a block scalar depends on surrounding whitespace. Maintaining those semantics would require a separate editor beyond the syntax parser. Use `ConfigFormat::of` for both reads and edits; a missing format is not an empty configuration. Keep the YAML grammar for ordinary syntax. Never reinterpret a configuration path or reference as a syntax target.

An occurrence can occupy several parts of the original. Record a nonempty list of half-open byte ranges in source order, without overlaps or duplicates. Use one range for a code node. Context can be partial; the reference must be complete. At binding, compare the list with the provider's ranges on the matched source. Do not sort, merge or repair a supplied list.

For a TOML table or array of tables built from several declarations, keep one span per contributing header or assignment, even when adjacent. Skip unrelated declarations, standalone comments and blank lines between declarations. A multiline assignment is still one declaration. The provider that issues the ranges must reproduce them at binding.

```toml
[a]
x = 1
[other]
z = 2
[a.b]
y = 3
```

Here `a` has four spans: `[a]`, `x = 1`, `[a.b]` and `y = 3`. Its reference skips the entire `[other]` section. Conversely, `a.a.b = 1` can give `a` and `a.a` identical spans, roles, shapes and even the same key name. Their identities must still distinguish the two positions in the document when read back in a fresh process on the same base. Resolve each reference to one provider-local occurrence during binding. A transient parser ID cannot serve as the external reference.

Expose one reference per displayed occurrence. In JSON and TOML, a kind/name selector matches roles and member keys, never parser kinds such as `key` or `array`. Do not issue or accept raw syntax references for keys, values or comments. Use explicit lines or file boundaries for raw edits. A missing suffix has no reference.

Use the decoded key as the member name for both lookup and filtering. A decoded empty string is a name.

A path is a query, not an occurrence ID. In `{"a":1,"a":1}` the two members remain distinct despite equal keys and values. A reference can select either one. A name filter lists both, but an edit by name or path is ambiguous.

Role and shape determine the meaning of the operation. The provider must also be able to express it on this original while preserving unrelated entries. A single range does not guarantee support, and several ranges do not by themselves prevent it. Reject the batch if the operation cannot be realized in full.

| Original subject | Permitted effects |
| --- | --- |
| Inclusive lines or anchors | Replace, delete or move a range; insert before or after a single line. Numbered coordinates are one-based. |
| Syntax node (including YAML) | Raw replace, delete, insert before/after, scoped regex, or move with literal affixes. These operations act on the selected syntax, not its parent. |
| Mapping member or sequence element | Replace one value or delete the whole entry with the required separators. |
| Sequence, whether at the root or held by an entry | Append one element. A scalar or mapping has no sequence tail. |
| Creation site | Add a nonempty suffix of keys to a supported mapping, or start the first mapping in empty JSON input. |
| File start/end | Insert literal bytes or locate a move destination. Both boundaries name one gap in an empty file. |

In `{"plugins":["a"]}`, `plugins` is one member with a sequence value. Replacing it changes only `["a"]`, deleting it removes the member, and appending adds to the sequence. The string inside is a separate, unnamed element. A root can supply a traversal or creation context, or a tail if it is a sequence. It has no parent entry to replace or delete.

#### Configuration requests

Use `--symbol` for code names and `--config-path` for settings. Like `--symbol`, `read --config-path` resolves one existing occurrence per file before paging. It returns the usual reference and base. Apply the same path independently to each file. A read with `--base` takes just one file. `preview`, `write` and `plan` share the lookup.

```sh
identedit read --config-path 'services[0]["sidecar.port"]' app.json
identedit write app.json --current --config-path 'services[0]["sidecar.port"]' --replace --text 9090
```

The second command deliberately looks up the path afresh. To edit the version you inspected, pass its `--base TOKEN` instead of `--current`. The JSON equivalent of the fresh request is:

```json
{"version":1,"files":[{"file":"app.json","base":"current","edits":[
  {"target":{"config_path":{"path":["services",0,"sidecar.port"]}},"op":{"type":"replace","text":"9090"}}
]}]}
```

Parse the [CLI path expression](../../../skills/identedit/references/config-path-patching.md#path-syntax) once. JSON takes the segments directly: strings are literal keys and nonnegative integers are zero-based sequence indices. No other segment type is valid. This avoids quoting a path expression inside a JSON string. `[]` selects the root (CLI: `--config-path '[]'`), `[""]` an empty key, `[0]` the first element and `["0"]` a numeric-looking key. Reject a missing path, a CLI expression containing nothing but whitespace or a JSON `path` that is not an array. `--kind member --name GLOB` searches the whole file by glob. Use a path or reference for a literal key such as `*`.

For an existing setting, its role and shape determine which operations apply: `--replace`, `--delete` or `--append` (`replace`, `delete`, `append` in JSON). Only a path accepts `--replace-or-create` (`replace_or_create`). A separate verb avoids a creation switch on unrelated operations. Supply one encoded value via `--text`, `--text-file` or JSON `text`. For example, `--text '""'` supplies two quote characters, while `--empty-text` supplies no encoded value and fails. Preserve the supplied spelling for the format checks. A reference still needs its own observed base.

#### Resolve paths on the original

Walk one direct child at a time. Compare keys with the same decoded names used by the reader, including empty strings. Resolve indices in the original sequence. If the requested key occurs more than once at any step, stop: `a.y` is ambiguous in `{"a":{"x":1},"a":{"y":2}}` even though only one branch contains `y`. An exact reference to that `y` needs no path lookup.

Build parent links and ordered children as the provider visits each entry. For writes, keep the original syntax and the link from each occurrence to its entry, value and contributing declarations through validation. A filtered row number, a key and even the full span list can each lose identity. Use that link rather than finding the target again by path or span. Neither the read response nor the fixed plan needs the parent links.

A read of `a.b` misses in both `{"a":{}}` and `{"a":null}`. Only the first supplies a parent for creation. The shared lookup must distinguish a missing suffix under a mapping from blocked descent before the reader reports a miss. Keep `delete` distinct from `replace` until the subject is known: an empty fragment can clear a code span but supplies no configuration value.

**Creation.** Normalize `replace_or_create` to `replace` on a match before checking operation support or reserving bytes. Create only if the parent is a supported mapping and the whole missing suffix consists of keys. JSON can traverse existing sequence elements. TOML can replace an existing value through an index but cannot create a key through one. Never invent a sequence, extend one by index or turn an existing scalar into a mapping.

Keep the caller’s configuration path through binding, including when `replace_or_create` becomes a replacement. Format rules explain why they refused an edit. The planner adds the path to that edit’s error, never a guessed path for a reference, selector or failure of the combined result.

Distinguish the input document, the supplied value and the proposed result. A failed validation of the result alone cannot establish that the edit caused the problem. If the same check also fails on the original, report that failure without changing which inputs the edit accepts.

| Original input | Root lookup (`[]`) | Creating a first key |
| --- | --- | --- |
| Empty or comment-only TOML | Existing mapping | Use that mapping |
| Empty JSON input (optional BOM and JSON whitespace) | No root or reference | Start a mapping at EOF, preserving existing bytes |
| JSON scalar such as `null` | Existing scalar | Reject descent |

A parse failure never proves absence. To start a JSON mapping, require an existing file with only an optional BOM and JSON whitespace and a nonempty path of keys.

#### Move lines or code

The source selects the unit. `--lines` and `--anchors` move whole rows. A symbol, selector or code reference moves one exact syntax span. The destination only says where. Neither operation reindents code or decides which comments and decorators belong to a declaration.

Two functions on one line have distinct references but the same `covering_lines`. An edit-time switch to widen a symbol to lines could take the other function too. Instead, expose the range at read time. Callers can inspect and adjust it before using it with any line operation.

Flag shorthand for `preview`, `write` and `plan`: `identedit write a.py --base "$base" --lines 8-15 --move-after 30`. This puts the block after original line 30, without renumbering anything in the request. The equivalent JSON is:

```json
{"version":1,"files":[{"file":"a.py","base":"<read token>","edits":[
  {"target":{"lines":[8,15]},"op":{"type":"move","destination":0,"gap":{"after":{"lines":[30,30]}}}}
]}]}
```

Use `--move-before` or `--move-after` with one line number or `LINE:HASH` in the same file. Accept either source unit. Lower these flags to entry 0, repeating the destination number or anchor to denote one line. Use `--request` for a different file, a file edge, a node gap or literal affixes. JSON always names a `destination`, even for the source entry itself.

Choose one `gap`: `before` or `after` a single line, `{"boundary":"start"}` or `{"boundary":"end"}`. A line runs from before its indentation through its terminator, or to EOF. These gaps work in any existing UTF-8 file, including configuration files. A code move can also name `before` or `after` a code node. Failed selection never falls back to another address.

**Line range.** Take the ordered contents of the selected rows, preserving indentation and empty rows. Omit the last terminator: it does not create another row. Delete the range under the source's line rules and insert the rows under the destination's. Never use the bytes consumed by deletion as the payload: cutting an unterminated suffix can also consume the preceding break. Reject a node gap or any `prefix` or `suffix` field, even an empty one.

One blank row is a nonempty block. In an empty file, start and end name one gap: use LF between rows, no leading separator and a final break only for a blank last row. Otherwise the edges mean before the first or after the last line.

#### Move a code fragment

Cut a nonempty code span `[s,e)` and insert `prefix + original bytes + suffix` literally. Each affix defaults to `""`. A node gap is the target node's start or end offset. A zero-width node can locate a gap but cannot supply the moved text, even with affixes. A configuration occurrence cannot serve as a code node.

To append `f` from `a.py` after line 1 of `b.py`, supplying a literal LF:

```json
{"version":1,"files":[
  {"file":"a.py","base":"<a token>","edits":[
    {"target":{"symbol":"f"},"op":{"type":"move","destination":1,
      "gap":{"after":{"lines":[1,1]}},"suffix":"\n"}}
  ]},
  {"file":"b.py","base":"<b token>","edits":[]}
]}
```

In `"def g(): pass\r\n"` the gap after `g` is 13 and the gap after line 1 is 15. Neither converts the LF. After an unterminated `"x"`, the example would concatenate `x` and `def`. Supply a prefix to separate them, or move the whole line instead. A decorator outside `f` stays behind and could attach to the next function.

#### Plan both ends together

In `crates/guarded/src/plan.rs`, split source binding from finalizing `PlannedSource`. A destination can sort first, have no local edits or send another block back. Bind the originals involved before composing either file. Resolve each local or incoming address once. Share the line index and any node catalog within a file. Retain source slices rather than a copy of the file per move.

Expand each text move into an ordinary removal and insertion with the same original edit position and distinct `Source` and `Destination` roles. Send line operations through `Lines::compose`. Include literal writes in the common conflict check in `compose.rs` even at a destination with no node lookup. Carry the role through `ResolvedWrite::freeze`; ordinary writes use `Edit`. No separate text-move record or interpreter survives in the plan.

Check both ends against all claims, including each other. Only the destination gap is claimed, not the node or line used to find it. Moving two functions just before each other fails: the insertions touch the deletions. Opposite transfers to disjoint gaps can succeed. Report a self-conflict once with the offending gap, or both origins for competing edits. Freeze both contributions or neither, even when the bytes stay the same.

#### Combine claims on the original

Compare claims on the original. Two nonempty byte spans conflict if they intersect. An insertion conflicts with another at the same gap and with any span it touches, including either endpoint. Count separators consumed by a deletion as part of its span.

Keep the original line claim until conflict checks finish. Replacements and deletions conflict if they share a line, even an empty one. Inserting before or after a line claims only the gap. For a line replacement, let `s` be the first line's start, `c` the end of the last line's content and `t` the end of its terminator (`t = c` if absent). The replacement covers `[s, c)`, including any internal line breaks. Compare independent byte edits as follows:

- An insertion at `p` conflicts if `s ≤ p ≤ t`. The retained terminator extends this guard without becoming part of the content rewrite.
- A nonempty write `[a, b)` conflicts if `a < c` and `s < b`. For a single empty line (`s = c`), this requires the write to cross that position.

Order accepted forward contributions by `(start, end)` in the original. A write ending at the empty line comes first, then the line replacement, then a write starting there. Keep the middle contribution even when it emits nothing. Once frozen, the sequence itself determines the order (§4).

An empty byte span alone cannot identify an insertion. In `"\ny"`, replacing line 1 with `"x\n"` and inserting `"x"` before line 1 both emit `"x\n"` at offset 0. Only the replacement blocks an insertion at offset 1, just after the original LF.

**Read text in the unit of the operation.** In `guarded::request`, `Site::insert` requires nonempty text for direct insertion at a file edge or code node. Code replacement and scoped substitution can remove text with `""`. A [configuration edit](#configuration-requests) that takes a value needs one encoded value.

For a line replacement or insertion, split on CRLF, CR or LF and keep empty parts. `""` supplies one blank row, `"\n"` supplies two and deletion supplies none. Validate the same way for numbers and anchors, flags and JSON, `preview`, `write` and `plan`. Keep the base checks in §2. Use `Lines::insert_lines` for both incoming rows and direct line insertions.

Resolve all logical line ranges on the original before choosing separators. Inserting before `i+1` and after `i` names one gap. Use the preceding terminator there, the first line's style at the start, or the nearest preceding style at unterminated EOF, defaulting to LF.

Use the first selected line's terminator between replacement lines. If it has none, use the preceding surviving line's ending or LF at the start. Keep the last selected line's terminator after the replacement.

Preserve the file's final newline convention unless the last surviving line is empty: it needs a terminator to remain visible. At unterminated EOF, a payload ending in a break repeats its internal separator to terminate the final blank. An empty replacement instead takes the preceding surviving line's ending or LF if none survives. For example, replacing lines 2–3 of `"a\nb\rc"` with `"x\n"` gives `"a\nx\r\r"`, while `""` gives `"a\n\n"`.

When deleting a suffix of an unterminated file, determine the last surviving line from the original and the logical line edits alone. If it is nonempty, include its separator in the first deletion of the suffix. If it is empty, keep its separator. Deleting every line leaves zero bytes.

Check where the combined line edits join. A bare CR followed by an empty line ending in LF would read back as one CRLF. Insert a CR immediately before that LF, in the replacement supplying the LF or the rightmost splice touching it from the left. This keeps both bytes and changes the empty line's ending to CRLF. A replacement that fills the blank instead needs no adjustment. Freeze these contributions before merging independent raw writes. Do not normalize the merged file or rerun line rules on an inverse.

A line replacement supplies logical lines. A code edit specifies only which text to change. The two can produce identical bytes on their own yet [compose differently with a deletion](specs/edit-composition/spec.md#requirement-keep-code-edits-literal-in-mixed-batches). Check code edits against the fixed line claims, including any separators the deletion consumes.

Expand regex captures against the original selected text, including strings and comments. Retain each match span, not a replacement of the enclosing function. Reject invalid patterns and zero matches. Treat zero-width matches as gaps subject to the same conflict rules. A whole-node replacement still conflicts with interior substitutions.

Validate [capture references](specs/edit-composition/spec.md#requirement-validate-capture-references-before-substitution) in `guarded::text` when preparing the operation for either input form. Use the regex engine’s interpolation grammar for both validation and expansion. Resolve indices (including group 0) and names against the compiled pattern, not just the groups present in one match. The library otherwise silently substitutes empty text for an unknown group. In `$1_new`, the whole `1_new` is the reference. Use `${1}_new` for group 1 followed by `_new`, or `$$` for a literal dollar. Do not reject a valid expansion just because it is empty.

#### Plan configuration writes by parent

The provider checks each operation on its original occurrence, regardless of address. Keep the [format restrictions](../../../skills/identedit/references/config-path-patching.md#rules) except where this proposal changes them. Check three things separately:

1. **Logical target.** Replacing or deleting an entry conflicts with another structural edit of that entry or its descendants, even across sections. Two appends compete for the same sequence tail. Appending and editing an existing element can coexist if their byte claims allow it. Claim the first missing key under the original parent occurrence. The same key in different objects is independent. Two creations of the same missing prefix compete even at different insertion sites.
2. **Write extent.** Replacing a value claims its representation, deleting an entry claims every part and its assigned separators, and appending claims the insertion site and punctuation. Creating a key claims one insertion gap, including any punctuation and missing parent declarations in the inserted text. Do not treat the reference spans as a list of replacements.
3. **Rendering context.** A provider may inspect or render the enclosing object to check a value. That does not reserve the object. Unlike the 0.9.0 container replacement, a large rendering context alone cannot exclude a raw edit of a sibling.

After checking logical conflicts, [assign commas](specs/edit-composition/spec.md#requirement-assign-separators-once-per-container) to consecutive runs of deleted siblings in original order. Each entry takes its following comma, if present. There is one exception: if a run ends the container, a sibling survives before it and there is no trailing comma, each entry takes its preceding comma instead. Deleting `2` and `3` from `[1,2,3]` thus removes `,2` and `,3`. Deleting everything removes each comma once, including any trailing comma. Keep intervening comments outside the deletion spans.

Choose append punctuation from the surviving entries and separators. Preserve standalone comments.

When a line comment follows the last element of a TOML array, leave it on that line. Insert a missing comma before the comment and the next element after it. Both writes belong to the append, but only the second carries the value.

For strict JSON, insert after the last member, just inside the opening brace of an empty object, or at EOF for the first object in a blank file. Copy separator style from the original object. A replacement of its last value ends at that same gap and conflicts, even if the replacement is a no-op.

For TOML, use the last direct assignment’s closing line, including any inline comment and line ending, or the header line of an empty table. A root with no assignments takes new keys before the first table or array-of-tables header line, after any BOM, or at EOF if no header exists. Append new table blocks at EOF. Keep [original bytes](specs/edit-composition/spec.md#requirement-insert-toml-keys-at-fixed-positions-without-rewriting-existing-text), but do not infer comment ownership, groups or sort order. For instance, a new root key can separate a comment from the first table. Encode table names and assignment keys with the same TOML key writer. Check implicit table declarations against the original: a dotted assignment can already preclude an explicit header.

For TOML documents, treat a bare CR as a line ending even when the same document contains LF or CRLF. Use the same length-preserving parser view for lookup, the rendered configuration and the extra TOML check when declaring an implicit table. Determine placement and build writes from the original bytes. This does not relax TOML syntax for a supplied value.

Preserve blank lines when [composing line edits](#combine-claims-on-the-original). A TOML insertion or deletion can bring a CR and an LF together. Keep both bytes and let them form one CRLF. Adding a CR to preserve the blank line would leave an extra line if another edit deletes or fills it in the same batch.

Fix these spans and gaps before checking physical conflicts in the common composer. Do not move a comma to accommodate a line edit or shift an append away from a deletion endpoint. Keep each part with its request origin for conflict reporting and [inversion](#5-reverse-the-effect-not-the-request).

Check each payload in context, then check the combined format edits on the original without independent raw edits. Each replacement, append or created leaf supplies one value. Account for every surviving entry in order, preserving duplicates and all content outside the requested changes. Deleting an element can shift indices but cannot retarget another edit. A map that collapses repeated keys cannot establish this: in `{"a":1,"a":2}`, replacing `1` with `10, "a":99` would add an entry without changing the final lookup of `a`. Reject the batch if the provider cannot establish these properties.

Check the surviving parent even if every byte of its children changed. Count new declarations alongside surviving ones when locating the first declaration of an implicit TOML ancestor. Removing its original last child need not remove the ancestor: a new section at EOF can keep it alive, after a previously later sibling.

In TOML, after `[[items]]` and `name = "a"`, a later `[items.meta]` still belongs to that element even across `[other]`. Inserting a new `[[items]]` immediately after the name would transfer `meta` to the new element. A valid append must preserve that ownership. Reject a comment after the supplied inline table: when expanding the table, there is no unambiguous field to attach it to.

Emit literal replacements at the claimed spans and insertions at the claimed gaps. Applying just these format writes to the original must reproduce the checked format rendering byte for byte. Merge them with the raw writes on the same original, copying every unclaimed interval unchanged. Keep each contribution distinct, including adjacent and equal-value edits. This lets a line edit of `b` survive a member edit of `a` even when both lines are inside the object the provider rendered. Never rediscover ownership by diffing two buffers: equal substrings can occur more than once.

For example, changing `a.x` cannot itself change `b.y`. A separate line edit may explicitly change `b.y`. A raw edit can also rename `[a]` or even put the selected bytes inside a TOML multiline string. The contract locates `a.x` in the original. Finding an equal `a.x` elsewhere in the final text would not establish that the edited bytes still serve that role. We do not track that property for either code or settings.

In TOML, determine which containers remain after combining all format edits. Deleting both `a.x = 1` and `a.y = 2` leaves no `a` if those assignments alone defined it. The same rule applies up the chain of implicit parents. Keep an explicit `[a]` even if it becomes empty. Do not synthesize a declaration or an extra edit for an implicit parent.

A `[[items]]` header declares one element. Removing its last field leaves an empty element. Removing the last element leaves no `items` member. In contrast, `items = [1]` has its own assignment, so deleting the element leaves `items = []`. The inverse restores the original declarations from the recorded edits.

### 4. Freeze only what execution needs

Follow [reviewed plans](specs/reviewed-plans/spec.md). Record each existing file's resolved path, operand spellings, source version and origins. Keep a check-only entry or a text effect with its result digest and reporting scope. Resolve selection, claims and format obligations at planning time. Execution checks the recorded conditions and reconstructs the proposed bytes without repeating selection or rebuilding claims.

A text effect contains a nonempty sequence of literal splices: `{span, replacement, origin, role}`. One operation can contribute several, as with a scattered member or scoped matches. Order all contributions for the file together. For each `[start, end)` require `0 ≤ start ≤ end ≤ input length` and `end ≤ next start`. Copy untouched bytes up to each span, emit its replacement and advance the input cursor to `end`. Copy the remaining suffix once.

The conflict rules in §3 govern independent requests. A fixed plan already orders its edits, including several insertions at one gap or an insertion touching a replacement. Preserve that sequence through saving, loading, preview, execution and inversion. The origin identifies the contributing request, not the execution order. Do not group by origin, merge adjacent edits or check request conflicts again.

Before lowering, mark each file touched by a structural operation, including both ends of a code move and creation on an empty file. A line move alone requests no diagnostics, even if it inserts exactly the same bytes. Choose the provider family and grammar policy per file, independently of whether locating a gap required parsing. For a file that only receives code at an explicit line or boundary, record `fallback` with `no_parser` if no bundled parser matches. A node address on either end requires a parser. Use this policy for diagnostics on the proposed text (§7). Store neither a cached verdict nor a `current` lookup, query, regex program, executable hook or library path.

Resolve existing parents through the filesystem before joining the final component. Reject final symbolic links and unresolvable parents. Bind relative operands to the physical invocation directory, not the plan directory. Recheck every spelling, including aliases grouped together, and compare resolved paths without lossy display conversion. Distinct paths identified as the same underlying file by the platform's duplicate check conflict within a batch. Between commands an inode change alone is harmless. A missing source fails the check even if the original was empty.

`guarded::source` checks the final file name on the original OS string. Component iteration alone can discard a trailing separator or `/.`. Use the same rule for targets, plan outputs and both file paths in a saved binding. Only a live source must already be a regular file. Check that on the resolved path used for reads and replacements. Publication instead requires an absent entry.

Renaming over one of two hard links separates the names. Undo can restore the bytes but cannot reunite them. Do not offer a force option, write through all names in place or try to recreate the links. For `plan`, compare each composed result with its original, then check the changed paths only after ruling out duplicate files. Use path metadata without taking a new lock. A move can change a destination with no local edits. Do not store link counts: a new name can appear without changing the path, bytes or identity.

Windows resolves a canonical parent in the verbatim namespace. Before looking up the parent, compare the native absolute path of the whole operand with the absolute parent joined to the unchanged name. Reject a mismatch rather than choosing between two files. An alternate data stream is not a separate directory entry. Unix resolves parent links and `..` together through the filesystem.

Keep each supplied spelling with its input ordinal and file index, in request order at each resolved path. Preserve these pairs on save and inversion for [display](#account-for-every-checked-file) and [error attribution](#attribute-the-cause-before-reporting-recovery). Check every binding. Never use a display name for a guard.

In `guarded::cli`, parse `plan -o` (`--output`) and both `--save-inverse` arguments with one [output path rule](specs/reviewed-plans/spec.md#requirement-distinguish-plan-files-from-standard-input). Reject the bare token `-` as a usage error before reading requests or plan bytes. Preserve the native spelling, including `./-` for a file named `-`. Stripping `./` would turn the returned name into stdin on `preview --plan` or `apply`.

Use one publisher for forward and inverse plans. Reject target paths even when the filesystem treats different spellings as the same name. Before staging the plan, check that the output entry is absent, then recheck every target binding. In the opposite order, a target removed between checks could leave its name free for the plan.

Stage a complete private file beside the requested output. Publish without replacing any entry, including an empty file or dangling symlink created after the initial check. For `plan`, proceed only on a successful `planned` receipt. Redirecting stdout saves a receipt or an error, not a plan.

`guarded::plan::publish` owns the [installation evidence](#publish-before-installing-targets). Carry one of `NotInstalled`, `Unconfirmed` or `Installed` with the cause. Failures before `persist_noclobber` are `NotInstalled`. An error from that call is `Unconfirmed`, even for an apparent name conflict. Success establishes `Installed` before directory sync. On error, stop without retrying or removing the output.

Version 1 is a private JSON artifact with `version`, `inputs` and `sources`. Encode sources as a sequence, not an object keyed by display paths. Preserve the native OS representation of each resolved path and physical working directory. Store each input’s ordinal, digest and edit count per file in request order, before routing moves. Store positions as indices and derive JSON pointers for reports.

Keep the [v1 binding](specs/reviewed-plans/spec.md#requirement-keep-native-bindings-through-undo) distinct from its public projection. Use `PathValue` for `Binding.file` on the first operand and every alias. Require the existing native tag on every `resolved`, even when the path is ASCII. Relative operands also require a tagged physical `cwd`. For absolute operands, `cwd` stays absent or null.

After checking any expected digest, use the same native decoder for all tagged paths, including `resolved` and any `cwd`. Check the tag, duplicate and extra members, unit range, empty sequences and NUL before looking up a target. A NUL in a directory makes the plan invalid even if the target is missing. Never re-encode an old plan to verify it. Older readers that expect string operands cannot open new plans or inverses containing native objects in `file`. Check the recorded absolute locations for navigation components without resolving them. Only the original operand can contain `.` or `..` on the way to a file. A root directory is a valid `cwd`; it needs no file name.

On load, reject duplicate sources, inconsistent aliases and invalid reporting descriptors without consulting the filesystem or loading a grammar. Account for each file position once, including checks. Each edit contributes one or more ordinary splices at its own file, or one source and one destination in the same request. Either end can own the original edit after inversion. Check splice order and direction as stored. Locked preflight checks the actual bindings, versions, byte bounds, UTF-8 boundaries and reconstructed result digests before any write.

Read a saved plan once. Compute `plan_digest` over those exact serialized bytes and compare any supplied digest before decoding or accessing targets. [Require `--expect DIGEST` on every apply](specs/reviewed-plans/spec.md#requirement-identify-the-reviewed-artifact), including `apply - --expect DIGEST` and inverse plans. A failed `plan -o P` can leave a valid older plan at P. Checking the target version cannot distinguish two plans for the same input. `write` serves callers who want to execute fresh requests without an artifact.

Keep `--expect` optional for `preview --plan`. A caller can review a trusted file without a saved receipt. Pair the diff with the digest from that same invocation: JSON returns `plan_digest`, and `--diff` prints `plan_digest=D` on stderr. Do not fetch a digest later for a diff seen earlier. The plan at the path may have changed. For stdin, retain the original bytes and supply them again to apply; preview consumes its stream.

`apply` returns the consumed `plan_digest` on success. A requested `inverse.plan_digest` names the new artifact, not the input. `write` has no input plan digest. A digest pins bytes, including the reporting policy, not the author, a prior review, checker availability or findings.

### 5. Reverse the effect, not the request

Let `A` and `B` be the bytes at all bound paths before and after the fixed edits in `P`. For verified `A`, the renderer can return both `B` and a plan `Q` on `B`. Require two laws:

- **Same forward effect.** Discarding `Q` gives the ordinary render of `P` on `A`. Both modes check the same inputs and result digests and reject the same mismatches.
- **Reversal.** Rendering `Q` on `B` with inversion returns `A` and a plan equivalent to `P`: same bindings, guards, request provenance, reporting policy and ordered splices, including their origins and roles.

Require both laws for each new edit kind. Neither extends to the transaction. An occupied inverse path can prevent an otherwise valid commit. Conversely, a commit and a [failed recovery](specs/edit-execution/spec.md#scenario-the-inverse-still-matches-after-failed-recovery) can leave the same target bytes and the same inverse.

#### Collect the inverse during locked preflight

Keep no undo history by default. The `--save-inverse PATH` option on `write` and `apply` uses the same destination rules as `plan -o PATH`. The caller supplies the path for this invocation. Keep it out of requests and saved plans. Managed history under XDG state would require separate opt-in and a retention policy.

`guarded::execute` owns the locks and live path checks. It distinguishes preview, commit without saving and commit with an inverse path. In all three cases, `guarded::plan` verifies each snapshot’s binding and version, renders any text once and checks the result digest. This calculation needs no open file. When the caller requests an inverse, collect it during the same calculation:

- **Text:** Derive the inverse base token from the bound path and complete proposed bytes. Compute the inverse result digest from the original bytes. Even when edits cancel, keep each inverse splice and the reporting scope. Neither direction writes unchanged text.
- **Checks:** After verifying the bytes, carry over the original condition and all operand bindings. Keep the lock, but release the byte buffer. An all-check batch is its own inverse.

Derive one inverse splice per forward splice. After copying the preceding untouched bytes, let `a` be the current output byte offset. Emitting a replacement of byte length `n` gives the span `[a, a+n)` in the result. The inverse replaces that span with the verified original bytes of the forward splice. Keep its origin, including the input ordinal and pointer. For a text move, swap `Source` and `Destination`. The reverse source includes any inserted affixes. A [line break adjustment](specs/reviewed-plans/spec.md#scenario-undo-a-line-move-across-mixed-endings) can make the reverse destination a replacement rather than a gap. Other roles stay unchanged.

Keep inverse splices in file order. Between any two replacements the inverse sees exactly the same untouched bytes as the forward plan. Its spans therefore remain ordered and disjoint, even when several are empty at one position. Reversing again exchanges the slices back and recovers every original offset, replacement, origin and role. This argument needs the verified input and the ordered splices, not the subject's ranges or a reverse lookup.

Consider two scoped substitutions with empty replacements on `abcde`: X matches `b` and `d`, Y matches `c`. The result is `ae`. All three inverse spans are `[1,1)`. A streaming renderer emits `b` (X), `c` (Y), `d` (X). An in-place renderer visits them backwards: `ae → ade → acde → abcde`. Only the final buffer is installed. Grouping by request would produce `abdce` or `acbde`. Even when the three bytes are identical, grouping loses the original attribution.

Assemble `Q` in `guarded::plan` from the same traversal of `P`, keyed by resolved path. Keep every spelling and the original `inputs` table (ordinals, request digests and edit counts before routing moves). Each checked source contributes exactly one action, even a binary check with no output text. Finish only after the whole traversal succeeds. On failure discard the partial result.

The write list drops checks and unchanged text. The receipt can omit locations, and no digest supplies deleted text. Collecting inverse splices adds no target read, second render or diff. It does cost space for original slices and metadata, plus the work of hashing the text buffers, encoding the plan and publishing it.

#### Publish before installing targets

Pass the writer either no inverse or the destination paired with the complete `Q`. Under the same locks, [prepare every replacement](#prepare-all-replacements-before-the-first-write), then call the [plan publisher](#4-freeze-only-what-execution-needs) once if requested. A no-op skips target preparation and the pre-install recheck but still attempts the requested save. Even an all-check commit fails if that save fails.

After a successful save, keep the publisher’s `{output, plan_digest}` instead of `Q`. Never reopen the path to identify the saved bytes. On `committed`, include that pair as `inverse` exactly when requested, even with `changed: false` or `--no-diff`. For `write` and `apply`, omit success fields from JSON errors and report the following:

| Failure point | `status` | `error.publication` |
| --- | --- | --- |
| No save requested | `rejected`, `rolled_back` or `rollback_failed` per [§6](#recover-the-visible-prefix) | Absent |
| Save requested but not started, e.g. digest mismatch or failed preparation | `rejected` | Absent |
| Publisher fails before calling the no-replace install, including on a binding recheck | `rejected` | `{output, published: false}` |
| The no-replace install itself [reports an error](#risks--trade-offs) | `rejected` | `{output, published: null}` |
| Plan installed but its directory sync fails | `rejected` | `{output, published: true}` |
| Save succeeds, then the batch recheck or first install fails before any replacement takes effect | `rejected` | `{output, published: true}` |
| A target replacement became visible after the save, then the transaction failed | `rolled_back` or `rollback_failed` | `{output, published: true}` |

The publisher rechecks bindings, not contents. Suppose C is check-only and another writer intervenes while the last replacement is being prepared. Redirect an alias of C and the publisher rejects that entry before saving. Change only C’s bytes in place and the save can succeed, but the subsequent batch recheck rejects the stale source. Both commands report `rejected`, with different publication evidence.

Keep the publisher’s own errors intact. After a successful save, cover the entire batch recheck and install loop with one error path. Attach publication to the [attributed cause](#attribute-the-cause-before-reporting-recovery) before recovery classifies the outcome. `guarded::error_response` reads `GuardedFailure` at the outer level. Wrapping it in `PlanPublication` would hide the recovery status and paths.

Never infer commit from publication or delete a published plan on failure. [Recover only visible writes](#recover-the-visible-prefix): if `(a, b)` should become `(x, y)` but only the first write succeeded, `Q` expects `(x, y)`, not `(x, b)`. Conversely, if all replacements became visible and recovery could not restore any, `Q` can pass every check despite `rollback_failed`.

#### Pin each direction separately

In `apply change.plan --expect P_DIGEST --save-inverse undo.plan`, `--expect` pins the bytes read from `change.plan`. The committed `inverse.plan_digest` identifies the bytes written to `undo.plan`. Pass it as `Q_DIGEST` in `apply undo.plan --expect Q_DIGEST`. Two edits can both produce `b` at the same path, one from `a`, one from `c`. Both inverses accept `b`, but only one restores `a`.

Use ordinary preview and apply for `Q`, with fresh preflight against all of `B`. Render the complete restoration before any target write. Check the proposed restoration under the recorded syntax policy. Do not rerun selectors or require a successful parse in either direction. Undoing a repair can restore a broken file.

For redo, a retained `P` with its own digest can be checked again on `A`. Otherwise, for example after an immediate `write`, request an inverse at a new path when applying `Q`. Use `inverse.plan_digest` from this new receipt for redo, not the top-level `plan_digest` for `Q`. Even whitespace in the original serialized `P` affects its digest, so the new plan need not match it.

#### If the commit receipt is missing

Inspect the current targets, including any paths reported as unresolved. Never repeat the command or apply an inverse automatically. A stale comparison on one path cannot establish the state of the whole batch.

- With an independently retained digest for `Q`, stop if the candidate differs. If you decide to undo, pass that digest to `apply --expect` so a later substitution also fails.
- Without that digest, treat a trusted candidate as a [new proposal](specs/reviewed-plans/spec.md#scenario-review-a-candidate-after-losing-the-receipt). Check the paths and proposed restoration in the JSON preview with its diff. If you accept that edit, pass the preview’s digest to `apply --expect`. The preview identifies the current plan, not what happened earlier.

### 6. Admit the batch once and record effects at commit

#### What survives review

The CLI sends the planner’s `FixedPlan` for request preview and `write`, or decodes one for `preview --plan` and `apply` (§4). Both preview forms enter the same read-only preflight. Only `write` and `apply` can request write access to targets. Source acquisition supplies bytes and identity. Only the transaction may replace or restore targets. Neither the artifact digest nor a successful preview says the sources still match.

Acquire locks in deterministic resolved-path order. Check each opened file for duplicates before locking it: a second lock on a hard link can look like contention. Preview and check-only entries need only read access and shared locks. Text commits open for reading and writing and take exclusive locks up front, even for cancelling edits. Never upgrade a reader. Preview releases its locks before returning. Commit holds every source lock through success or recovery, then releases them.

For every preflight, including preview and inverse execution, verify all operand spellings and complete source versions. Reconstruct the proposed bytes from the locked inputs. Read through the locked handle: a second reader can conflict with the lock on Windows. Report stale bytes with the same path-bound version tokens as discovery, including on late checks.

Once the locked input and proposed bytes are verified, check the link count on the held file only if the bytes differ. Use Unix `nlink` or the `NumberOfLinks` field from Windows `FileStandardInfo`. One passes this check, two or more mean `hard_linked`, and zero or a failed query means `link_count_unavailable`. Zero can mean the name disappeared. Preserve earlier path, identity and version errors.

#### What authorizes a replacement

| Decision | What must match |
| --- | --- |
| Reuse a plan across commands | Every operand’s bound location and the complete bytes there (§4). |
| Detect a duplicate within a batch | Two distinct bound paths identify the same file by the platform’s duplicate check. |
| [Replace a target](specs/edit-execution/spec.md#requirement-guard-each-target-replacement) | The path still names the locked file, its bytes still match the original and it has exactly one hard link. |

An identical copy at the same path before `apply` can satisfy the plan. Substituting that copy after locking defeats the replacement check. Conversely, rewriting the locked file in place can preserve its identity, size and timestamp while changing the bytes.

Compare device and inode on Unix, or volume and file ID on Windows. Windows reserves [128-bit IDs with all bits zero or all bits one](https://learn.microsoft.com/en-us/openspecs/windows_protocols/ms-fscc/98860416-1caf-4c80-a9ab-8d61e1ccf5a5). Two unavailable IDs never prove a match. In that case fall back to canonical paths only for duplicate detection. Size and timestamp changes can flag a mismatch but equal metadata cannot establish identity. Preserve actual I/O errors.

Derive the ordered writes from the checked sources whose proposed bytes differ. Keep the entire checked batch: `edit A` and `edit A, check B` have the same writes but different conditions. An unchanged text edit keeps its exclusive lock, locations and reporting scope. After preflight, collect [diagnostics](#keep-diagnostics-independent-of-commit) for JSON results. If no target needs replacement, publish the inverse if requested (§5) and return.

If a commit needs any replacement, require a usable identity for **every** locked source at preflight. Reject before staging if one is unavailable. A new check-only file with the same bytes would otherwise pass while the lock still protects the old file. Distinguish unavailable identity from an observed path change: rereading the same file may never supply an ID. This requirement does not apply to preview or commits without replacements.

#### Prepare all replacements before the first write

Suppose A and B will change and C is check-only. B can pass preflight even though its directory cannot accommodate a temporary file. Installing A before preparing B turns that failure into a rollback. Checking C before preparing B can also miss a change to C during that work.

After collecting diagnostics, use the following order for `write` and `apply`, including a saved inverse:

1. **Prepare every changed file.** Before creating each adjacent temporary file, recheck the target’s spellings and locked identity without rereading its bytes. Write the proposed text, apply permissions from the locked source and sync the temporary file. Keep its handle open in a mode that permits rename. Establish its identity now, while the transaction still knows which file it created. Once all replacements are ready, briefly open each directory that needs syncing without closing any source or staged file. This catches missing read access or a shortage of file descriptors before the first replacement. The later sync can still fail.
2. **Publish the inverse if requested.** Preparation failure leaves the targets untouched and publishes nothing. A successful save (§5) survives a later failure.
3. **[Recheck the whole batch](specs/edit-execution/spec.md#requirement-prepare-the-whole-batch-before-replacing-any-target).** Verify that each spelling resolves to its bound path and that the path still names the locked file. Read the complete bytes through each locked handle and compare them with the planned base, including checks and unchanged text. Release each check-only buffer after comparison. Check the first write target last so it can be replaced immediately. Reject without replacing any target if a check fails.
4. **Install in order.** Immediately before each later replacement repeat the same check for that target alone. Verify each staged name against its held handle before rename. Record each visible replacement before syncing its directory. On failure stop installing and recover the visible prefix.

For a successful commit with replacements, the transaction reads the first target twice, later targets three times and other sources twice, including preflight. It never rescans the whole batch per write. These checks are separate observations, not a snapshot. An outside writer ignoring the locks can still change C after its last check.

Keep one prepared entry per replacement: a reference to the checked text, the temporary name and the open file with its identity. This requires space and handles for all replacements at once. Discard uninstalled entries on failure, cleaning up only temporary names still owned by the transaction. Never treat a prepared file or a published inverse as a target effect.

Repeat the link check with the other replacement checks in steps 3 and 4. An isolated count before saving the inverse could describe a file that no longer occupies the target path. A link created during preparation can therefore leave a saved inverse but no installed targets. Neither a final check nor the lock prevents every external link or rename race.

#### Recover the visible prefix

Transfer the checked text reference and held file into the recovery log as soon as the replacement is visible. An ID can be reused after deletion, so keep the handle through commit or recovery. For writes A then B, failure before B’s rename leaves `[A]`. Failure syncing B’s directory leaves `[A, B]`.

On some filesystems, [rename can take effect even if it reports an error](https://man7.org/linux/man-pages/man2/rename.2.html#BUGS). If a forward rename reports an error, check the destination once against the identity recorded while staging. If it matches, log the replacement before propagating the original error. Matching bytes alone do not establish identity. Never retry the rename or continue installing.

Exact accounting assumes the failed rename either changed nothing or left the staged file identifiable at the destination until that check. If the lookup fails or finds another file, the report can miss a replacement that was briefly visible.

Visit the log in reverse order. The full inverse requires the complete result (§5). The original lock follows the old file. Holding the replacement open preserves identity but does not reserve exclusive access. Take an exclusive lock on the installed file at the bound location, never through a redirected operand. Immediately before restoring, verify that location, the installed identity and the exact proposed bytes.

Skip a contested or unverifiable path. Restore the original bytes with the saved permissions where safe, then verify the original bytes at the bound location. A failed restore, including a late sync error, or a failed verification leaves the path unresolved. Continue with independent entries. The restored and unresolved paths must partition the visible writes. [Report the outcome](specs/edit-execution/spec.md#requirement-report-failure-at-the-effect-boundary) with the original cause and any publication evidence.

Automatic recovery restores bytes at the bound path, not the original inode or its links. Do not require a single link for recovery: abandoning a verified installation could lose the only copy of the original bytes. An additional name for the installed result can retain the edited bytes. Applying a saved inverse later is a new commit and needs the ordinary link checks.

### 7. Derive the answer before discarding the buffers

Return JSON on stdout by default for edit commands. After exit 0 with a JSON receipt, use `jq -e '.status == "committed"'` to check completion. Read `.changed` only in that branch: false means a successful no-op. `planned` confirms plan publication. `preview` reports a checked proposal with `would_change`. Neither commits the edit. Tag the [preview source](specs/edit-execution/spec.md#requirement-preview-a-request-or-a-saved-plan) at the CLI boundary. Only the loader can supply a preview’s `plan_digest`. Never serialize an in-memory proposal just to assign it a digest.

#### Account for every checked file

In `guarded::execute`, classify each source after routing moves and assembling the proposed bytes. Use the same classification to select replacements and [report effects](specs/edit-execution/spec.md#requirement-count-net-effects-by-input-file). Preview reports the comparison after the whole batch passes. Only the transaction can confirm a commit, including any requested inverse publication even on a no-op. On failure return the cause and recovery outcome instead.

| Checked action | `file_effects[].effect` | Needs replacement on commit |
| --- | --- | --- |
| Check only, possibly binary | `check_only` | No |
| Text, original and proposed bytes equal | `same_bytes` | No |
| Text, original and proposed bytes differ | `different_bytes` | Yes |

Give each resolved path one row with `file`, `effect` and [reporting scope](#keep-diagnostics-independent-of-commit) in the [lock order](#what-survives-review), using the first spelling in request order. `checked_files` is the list length. Count `different_bytes` rows for `change_count` and use `change_count > 0` for the phase's flag. Inversion swaps the buffers, preserving their equality. A file with no local edits can receive a move. A JSON replacement can preserve the numeric value but change the whitespace. Compare bytes, not edit counts or parsed values.

Even with `--no-diff`, a caller can list the files a commit changed. A changed-files list alone cannot tell whether B received an edit with identical output or only a check once A fills the location list. Keep one row per file. Output grows with the number of files and the lengths of their first spellings. Listing all aliases would also let callers look up a later spelling, but would make the report grow with the number of aliases. Keep that mapping in the plan.

Keep the [existing 16-entry limit](../../../skills/identedit/references/protocol.md#resolved-edit-locations) across the batch for `locations`. Sum the splice counts without materializing every location. Take the prefix in file order, then stored splice order within each file. Report each included splice's half-open input byte span, origin and role, even for ties. The span describes the write, not the selected subject or a diagnostic on the proposed text. Inverses use their own input spans and roles but retain the original edit positions. Neither inversion nor reporting scope depends on which locations fit.

#### Keep diagnostics independent of commit

Selection, operation constraints, conflicts and transaction guards decide whether an edit can proceed. [Diagnostics](specs/edit-execution/spec.md#requirement-attach-diagnostics-to-the-checked-source) describe the complete proposed text. They cannot establish whether the edit preserved the intended structure.

Guarded omits `structure_changes` by design. A parser can name a Python keyword argument but expose no name for a C function. Counting those names can report a change for a call and none for a deleted function. Configuration paths have a similar problem: deleting the first item in a list can make only the last path disappear. Use the diff and source context to review placement. Do not infer a rename, a move or a safety verdict from parser names.

`guarded::execute` builds one row per source after the entire batch passes locked preflight, before filtering replacements, staging or publishing an inverse. Return the rows in JSON only on successful preview or commit.

```text
Checked action                effect                    scope and diagnostics
Check                         check_only                out_of_scope
Text(A, B, Plain)             compare_bytes(A, B)       out_of_scope
Text(A, B, Structural(P))     compare_bytes(A, B)       structural(P, diagnose(B))
```

`A` is the original, `B` the complete proposal including raw edits, and `P` the recorded provider and grammar policy. A code move and a line move can produce identical bytes. Only the code move requests diagnostics on both files. Use the plan to determine scope, even on a no-op.

Deleting `A.f` from `class A:\n    def f(self): pass\n` leaves `class A:\n    \n`. The same `file_effects` row can appear in a preview or a committed receipt:

```json
{
  "file": "example.py", "effect": "different_bytes", "scope": "structural",
  "provider": "tree-sitter-python", "grammar": "bundled",
  "diagnostics": {
    "status": "checked", "total": 1, "omitted": 0,
    "entries": [{"kind": "empty_block", "span": {"start": 0, "end": 8}}]
  }
}
```

#### Share parser evidence, not verdicts

`common::provider` exposes the parse tree, including error nodes, or reports that no tree was available. A node lookup requires a successful parse of the original. For diagnostics, `guarded` parses only `B`. Do not reopen files, reuse an intermediate rendering or rerun selection. On undo, `B` is the proposed restoration, even if the input no longer parses.

Resolve each recorded `(provider, grammar)` pair once per execution. Never match the filename again. The name `tree-sitter-python` alone cannot distinguish `installed` from `bundled`. The plan pins the policy, not checker availability, versions or findings.

- Plain edits and checks alone need no checker lookup. For `no_parser`, report `unavailable` with `unsupported_provider`.
- For a saved `installed` policy, report `checker_unavailable`. The CLI no longer loads external grammars.
- One accepting grammar suffices. For `c_or_cpp`, stop at the first acceptance. If none accepts and any required grammar or tree is missing, report `unavailable` with `checker_unavailable`.
- If every candidate rejects the proposal, report one `syntax_error`. Use the first error or missing node in preorder when available. Omit the span on joint header rejection because neither tree supplies a location for both.
- Only on an accepted bundled Python tree, report every zero-width named `block` as `empty_block` at its owner’s span. Use zero-based, half-open byte spans in `B`, counting any BOM. A missing token can have an empty span.

Count all findings in tree preorder and keep the first 16 per file, independently of `locations`. Drop each tree after use. `checked` carries `total`, `omitted` and `entries`. `unavailable` carries only the reason alongside its status. Given the same bindings, buffers, policy and checker evidence, preview, `write` and saved `apply` produce the same rows.

#### Select the view at the CLI

Use the same checked file facts for JSON and `preview --diff`. Remove the separate preview path that bypasses diagnostics. This costs the proposed-result parse on structural files even for a text diff. It prevents the choice of renderer from hiding an empty block or a missing checker. Plain edits and check-only files still need no reporting parse.

A source path and a unified diff header have different domains. Once the combined bytes are known, validate [the header field](specs/edit-execution/spec.md#requirement-emit-unambiguous-unified-paths) for each changed file if the caller wants a diff. Use the first spelling, even for a check followed by an edit through an alias. Reject the whole request before staging or publishing an inverse if that spelling cannot be used. A tab terminates the field, a newline starts another record and patch readers can skip leading spaces or treat trailing spaces as part of the separator. GNU patch does both. Git quoting is not portable: other readers can target a literal quoted name. Never substitute another spelling or silently omit a file.

Render checked buffers with `common::diff` in file order. A move can contribute two locations but no hunks. `--no-diff` skips rendering and omits only `diff` in JSON `preview`, `write` or `apply`. Only `preview --diff` accepts `--color always|auto|never` (default `auto`, color only on a terminal). `--color never` writes exactly the bytes of JSON `diff.text`, without an extra newline. An empty diff writes zero bytes.

Finish evaluating the whole command before emitting anything. After writing and flushing the diff, send the saved plan digest, if applicable, and one `diagnostic:` line per affected file to stderr in file order. Use the [compact path value](#preserve-path-spellings-across-commands) even when an unchanged file needs a notice but no diff header. Give the finding total and first kind or the reason the check was unavailable. Stay silent for clean and out-of-scope files. For full details use JSON. Never send success summaries alongside an execution error.

#### Attribute the cause before reporting recovery

Keep the failing check with its input position in `guarded::plan`. A path change can mean that an alias now leads elsewhere or that the file at the same location changed after locking. Even for the first spelling, callers need to know which check failed before reusing the name.

- **Entry.** A failed resolution, binding recheck or explicit base check identifies that occurrence. If the second request's first path is redirected, `error.origins` contains `{"input":1,"pointer":"/files/0","file":"alias/a.py","scope":"entry"}`. Flags use the equivalent single-file request.
- **Source.** For a failure reading, locking, verifying, staging, replacing or syncing a bound source, use its first entry with `scope: "source"`. That entry represents the file, even if it only requested a check. The file's action determines whether a stale saved plan can [compare the proposed bytes](specs/reviewed-plans/spec.md#requirement-diagnose-stale-input-without-claiming-prior-success). For duplicate files, report both representatives in input order, not lock order.

When resolving and combining edits, `guarded::compose` keeps the positions of individual errors and conflicting edits. `FixedPlan::bind` uses the first entry for failures in text decoding, provider setup, parsing the original or validating combined settings without a more specific cause. Both ends of a move share one edit position. It identifies a missing symbol, but cannot tell callers which file failed to parse.

For configuration edits, `config/validate.rs` attributes a failed value check to the edit that supplied the value. Only a path query contributes a path to the message. If a rendered document is invalid and no check identifies a particular edit, name an edit only if it accounts for every changed part. Unchanged writes still claim their targets, but cannot explain a change in the bytes.

A trailing TOML comment may extend over spaces and tabs up to the line ending or end of file. This leaves the bytes intact and changes no setting. Reject a comment that would hide any other text, including a trailing comma or an existing comment. Use the same test for accepting an edit and reporting which edits failed.

On refusal, check each replacement or append separately. Look for a comment on the last line of the supplied text after the value span reported by `toml`. An earlier comment in the output can hide a later one or make a quoted `#` look like a comment. Check what follows the value in the combined configuration: a deletion can remove the comma that a comment would hide. Report the offending edits in request order.

A parser error on a temporary assignment used to check a value is a request error, including when expanding an inline table for `[[items]]`. Name the failed check even when the parser supplies no explanation. Keep the temporary assignment and its coordinates out of diagnostics.

Attach a representative only when the cause lacks attribution. Preserve an alias failure, a conflicting pair or an edit position through outer calls. Request shape and edit errors keep `{input, pointer}`. A digest mismatch before decoding has no file origin. The [current error format](../../specs/edit-execution/spec.md#requirement-identify-the-file-entry-behind-a-source-error) uses `error.origins` instead of `error.request_pointers`.

In `guarded::error_response`, omit `error.publication` if the save never started. Otherwise include the requested output and map the [three installation outcomes](#publish-before-installing-targets) to `published` without dropping a `null`. A failed binding recheck during publication still identifies the target. If B fails after a successful save, keep B’s type, message, attribution and evidence alongside `published: true`.

In `guarded::error_response`, preserve the cause. The [current parser contract](../../specs/source-references/spec.md#requirement-distinguish-required-parser-failures-from-source-syntax-errors) distinguishes parser failures from rejected syntax by `error.type` rather than `error.stage`. Do not describe every I/O failure as a read, assume another apply holds a lock, or advise retrying a path change.

#### Separate the outcome from delivery

Branch on the process exit code before parsing a stream. These rules cover `read`, `preview`, `write`, `plan` and `apply`. Text views are ordinary `read` without `--json` and `preview --diff`.

| Exit | Meaning | stdout | stderr |
| --- | --- | --- | --- |
| 0 | Success, including a no-op or nonblocking findings | Selected result | Diff summaries when applicable |
| 1 | Input or execution failure | One typed JSON error in JSON mode, empty in text mode | The same error in text mode only |
| 2 | Invalid invocation, no input read or file changed | Empty | Usage diagnostic |
| 3 | Detected output failure, not a transaction status | May be partial | Best effort if still usable |

A missing or malformed `--expect` value is a usage error. A well-formed digest that does not match, a malformed request, an undefined capture reference or an empty replacement file is an input failure. Source selection can require a parser even when a result check would be optional. Exit 1 includes unsuccessful recovery. It does not mean that retrying is safe.

Keep the typed outcome alive through rendering. At the process boundary, handle encoding, writes and flushes on both streams, including usage and failure output. A detected delivery error overrides the original exit code. Never panic, retry the operation, trigger recovery or append another response. If encoding or stdout failed and stderr works, give a short delivery notice with the known status and advise checking targets and artifact paths before retrying an effectful command. Do not dump a diff or replacement text into the fallback. Successful delivery to the OS does not prove a reader received the result.

A failure on B can mean `rejected` before any replacement, `rolled_back` after restoring A, or `rollback_failed` with A unresolved. Report restored and unresolved paths at their bound locations, even if the spelling in the cause now points elsewhere. Inspect unresolved paths before deciding what to do next.

Receipt delivery is separate from mutation. If the process stops or the caller loses stdout, [inspect current files](#if-the-commit-receipt-is-missing) before retrying. A stale same-path comparison can show `matches_proposed`; it cannot recover the original receipt or justify retrying a fresh append.

After a successful inverse, the original plan can match again. The sequence `A → B → A` and an untouched `A` have the same bytes at the same paths. Neither a base token nor a plan digest is an idempotency key.

## Risks / Trade-offs

- [More stale refusals] → A comment-only edit can invalidate a plan. Re-read and deliberately replan from retained requests rather than silently retargeting.
- [Full-file work for small windows] → Pay for one observation per file per binding. Compact output saves repeated metadata, not source I/O. Measure response sizes separately from execution time.
- [Repeated lines] → A single change can match most gaps in a file. Return all candidates, but store the row index once per file and the replacement once per block. Limit display context, not the search.
- [Concurrent writes] → Locks can be advisory and path checks are not a filesystem compare-and-swap. Preserve guarded replacement, no-clobber plan publication and explicit incomplete recovery. Do not promise restoration of inode identity or metadata.
- [Contention during recovery] → A preview can hold a shared lock on a newly installed file and prevent reversal. Leave that path unresolved. Locking replacements exclusively before installation would also block previews. Decide that separately after checking Windows rename and lock behavior.
- [Unconfirmed plan installation] → On NFS, a [rename can succeed but report an error](https://man7.org/linux/man-pages/man2/rename.2.html#BUGS). A repeated operation can then find the name occupied, just as it could if another writer created the file. The publisher has closed the staged file, and identical bytes cannot identify the writer. Report [uncertainty](specs/edit-execution/spec.md#scenario-the-plan-installation-reports-an-error-with-no-conclusive-outcome) for either kind of plan.
- [Sensitive local artifacts] → Plans contain paths and replacement text. An inverse can contain secrets the edit removed. Keep artifacts local and private. A digest detects substitution only if the caller retains the expected value independently.

## Migration Plan

The 0.10.0 source tree has one editing protocol. All edits go through request binding, `FixedPlan` and one transaction. Reject old changesets rather than attempting to reconstruct missing evidence.

Clients should pass `file` as a JSON value rather than converting it to a shell string. Text headers change from `# task.go base=…` to `# "task.go" base=…`.

If a changed file’s first spelling cannot appear in a unified header, `--no-diff` lets the batch proceed. The preview still reports file effects, locations and diagnostics, but shows no replacement text for **any** file. Splitting the writes would lose the joint checks and recovery.

If only a parent directory has an unsuitable name, start there and use a relative name such as `src/a.py` from the first read through planning and execution. A saved plan keeps its original spellings. Changing directories after planning cannot give that plan a different diff header.

### Isolate the two editing protocols

The `identedit` binary dispatches the public commands and delivers the results. The [bundled-only change](../../specs/edit-execution/spec.md#requirement-run-without-external-grammars) removed the separate grammar command. The development `guarded` command, Cargo feature and `src/legacy/` dispatch have been removed.

- `crates/common` has no internal dependencies. It supplies the shared [path codec](#preserve-path-spellings-across-commands), file locks and fingerprints, the bundled parser catalog, parser output, byte spans and text diff rendering. It does not decide which edits to accept, what a reference means or which recovery advice to give.
  Only `common` uses the [patched Rust grammar](../../../crates/tree-sitter-rust/README.md). This third-party package is not a workspace member and has no Identedit rules or internal dependencies.
- `crates/guarded` depends only on common within the workspace. It owns the guarded CLI, addresses, configuration paths and edits, plans, execution and reports. Keep editing rules here even when several commands use them.

Check internal dependencies with Cargo metadata, including optional, target-specific and test dependencies. Run `cargo test --locked -p identedit-common` and `cargo test --locked -p identedit-guarded` separately so neither needs the binary package. Run `cargo test --locked -p identedit` against the default binary, including its failure and recovery paths.

### Replace each path at its last caller

Remove each obsolete consumer, its private types, error mappings and superseded fixtures in the change that switches its last caller. Below, `guarded::` and `common::` refer to modules under `crates/guarded/src/` and `crates/common/src/`. The retired code was under `src/legacy/` unless noted.

| Step | Keep or adapt once | Retire |
| --- | --- | --- |
| Read and locate | Use `guarded::source` and `guarded::nodes` for both read and bind. Keep line spans in common, hashes and anchors in `guarded::anchor`, and symbol qualification in `guarded::symbols`. Return read-only failed-diff candidates with the base of the bytes searched. | The `TransformTarget` and `HashedLine` adapters, handle-based selectors, old read selectors and `hashline` apply, check and repair paths. |
| Plan text edits | Use `guarded::request`, `guarded::lines` and `guarded::compose` for flags and JSON, including both ends of a text move. Compile patterns while decoding flags or JSON. Keep capture validation and move text in `guarded::text`. | Whole-node regex rewriting, separate same-file and cross-file move builders and the direct line writer. |
| Select and edit settings | Use the [shared traversal](#resolve-paths-on-the-original) in `guarded::structure`. Plan [joint edits](#plan-configuration-writes-by-parent) in `guarded::config` and send writes directly to `guarded::compose`. | Per-format searches, missing-key decisions based on error messages, container-to-`EditOperation` conversions, the old append and YAML renderers, and separate conflict checks in `patch/config_path` and `transform`. |
| Locate code | [Require a bundled parser](../../specs/source-references/spec.md#requirement-require-a-bundled-parser-for-fresh-structural-selection) for node addresses. Use lines or file edges for other text. | The fallback detector, `SelectionHandle`, its eager copies of paths and text, and the adapters used by the old named-structure report. |
| Execute and report | `guarded::execute` owns staging, replacement and recovery. Keep no-replace publication separate from target replacement. Give JSON and text the same checked facts. Handle delivery in `src/main.rs`. | Changeset preflight, `apply/replacements`, whole-file move handling and vacancy ordering in `apply/move_ops`, the old transaction loop, receipts and `CommittedChanges` bridge. |
| Switch the CLI | Promote the guarded handlers to `read`, `preview`, `write`, `plan` and `apply`. | `grammar install`, old read, patch and apply handlers, `cli/edit*`, `line_patch`, `merge*`, remaining `changeset` and `transform` code, `execution_context`, the development feature and nested dispatch in `src/main.rs`. |

Trace each command from `src/main.rs` through its handlers, including failures and tests. Exercise [failed-diff discovery](#locate-changed-blocks-before-choosing-edits) through public `read`.

### Keep tests for distinct failures

Ask what wrong result would go undetected if a test disappeared. Keep the simplest case that exposes it. A different caller, platform or failure point can justify another case. A different helper or flag spelling alone does not. Remove unused fixtures, wrappers and test-only entry points with the tests that needed them. Apply this to the guarded path too.

- **CLI.** Exercise accepted input and the output callers consume. Check that conflicting stdin options fail before reading and rejected requests leave targets untouched. Drop duplicate flag lists scraped from help and assertions about manifest text or the absence of `src/lib.rs`. Check packaging through the actual build targets.
- **Planning.** Keep the paged read → edit workflow at the CLI. For conflict and inverse tests, bind requests directly with `FixedPlan::bind`. Drop the two-line CLI read in the shared `plan` fixture and the test-only identity resolver and changeset builders in `src/legacy/transform/build.rs`. A wrong edit can still round-trip. Compare the first result with expected bytes, then check restoration, order, attribution and reporting scope where relevant. Avoid blanket equality checks on private plan structs.
- **Recovery.** Check files and reported outcomes instead of counting hook calls or manufacturing dangling snapshot indices. Fail the second replacement just before and just after rename: only the first write needs undo in one case, both in the other. Also check that recovery leaves a competing write intact. Where real filesystem failures are hard to trigger, inject the failure locally at the actual I/O step. Remove chains of no-op callbacks rather than maintaining a second execution path for tests.
- **Cutover.** Replace the whole-file move test for check-only locks with a text batch. Verify that a competing writer cannot lock the check-only file exclusively during another file's replacement and can do so afterwards. Keep the existing binary checks and stale-input cases. Remove tests, fixtures and CI filters specific to whole-file moves with the last 0.9.0 caller. In mixed suites, keep the cases that still exercise text edits, guards, publication or recovery.

### Migrate callers

Update CLI help, README, the project skill and its references together. Use `write` for immediate edits, `plan -o` instead of redirecting `edit`, repeated request inputs instead of `merge`, and `preview` instead of `patch --dry-run`. Reject old preview forms before writing. Never suggest simply dropping `--dry-run`. Re-read stale inputs explicitly rather than repairing them.

- Replace development `guarded preview PATH` with `preview --plan PATH`, including `--plan -` for stdin. Retain the digest of the reviewed bytes for `apply PATH --expect DIGEST`. Do not derive it from an unchecked reread. Check the [exit code and channel](#separate-the-outcome-from-delivery) before interpreting the result.
- Replace `--mode line` with plain `read`, `--mode base` with `--base-only`, and `--mode node` with `--list` for discovery or the address alone for one lookup. Use `--list` for 0.9.0 filters. Read ambiguity candidates as references under `error.base`, not old handles. `--json` selects output; it does not read a query from stdin.
- Replace `--offset 8 --limit 8` or a two-argument edit range with `--lines 8-15`. Read without a limit from line 8 with `--lines 8-`. Use `--show-anchors` for display, `--anchors` with one token or a hyphenated pair for editing. Read `total` from the file, not the node window. Use `first` plus an index and one `base` instead of per-line metadata.

For a [failed patch](#locate-changed-blocks-before-choosing-edits), run `read --from-diff PATH --json` with the original diff instead of translating a saved 0.9.0 handoff. Inspect `files[0].changes` and reuse that file's base. Replace scripts that copied `op` from a candidate or treated the first candidate as a default. The response itself is neither a request nor a saved plan.

The 0.9.0 parser could skip a `git show` log message, file mode changes or a trailing blank record after a counted hunk. The new reader checks the entire input. Supply a content diff without the log or mode changes. Use one header per hunk instead of stacking labels. If a hunk contains only context, check its row prefixes or remove the hunk. For an unnumbered hunk whose label starts like a range, use bare `@@`. Keep all context rows and remove extra blank records outside the counts.

A `---` / `+++` pair inside an unnumbered hunk is ambiguous. Supply [line counts](specs/failed-diff-discovery/spec.md#scenario-a-possible-file-header-in-an-unnumbered-body) that include the two rows if they are data. If the pair starts a new section, count only the preceding rows and include the new section's hunk.

If an insertion returns `no_context`, inspect the original diff and the current file. To populate an empty file deliberately, choose `boundary: "start"` with a literal `insert` and include the final line break if wanted.

Copy the whole `op` as JSON. Shell command substitution strips trailing line breaks and can turn two blank rows into one. Move the body out of the operation flag. For example, change `--replace-file PATH` to `--replace --text-file PATH`. For line insertions, use `--text "$value"` for nonempty text and `--empty-text` for a deliberate blank line. If empty means skip, check the variable before calling Identedit.

For `--scoped-regex`, replace `--scoped-replacement` with the same body options. Quote shell templates literally, for example `--text '${1}_new'`. Escape literal dollars as `$$`. Unknown capture references that used to erase matches now reject the batch.

An exhausted pipe produces no bytes, but a failed generator can also leave a nonempty prefix. Identedit cannot tell that prefix from a complete body. If the generator must succeed before a write, run it first and use a fresh file: `generate > body && identedit write … --text-file body`. Checking the pipeline status after the write is too late. Likewise, a script building JSON from an empty variable can still request an explicit empty replacement. Check the variable before constructing the request.

Read new structural references before migrating a saved address. Pass the whole `spans` list, even for a single code range. Do not wrap a legacy `span` hint in a list or infer an entry from a former literal value handle. Use a member reference for entry operations and a line edit for a raw change such as renaming a key.

For JSON and TOML [settings](#configuration-requests), change `--set-value` to `--replace`, `--set-value … --create-missing` to `--replace-or-create`, and `--append-value` to `--append`. Pass the value separately with `--text` or `--text-file`. Keep `--delete` without a body. Convert JSON path expressions to segment arrays. Recheck the target on a fresh read and use its file-level `base` instead of `expected_file_hash`. Do not accept the old spellings as aliases.

For YAML, read the file again and use a syntax reference with its base or address lines explicitly. Remove `--document-index` and JSON `document_index`; neither is accepted. A syntax edit changes the selected text, not a resolved setting.

Use `move` for lines and code within or across files. Keep literal affixes for code. Check `file_start`: 0.9.0 skips a UTF-8 byte order mark, while the guarded start is offset zero. For a block, reuse or adjust `covering_lines` under the same base. Callers with coordinates from another tool can get just the token with `read --base-only FILE`. They must use coordinates for that version; a fresh token cannot validate an earlier search.

For a [file path change](#file-path-changes), run `git mv`, `mv` or `repren` separately, then read the new path and plan edits against that version. A failed edit or an inverse will not undo the rename. Identedit rejects the entire batch if it contains a whole-file move, even if its other edits are valid. Read `diff.text` as before and stop consuming `diff.file_moves`.

Replace `.transaction.status` and `.changed == true` as completion tests with the [top-level status check](#7-derive-the-answer-before-discarding-the-buffers). Look up a file in `file_effects` by its first supplied spelling. Other aliases do not get separate rows. `locations` can omit a file entirely, and `--no-diff` removes only `diff`. Read `error.origins` for attribution, not `error.message`.

For callers of earlier development builds, use `./-` instead of `-` to save a literal file or reopen one named `-` in an old receipt. Accept `null` in addition to booleans for `published`. First check whether `error.publication` exists, then test `published` explicitly. A default such as `// false` in jq loses the distinction between no attempt, a known refusal and an unconfirmed install. Older builds reported `false` even for an unconfirmed install.

A proposed-result parse error used to imply no writes. Check `status` first. To stop on findings, inspect `file_effects[].diagnostics` on structural rows in JSON preview before applying. Decide separately whether to proceed when a check is unavailable. After a commit, correct the result or apply a previously requested inverse. Do not retry a committed edit because of a finding.

Remove checks for the 0.9.0 `structure_changes` summary. Guarded has no equivalent. Its absence says nothing about changes to declarations or nesting. A missing `scope` in an older development receipt does not mean `out_of_scope`.

Old changesets lack the necessary path and version evidence. Finish them with the matching old CLI or migrate the supported edits to new requests. On rollback restore the previous binary and matching caller guidance together, discard incompatible artifacts and inspect any uncertain effects before issuing new writes. Switching binaries never undoes edits.

The 0.10.0 CLI no longer accepts `apply --inject-failure-after-writes`. Exercise recovery in tests at the write boundary rather than shipping a command to manufacture failures.
