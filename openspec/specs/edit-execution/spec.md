# edit-execution Specification

## Purpose

Show people and scripts what happened after an immediate edit or a saved plan, regardless of the target type.

## Requirements

### Requirement: Select the output on each command
`read`, `preview`, `write`, `plan` and `apply` SHALL default to text on terminals, in pipes and under redirection. Each SHALL accept `--json` to select structured output only. Neither output choice SHALL change input selection or the edits. Only `preview` SHALL accept `--diff`. Only `preview`, `plan --preview`, `write` and `apply` SHALL accept `--no-diff`, with or without `--json`.

#### Scenario: A literal flag in the edit
- **WHEN** a caller supplies `--text=--json` to a valid write and pipes its output
- **THEN** the replacement is the literal string `--json` and the receipt is text unless the caller also passes the separate `--json` flag

#### Scenario: Saving without a preview has no diff to suppress
- **WHEN** a caller supplies `plan --request - -o edit.plan --no-diff` without `--preview`
- **THEN** the command exits 2 before reading stdin or creating a plan

#### Scenario: Incompatible views
- **WHEN** a caller combines `preview --request - --json` with `--diff` or `--color never`
- **THEN** the command exits 2 with a usage diagnostic on stderr, empty stdout and stdin unread

### Requirement: Reject invalid command forms before input
`read`, `preview`, `write`, `plan` and `apply` SHALL consume every argument in exactly one valid command form before opening inputs, reading stdin or writing files. They SHALL reject missing, conflicting, repeated non-repeatable or unused options, invalid argument syntax and multiple stdin sources. Among input paths only the exact token `-` SHALL select stdin. A target operand SHALL always name a file. No option SHALL silently override another.

#### Scenario: A conflicting option cannot excuse a missing prerequisite
- **WHEN** a caller uses `preview --request - --expect DIGEST`, `preview --plan - --no-diff --color always` or `write f --current --lines 1 --replace --text-file -`
- **THEN** each fails as usage with empty stdout and leaves stdin unread
- **AND** a saved preview with the same valid digest, or a numeric replacement with the matching base, can consume its input

#### Scenario: Two arguments claim the same stream
- **WHEN** the caller supplies `--request -` twice
- **THEN** the command fails as usage without reading either input

### Requirement: Resolve file entries without changing the selected name
Targets and plan outputs SHALL name individual file entries. Reject a directory suffix or any spelling that would select a different entry when resolving the parent separately. On Windows this includes alternate data streams and ordinary names that lose trailing periods or spaces. Preserve explicit verbatim names.

#### Scenario: Windows interprets a file name differently after resolving its parent
- **WHEN** the directory contains both `report` and a literal `report.` and a caller selects `report.` as the only target under ordinary Windows path rules
- **THEN** Identedit rejects the operand without reading either file’s contents, changing either file or publishing an inverse
- **AND** an explicit verbatim path to the literal entry selects only that entry

### Requirement: Preserve native filesystem paths
`read`, `preview`, `write`, `plan` and `apply` SHALL accept native path arguments and preserve their spelling. In public JSON, emit a string for Unicode paths. Otherwise emit an object with exactly one member: `{"Unix":[...]}` with unsigned bytes on Unix or `{"Windows":[...]}` with unsigned 16-bit code units on Windows. Preserve the full sequence, including unpaired Windows surrogates. A name alone SHALL NOT turn a result or error into a delivery failure.

#### Scenario: Name the file that actually needs recovery
- **WHEN** a Unicode operand leads through a directory link to a non-Unicode path and rollback cannot restore the file
- **THEN** `unresolved` contains the native object for the bound path, even if the link now points elsewhere
- **AND** a verified restoration would use that same path in `restored`

#### Scenario: Save an inverse under a non-Unicode name
- **WHEN** a caller supplies a non-Unicode output path to `--save-inverse`
- **THEN** `inverse.output` on success or `error.publication.output` on a publication failure preserves that spelling
- **AND** the same rule applies to the output of `plan -o`

#### Scenario: A later spelling could fit the header
- **WHEN** the first spelling for a source is non-Unicode and an edit through a Unicode alias changes that source
- **THEN** a requested diff fails for the batch before any replacement or inverse publication, without substituting the alias
- **AND** `--no-diff` retains the first spelling in `file_effects`

### Requirement: Accept one path value per target
Version 1 requests SHALL accept `file` as a Unicode string or a native object for the host OS family, even for Unicode names. Array elements MUST be integers in range. Reject empty paths, NUL units, foreign tags, duplicate or extra members, invalid units and all other shapes as `invalid_request` before binding targets or publishing plans. Flags and JSON SHALL use the same decoded spelling. A target always names a file, including `-`.

#### Scenario: Two encodings of one spelling
- **WHEN** a Unix request checks `{"Unix":[46,47,97]}` and edits `"./a"` under the same base
- **THEN** both entries name `./a` and the one file effect reports `"./a"`, not `"a"`
- **AND** `{"Unix":[45]}` and `"-"` both name the file `-`

#### Scenario: A Windows code unit is not a byte
- **WHEN** a Windows request supplies `{"Windows":[256]}` or `{"Windows":[55296]}`
- **THEN** the first decodes to `Ā` and the second retains the lone surrogate `0xD800`
- **AND** `{"Windows":[0]}` is invalid before any target lookup

#### Scenario: One invalid target in a batch
- **WHEN** a second entry on Unix has `{"Unix":[256]}`, `{"Windows":[97]}`, `{"Unix":[97],"Unix":[98]}`, `null` or a string containing `\u0000`
- **THEN** the command reports `invalid_request` at `/files/1` without a target origin, even if the first entry names a missing file
- **AND** the message distinguishes an out-of-range unit, a tag for the wrong OS and a value of the wrong shape
- **AND** no target, plan or inverse is written

