# Spec Delta

## Purpose

Give scripts one way to decide what happened after an immediate edit or a saved plan, regardless of the target type.

## ADDED Requirements

### Requirement: Separate preview from completion
`preview` SHALL report the checked proposal without changing targets or reserving a write. `patch` and `apply` SHALL report `committed` only after the entire batch succeeds. For the same resolved versions, fixed effects and checks, immediate and deferred execution SHALL agree on the edit effect. Only preview success SHALL carry `would_change`; only commit success SHALL carry `changed`.

#### Scenario: One predicate for every target
- **WHEN** a caller tests `status == "committed"` on JSON for a line, node, config, boundary, text move or mixed batch
- **THEN** it is true for every completed commit including no-ops, and false for planning, preview, discovery and failure

#### Scenario: Files changed since preview
- **WHEN** preview reports `would_change: true` but an unrelated comment in a source changes before apply
- **THEN** apply rejects the stale plan and reports no committed effect

### Requirement: Match lock access to the requested action
Preview and check-only sources SHALL use shared locks without requiring write access. A text commit SHALL acquire an exclusive lock before checking the effect, even when all edits cancel out. Contention for a source lock SHALL fail preflight without writing. The transaction SHALL hold all source locks, including check-only locks, until commit or recovery finishes and then release them. No lock SHALL carry over from preview to commit.

#### Scenario: Another reader holds a shared lock
- **WHEN** a cooperating reader holds a shared lock on a source the caller can read and write
- **THEN** a preview and a check-only commit can still inspect the source
- **AND** a text commit reports contention until the reader releases its lock

### Requirement: Count net effects by input file
JSON preview and commit SHALL list every distinct checked source once in `file_effects`. Each row identifies the `file`. Its `effect` is `check_only` for a check without text edits, `same_bytes` for edits that reproduce the input bytes, or `different_bytes` for edits that change them. `checked_files` SHALL count all rows, `change_count` only `different_bytes`. The phase's flag SHALL be true exactly when `change_count` is positive.

#### Scenario: Edits cancel out
- **WHEN** a caller replaces the first line of `a\nb\nc\n` with `a\nb` and deletes the original second line
- **THEN** preview and commit report `same_bytes`, two locations and zero changes
- **AND** replacing it with `a\nz` instead yields `different_bytes` and one change

#### Scenario: A location limit hides an entire file
- **WHEN** A fills the location list, B replaces a line with identical bytes and C contributes only a check
- **THEN** B reports `same_bytes` and C reports `check_only` even with `--no-diff`
- **AND** exchanging the roles of B and C exchanges their effects without changing either count

#### Scenario: The value stays the same but the bytes change
- **WHEN** a JSON edit changes `{"n":1}` to `{"n": 1 }` without changing the numeric value
- **THEN** preview and commit report `different_bytes` and count one change

#### Scenario: A text move with a binary guard
- **WHEN** a batch moves a function between two files and checks a third, binary file
- **THEN** preview and commit count three checked sources and two changed files
- **AND** the destination reports `different_bytes` even if its own edit list was empty

### Requirement: Preserve reporting scope across execution paths
JSON preview and commit SHALL use the recorded provider policy for `diagnostics` on the complete proposed bytes. Each file with a structural edit, including a configuration operation or either end of a code move, SHALL request diagnostics even on a no-op. Line edits (including moves), boundary inserts and checks alone SHALL request none. Saved and inverse plans SHALL preserve this scope and policy.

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
A finding or unavailable checker SHALL NOT by itself prevent a commit, change its exit status or trigger rollback. JSON preview and commit SHALL derive diagnostics from verified buffers before staging or publishing an inverse, without reopening targets. A failure SHALL NOT return a partial success report. A clean diagnostic does not establish compiler acceptance or correct placement.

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
Checked diagnostics SHALL give `total`, `omitted` and the first 16 `entries` in tree preorder or all if fewer. Count findings before limiting. `omitted` is `total` minus the number shown. The bound applies independently to each file and does not depend on the number of reported locations.

#### Scenario: A second file retains its findings
- **WHEN** one file contains 18 empty Python suites after editing and a second contains one
- **THEN** the first lists 16 findings and reports two omissions
- **AND** the second lists its finding even with `--no-diff` and no remaining location entries

### Requirement: Keep optional views separate from outcomes
JSON preview and commit SHALL include the full, uncolored text diff in `diff.text` unless suppressed. They SHALL NOT emit `diff.file_moves`. `--no-diff` on `preview`, `patch` or `apply` SHALL omit `diff` and preserve every other field, including any inverse receipt. Only `preview --diff` selects text output on success. With `--color never` its bytes SHALL equal `diff.text`, including for line and code moves. Bounded summaries SHALL report totals and omissions.

#### Scenario: A cross-file move in both views
- **WHEN** a batch moves a block of lines between files and checks a binary file
- **THEN** `diff.text` and text-only preview show the removal and insertion
- **AND** `--no-diff` omits `diff` but still reports three checked sources and two changes

#### Scenario: A move reproduces the original file
- **WHEN** the only edit moves the first line of `x\nx\nx\n` after the third
- **THEN** the two contributions to that file yield `same_bytes` and `diff.text` is the empty string
- **AND** text-only preview succeeds with empty stdout, while commit reports `committed` with `changed: false`

#### Scenario: Suppress the diff without losing diagnostics
- **WHEN** a caller uses `--no-diff` for a batch with an empty Python block and a second file with an unavailable checker
- **THEN** the first file retains the finding and the second retains its reason for unavailability

### Requirement: Distinguish displayed and bound paths
`file_effects` SHALL use the first spelling supplied for each bound path, even if that entry only contributed a check. Diff headers, locations and per-file observations SHALL follow the same order and use those names for the files they include. Preview, immediate and saved commits and inverses SHALL agree on names and order for the same bindings. Recovery SHALL identify restored and unresolved entries by bound path.

#### Scenario: Two spellings of one path
- **WHEN** a batch checks `src/a.py` and then edits `alias/a.py` through a link to the `src` directory
- **THEN** both preview and commit use `src/a.py` for the one file, including after loading a saved plan
- **AND** the edit location still points to the request that supplied the edit

### Requirement: Identify the file entry behind a source error
For target file errors, `error.origins` SHALL give `{input, pointer, file, scope}`: zero-based request ordinal, `/files/i`, supplied spelling and scope. Use `entry` for a failed spelling or its supplied base. Use `source` with the first entry for a source-wide failure. A duplicate-file conflict SHALL report both representatives in input order. Request shape and edit errors SHALL retain their own positions. Errors without a known target SHALL NOT invent one.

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
- **THEN** the error identifies `alias/a.py` with `source` and any reported source versions use the same token format as the read

### Requirement: Report physical contributions in plan order
JSON preview and commit SHALL list splice locations in `file_effects` order and each file's stored splice order. Each splice contributes its file, half-open input byte span, origin and role, preserving repeats and ties. `locations.entries` SHALL contain the first 16 contributions across the batch or all if fewer. `total` SHALL count all contributions and `omitted` the remainder. This bound SHALL NOT limit execution or inversion.

#### Scenario: Repeated inverse locations
- **WHEN** a saved inverse inserts three contributions from X, Y and X at the same offset and all three fit in the report
- **THEN** preview and commit show three locations at that offset in order X, Y, X and count the changed file once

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
