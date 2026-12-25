# source-references Specification

## Purpose

Let a caller reuse a source observation for editing without copying file names, hashes and anchors for every line.

## Requirements

### Requirement: Choose a read view explicitly
`read FILE...` SHALL show numbered lines by default. `--list` SHALL list occurrences, with optional `--kind`, `--name` and repeatable `--exclude-kind` filters. A single lookup SHALL instead use `--symbol`, `--config-path`, `--reference` or the pair `--kind` and `--name`. `--base-only` SHALL return just paths and tokens, including for binary files. `--from-diff` SHALL select a separate discovery view. These views SHALL be exclusive. `--json` SHALL select output format only.

#### Scenario: Filter a list or require a unique occurrence
- **WHEN** two functions match `--kind function_definition --name 'get_*'` in a file
- **THEN** `read` with `--list` returns both and the same query without `--list` fails as ambiguous
- **AND** either filter alone requires `--list`, as does excluding a kind

#### Scenario: Removed document selector
- **WHEN** a caller supplies `--document-index 1`, even with `--config-path`
- **THEN** the command rejects the invocation before reading files or stdin

### Requirement: Bind a read to its inputs
Line and structural reads SHALL accept `--base TOKEN` for one file only. `--reference PATH` SHALL require it. Other views SHALL reject it. `read` SHALL reject `--current`. A multi-file read SHALL use the same view independently on each operand and return results in operand order only if all succeed. An empty list or page SHALL count as success, not as a failed lookup.

#### Scenario: Extend a page on a known version
- **WHEN** a caller requests the next page with the first page’s base after another part of the file changes
- **THEN** the read fails rather than mixing versions

#### Scenario: One file lacks the requested symbol
- **WHEN** `read a.py b.py --symbol f` finds `f` in a.py only
- **THEN** the command fails without printing a successful read of a.py
- **AND** `read a.py b.py --list --name f` can return both files with an empty list for b.py

### Requirement: Return a reusable file name
In every read view the `file` value SHALL preserve the supplied operand in the public JSON path format. If a diff alone names the file, use the operand it supplies. In the same working directory callers SHALL be able to copy `file` and `base` unchanged into a request, subject to the same guards as an explicit argument. The same rule applies to `error.file` and `error.base` on ambiguous symbols and kind/name pairs.

#### Scenario: Reuse an operand without converting it to text
- **WHEN** a Unix caller reads `a.py` and the name with bytes `FF 2E 70 79` (hex) together with `--json`
- **THEN** the two entries report `"a.py"` and `{"Unix":[255,46,112,121]}` in argument order, each with its own base
- **AND** a caller in the same directory can copy the second `file` and `base` unchanged into a line edit with `--no-diff`
- **AND** changing the second source before binding still invalidates the edit

#### Scenario: An ambiguous symbol in a file with a non-Unicode name
- **WHEN** a symbol matches twice in a file with a non-Unicode name
- **THEN** `read --json` returns `ambiguous_target` with the native `error.file`, base and both candidates
- **AND** a request using that file and base can select either occurrence by its reference

### Requirement: Separate a page from a target
Line and structural reads SHALL accept `--lines N`, `N-M` or `N-` for one line, an inclusive range or a suffix, one-based per file and clipped at EOF. `--show-anchors` SHALL add line anchors. Single lookups SHALL resolve before paging, even off page. Lists SHALL report `match_count` after filtering the whole file but before paging. Both line and structural views SHALL give the file’s line count once as `total` in JSON and `total=N` in the text header.

#### Scenario: An empty page is not an empty inventory
- **WHEN** a 300-line file’s only matching member is on line 300 and a caller uses `--list --kind member --name replicas --lines 1-20`
- **THEN** both output formats report 300 lines and one match, with no displayed hits
- **AND** without `--list` the single lookup returns its full reference and no source windows

#### Scenario: Distinguish exclusion from display context
- **WHEN** a list excludes comments and the caller requests `--context 1` around a function
- **THEN** an adjacent comment can appear in the source but contributes neither an occurrence nor a match
- **AND** the same list without `--context` or `--show-anchors` returns the hit with `windows: []` and displays no source

### Requirement: Offer bounded recovery for ambiguous names
For an ambiguous symbol or kind/name pair, reads and request binding SHALL report `ambiguous_target`. The error SHALL contain `file`, `base`, `candidates` (the first 16 hits in inventory order or all if fewer, with their references) and `candidate_summary: {total, omitted}`. The limit SHALL NOT affect lookup, `--list` or failed-diff discovery. No candidate SHALL be selected automatically.

#### Scenario: A page hides a duplicate
- **WHEN** 17 functions match a symbol and only one intersects the requested page
- **THEN** lookup still fails with 16 candidates, total 17 and one omitted
- **AND** an unpaged list on that base includes the omitted occurrence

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
A base token SHALL bind the resolved path and all original file bytes, including line endings and bytes outside the view. Bare line numbers in edits and references to observed nodes SHALL require that token. Every supplied reference and guard SHALL match the bound source; failure SHALL NOT fall back to a new lookup.

#### Scenario: Unseen change
- **WHEN** only a line ending outside the displayed window changes before a request uses the token
- **THEN** the request fails as stale even if the selected text is unchanged

#### Scenario: Equal content elsewhere
- **WHEN** a caller supplies a token for a different resolved path containing identical bytes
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

