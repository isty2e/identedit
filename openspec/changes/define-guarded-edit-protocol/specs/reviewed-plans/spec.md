# Spec Delta

## Purpose

Let a caller review fixed edits, hand them to another process and reject execution against different targets or input versions.

## ADDED Requirements

### Requirement: Publish one fixed plan
`plan` SHALL publish a complete, private, versioned plan at a new, non-target path without replacing any entry or editing targets. Each source SHALL have exactly one action: a check or a fixed text effect. The plan SHALL retain concrete conditions, reporting scope and request provenance (input ordinal, digest and attributable positions). Only requests compose. A saved plan SHALL NOT be a request, require the original request to execute, or rerun a selection or repair.

#### Scenario: Hand off without the original request
- **WHEN** a caller saves a plan from two requests, then removes the request files
- **THEN** `preview` and `apply` can still check and use the plan on matching inputs
- **AND** submitting the plan as another input to `plan` fails

#### Scenario: Publication conflict
- **WHEN** the requested output names a target or an existing entry, including an empty file or a dangling symlink
- **THEN** planning fails without replacing that entry or changing any target

### Requirement: Distinguish plan files from standard input
`plan -o` and `--save-inverse` on `patch` and `apply` SHALL reject a bare `-` as an output argument before reading input or writing files. `./-` SHALL name a literal file subject to the ordinary publication rules. For plan input, `preview -` and `apply -` SHALL read stdin.

#### Scenario: A path that resembles the stdin token
- **WHEN** the caller runs `apply -- -/` with a valid plan on stdin and no such input file
- **THEN** the input file read fails without consuming stdin, writing an inverse or editing a target

#### Scenario: A request on stdin with an invalid output
- **WHEN** a caller supplies `plan --request - -o -` or `patch --request - --save-inverse -`
- **THEN** the command fails with a usage diagnostic on stderr and empty stdout without consuming stdin, saving a plan or editing targets

#### Scenario: A literal dash survives the handoff
- **WHEN** a caller saves a plan at `./-` and provides a different valid plan on stdin
- **THEN** preview with the returned output path reads the file and reports the saved digest, while `preview -` reports the other plan’s digest

### Requirement: Check the location and complete version
Preview and apply SHALL recheck every spelling against its planned resolved path, the original working directory for relative operands and the exact bytes of each source. They SHALL reject platform-detected duplicate files across distinct source paths and final-component symlinks, including dangling ones. They SHALL distinguish absence from an empty file and SHALL NOT silently redirect a path or refresh a condition.

#### Scenario: Equal bytes in two checkouts
- **WHEN** a relative operand is used from a different working directory containing an identical file
- **THEN** the command rejects the plan without editing either checkout

#### Scenario: Absolute operand
- **WHEN** an absolute path still resolves to the planned location with identical bytes but the working directory or inode changed
- **THEN** those differences alone do not invalidate the plan
- **AND** redirecting a parent symlink to a different location with identical bytes invalidates it

#### Scenario: Distinct paths become aliases
- **WHEN** two planned source paths with identical bytes become hard links to the same file before apply on a platform that detects the alias
- **THEN** apply rejects the batch even though both individual versions still match

#### Scenario: An empty source disappears
- **WHEN** an empty source is moved to another path after review
- **THEN** apply rejects the entire plan without recreating the source or following it to the new path

### Requirement: Identify the reviewed artifact
`plan` and `preview` SHALL return `plan_digest` in JSON for the exact serialized plan bytes. `apply --expect DIGEST` SHALL require a match against the bytes actually consumed. Without `--expect`, apply SHALL check the supplied plan without asserting a prior review. Unsupported, malformed or inconsistent plans SHALL fail before target mutation.

#### Scenario: Same inputs, different replacement
- **WHEN** another valid plan for the same input replaces the reviewed plan
- **THEN** applying with the reviewed digest rejects it, even if all source versions match