### Requirement: Quote paths in text reports
In `read`, `preview`, `write`, `plan` and `apply`, Identedit SHALL render each path it inserts in a text header, file effect, plan receipt, diagnostic notice, error, recovery list or decoded `error.message` as one compact JSON path value, without additional quoting. Escape strings as in JSON. This rule does not apply to source text, configuration keys, diff headers or messages supplied by the OS or a library.

#### Scenario: An unchanged structural file still needs a notice
- **WHEN** the only edit preserves the bytes of a file with a non-Unicode name and the structural checker reports a finding
- **THEN** `preview --diff` succeeds with empty stdout and identifies the file by its native object in the stderr notice

#### Scenario: A literal replacement character and two invalid bytes
- **WHEN** a Unix read reports an I/O error for a missing name consisting of one byte `FE` or `FF` (hex), or the character `U+FFFD`
- **THEN** the respective path in the message is `{"Unix":[254]}`, `{"Unix":[255]}` or `"�"`

#### Scenario: A name spans two lines
- **WHEN** a text read succeeds on a file with a line feed between `a` and `b`
- **THEN** the header starts with `# "a\nb" base=` on one line

### Requirement: Retire the old editing commands together
At cutover the CLI SHALL reject `patch`, `edit`, `merge`, the development `guarded` prefix and `--dry-run` as usage errors. It SHALL NOT reinterpret an old preview as a commit. Fresh edits SHALL enter `write` explicitly; only `apply` SHALL commit a saved plan.

#### Scenario: A former preview cannot change a target
- **WHEN** a caller supplies `patch --json --dry-run --diff` or adds `--dry-run` to an otherwise valid apply
- **THEN** the command exits 2 without reading stdin, saving an inverse or changing targets

### Requirement: Preview a request or a saved plan
`preview` SHALL accept exactly one input form: a target with edit flags, one or more `--request` inputs, or a single `--plan PATH`. It SHALL reject incomplete or mixed forms, `--expect` without `--plan`, and plan or inverse output options before reading files or stdin. It SHALL NOT infer the form from a path or its contents. For this command, JSON SHALL report `source: "request"` without `plan_digest` for a fresh request or `source: "plan"` with `plan_digest` for a saved plan.

#### Scenario: Compare immediate and saved previews
- **WHEN** a caller previews a request, saves it with `plan` and previews the saved plan under the same bindings, effects and checkers
- **THEN** the previews agree on input versions, file effects, diagnostics, counts and diff; only the saved preview identifies an artifact

#### Scenario: Ambiguous or mixed inputs
- **WHEN** a caller supplies only `preview change.plan` or mixes `preview --plan change.plan` with `--request -`
- **THEN** the command reports a usage error before opening the file or consuming stdin and points to `preview --plan PATH` for saved plans

#### Scenario: A later write reads a different replacement
- **WHEN** a caller previews and saves a request using replacement text A, then changes the replacement file to B without changing the target
- **THEN** `preview --plan` still shows A, but a fresh `write` with the same target base reads B

### Requirement: Separate preview from completion
`preview` SHALL report the checked proposal without changing targets, publishing a plan, staging replacements or reserving a write. `write` and `apply` SHALL report `committed` only after the entire batch succeeds. For the same resolved versions, fixed effects and checks, immediate and deferred execution SHALL agree on the edit effect. In JSON, only successful `preview` and `plan --preview` SHALL carry `would_change`; only commit success SHALL carry `changed`.

#### Scenario: One predicate for every target
- **WHEN** a caller tests `status == "committed"` on JSON for a line, node, config, boundary, text move or mixed batch
- **THEN** it is true for every completed commit including no-ops, and false for planning, preview, discovery and failure

#### Scenario: Files changed since preview
- **WHEN** `preview --plan PATH` reports `would_change: true` but an unrelated comment in a source changes before apply
- **THEN** apply rejects the stale plan and reports no committed effect

### Requirement: Match lock access to the requested action
Preview and check-only sources SHALL use shared locks without requiring write access. A text commit SHALL acquire an exclusive lock before checking the effect, even when all edits cancel out. Contention for a source lock SHALL fail preflight without writing. The transaction SHALL hold all source locks, including check-only locks, until commit or recovery finishes and then release them. No lock SHALL carry over from preview to commit.

#### Scenario: Another reader holds a shared lock
- **WHEN** a cooperating reader holds a shared lock on a source the caller can read and write
- **THEN** a preview and a check-only commit can still inspect the source
- **AND** a text commit reports contention until the reader releases its lock

### Requirement: Lead text reports with the outcome
Default text for `preview`, `write` and `apply` SHALL lead with the phase and net effect. For one file, put the effect and path on that line. For a batch give changes (including zero) out of all checked files, then list each in `file_effects` order by its first spelling. Distinguish proposed from committed changes and unchanged text from check only. Omit edit versions and parser metadata. Plain `plan` SHALL give only planned status, saved path and full digest.

#### Scenario: A batch with two identical basenames
- **WHEN** a text preview checks a binary dependency and sets the same edition in `a/Cargo.toml` and `b/Cargo.toml`, changing only the first
- **THEN** the report says one of three files would change, names both paths with distinct effects and identifies the dependency as check only
- **AND** committing with `--no-diff` reports one change and the same three paths without a patch