### Requirement: Configuration references identify editable subjects
A structural read of a JSON or TOML file SHALL expose one reference per displayed occurrence, with role `Member`, `Element` or `Root` and value shape `Scalar`, `Mapping` or `Sequence`. Only members can have key names. The reference SHALL identify the occurrence under its base, not a separate key or value token. Binding SHALL check the subject, identity and complete list of spans.

#### Scenario: An array held by a member
- **WHEN** a caller reads the structure of `{"plugins":["a"]}`
- **THEN** the document is a mapping root, `plugins` is a sequence member and its child is an unnamed scalar element
- **AND** neither the key token nor the literal `["a"]` supplies another reference for the member

### Requirement: Look up a configuration path on the original
`read --config-path PATH` SHALL resolve one existing occurrence per file before paging and return its inventory reference and base. It SHALL reject a path combined with a symbol, reference or kind/name filter. Each step selects a direct child by literal decoded key or zero-based sequence index. A missing step fails the read. A repeated matching key at any step or a failed evaluation SHALL reject the lookup.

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
- **THEN** a path lookup for `port` fails, but a syntax listing returns syntax references
- **AND** the caller can use a fresh syntax reference with its base or explicitly address lines to edit the file

### Requirement: Page the occurrences before adding context
When listing nodes, the reader SHALL return each matching occurrence once on every page touched by its spans and on no other page. A nonempty span touches the lines containing its bytes. A zero-width span belongs to the line containing the next byte, or the final line at EOF. In an empty file it belongs to the first page without adding a line. Context SHALL NOT select additional occurrences or combine references.

#### Scenario: A root without declarations
- **WHEN** a TOML file contains only comments and the caller lists its root one line at a time
- **THEN** the page containing the last line returns the same root reference as an unrestricted list
- **AND** earlier pages and pages starting past EOF return no root

### Requirement: Reuse the lines of a code match
For each nonempty code span, both text and JSON reads SHALL give the first and last original lines containing its bytes, inclusive, alongside the reference. The range SHALL be independent of paging, context and whether source text is displayed. Gaps and configuration occurrences SHALL omit this range. Selecting the reference for an edit SHALL NOT select whole lines.

#### Scenario: A partial page through a method
- **WHEN** the method spans lines 8–15 and the page shows only lines 10–12
- **THEN** the hit gives `[8,15]` and the complete reference under the same file version
- **AND** a line edit can use those numbers and that version without repeating the query

#### Scenario: Two functions share a line
- **WHEN** two functions, `f` and `g`, both start and end on line 7
- **THEN** their references select distinct spans but both hits give `[7,7]`
- **AND** deleting line 7 removes both functions, while deleting `f` by reference leaves `g`

### Requirement: One reference for all parts of an occurrence
A `NodeRef` SHALL carry a nonempty list of distinct, non-overlapping half-open byte spans in source order. Code nodes have one span; a configuration occurrence can have several. The provider SHALL exclude unrelated entries between parts and keep the complete reference even in a partial view. Binding SHALL match the exact list, subject and identity to one occurrence under the observed base. Equal spans alone SHALL NOT establish identity.

#### Scenario: One table in separate sections
- **WHEN** a TOML document contains `[a]`, `[other]` and `[a.b]` in that order
- **THEN** the reference for `a` covers its own section and the `a.b` section without covering `other`
- **AND** binding rejects a shortened, reordered or enclosing range list even with the original base and identity

#### Scenario: The same declaration contributes to two parents
- **WHEN** `a.a.b = 1` supplies the same source range for the mappings `a` and `a.a`
- **THEN** their identities distinguish them even though both are mapping members named `a`
- **AND** binding each reference in a fresh process on the same base selects the same occurrence as its own path without claiming the whole declaration for every edit

### Requirement: Keep TOML declaration boundaries in references
For a TOML table or array of tables spanning multiple declarations, the provider SHALL keep one span per contributing header or assignment, even for adjacent declarations. It SHALL exclude standalone comments and blank lines between declarations.

#### Scenario: Declaration boundaries survive a compact read
- **WHEN** `a.x = 1` and `a.y = 2` are consecutive TOML assignments or separated by a blank line and a standalone comment
- **THEN** the reference for `a` contains two spans, one per assignment, even when the display uses one window
- **AND** binding rejects a single combined span in either case

### Requirement: Explicit binding time
Each edit request’s source entry SHALL specify either an observed base or `current`. Only explicit `current` permits an edit lookup without a prior version. Queries SHALL resolve uniquely against the entire eligible source, not just a displayed page. A current anchored range SHALL check both supplied endpoints, not claim prior knowledge of the interior. Binding SHALL fix the complete version for subsequent use.

#### Scenario: No borrowed base
- **WHEN** two entries name the same file and one uses a numeric line with `current` while the other supplies a matching token
- **THEN** the numeric edit is invalid in either order, even when both paths resolve to the same file

#### Scenario: Current versus observed lines
- **WHEN** the interior of a range changed before binding but both endpoint anchors still match
- **THEN** an explicit current anchored edit targets the current range and an edit using the old base is rejected
- **AND** bare line numbers with `current` are rejected

#### Scenario: Partial view of duplicate names
- **WHEN** only one of two matching definitions appears in the displayed page
- **THEN** a query matching both fails as ambiguous rather than picking the visible one