#### Scenario: Old changeset
- **WHEN** a caller submits an unversioned legacy changeset to preview or apply, including one that combines a whole-file move with text edits
- **THEN** the command rejects it without writing and directs the caller to plan supported edits from a request

### Requirement: Preserve the order of fixed text edits
Each text effect SHALL retain a nonempty sequence of literal edits with their origins, roles and half-open input byte spans. Each span SHALL be in bounds and end at or before the next start. Preview and apply SHALL reconstruct the file in stored order, preserving untouched bytes. Loading SHALL NOT regroup edits by origin, reorder or collapse ties, or reapply request conflict rules.

#### Scenario: Invalid edit order
- **WHEN** the next edit starts before the preceding edit ends, even if sorting could make the spans disjoint
- **THEN** preview and apply reject the plan before any write

#### Scenario: A gap and a replacement share a boundary
- **WHEN** deleting `b` and replacing `c` with `XY` takes `abc` to `aXY`
- **THEN** the saved inverse inserts `b` at offset 1 and replaces `[1,3)` with `c` in the input `aXY`
- **AND** preview and apply both reconstruct `abc` even though these would conflict as independent requests

### Requirement: Derive a guarded inverse for every plan
Every fixed plan on verified inputs SHALL have an inverse in the same format. It SHALL keep all bindings, checks, reporting policies and each request’s ordinal, digest and edit counts. Each text edit SHALL have one inverse edit in file order with the same origin. Inverting again SHALL recover the ordered edits and roles. Execution SHALL check the entire result before writing, without rerunning requests. Success SHALL restore exact bytes at every bound path without rewriting unchanged files.

#### Scenario: Invert a structural no-op
- **WHEN** a structural edit replaces a value with identical bytes
- **THEN** its inverse checks the same version and retains the reporting scope without scheduling a write
- **AND** a check-only entry for those bytes requests no structural reports in either direction

#### Scenario: Contributions from the same operation surround another edit
- **WHEN** operation X deletes `b` and `d` and operation Y deletes `c` in `abcde`, leaving `ae`
- **THEN** the saved inverse contains three insertions at byte offset 1, in output order `b` (X), `c` (Y), `d` (X)
- **AND** preview and apply reconstruct `abcde` as if inserting `d`, `c`, `b` at 1 in memory; no intermediate result reaches the target
- **AND** inverting again restores the three original spans, replacements, origins and roles

#### Scenario: Repeated bytes do not make locations interchangeable
- **WHEN** a fixed plan deletes the three `b` bytes of `abbbe` with origins X, Y, X in file order
- **THEN** the inverse retains that order and all three contributions even though each inserts `b` into the same gap

#### Scenario: Reverse a fragment move
- **WHEN** a plan removes a fragment from `a.py` and inserts it with literal affixes into `b.py`
- **THEN** the inverse attributes both legs to the same original request, with `b.py` as source and `a.py` as destination
- **AND** its source covers the inserted bytes including affixes and its destination names the gap left in `a.py`
- **AND** if either file changes before inverse preflight, the inverse rejects the entire batch without writing either file

#### Scenario: Undo a line move across mixed endings
- **WHEN** moving line 2 of `"A\rM\n\nZ"` to the end of `"X\r\n"` leaves `"A\r\r\nZ"` and `"X\r\nM\r\n"`
- **THEN** the inverse removes `"M\r\n"` from the second file and replaces `[2,3)` in the first with `"M\n"`
- **AND** these edits share the original move’s origin, with the second file as source and the first as destination

#### Scenario: Undo a repair
- **WHEN** an edit repairs a file with a syntax error and the matching result is later reversed
- **THEN** the inverse can restore the original bytes without requiring a successful parse of either version

### Requirement: Keep inverse storage optional
Only `patch` and `apply` accept an inverse path. Without it they SHALL NOT save an inverse. With it they SHALL publish privately at that non-target path without replacing any entry, after preparing all replacements and before writing targets. Save errors SHALL stop the edit. Commits SHALL return `inverse: { output, plan_digest }` for the exact saved bytes if and only if requested. Failures during or after saving SHALL report cause and publication status. Publication SHALL NOT imply success.

