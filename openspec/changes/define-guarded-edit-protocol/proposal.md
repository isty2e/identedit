# Proposal

## Why

An agent can preview an edit in one checkout and apply it to another with identical files. Agents also have to copy per-line metadata to reuse a read, and saving a plan can erase distinctions needed to combine edits safely.

## What Changes

- **BREAKING**: Return a reusable file version with compact numbered source. Show the full line range of a code match even on a partial page. Distinguish edits against that observation from edits against the current file.
- **BREAKING**: Move failed-diff lookup from `patch` and `edit` to `read`. Show the exact locations and how the surrounding lines compare under one file version. Unlike 0.9.0, the reader offers no location for an insertion without context, even in an empty file. The caller chooses which edits to submit.
- **BREAKING**: In guarded line edits, inserting `""` adds one blank line, just as replacing a line with `""` leaves one blank line. Scripts that pass an empty variable to an insertion will now request a write.
- **BREAKING**: Compose requests before rendering changes. Replace `edit` and saved-plan `merge` with `plan` over one or more requests. Let `patch` run the same batch immediately, including multi-file edits.
- Move a block of lines or an exact code fragment without copying its body into the request. Lines use the destination's line endings. A code fragment stays literal. Neither operation infers which comments or decorators belong to a declaration.
- **BREAKING**: Drop [whole-file moves](design.md#file-path-changes) and `diff.file_moves`. Keep `diff.text` for all content edits, including moves between files.
- **BREAKING**: Resolve code symbols, configuration paths and observed references through the same selection step. Configuration references identify members, elements and roots rather than raw syntax nodes. One reference can cover several ranges without claiming the text between them, or distinguish entries that share a path.
- **BREAKING**: Deleting the last child of a YAML collection leaves an empty mapping or sequence. Callers can add keys to both block and flow mappings. Deleting adjacent entries in one batch no longer fails just because the deletions would choose the same comma in isolation.
- **BREAKING**: Drop the 0.9.0 `structure_changes` summary. Report syntax findings per file in JSON preview and commit results. Findings no longer block writes. Source conditions, selection, conflict and operation checks remain mandatory.
- **BREAKING**: Bind saved plans to paths, exact input versions and fixed effects. Use `preview` to inspect a plan and `apply` to execute it, with an option to require the exact plan reviewed. Reject old changesets rather than guessing their missing conditions.
- Derive a guarded inverse for every plan from its verified inputs and fixed effects. Preserve file order when contributions from several requests undo at the same gap. Save the inverse only on request and return its path and digest on commit.
- **BREAKING**: Give all edit targets the same execution results. Distinguish a preview, a successful no-op, a rejection and an incomplete recovery.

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

With `--features guarded`, the development build can read line windows, [configuration paths](../../../skills/identedit/references/structural-pipeline.md#looking-up-a-configuration-path) and [node references](../../../skills/identedit/references/structural-pipeline.md#node-references-in-a-development-build). `guarded patch` combines line, file-boundary, [configuration](../../../skills/identedit/references/config-path-patching.md#guarded-configuration-edits-development-builds-only) and [code edits](../../../skills/identedit/references/protocol.md#guarded-code-requests-development-builds-only) across files, including [whole-line moves](../../../skills/identedit/references/line-editing.md#moving-whole-lines) and [literal code moves](../../../skills/identedit/references/structural-pipeline.md#moving-a-code-fragment).

`guarded plan -o PATH` saves the same edits without changing targets. It writes a private plan to a new file and prints the [receipt](../../../skills/identedit/references/protocol.md#guarded-line-requests-development-builds-only) on stdout. [`guarded preview PATH`](../../../skills/identedit/references/transactions.md#preview-a-saved-plan-development-builds-only) checks the saved plan against the current files and reports the proposed changes. [`guarded apply PATH --expect DIGEST`](../../../skills/identedit/references/transactions.md#apply-a-saved-plan-development-builds-only) commits the reviewed plan after rechecking the inputs.

JSON preview and commit receipts include [syntax diagnostics](../../../skills/identedit/references/protocol.md#guarded-syntax-diagnostics) for each structurally edited file. To review where the new code will land, inspect the diff and the surrounding source.

Both `guarded patch` and `guarded apply` can [save an inverse](../../../skills/identedit/references/transactions.md#undo-and-redo) with `--save-inverse PATH`. Use `guarded preview` and `guarded apply --expect` to review and apply it. The published CLI and protocol remain in force until cutover. Installation and release are separate decisions.

[`guarded read --from-diff`](../../../skills/identedit/references/failed-diff-handoff.md#guarded-discovery-development-builds-only) returns possible edit locations under the observed file version. The [0.9.0 handoff](../../../skills/identedit/references/failed-diff-handoff.md#installed-090-commands) still uses `patch` or `edit` and a different JSON format.

For 0.10.0, replace the 0.9.0 editing paths rather than shipping two planners or a compatibility mode. The [cutover](design.md#migration-plan) covers scripts, saved changesets, agent guidance and the Rust modules they use. Callers that combine or replan work must keep their requests. No background service, new runtime tool, grammar installation change or project-wide compiler check is proposed.
