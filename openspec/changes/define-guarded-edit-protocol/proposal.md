# Proposal

> The [current source contract](../../specs/source-references/spec.md) supersedes the original symbol lookup, list defaults, per-hit windows and object references below. See [code addresses](../../specs/edit-composition/spec.md#requirement-select-raw-syntax-without-resolving-declarations) for edits and move destinations.

## Why

An agent can preview an edit in one checkout and apply it to another with identical files. Agents also have to copy per-line metadata to reuse a read, and saving a plan can erase distinctions needed to combine edits safely.

## What Changes

- **BREAKING**: `read FILE` shows numbered lines by default. Use `--list` to discover occurrences or the same structural address as an edit to inspect one. A page limits display, not lookup. Report the file version and line count even on empty pages. Use that version to guard a later action or choose a fresh lookup explicitly.
- **BREAKING**: [Preserve native file names](design.md#preserve-path-spellings-across-commands) through reads, edits and undo. A JSON path is a string when possible or a tagged array of native units otherwise. Copy the value intact into a request. Text headers quote even ordinary names. Use `--no-diff` when a changed name cannot appear in a unified diff.
- **BREAKING**: Move failed-diff lookup from `patch` and `edit` to `read`. Show the exact locations and how the surrounding lines compare under one file version. Unlike 0.9.0, the reader offers no location for an insertion without context, even in an empty file. The caller chooses which edits to submit.
- **BREAKING**: Select one operation such as `--replace` or `--move-after 30`. At cutover, `--text` and `--text-file` reject empty input, including an empty shell variable or an exhausted pipe. Use `--empty-text` to supply empty text deliberately. JSON requests still use `""`. For line insertion or replacement, empty text supplies one blank line; deletion supplies none.
- **BREAKING**: Replace `patch`, `edit` and saved-plan `merge` with three ways to use the same edit requests: `preview` shows the result without saving anything, `write` applies it immediately, and `plan` saves it for later review. Each accepts single-target flags or a batch of requests. Reject unused qualifiers before reading any inputs. Scoped substitutions reject references to nonexistent capture groups in both forms.
- Move a block of lines or an exact code fragment without copying its body into the request. Lines use the destination's line endings. A code fragment stays literal. Neither operation infers which comments or decorators belong to a declaration.
- **BREAKING**: Drop [whole-file moves](design.md#file-path-changes) and `diff.file_moves`. Keep `diff.text` for all content edits, including moves between files.
- **BREAKING**: Resolve code symbols, configuration paths and observed references through the same selection step. Configuration references identify members, elements and roots rather than raw syntax nodes. One reference can cover several ranges without claiming the text between them, or distinguish entries that share a path.
- **BREAKING**: Only JSON and TOML support configuration lookup and editing. Use syntax references or lines for YAML. Remove `--document-index` and JSON `document_index` from the protocol.
- **BREAKING**: Create JSON and TOML keys by insertion, allowing other edits at disjoint sites. Place TOML assignments at fixed section boundaries instead of guessing sort order, key groups or which key a comment describes.
- **BREAKING**: Deleting adjacent entries in one batch no longer fails just because the deletions would choose the same comma in isolation.
- **BREAKING**: Drop the 0.9.0 `structure_changes` summary. Report syntax findings and unavailable checks per file in JSON previews and commits. `preview --diff` keeps stdout for the diff and reports these warnings on stderr. Findings no longer block writes. Source conditions, selection, conflict and operation checks remain mandatory.
- **BREAKING**: Bind saved plans to paths, exact input versions and fixed effects. Use `preview --plan PATH` to inspect a plan and `apply PATH --expect DIGEST` to execute those exact bytes, including for undo. Reject old changesets rather than guessing their missing conditions.
- **BREAKING**: Refuse to replace a file unless it has exactly one hard link. Check changed targets during planning, preview and commit, including undo. Leave checks and byte-preserving edits eligible.
- Derive a guarded inverse for every plan from its verified inputs and fixed effects. Preserve file order when contributions from several requests undo at the same gap. Save the inverse only on request and return its path and digest on commit.
- **BREAKING**: Give all edit targets the same execution results. Distinguish a preview, a successful no-op, a rejection and an incomplete recovery. Separate usage and execution errors from failures delivering the result: the edit may already have committed.

## Capabilities

### New Capabilities

- `source-references`: Read compact source windows and distinguish historical references from current lookups.
- `failed-diff-discovery`: Locate line ranges and insertion points when a patch no longer fits its original context.
- `edit-composition`: Resolve edits on shared originals, check their effects and explain conflicts.
- `reviewed-plans`: Save and inspect fixed changes and check their identity and input versions on use.
- `edit-execution`: Execute immediate and deferred changes and report their effects and failure states.

### Modified Capabilities

None. This is the first OpenSpec change for the project.

## Impact

The source build uses one editing protocol. [Read a page](../../../skills/identedit/references/line-editing.md#read-a-page), [reuse a node reference](../../../skills/identedit/references/structural-pipeline.md#reuse-a-reference) or [locate a failed patch](../../../skills/identedit/references/failed-diff-handoff.md). Submit one flag edit or combine [requests](../../../skills/identedit/references/protocol.md#requests) for several files.

Use `preview` to check a request, `write` to commit it now, or `plan -o PATH` to save a private artifact for [review and application](../../../skills/identedit/references/transactions.md#review-a-batch). Both `write` and `apply` accept `--save-inverse PATH` for [undo](../../../skills/identedit/references/transactions.md#undo-and-redo). Inspect the [outcome and file effects](../../../skills/identedit/references/protocol.md#completion-and-file-effects) before deciding what to do next.

The [0.10.0 cutover](design.md#migration-plan) replaces the 0.9.0 editing commands, changesets and agent guidance together. There is no compatibility mode. Keep requests to combine or replan work. Installation and release remain separate decisions. [Bundled parsers only](../../specs/edit-execution/spec.md#requirement-run-without-external-grammars) supersedes the original decision to keep grammar installation.
