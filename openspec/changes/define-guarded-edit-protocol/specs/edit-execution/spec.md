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
The effect count SHALL include one per text file whose final bytes differ from its original. The phase's effect flag SHALL be true exactly when this count is positive. Each distinct checked source SHALL count once toward coverage even if it has no edits. Operation and location counts SHALL NOT determine the effect.

#### Scenario: Edits cancel out
- **WHEN** a caller replaces the first line of `a\nb\nc\n` with `a\nb` and deletes the original second line
- **THEN** preview and commit both count zero changes, while replacing it with `a\nz` instead counts one

#### Scenario: A text move with a binary guard
- **WHEN** a batch moves a function between two files and checks a third, binary file
- **THEN** preview and commit count three checked sources and two changed files

### Requirement: Preserve reporting scope across execution paths
JSON preview and commit SHALL use the recorded provider policy for `diagnostics` on the complete proposed bytes and `structure_changes` comparing original and proposed bytes. Each file with a structural edit, including a configuration operation or either end of a code move, SHALL request both reports even on a no-op. Line edits (including moves), boundary inserts and checks alone SHALL request neither. Saved and inverse plans SHALL preserve this scope and policy.

#### Scenario: Same inserted bytes, different operation
- **WHEN** moving a one-line function to an empty file by reference or by line number would insert the same bytes
- **THEN** the code move requests observations in both files, while the line move alone requests none
- **AND** adding a separate structural edit in the source of the line move requests both reports there only

#### Scenario: Create the first configuration entry
- **WHEN** creation inserts the first key into either an empty JSON file or `{}`
- **THEN** both operations request both observations, even if one compiles to a file-boundary insertion

#### Scenario: A raw edit breaks the assembled configuration
- **WHEN** a configuration replacement passes its own checks but a separate line edit introduces a syntax error detected by the file's recorded checker
- **THEN** the diagnostic describes the complete proposed file, not the intermediate configuration rendering
- **AND** the finding alone does not reject the batch, even if the structure comparison is unavailable

### Requirement: Report findings independently of the edit outcome
Each report SHALL distinguish checked results (including no findings), unavailable checks with reasons, and out-of-scope files. Diagnostics SHALL identify the file, check and finding, with positions in the proposed file when known. A finding or unavailable observation SHALL NOT by itself prevent a commit, change its exit status or trigger rollback. A clean report does not establish compiler acceptance.

#### Scenario: Two deletions empty a Python suite
- **WHEN** deleting both methods leaves a class with an empty required block under the bundled Python check
- **THEN** JSON preview reports that finding without writing, and a successful apply reports `committed` with the finding under the same checker
- **AND** the caller can use a requested inverse even if the edited file cannot be parsed

#### Scenario: Incomplete fragments
- **WHEN** two replacements each look incomplete in isolation but together form an expression accepted by the checker
- **THEN** neither intermediate fragment supplies a result diagnostic

#### Scenario: A missing provider after planning
- **WHEN** the recorded provider is unavailable during apply but the paths, bytes and fixed effects still check out
- **THEN** the affected observations report unavailability without reselecting targets or blocking the write

### Requirement: Keep optional views separate from outcomes
JSON preview and commit SHALL include the full text diff in `diff.text` unless suppressed. They SHALL NOT emit `diff.file_moves`. Suppressing `diff` SHALL preserve all other fields, including any inverse receipt. Bounded summaries SHALL report totals and omissions. `diff.text` and text-only preview SHALL show the net changes from line and code moves.

#### Scenario: A cross-file move in both views
- **WHEN** a batch moves a block of lines between files and checks a binary file
- **THEN** `diff.text` and text-only preview show the removal and insertion
- **AND** `--no-diff` omits `diff` but still reports three checked sources and two changes

#### Scenario: Observation unavailable
- **WHEN** a checker finds an empty block but structure extraction fails
- **THEN** the report retains that finding and marks the structure comparison unavailable rather than reporting zero changes

### Requirement: Distinguish displayed and bound paths
Diff headers, locations and observations SHALL use the first supplied spelling of each bound path. Saving and reversing a plan SHALL preserve that choice at each path. An operand failure SHALL identify the offending spelling. Recovery SHALL identify restored and unresolved entries by bound path.

#### Scenario: Two spellings of one path
- **WHEN** a batch addresses `src/a.py` and then `alias/a.py` through a link to the `src` directory
- **THEN** both preview and commit use `src/a.py` for the one file, including after loading a saved plan
- **AND** if the link is redirected between preview and apply, the command rejects the plan and identifies `alias/a.py`

#### Scenario: A guarded source fails a late check
- **WHEN** a caller supplies `alias/a.py` and the resolved source is busy or has changed during execution
- **THEN** the error identifies `alias/a.py` and any reported source versions use the same token format as the read

### Requirement: Report physical contributions in plan order
For each text file, preview and commit reports with locations SHALL project one input span, origin and role per splice in the current plan's order before bounding the list. Repeated origins and equal spans SHALL remain distinct. Location bounds SHALL NOT limit execution or inversion.

#### Scenario: Repeated inverse locations
- **WHEN** a saved inverse inserts three contributions from X, Y and X at the same offset and all three fit in the report
- **THEN** preview and commit show three locations at that offset in order X, Y, X and count the changed file once

### Requirement: Prepare the whole batch before replacing any target
Before staging, the executor SHALL establish every locked source’s identity. It SHALL stage all replacements, then open each directory that needs syncing with all source and staged files open. After preparation and any inverse publication but before the first replacement, it SHALL verify that each spelling resolves to its bound path, which still names the locked file whose complete bytes match the plan. Failure or uncertainty SHALL reject the batch without replacing a target.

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
- **AND** that missing identity alone does not prevent preview or a commit with no replacements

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

### Requirement: Preserve intervening changes during recovery
Immediately before restoring a bound path the executor SHALL verify both the identity of the file it installed there and the exact proposed bytes. A mismatch or missing proof SHALL leave that path untouched and unresolved. A failed restoration or inability to verify the original bytes afterward SHALL also leave the path unresolved. Recovery SHALL continue for other paths where safe.

#### Scenario: Another writer installs identical text
- **WHEN** both A and B became visible, commit failed and another writer replaced B with a different file containing the same proposed bytes
- **THEN** recovery leaves B intact and still attempts to restore A
- **AND** if A is restored, the failure reports `rollback_failed` with A restored and B unresolved