### Requirement: Report a saved proposal
On success, `plan --preview` SHALL append the preview report to the plain `planned` line without repeating the digest. In JSON, a successful `plan` SHALL return `status: "planned"`, `output` and `plan_digest`. With `--preview` only, add `would_change`, `checked_files`, `change_count`, `file_effects` and the requested `diff` at the top level. Use the same effects, versions, diagnostics and diff as `preview --plan` for the same plan, inputs, checkers and view. Omit `source`.

#### Scenario: Saving a checked no-op
- **WHEN** `plan --preview --json` saves a byte-preserving edit with a check-only dependency
- **THEN** `status` is `planned`, `would_change` is false, both rows carry `input_base` and `diff.text` is empty
- **AND** `--no-diff` omits only `diff` in JSON and only the patch in text

### Requirement: Count net effects by input file
JSON preview and commit SHALL list every distinct checked source once in `file_effects`. Each row identifies the `file`. Its `effect` is `check_only` for a check without text edits, `same_bytes` for edits that reproduce the input bytes, or `different_bytes` for edits that change them. `checked_files` SHALL count all rows, `change_count` only `different_bytes`. The phase's flag SHALL be true exactly when `change_count` is positive.

#### Scenario: Edits cancel out
- **WHEN** a caller replaces the first line of `a\nb\nc\n` with `a\nb` and deletes the original second line
- **THEN** preview and commit report `same_bytes` and zero changes
- **AND** replacing it with `a\nz` instead yields `different_bytes` and one change

#### Scenario: A batch mixes changes, no-ops and checks
- **WHEN** a caller sets the same edition in two `Cargo.toml` files, only the second already has that edition, and the batch checks a binary file
- **THEN** even with `--no-diff` the files report `different_bytes`, `same_bytes` and `check_only` respectively
- **AND** the batch reports three checked files and one change

#### Scenario: The value stays the same but the bytes change
- **WHEN** a JSON edit changes `{"n":1}` to `{"n": 1 }` without changing the numeric value
- **THEN** preview and commit report `different_bytes` and count one change

#### Scenario: A text move with a binary guard
- **WHEN** a batch moves a function between two files and checks a third, binary file
- **THEN** preview and commit count three checked sources and two changed files
- **AND** the destination reports `different_bytes` even if its own edit list was empty