#### Scenario: Preparation fails before publication
- **WHEN** the caller requests an inverse but the executor cannot prepare a replacement
- **THEN** the command reports `rejected` with the preparation error and no `error.publication`
- **AND** it neither publishes the inverse nor replaces any target

#### Scenario: Save an inverse without replacing a target
- **WHEN** a caller moves the first `()` to the end of a Python file containing exactly `f()()` and requests an inverse with `--no-diff`
- **THEN** a successful commit reports `changed: false` and `inverse` but no `diff`
- **AND** the saved inverse inserts `()` at offset 1 and removes `[3,5)` from the same `f()()`

#### Scenario: A check survives the handoff
- **WHEN** a patch changes A, checks a binary file B and saves an inverse, then only B changes
- **THEN** applying that inverse rejects the whole batch and leaves A in its edited state

#### Scenario: Pin the inverse at publication
- **WHEN** a commit returns an inverse that restores `a` from `b`
- **THEN** `inverse.plan_digest` matches the `plan_digest` from a JSON preview of that file on unchanged inputs
- **AND** if another valid plan that takes the same `b` to `c` replaces the inverse, `apply --expect` with the returned digest rejects it without writing targets or saving a requested redo plan

#### Scenario: Review a candidate after losing the receipt
- **WHEN** the caller loses the receipt for an inverse from `b` to `a` and the same path now holds a valid plan from `b` to `c`
- **THEN** JSON preview on `b` shows the change to `c` and the digest of the plan it read, not the outcome or digest of the earlier save
- **AND** if the original inverse returns to that path, applying with the new preview digest rejects it before writing

#### Scenario: Request a redo when applying the inverse
- **WHEN** a caller applies a pinned inverse from `b` to `a` and requests another inverse at a new path
- **THEN** the commit restores `a` and returns the output path and digest of the plan that takes `a` back to `b`
- **AND** applying the same inverse to `b` without requesting a redo saves no plan and returns no `inverse`

#### Scenario: Cannot save the requested inverse
- **WHEN** the publisher checks the inverse path and finds a target or an existing entry, including a dangling symlink
- **THEN** the command reports `rejected` with `error.publication.published: false`
- **AND** it neither overwrites the output nor changes any target

#### Scenario: Directory sync fails after inverse publication
- **WHEN** the command installs the inverse but cannot sync its parent directory
- **THEN** it reports `rejected` with the sync error and `error.publication.published: true`
- **AND** it leaves the complete inverse in place and writes no targets

#### Scenario: Rejection after inverse publication
- **WHEN** the command saves the inverse but the batch recheck fails or the first replacement fails before taking effect
- **THEN** the command writes no targets and reports `rejected` with the cause and `error.publication.published: true`
- **AND** the inverse remains at the requested path, so a retry requesting an inverse needs a different output path while that entry exists

#### Scenario: Commit fails after saving the inverse
- **WHEN** the command publishes the inverse and replaces A, then B’s write fails before taking effect
- **THEN** it reports B’s error and `error.publication.published: true`
- **AND** the status is `rolled_back` if it verifies restoration of A or `rollback_failed` otherwise
- **AND** it attempts to restore only A, leaves the saved inverse in place and returns no `inverse` receipt

### Requirement: Diagnose stale input without claiming prior success
A version mismatch SHALL invalidate the plan even if the target already equals the proposed result. For a text edit with a complete current read at the verified path, a stale result SHALL report `matches_proposed` against the planned result. The field SHALL be absent for check-only entries, unverified locations and incomplete reads. Equality SHALL NOT establish who wrote the file.

#### Scenario: Lost receipt
- **WHEN** a text edit took effect but the caller never received the receipt and tries the same plan again
- **THEN** if the same path still holds the different proposed bytes, the retry rejects as stale with `matches_proposed: true` and writes nothing
