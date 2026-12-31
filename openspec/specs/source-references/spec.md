# source-references Specification

## Purpose

Let a caller reuse a source observation for editing without copying file names, hashes and anchors for every line.

## Requirements

### Requirement: Choose a read view explicitly
`read FILE...` SHALL show numbered lines by default. `--list` SHALL discover occurrences. A single lookup SHALL instead use `--config-path`, `--ref` or the pair `--kind` and `--name`. Reject `--symbol` for all languages. `--base-only` SHALL return just paths and tokens, including for binary files. `--from-diff` SHALL select a separate discovery view. These views SHALL be exclusive. `--json` SHALL select output format only.

#### Scenario: Filter a list or require a unique occurrence
- **WHEN** two functions match `--kind function_definition --name 'get_*'` in a file
- **THEN** `read` with `--list` returns both and the same query without `--list` fails as ambiguous
- **AND** either filter alone requires `--list`, as does excluding a kind

#### Scenario: Removed document selector
- **WHEN** a caller supplies `--document-index 1`, even with `--config-path`
- **THEN** the command rejects the invocation before reading files or stdin

### Requirement: Scope a list to the requested structure
Raw syntax lists SHALL require `--kind K`, `--name GLOB` or explicit `--lines RANGE`. Reject missing scope, including `--exclude-kind` alone, with guidance naming all three. Match the kind exactly. A glob matches a node once if any of its [names](#requirement-report-the-names-used-for-syntax-matching) match. Never infer declarations, qualify names or search source text. Apply the same rule to single lookups. Repeated `--exclude-kind` removes exact kinds or roles from a list.

#### Scenario: A missing scope in one operand
- **WHEN** `read settings.json client.py --list` reaches a supported syntax file without a filter or explicit page
- **THEN** the command fails without returning the settings
- **AND** adding `--lines 1-` lists all code nodes and the top level of the settings

#### Scenario: A grammar does not name functions
- **WHEN** a C function has kind `function_definition` but no name field
- **THEN** listing that kind returns the function and listing by its spelling does not
- **AND** a caller can select it by its observed reference

### Requirement: Report the names used for syntax matching
Syntax hits and ambiguity candidates SHALL show all searchable names in source order, including repeated spellings, regardless of the filter. Return JSON `names` as an array even for one name, never `name`. Quote each name separately in text. Omit names on unnamed nodes. JSON and TOML members SHALL retain a single decoded `name` instead, including an empty key.

#### Scenario: Two names on one import
- **WHEN** the only Python import is `from legacy import load, save`
- **THEN** `--kind import_from_statement` with either `--name save` or `--name '*'` finds that whole statement once
- **AND** both results show `["load","save"]` in JSON and `"load" "save"` in text

#### Scenario: A name has a different position in another import
- **WHEN** `from current import save` follows `from legacy import load, save`
- **THEN** listing `import_from_statement` with `--name save` finds both statements and a single lookup fails as ambiguous
- **AND** the two candidates give the same names and references as the unfiltered list of that kind

### Requirement: Keep syntax names at grammar field boundaries
Searchable names SHALL use nonempty grammar `name` fields, including inherited names, without splitting field text or collecting unrelated descendants. Exclude separator tokens such as Go commas, Dart dots and zsh subscript brackets. When Swift also labels types as names after a non-type name, exclude those types. Preserve names on type-only nodes.

#### Scenario: An opaque import name
- **WHEN** Python reports `save as s` as one name on an import statement
- **THEN** neither `save` nor `s` by itself matches that field

#### Scenario: Inherited assignment names
- **WHEN** Lua parses `x, y = 1, 2` with a variable list under `assignment_statement`
- **THEN** the assignment exposes both `x` and `y`

#### Scenario: Inherited names on separate list items
- **WHEN** a C# tuple is `(1, save: F(inner: 2), other: 3)`
- **THEN** its `tuple_expression` exposes `save` and `other` in order, not `inner`
- **AND** the same rule gives `$a` and `$b` for the `arguments` of SCSS `@include foo(1, $a: 2, $b: 3);`

#### Scenario: A Swift return type and a function name
- **WHEN** Swift declares `func open() -> Cache { Cache() }` and `func resetCache() {}`
- **THEN** a `function_declaration` query for `*Cache` selects only `resetCache`

### Requirement: List configuration children or search all depths
For JSON and TOML, `--list` SHALL show direct members of a nonempty root mapping, otherwise the root itself if present. `--list --config-path P` SHALL list only the direct children of the uniquely resolved entry. `--kind` or `--name` SHALL instead search every depth and exclude `--config-path`.

#### Scenario: Expand only the requested array
- **WHEN** the JSON root is `[{"port":80},{"port":81}]`
- **THEN** `--list` shows one sequence of length two and `--list --config-path "[]"` shows two elements
- **AND** `--list --name port` returns the two members with paths `[0,"port"]` and `[1,"port"]`

#### Scenario: An empty scope is not an empty value
- **WHEN** the root is `{}`, `[]`, a scalar or absent
- **THEN** the top view shows an empty mapping, an empty sequence, a scalar or no hits respectively

### Requirement: Bind a read to its inputs
Line and structural reads SHALL accept `--base TOKEN` for one file only. `--ref R` SHALL require it. Other views SHALL reject it. `read` SHALL reject `--current`. A multi-file read SHALL use the same view independently on each operand and return results in operand order only if all succeed. An empty list or page SHALL count as success, not as a failed lookup.

#### Scenario: Extend a page on a known version
- **WHEN** a caller requests the next page with the first page’s base and the current token differs
- **THEN** the read fails rather than mixing versions

#### Scenario: One file lacks the requested function
- **WHEN** `read a.py b.py --kind function_definition --name f` finds `f` in a.py only
- **THEN** the command fails without printing a successful read of a.py
- **AND** `read a.py b.py --list --name f` can return both files with an empty list for b.py

### Requirement: Return a reusable file name
In every read view the `file` value SHALL preserve the supplied operand in the public JSON path format. If a diff alone names the file, use the operand it supplies. In the same working directory callers SHALL be able to copy `file` and `base` unchanged into a request, subject to the same guards as an explicit argument. The same rule applies to `error.file` and `error.base` on ambiguous kind/name pairs.

#### Scenario: Reuse an operand without converting it to text
- **WHEN** a Unix caller reads `a.py` and the name with bytes `FF 2E 70 79` (hex) together with `--json`
- **THEN** the two entries report `"a.py"` and `{"Unix":[255,46,112,121]}` in argument order, each with its own base
- **AND** a caller in the same directory can copy the second `file` and `base` unchanged into a line edit with `--no-diff`
- **AND** changing the second source before binding still invalidates the edit

#### Scenario: An ambiguous selector in a file with a non-Unicode name
- **WHEN** a kind/name pair matches twice in a file with a non-Unicode name
- **THEN** `read --json` returns `ambiguous_target` with the native `error.file`, base and both candidates
- **AND** a request using that file and base can select either occurrence by its reference

### Requirement: Separate a page from a target
Line and structural reads SHALL accept `--lines N`, `N-M` or `N-` for one line, an inclusive range or a suffix, one-based per file and clipped at EOF. `--show-anchors` SHALL add line anchors. Single lookups SHALL resolve before paging, even off page. Lists SHALL report `match_count` after filtering the whole file but before paging. Both line and structural views SHALL give the file’s line count once as `total` in JSON and `total=N` in the text header.

#### Scenario: An empty page is not an empty inventory
- **WHEN** a 300-line file’s only matching member is on line 300 and a caller uses `--list --kind member --name replicas --lines 1-20`
- **THEN** both output formats report 300 lines and one match, with no displayed hits
- **AND** without `--list` the single JSON lookup returns its full reference and no source windows

#### Scenario: Distinguish exclusion from display context
- **WHEN** a list excludes comments and the caller requests `--context 1` around a function
- **THEN** an adjacent comment can appear in the source but contributes neither an occurrence nor a match
- **AND** the same list without `--context` or `--show-anchors` returns the hit with `windows: []` on the file and displays no source

### Requirement: Report the same structural selection in both formats
Each structural file result SHALL give one base, `view` (`syntax`, `config_top`, `config_children`, `config_search` or `single`), `match_count` before paging and `displayed_count` for returned rows. Preserve traversal order, hits, subject, names when present and first range in both formats. Retain one row for an off-page single lookup. Mark partial and off-page hits (JSON `visibility`: `full`, `partial`, `off_page`). Do not cap or truncate lists.

#### Scenario: A method outside the page
- **WHEN** only the second of two matching methods touches the page
- **THEN** a list reports two matches and one displayed hit without making the query unique

### Requirement: Locate the first span without hiding gaps
JSON `first_range` and text `line:byte..line:byte` SHALL locate the first span of the occurrence, even when the page shows only a later span. Count lines from one and bytes within the first and last touched lines from zero. End offsets are exclusive, counting any included line terminator. Show a gap as the same position twice. Text SHALL give the number of additional spans. Successful text reads SHALL omit reference strings.

#### Scenario: A prefix before the selected function
- **WHEN** a TSX function starts after `export ` on the first line
- **THEN** the range starts at `1:7`, or `{"line":1,"byte":7}` in JSON

### Requirement: Share displayed source across hits
Lists SHALL omit source and configuration values by default. Single lookups SHALL show source by default. `--context N` or `--show-anchors` SHALL include source in a list. Expand context by up to N lines on each side, clip to the page and return each source line at most once per file in order, in file-level `windows` in JSON. Merging windows SHALL NOT merge occurrences.

#### Scenario: Two methods share context
- **WHEN** two methods match and the last line of the first context window is the first of the second
- **THEN** the file has two hits and shows the shared line and any anchor once
- **AND** a page touching only the second method reports two matches, one displayed, and cannot make the query unique

### Requirement: Offer bounded recovery for ambiguous names
For an ambiguous kind/name pair, reads and request binding SHALL report `ambiguous_target`. JSON SHALL give `file`, `base`, `candidates` (first 16 in inventory order or all if fewer, with references) and `candidate_summary: {total, omitted}`. Text SHALL give the same file, base once, counts and ordered list rows ending in ` ref=R` with each full reference. Omit page markers and source excerpts. Never auto-select. The limit SHALL NOT affect lookup, `--list` or failed-diff discovery.

#### Scenario: Two imports on one line
- **WHEN** `plan` tries to select `--kind import_from_statement --name save` in `from legacy import save; from current import save`
- **THEN** no plan is published and the text error gives two locations and two distinct references under one base
- **AND** it explains how to inspect lines on that base and choose a candidate with `--base B --ref R`
- **AND** a write using that base and the second reference replaces only the second import, or fails the precondition if the base token differs

#### Scenario: Duplicate ancestors
- **WHEN** a configuration path matches duplicate ancestors before reaching the requested key
- **THEN** the ambiguity supplies neither candidates nor a candidate base in either format

#### Scenario: A page hides a duplicate
- **WHEN** 17 functions match a kind/name pair and only one intersects the requested page
- **THEN** lookup still fails with 16 candidates, total 17 and one omitted
- **AND** the text error gives `base=B` on its own line and shows how to list all matches on that base
- **AND** an unpaged `--list` using the same filters and `--base` includes the omitted occurrence

### Requirement: Compact source windows
A line read SHALL return the file, one opaque base token, total line count, first returned line number and ordered line texts without terminators. JSON SHALL use an array of strings. Text output SHALL number the lines. Anchors SHALL be opt-in. A window and its token SHALL describe the same observation.

#### Scenario: Read part of a file
- **WHEN** a caller requests lines 104 through 106 of a longer file
- **THEN** the first number is 104 and the three texts retain tabs, blank lines and trailing spaces
- **AND** the caller can address line 105 using that number and the single base token

#### Scenario: Nothing to display
- **WHEN** an otherwise valid window starts beyond the last line, including in an empty file
- **THEN** JSON has no lines and `first: null`; both formats retain the actual total and a usable base token

### Requirement: Versioned references
Hash the resolved path and all file bytes, including line endings and undisplayed text. `base` and `error.base` SHALL return the first eight lowercase hex digits. Flags and JSON SHALL accept exactly eight ASCII hex digits or `v1:` plus exactly 64, in either hex case. Compare all supplied digits: the first eight of the file hash for compact input, the full hash for a `v1:` base.

Different versions can share a short checksum. A match cannot prove the file is unchanged since the read.

#### Scenario: Reuse a base from 0.10.0
- **WHEN** all 64 digits of a `v1:` base match the current file hash
- **THEN** the base check passes and the response uses the compact form
- **AND** changing only the last digit fails with `precondition_failed` before selection, without publishing a plan or changing files

#### Scenario: Reject malformed bases
- **WHEN** a base has 64 digits without `v1:`, a malformed suffix or any other width
- **THEN** reject the input and advise reading again without publishing a plan or changing files

### Requirement: Check the observed base before selection
Bare line numbers in edits and node references SHALL require the observed base for that entry. Check the [supplied base](#requirement-versioned-references) before selection. A mismatch SHALL fail without a fresh lookup. After binding, every recheck SHALL use the full version captured at binding, including in [saved plans](../reviewed-plans/spec.md#requirement-check-the-location-and-complete-version).

#### Scenario: Unseen change
- **WHEN** a line ending outside the displayed window changes and the resulting token differs
- **THEN** the request fails as stale even if the selected text is unchanged

#### Scenario: Equal content elsewhere
- **WHEN** a caller supplies a token for a different resolved path containing identical bytes but yielding a different token
- **THEN** binding fails without changing either file

### Requirement: Require a bundled parser for fresh structural selection
A structural read or fresh edit address, including a move’s destination node, SHALL use the bundled parser for the file’s recognized extension or basename. If none matches, the command SHALL fail with `no_provider`, identify the file and suggest a line edit with an observed base. It SHALL NOT guess occurrences, return a partial read, write targets or publish a plan.

#### Scenario: A function in an unsupported file
- **WHEN** `read a.py notes.txt --list --name first` sees function-like text in `notes.txt`
- **THEN** the read fails for `notes.txt` rather than returning guessed hits or an empty list
- **AND** the caller can still read numbered lines and edit them with the returned base

#### Scenario: An unsupported node determines the gap
- **WHEN** a request moves a Python function before a node in an unsupported file
- **THEN** planning rejects the whole request even if another edit names a line in that file

#### Scenario: A recognized filename without an extension
- **WHEN** a caller lists functions in `.bashrc`
- **THEN** Identedit uses the Bash grammar, while an arbitrary extensionless `script` has no parser

### Requirement: Distinguish required parser failures from source syntax errors
Failure to start a required parser or obtain a tree SHALL return `parser_unavailable`, including during required configuration checks. Only syntax rejection of the original SHALL return `parse_failure`. Neither uses `error.stage`. Invalid supplied values and invalid combined configuration remain `invalid_request`. Result diagnostics are separate.

#### Scenario: An intact neighbor in a rejected source
- **WHEN** an original syntax tree has errors outside the requested selection
- **THEN** structural reads and fresh structural edits fail even with a matching base and reference
- **AND** no recovered hits, partial inventory, inferred creation, plan publication or target changes result
- **AND** explicit line edits and replay of fixed plans and inverses do not require a fresh structural selection

#### Scenario: One failure in a multi-file read
- **WHEN** a later file fails to open or parse
- **THEN** identify that operand in `error.file` and return no earlier files

### Requirement: Locate syntax rejection in read coordinates
Identify the file and parser. Explain that valid syntax may be unsupported and how to inspect lines and guard an explicit line edit. `error.line` SHALL give the first error or missing node's start below the root, one-based as in `read`, including bare CR. Omit the line for empty input, a root error alone, EOF after a final terminator, or joint C and C++ rejection of a header.

#### Scenario: A missing token at EOF
- **WHEN** the detection is at EOF on an unterminated last line
- **THEN** report that real line, without claiming it caused the error

#### Scenario: A requested line is outside the file
- **WHEN** an edit requests line 6 in a five-line file
- **THEN** report the requested number and actual count in the message without `error.line`

### Requirement: Configuration references identify editable subjects
JSON and TOML hits SHALL show the path, role (`member`, `element`, `root`), shape (`scalar`, `mapping`, `sequence`) and container `child_count`, including zero. Only members have key names. JSON `path` uses decoded keys and zero-based indices. Mark `path_ambiguous` if a path is not unique, including duplicate ancestors or off-page duplicates. A reference identifies the occurrence, not its key or value token.

#### Scenario: An array held by a member
- **WHEN** a caller reads the structure of `{"plugins":["a"]}`
- **THEN** the document is a mapping root, `plugins` is a sequence member and its child is an unnamed scalar element
- **AND** neither the key token nor the literal `["a"]` supplies another reference for the member

### Requirement: Look up a configuration path on the original
For JSON and TOML, `read --config-path PATH` without `--list` SHALL resolve one existing occurrence per file before paging and return its base and, in JSON, its reference. It SHALL reject a path combined with a reference or kind/name filter. Each step selects a direct child by literal decoded key or zero-based sequence index. A missing step fails the read. A repeated matching key at any step or a failed evaluation SHALL reject the lookup.

#### Scenario: A literal key below an element
- **WHEN** the caller requests `services[0]["sidecar.port"]`
- **THEN** the result selects the literal key `sidecar.port` in the first element, not `sidecar` followed by `port`
- **AND** an empty key `[""]`, a string key `["0"]` and an element index `[0]` are distinct from the root `[]`

#### Scenario: A unique leaf behind a repeated key
- **WHEN** the caller requests `a.y` in `{"a":{"x":1},"a":{"y":2}}`
- **THEN** lookup fails at `a` even if only `y` appears on the requested page

#### Scenario: Empty inputs
- **WHEN** a caller requests `[]` on empty files
- **THEN** empty TOML has a mapping root, but empty JSON has no root reference

### Requirement: Keep YAML on the syntax and line paths
Only JSON and TOML SHALL support configuration paths and configuration references. For `.yaml` and `.yml`, the reader SHALL expose ordinary syntax references and numbered lines. A configuration request SHALL fail rather than select syntax or lines implicitly.

#### Scenario: JSON-shaped YAML
- **WHEN** a YAML file contains `{"port":80}`
- **THEN** a path lookup for `port` explains the JSON/TOML restriction and suggests syntax or lines, while a syntax listing returns syntax references
- **AND** the caller can use a fresh syntax reference with its base or explicitly address lines to edit the file

### Requirement: Page the occurrences before adding context
When listing nodes, the reader SHALL return each matching occurrence once on every page touched by its spans and on no other page. A nonempty span touches the lines containing its bytes. A zero-width span belongs to the line containing the next byte, or the final line at EOF. In an empty file it belongs to the first page without adding a line. Context SHALL NOT select additional occurrences or combine references.

#### Scenario: A root without declarations
- **WHEN** a TOML file contains only comments and the caller lists its root one line at a time
- **THEN** the page containing the last line returns the same root reference as an unrestricted list
- **AND** earlier pages and pages starting past EOF return no root

### Requirement: Reuse the lines of a code match
For each nonempty code span, both text and JSON reads SHALL give the first and last original lines containing its bytes, inclusive. JSON SHALL also return this pair as `covering_lines`. The pair SHALL be independent of paging, context and whether source text is displayed. Gaps and configuration occurrences SHALL omit `covering_lines`. Selecting a reference for an edit SHALL NOT select whole lines.

#### Scenario: A partial page through a method
- **WHEN** the method spans lines 8–15 and the page shows only lines 10–12
- **THEN** the JSON hit gives `[8,15]` and the complete reference under the same file version
- **AND** a line edit can use those numbers and that version without repeating the query

#### Scenario: Two functions share a line
- **WHEN** two functions, `f` and `g`, both start and end on line 7
- **THEN** their references select distinct spans but both hits give `[7,7]`
- **AND** deleting line 7 removes both functions, while deleting `f` by reference leaves `g`

### Requirement: One reference for all parts of an occurrence
In JSON, each structural hit and each candidate for an ambiguous kind/name pair SHALL give `subject` and a shell-safe `reference` string. Use `subject.type` (`syntax` or `config`) and omit `selection`. The reference SHALL cover the entire occurrence: one or more distinct, non-overlapping half-open byte spans in source order. Syntax has one span. A setting can have several, excluding unrelated entries between parts.

#### Scenario: One table in separate sections
- **WHEN** a TOML document contains `[a]`, `[other]` and `[a.b]` in that order
- **THEN** the reference for `a` covers its own section and the `a.b` section without covering `other`
- **AND** callers cannot submit a shortened, reordered or enclosing list of spans instead of the token

### Requirement: Summarize discovery and expose exact ranges on a single lookup
In JSON, `--list` hits and ambiguous kind/name candidates SHALL give `first_range` and the total `span_count`, omitting `spans`. Single lookups SHALL give `first_range` and all ordered `spans` as absolute, zero-based byte offsets, omitting `span_count`. The choice SHALL depend only on the view, never on the number of hits, span count, page or context. A TOML table can have hundreds of spans, but callers can edit it by reference without listing them all.

#### Scenario: Only the last part of a table is visible
- **WHEN** a page shows the fourth and last span of one table
- **THEN** its list hit reports `span_count: 4` and the first range of the table
- **AND** a lookup by its base and reference gives all four spans and the same first range even on that page

#### Scenario: Two candidates share a name
- **WHEN** `x = {a.b=1, other=2, a.c=3}` and `y.a.d=4` appear on consecutive lines and a member lookup for `a` is ambiguous
- **THEN** the two candidates report span counts of two and one respectively
- **AND** resolving the first reference returns the exact spans of `a.b=1` and `a.c=3`, excluding commas and `other=2`
- **AND** deleting with the error’s `base` and the first candidate’s `reference` changes the first line to `x = {other=2}` without changing the second

### Requirement: Verify one exact occurrence on the guarded original
An output `reference` SHALL contain the zero-based decimal traversal ordinal, a dot and the first eight lowercase hex digits of the occurrence digest. Compute the digest from the **full source version**, provider, ordinal before filtering or paging, selection kind, subject and all ordered spans without session state. The suffix can coincide across versions.

#### Scenario: One occurrence in different views
- **WHEN** the same occurrence appears in a list, a single lookup and an ambiguity error on one source version
- **THEN** all three return the same complete reference, usable as a target or a move destination

### Requirement: Reject inconsistent references
Check the base before parsing (`precondition_failed` on mismatch). Require a canonical decimal ordinal, a dot and exactly 8 or 64 lowercase ASCII hex digits. Compare the entire suffix with the first 8 or all 64 digits of the recomputed occurrence digest, independently of the base format. Invalid or mismatched references SHALL fail with `invalid_request`. Never retry by name, position or selection kind. Failed binding SHALL NOT publish a plan or change targets.

#### Scenario: Reuse a reference from 0.10.0
- **WHEN** a reference in a flag, request target or move gap matches the full 64-digit occurrence digest
- **THEN** it selects the same occurrence as the compact form and the response uses the compact form
- **AND** a mismatch or non-hex character anywhere in that suffix makes the reference invalid, even when the first eight digits match

#### Scenario: A stale destination
- **WHEN** a move uses a reference to a destination that now has invalid syntax and a different base token
- **THEN** the old destination base fails before parsing, even if the source still matches
- **AND** after a repair, a matching new base still cannot authorize an old reference whose recomputed suffix differs

### Requirement: Pass a reference without a separate input stream
`read`, `preview`, `write` and `plan` SHALL accept `--base B --ref R`. A request SHALL supply only the string in `target.reference` under its entry’s observed `base`. A gap reference SHALL use the destination entry’s base. Reject `current`, object-valued references and `--reference PATH`.

#### Scenario: The reference and body use separate inputs
- **WHEN** a caller selects the second of two methods with `--base B --ref R --replace --text-file -`
- **THEN** only the body comes from stdin and the same `target.reference` and body in JSON select the same bytes

#### Scenario: The same declaration contributes to two parents
- **WHEN** `a.a.b = 1` supplies the same source range for the mappings `a` and `a.a`
- **THEN** their references distinguish them even though both are mapping members named `a`
- **AND** binding each reference in a fresh process on the same base selects the same occurrence as its own path without claiming the whole declaration for every edit

### Requirement: Keep TOML declaration boundaries in references
For a TOML table or array of tables spanning multiple declarations, the provider SHALL keep one span per contributing header or assignment, even for adjacent declarations. It SHALL exclude standalone comments and blank lines between declarations.

#### Scenario: Declaration boundaries survive a compact read
- **WHEN** `a.x = 1` and `a.y = 2` are consecutive TOML assignments or separated by a blank line and a standalone comment
- **THEN** the list hit for `a` reports two spans and a single lookup gives both ranges, one per assignment, even when the display uses one window
- **AND** its reference binds both original spans, never their enclosing range

### Requirement: Explicit binding time
Each edit request’s source entry SHALL specify either an observed base or `current`. Only explicit `current` permits an edit lookup without a prior version. Queries SHALL resolve uniquely against the entire eligible source, not just a displayed page. A current anchored range SHALL check both supplied endpoints, not claim prior knowledge of the interior. Binding SHALL fix the complete version observed at binding time for subsequent checks.

#### Scenario: No borrowed base
- **WHEN** two entries name the same file and one uses a numeric line with `current` while the other supplies a matching token
- **THEN** the numeric edit is invalid in either order, even when both paths resolve to the same file

#### Scenario: Current versus observed lines
- **WHEN** the interior of a range changed before binding and the base token differs but both endpoint anchors still match
- **THEN** an explicit current anchored edit targets the current range and an edit using the old base is rejected
- **AND** bare line numbers with `current` are rejected

#### Scenario: Partial view of duplicate names
- **WHEN** only one of two matching definitions appears in the displayed page
- **THEN** a query matching both fails as ambiguous rather than picking the visible one