### Requirement: Return the file version for the reported phase
Each JSON `file_effects` row SHALL carry one [base token](../source-references/spec.md#requirement-versioned-references). All previews, including `plan --preview`, return `input_base` for the verified original. Successful `write` and `apply`, including undo, return `result_base` for the committed bytes. For `same_bytes` and `check_only` use the original. Keep the token with `--no-diff`. Omit both fields from text, `preview --diff` and all failures including rollback.

#### Scenario: An inverse restores the original version
- **WHEN** a saved edit changes a file from version A to B and its inverse restores A
- **THEN** the forward preview reports `input_base: A` and the commit reports `result_base: B`
- **AND** the inverse preview reports `input_base: B` and the inverse commit reports `result_base: A`

### Requirement: Bind each version to the checked bytes
Use the resolved path and complete bytes verified or installed by this execution. Identedit SHALL NOT reopen the target to compute a reported version. The token guards a file version, not an edit target, a plan or the state of the path when the caller receives the result.

#### Scenario: Another writer replaces the result
- **WHEN** a write installs B but another writer changes the file to C with a different base token before the caller uses the receipt
- **THEN** the receipt identifies B and a subsequent edit guarded by B fails while C is present

### Requirement: Preserve reporting scope across execution paths
All preview and commit views SHALL use the recorded provider policy for `diagnostics` on the complete proposed bytes. Each file with a structural edit, including a configuration operation or either end of a code move, SHALL request diagnostics even on a no-op. Line edits (including moves), boundary inserts and checks alone SHALL request none. Saved and inverse plans SHALL preserve this scope and policy.

#### Scenario: Same inserted bytes, different operation
- **WHEN** moving a one-line function to an empty file by reference or by line number would insert the same bytes
- **THEN** the code move requests diagnostics in both files, while the line move alone requests none
- **AND** adding a separate structural edit in the source of the line move requests diagnostics there only

#### Scenario: Create the first configuration entry
- **WHEN** creation inserts the first key into either an empty JSON file or `{}`
- **THEN** both operations request diagnostics, even if one compiles to a file-boundary insertion

#### Scenario: A raw edit breaks the assembled configuration
- **WHEN** a configuration replacement passes its own checks but a separate line edit introduces a syntax error detected by the file's recorded checker
- **THEN** the diagnostic describes the complete proposed file, not the intermediate configuration rendering
- **AND** the finding alone does not reject the batch

### Requirement: Report findings independently of the edit outcome
A finding or unavailable checker SHALL NOT by itself prevent a commit, change its exit status or trigger rollback. All preview and commit views SHALL derive diagnostics from verified buffers before staging or publishing an inverse, without reopening targets. A failure SHALL NOT return a partial success report. A clean diagnostic does not establish compiler acceptance or correct placement.

#### Scenario: Two deletions empty a Python suite
- **WHEN** deleting both methods leaves a class with an empty required block under the bundled Python check
- **THEN** JSON preview reports that finding without writing, and a successful apply reports `committed` with the finding under the same checker
- **AND** the caller can use a requested inverse even if the edited file cannot be parsed

#### Scenario: Incomplete fragments
- **WHEN** two replacements each look incomplete in isolation but together form an expression accepted by the checker
- **THEN** neither intermediate fragment supplies a result diagnostic

#### Scenario: A missing provider after planning
- **WHEN** the recorded provider is unavailable during apply but the paths, bytes and fixed effects still check out
- **THEN** diagnostics for that file report unavailability without reselecting targets or blocking the write

### Requirement: Attach diagnostics to the checked source
Each `file_effects` row SHALL include either `scope: "out_of_scope"` without checker fields, or `scope: "structural"` with `provider`, `grammar` and `diagnostics`. Diagnostics SHALL give `status: "checked"` with findings or `status: "unavailable"` with a `reason` instead of counts or entries. JSON preview, immediate and saved execution SHALL agree on these fields given the same buffers, policy and checker evidence. They SHALL NOT emit `structure_changes` at the top level or per file.

#### Scenario: Equal bytes with different coverage
- **WHEN** one file has a structural no-op, another has only a line edit reproducing its input and a third has only a binary check
- **THEN** both text edits report `same_bytes` but only the structural row carries diagnostics
- **AND** the binary check is `check_only` and `out_of_scope`

#### Scenario: A provider name matches but its policy does not
- **WHEN** a plan requests an installed grammar and only a bundled grammar of the same name is available
- **THEN** diagnostics are unavailable with `checker_unavailable`, even if a new extension lookup could select the bundled grammar
- **AND** a structural plan recorded with no parser instead reports `unsupported_provider`

### Requirement: Run without external grammars
The CLI SHALL reject `grammar` as a usage error. It SHALL NOT discover, load, install or remove external grammars, or consult their manifests, even for saved plans and inverses.

#### Scenario: An earlier installation is present
- **WHEN** the grammar directory contains a manifest and a library for a private language
- **THEN** neither a fresh lookup nor a rejected `grammar install` uses or modifies that installation

#### Scenario: A fixed edit used an installed grammar
- **WHEN** a valid guarded plan records `installed` and a bundled parser has the same name
- **THEN** preview, apply and inverse execution report `checker_unavailable` without substituting the bundled parser or repeating the lookup
- **AND** a recorded `no_parser` policy still reports `unsupported_provider`, even for a now recognized extension

### Requirement: Check incoming code independently of locating its destination
Receiving a code move at a line gap or file edge SHALL NOT require parsing the original destination. The destination SHALL retain its guards and request diagnostics on the whole proposal using its own bundled parser, or record `fallback` with `no_parser` and report `unsupported_provider` if none exists.

#### Scenario: Move to a broken file
- **WHEN** the destination is the end of a Python file with a syntax error and the proposal still has the error
- **THEN** the move can commit with a syntax finding
- **AND** adding a lookup in that destination instead requires a successful original parse

#### Scenario: Move to a text file
- **WHEN** a caller moves a function after a numbered line in `notes.txt` with the observed destination base
- **THEN** the destination reports `unsupported_provider` and a saved inverse can restore both files
- **AND** a change to the guarded destination before execution prevents both writes

### Requirement: Diagnose the proposed file
For a parser-backed policy, diagnostics SHALL inspect the entire proposal, including on inverse execution. Report one `syntax_error` when all candidates reject it. If none accepts and at least one returns no tree, report `checker_unavailable`. On an accepted bundled Python tree report each empty required block as `empty_block`. Each finding SHALL identify its `kind` and, when known, its half-open byte `span` in the proposal.

#### Scenario: Restore a parseable file
- **WHEN** removing a closing parenthesis from a clean Python file produces a rejected tree and the saved inverse restores the original
- **THEN** the forward diagnostic reports a syntax error and the inverse diagnostic reports no findings

#### Scenario: An empty suite still has an owner
- **WHEN** deleting the only method of a class leaves an empty block on an otherwise accepted bundled Python tree
- **THEN** the finding points to the class in the proposed file
- **AND** the inverse diagnoses the restored text

#### Scenario: A header with two candidate grammars
- **WHEN** either C or C++ accepts the proposed header
- **THEN** diagnostics report no findings even if the other grammar rejects the text or is unavailable
- **AND** if both reject it, diagnostics report a single `syntax_error` without a dialect-specific span

### Requirement: Bound diagnostics per file
For each file, checked diagnostics SHALL give `total` before limiting, the first 16 `entries` in tree preorder (or all if fewer) and `omitted` equal to total minus entries shown. Default text SHALL show the same ordered kinds, known half-open ranges labeled as proposed bytes, total and any omissions. Show zero findings for a clean check, the reason for an unavailable check and no syntax label outside the check scope.

#### Scenario: A second file retains its findings
- **WHEN** one file contains 18 empty Python suites after editing and a second contains one
- **THEN** the first lists 16 findings and reports two omissions
- **AND** the second lists its finding even with `--no-diff`

### Requirement: Keep optional views separate from outcomes
Preview (including `plan --preview`) and commit SHALL include the full uncolored diff at the end of default text and in JSON `diff.text` unless suppressed. JSON SHALL NOT emit `diff.file_moves`. `--no-diff` SHALL omit only the diff in either format, preserving any inverse receipt. Only `preview --diff` selects patch-only stdout on success. With `--color never` its bytes SHALL equal `diff.text`, including for line and code moves. Bounded summaries SHALL report totals and omissions.

#### Scenario: A cross-file move in both views
- **WHEN** a batch moves a block of lines between files and checks a binary file
- **THEN** `diff.text`, the default text report and `preview --diff` show the removal and insertion
- **AND** `--no-diff` omits `diff` but still reports three checked sources and two changes

#### Scenario: A move reproduces the original file
- **WHEN** the only edit moves the first line of `x\nx\nx\n` after the third
- **THEN** the two contributions to that file yield `same_bytes` and `diff.text` is the empty string
- **AND** `preview --diff` succeeds with empty stdout, default preview reports unchanged text, and JSON commit reports `committed` with `changed: false`

#### Scenario: Suppress the diff without losing diagnostics
- **WHEN** a caller uses `--no-diff` for a batch with an empty Python block and a second file with an unavailable checker
- **THEN** the first file retains the finding and the second retains its reason for unavailability

### Requirement: Emit unambiguous unified paths
For changed bytes, `preview`, `plan --preview`, `write` and `apply` SHALL use the first spelling in both `---` and `+++`: unquoted UTF-8 followed by tab and LF. Keep internal spaces. Reject empty paths, ASCII controls (including DEL), and an ASCII space or double quote at either end. Reject the whole batch with `invalid_request` at that source before staging, publishing a plan or inverse or emitting a diff. Skip this check for `--no-diff`, plain `plan`, checks and unchanged bytes.

#### Scenario: A tab in the name of a changed file
- **WHEN** a request or saved plan would change `base<TAB>other` and a sibling `base` exists
- **THEN** both JSON with a diff and text preview fail without identifying `base` as an edit target or publishing an inverse
- **AND** `--no-diff` permits the same edit and reports `base<TAB>other` in `file_effects`

#### Scenario: A name needs no header
- **WHEN** a batch checks a file whose name contains a tab and edits another such file without changing its bytes
- **THEN** the diff is empty and the receipt reports both effects

### Requirement: Keep diagnostics in the diff view
`preview --diff` SHALL use the same checked proposal and diagnostic policy as JSON. On success it SHALL write only the diff to stdout. On stderr it SHALL summarize each structural file with findings or an unavailable check, identifying the file with the finding count and first kind or the reason for unavailability. It SHALL NOT warn for clean or out-of-scope files. Only `--diff` SHALL accept `--color always|auto|never`. `--diff` SHALL conflict with both `--no-diff` and `--json`.

#### Scenario: Warnings are not hunks or failures
- **WHEN** an edit leaves an empty Python block, a second file’s checker is unavailable and a third file has only a line edit
- **THEN** `preview --diff --color never` exits 0 with stdout byte-for-byte equal to JSON `diff.text`
- **AND** stderr identifies the first two files with the finding count and unavailability reason respectively, with no warning for the third

### Requirement: Distinguish displayed and bound paths
`file_effects` SHALL use the first spelling supplied for each bound path, even if that entry only contributed a check. Diff headers and per-file observations SHALL follow the same order and use those names for the files they include. Preview, immediate and saved commits and inverses SHALL agree on names and order for the same bindings. Recovery SHALL identify restored and unresolved entries by bound path.

#### Scenario: Two spellings of one path
- **WHEN** a batch checks `src/a.py` and then edits `alias/a.py` through a link to the `src` directory
- **THEN** both preview and commit use `src/a.py` for the one file, including after loading a saved plan
- **AND** each phase's token identifies that same resolved path

### Requirement: Explain a failure without repeating work
All five commands SHALL identify the failed condition, the relevant input or option when known, and what to supply or check next. Use the same facts in text and JSON `error.message`. Do not parse rendered messages, open inputs earlier, reread or reparse targets, change the first failing check, suggest automatic retries or treat a receipt as permission to act.

#### Scenario: A bad value within an edit object
- **WHEN** the decoder knows a line and column only within an object inside a request
- **THEN** the message labels them as relative to that object or omits them, rather than presenting them as coordinates in the whole request
- **AND** a syntax error detected while decoding the whole request retains its whole-input coordinates

#### Scenario: A filename in a move request
- **WHEN** `destination` is a filename instead of an index
- **THEN** explain that `destination` indexes this request's `files` array from zero

#### Scenario: A dotted string in a request
- **WHEN** `config_path` or its `path` member is the string `a.b`
- **THEN** reject it and show the distinct forms `{"path":["a","b"]}` for nested keys and `{"path":["a.b"]}` for a literal key

#### Scenario: A missing nested path with a literal alternative
- **WHEN** `items[0].a.b` fails with `target_missing` and only `items[0]["a.b"]` matches when adjacent keys are joined with dots
- **THEN** show that path for inspection without selecting it
- **AND** do not suggest a path if a key along it is ambiguous or more than one complete alternative matches

#### Scenario: A stale file version
- **WHEN** a read guard, request base or planned version fails
- **THEN** identify the file and advise reading again and confirming the target before rebuilding
- **AND** return neither the expected nor the observed version, even in abbreviated form
- **AND** keep `matches_proposed` only for a complete comparison with a planned text result, including a negative comparison
- **AND** when present, explain that it compares only this file's bytes and cannot confirm a batch commit
- **AND** for a saved plan, advise reviewing any replacement plan and using its own digest with `--expect`

### Requirement: Identify the file entry behind a source error
When attribution is available, `error.origins` SHALL pair zero-based `input` with a JSON `pointer` within that request. Omit `error.request_pointers`. For a file error, include the supplied `file` and `scope` at `/files/i`: `entry` for a spelling or its base, `source` at the first entry for the whole file. Report both representatives of a duplicate-file conflict in input order. Retain shape and edit positions. Never invent a target.

#### Scenario: The same pointer occurs in two inputs
- **WHEN** two requests conflict at `/files/0/edits/0` in each request
- **THEN** the error reports both origins, with inputs 0 and 1 and the same pointer

### Requirement: Separate the failed address from the target file
If one target is known and no origin names it, JSON SHALL return its native spelling in `error.file`. Use the failing read operand or first spelling of a grouped source. Fresh lookup errors SHALL point under the requesting edit to `/target` or `/op/gap/{before,after,boundary}`. Use `/op/destination` for a bad index and the edit or a known field for operation errors. Preserve stored positions for plans and inverses.

#### Scenario: An auxiliary input fails
- **WHEN** a request, diff, replacement file or plan cannot be read
- **THEN** identify that input in the message without treating it as `error.file`

#### Scenario: A diff header names a missing file
- **WHEN** `read --from-diff` reads the explicit `FILE` successfully but cannot resolve a different path in a header
- **THEN** identify the header and the target in the message and omit `error.file`
- **AND** if the header instead supplies the only target and reading it fails, report that path in `error.file`

#### Scenario: An earlier check names the receiving file
- **WHEN** file 0 checks `./b.py` and an edit at `/files/1/edits/0` moves a function before a missing function in file 2, `b.py`
- **THEN** the origin points to `/files/1/edits/0/op/gap/before`, without a file or scope, and `error.file` is `./b.py`
- **AND** if parsing that source fails instead, the origin identifies file 0 with `source`; a stale base on file 2 identifies file 2 with `entry`. Neither repeats `error.file`.

#### Scenario: A numbered move destination lacks its own base
- **WHEN** the receiving entry selected by `op.destination` uses `current` and the gap uses a bare line number or a reference
- **THEN** the origin still points at the gap and the message identifies `/files/N/base` of the receiver within that input
- **AND** it explains how to get the base or, for lines, take fresh anchors

#### Scenario: An unrelated edit shares a configuration file
- **WHEN** the first input only checks a file, a second edits `c` and a third supplies a value for `s` that fails validation in context
- **THEN** the error identifies the edit in the third input, not the check or the other edit
- **AND** a path query retains its path in the diagnostic, but a reference or selector does not acquire an invented path

#### Scenario: A path targets an unsupported format
- **WHEN** a request checks a file and a later input addresses a YAML file by configuration path
- **THEN** the refusal identifies the edit in the later input

#### Scenario: The combined document cannot be parsed
- **WHEN** the rendered configuration fails to parse
- **THEN** if only one edit changed any bytes, the refusal names that edit
- **AND** if several edits changed bytes and the cause cannot be attributed, the first entry represents the source

#### Scenario: A TOML comment hides other text on the same line
- **WHEN** replacing `ports[0]` with `9 # old` in `ports = [1, 2]` hides `, 2]` and another edit updates a separate key
- **THEN** the refusal identifies the replacement, not the other edit
- **AND** the refusal lists offending edits once each in input order. A comment followed only by spaces or tabs on its line does not count.

#### Scenario: One comment hides another on the same line
- **WHEN** two replacements in `a = [1, 2, 3]` supply `9 # first` and `8 # second` for the first two elements
- **THEN** the refusal identifies both edits in input order because each comment would hide a comma, even though the first also hides the second
- **AND** a `#` inside a supplied string does not count as a comment

#### Scenario: Parsing a supplied table fails
- **WHEN** the planner cannot parse the inline table supplied for an append to `[[items]]`
- **THEN** it reports `invalid_request` at the append, not a parse failure of the source

#### Scenario: The redirected spelling comes first or last
- **WHEN** two requests name `src/a.py` and `alias/a.py` at `/files/0` and the alias points elsewhere after preview
- **THEN** apply rejects the plan and identifies `alias/a.py` with `scope: "entry"` and its own input and pointer in either order, even without the requests

#### Scenario: The first spelling also represents the source
- **WHEN** rechecking the first spelling finds a different resolved path, or verifying the locked file at the unchanged path finds a different identity
- **THEN** both failures report `path_changed` at the same position, with `entry` for the failed spelling and `source` for the failed identity check

#### Scenario: A check and an edit share a file
- **WHEN** request 0 checks `src/a.py` with `current` and request 1 appends `!` through an alias with an explicit base
- **THEN** a stale base during binding identifies request 1 with `entry`
- **AND** if the plan was saved while the base matched and another writer installs the proposed bytes at that path, apply reports `source` at request 0 with `matches_proposed: true`

#### Scenario: A guarded source fails a late check
- **WHEN** `alias/a.py` is the only spelling and the source lock is busy or its verified bytes no longer match the plan
- **THEN** the error identifies `alias/a.py` with `source` and gives no replacement version

### Requirement: Keep edit ranges in plans
Successful edit responses SHALL NOT include `locations`, range or match counts, or byte totals. This does not limit read selections, diagnostic spans, error origins or the ordered edits, origins and roles retained by plans and inverses.

#### Scenario: Several reverse edits share one gap
- **WHEN** a saved inverse restores `b`, `c`, `d` from origins X, Y, X at the same offset in `ae`
- **THEN** preview and apply report one changed file without listing the three insertions
- **AND** apply restores `abcde`

### Requirement: Refuse to split a hard link
For requests and saved plans, including inverses, preview and commit SHALL require one hard link on each locked file whose final bytes differ. Commit SHALL check at preflight before any preparation or inverse publication, at the batch recheck and just before each replacement. The first target’s final check MAY finish the batch recheck. Link count alone SHALL NOT block reads, check-only sources or unchanged bytes.

#### Scenario: A check cannot establish a single link
- **WHEN** path and version checks pass but the live count is not one or cannot be obtained
- **THEN** a count above one produces `hard_linked` with the observed count
- **AND** a zero count or failed query instead produces `link_count_unavailable` with the zero or the query failure
- **AND** both errors identify the source and explain how to check the target and prepare an independent file if separation is intended

#### Scenario: A link appears outside the observation window
- **WHEN** a link is created after the last check or the filesystem reports an inaccurate count
- **THEN** the check does not guarantee that replacement will preserve the link

#### Scenario: A link appears after preview
- **WHEN** a saved inverse previews successfully and a second name is then linked to the target
- **THEN** both another preview and an apply reject it as `hard_linked` even though the bytes and base still match
- **AND** apply neither writes a target nor attempts to save a requested redo plan

#### Scenario: A link appears while staging
- **WHEN** a target gains a second name during preparation and still has it at the batch recheck after inverse publication
- **THEN** the command reports `rejected` with `hard_linked` and `error.publication.published: true` without replacing any target

#### Scenario: An edit cancels out
- **WHEN** one file changes but the combined edits on a shared file leave its bytes unchanged
- **THEN** the link does not prevent the commit and the shared file is not replaced

### Requirement: Prepare the whole batch before replacing any target
Before staging replacements, the executor SHALL establish every locked source’s identity. It SHALL stage all replacements, then open each directory that needs syncing with all source and staged files open. After preparation and any inverse publication, but before the first replacement, it SHALL verify that each spelling resolves to its bound path, which still names the locked file whose complete bytes match the plan. Failure or uncertainty SHALL reject the batch without replacing a target.

#### Scenario: The last replacement cannot be prepared
- **WHEN** A and B pass preflight but the executor cannot prepare B after preparing A
- **THEN** the command reports `rejected` and replaces neither target, even temporarily

#### Scenario: Staging succeeds but a directory cannot be opened for sync
- **WHEN** both replacements are ready but the executor cannot open B’s parent directory for a required sync with all source and staged files still open
- **THEN** the command reports `rejected` and leaves A and B untouched

#### Scenario: A condition changes during preparation
- **WHEN** C changes while the executor prepares the last of two replacements A and B, and C still differs at the batch recheck
- **THEN** the command rejects the batch without replacing A or B, whether C is check-only or has edits that cancel out

#### Scenario: A check-only file has no usable identity
- **WHEN** an edit would change A but the executor cannot establish the identity of check-only C
- **THEN** the edit is rejected before preparation even if C’s bytes match
- **AND** that missing identity alone does not prevent preview or a no-op commit, including one that saves an inverse

### Requirement: Guard each target replacement
The executor SHALL replace only text whose bytes change. Immediately before each forward replacement it SHALL recheck every spelling of that target, its original bytes and whether the bound path still names the locked file. It SHALL stop without replacing that target if any check fails or cannot establish a match.

#### Scenario: Same bytes in a new file during commit
- **WHEN** another file takes the locked target’s place before its final check, with the same bytes, size and modification time
- **THEN** the executor leaves the new file intact and attempts safe recovery of any earlier writes

#### Scenario: A later target changes after the batch recheck
- **WHEN** A has been replaced and the final check of B finds different bytes in the same locked file
- **THEN** the executor leaves B intact and attempts to restore A

### Requirement: Identify visible writes after a rename error
If a forward rename reports an error, the executor SHALL compare the destination’s identity with that of the held staged file. It SHALL include that replacement in recovery if and only if the identities match. Complete accounting assumes that a rename reporting an error either made no change or left the staged file identifiable at the destination until this check.

#### Scenario: A rename takes effect but reports an error
- **WHEN** A has been replaced, renaming B reports an error and B now names the held staged file
- **THEN** the executor stops and attempts to restore B and then A, preserving the rename error as the cause

### Requirement: Emit one compact JSON object per structured response
Every structured success or error SHALL be one compact JSON object followed by LF. Preserve string contents, including whitespace in diffs. This rule applies to CLI output, not saved plan bytes.

#### Scenario: A diff contains multiple lines and trailing spaces
- **WHEN** a change adds two lines with trailing spaces
- **THEN** the JSON occupies one line and decoding `diff.text` recovers the spaces and line breaks

### Requirement: Read third-party notices from the executable
The top-level `--notices` option SHALL appear in `--help` and print the complete embedded third-party licenses and attributions to stdout as plain text. It SHALL NOT require a network connection, a companion file or stdin. Reject `--json` and read or edit commands combined with `--notices` as usage errors before opening inputs.

#### Scenario: Install only the executable
- **WHEN** a user extracts just `identedit` from a release archive and runs `identedit --notices` offline
- **THEN** stdout contains the notices for that build, stderr is empty and the process exits 0

### Requirement: Route command results by the chosen view
The five read and edit commands SHALL exit 0 on success, 1 on input or execution failure and 2 on usage error, subject to delivery. Success SHALL use stdout for the selected result. Usage errors SHALL use stderr with empty stdout. Exit 1 SHALL return one typed error on stdout with `--json` and a text error on stderr with empty stdout otherwise, including `preview --diff`. Neither a diff nor success notices SHALL accompany an error. Exit 1 alone SHALL NOT imply that no effects occurred.

#### Scenario: The same stale plan in three views
- **WHEN** a changed source invalidates a saved plan
- **THEN** JSON preview reports the failure on stdout and both default preview and `preview --diff` report it on stderr without producing a diff
- **AND** all exit 1 with the same cause and no success warnings

#### Scenario: Required selection versus optional diagnostics
- **WHEN** a provider required to select a syntax node cannot load
- **THEN** preview fails with exit 1, unlike a missing result checker after successful selection

### Requirement: Preserve failure evidence in text
Text errors SHALL lead with read failure, rejection, verified rollback or failed rollback. Show unresolved and restored paths and publication state before the cause. Distinguish no save started, install not attempted, installed and uncertain. Keep type, message and `matches_proposed` when known, including false. Show request and plan positions with file and scope when known. Escape control characters in messages.

#### Scenario: A flag address fails
- **WHEN** an edit uses `--lines` and `--move-after` with a destination beyond EOF
- **THEN** text names the options rather than synthetic request positions, while JSON retains the equivalent origin and the same explanation

#### Scenario: A replacement fails after saving an inverse
- **WHEN** the writer cannot restore one target after a later replacement fails and the inverse was installed
- **THEN** stderr identifies `rollback_failed`, the unresolved target, any verified restorations and the installed plan before describing the original failure
- **AND** the error gives no commit receipt

#### Scenario: A selector contains a fake status line
- **WHEN** a missing kind contains a newline followed by `rolled_back`
- **THEN** the text message escapes the newline and does not present a second outcome

### Requirement: Keep delivery separate from the command outcome
A detected failure to encode, write or flush required output SHALL take precedence with exit 3, including when reporting a failure. The CLI SHALL NOT panic, append a second response, repeat an operation or initiate rollback for a delivery failure. If encoding or stdout fails and stderr works, the CLI SHALL identify delivery failure, give the known status if available and advise inspection before retrying an effectful command.

#### Scenario: The reader closes the pipe after starting a write
- **WHEN** a write commits an append but stdout has no reader when the receipt is sent
- **THEN** the command exits 3, the text was appended once and the fallback on a working stderr identifies `committed`
- **AND** losing the response to a read also yields 3 but does not suggest any mutation

#### Scenario: The review cannot be delivered after a successful save
- **WHEN** `plan --preview` publishes the plan but cannot deliver its report
- **THEN** the command exits 3, leaves the plan in place and does not modify targets
- **AND** a working stderr identifies `planned` and advises inspection before retrying

#### Scenario: The failure response itself is lost
- **WHEN** a transaction reports `rollback_failed` and writing its error JSON fails partway through
- **THEN** the process exits 3 without appending another JSON document or attempting another recovery
- **AND** an available stderr identifies the unresolved outcome; a partial stream is not a receipt

### Requirement: Report failure at the effect boundary
On transaction failure the executor SHALL stop forward writes and report the cause without success flags. It SHALL report `rejected` if no target replacement became visible. Otherwise it SHALL attempt safe recovery in reverse order and account for each visible replacement exactly once by bound path, as restored or unresolved. It SHALL report `rolled_back` if all were verifiably restored and `rollback_failed` otherwise.

#### Scenario: Failure before the second replacement
- **WHEN** A has been replaced and the second write fails before replacing B
- **THEN** recovery covers only A

#### Scenario: Failure after the second replacement
- **WHEN** A and then B have been replaced and syncing B’s directory fails
- **THEN** recovery covers B and then A
- **AND** if both restorations succeed and verify, the executor reports `rolled_back` with the sync error

### Requirement: Keep the cause separate from recovery
Failures SHALL preserve the cause, type and attribution through publication and recovery. JSON errors SHALL include `error.publication: {output, published}` exactly when saving a plan started. `published` SHALL be `false` before installation is attempted, `true` after confirmed installation and explicit `null` if the attempt leaves installation uncertain. Failures SHALL NOT report successful effects or recommend retry based only on the cause. A missing receipt does not establish rejection.

#### Scenario: A spelling changes while saving a plan
- **WHEN** the publisher rechecks a target spelling before saving `change.plan` and it resolves to a different path
- **THEN** `plan` reports `rejected` with `path_changed` at that entry, not an output I/O error
- **AND** `error.publication` identifies `change.plan` with `published: false`

#### Scenario: The plan installation reports an error with no conclusive outcome
- **WHEN** the final step to install a forward or inverse plan reports an error without establishing whether it created the output
- **THEN** the command reports `rejected` with the original cause, the requested output and `error.publication.published: null`
- **AND** it does not retry the installation, remove the output or replace any target, even if the output now contains the expected bytes

#### Scenario: The same cause after a visible write
- **WHEN** a path check fails on B after replacing A and A cannot be safely restored
- **THEN** the failure identifies B as the cause and reports `rollback_failed` with A's bound path in `unresolved`
- **AND** the caller receives no instruction to repeat the edit

#### Scenario: The inverse still matches after failed recovery
- **WHEN** a command saves the inverse and replaces its only target but directory sync fails and recovery cannot lock the replacement
- **THEN** it reports `rollback_failed` with that target unresolved, `error.publication.published: true` and no `inverse` receipt
- **AND** once the lock is free, preview of the saved inverse can succeed on the unchanged replacement just as it would after a commit

### Requirement: Preserve intervening changes during recovery
Immediately before restoring a bound path the executor SHALL verify both the identity of the file it installed there and the exact proposed bytes. A mismatch or missing proof SHALL leave that path untouched and unresolved. A failed restoration or inability to verify the original bytes afterward SHALL also leave the path unresolved. Recovery SHALL continue for other paths where safe.

#### Scenario: Another writer installs identical text
- **WHEN** both A and B became visible, commit failed and another writer replaced B with a different file containing the same proposed bytes
- **THEN** recovery leaves B intact and still attempts to restore A
- **AND** if A is restored, the failure reports `rollback_failed` with A restored and B unresolved

#### Scenario: A later target and an installed result gain links
- **WHEN** A was installed, its result gains a second name and the last check of B detects a new hard link
- **THEN** the executor leaves B intact and reports `hard_linked` at B
- **AND** it restores A if the recovery checks pass, regardless of A’s link count or its availability
- **AND** the other name for the installed result can retain the edited bytes
