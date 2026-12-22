# Transactions and Error Reference

## Preview a saved plan (development builds only)

After [saving a plan](protocol.md#guarded-line-requests-development-builds-only), run this from the original working directory if any target path was relative:

```bash
work=$(mktemp -d) &&
cargo run --quiet --features guarded -- guarded preview change.plan > "$work/preview.json" &&
jq . "$work/preview.json"
```

Use `-` instead of the path to read the plan from stdin. Preview takes shared locks, checks every target against the saved path and bytes, and reconstructs the edits without reopening the requests. It writes nothing to the targets and releases the locks before returning.

On success, JSON reports `status: "preview"`, `would_change` and the [file effects and locations](protocol.md#reading-a-guarded-receipt). To review [syntax diagnostics](protocol.md#guarded-syntax-diagnostics) before writing, inspect each structural row:

```bash
jq '.file_effects[] | select(.scope == "structural") |
    {file, diagnostics}' "$work/preview.json"
```

Decide whether to proceed if a checker is unavailable. Neither findings nor unavailable checks stop `apply`. A plan pins the provider and grammar policy, not an installed grammar version. If a grammar disappears after planning, `apply` can still commit and report `checker_unavailable`.

Compare `plan_digest` with the planning receipt. Keep the JSON containing both the digest and the diff: a later preview could read a different plan.

- `--no-diff` omits only `diff`.
- `--diff` prints just the unified diff on success. Use `--color never` with it for plain text. An empty diff can mean a successful no-op; check the exit status.

A stale file rejects the whole batch. For a text edit, `error.matches_proposed` compares the current bytes with the proposal for the file named in the error. Even `true` says nothing about the other files or who wrote this one. The field is absent for check-only files and when preview cannot verify the path or read the whole file. Inspect the files before replanning.

## Apply a saved plan (development builds only)

After reviewing the preview, run the following in the same shell. It uses the preview’s `plan_digest` and the private temporary directory from the example above. Omit `--save-inverse "$work/undo.plan"` if you do not need an undo plan.

```bash
digest=$(jq -er 'select(.status == "preview") | .plan_digest' "$work/preview.json") &&
cargo run --quiet --features guarded -- guarded apply change.plan \
  --expect "$digest" --save-inverse "$work/undo.plan" --no-diff > "$work/result.json" &&
jq -e '.status == "committed"' "$work/result.json" &&
jq -r '.file_effects[] | select(.effect == "different_bytes") | .file' "$work/result.json"
```

A committed no-op passes the status check and prints no filenames. If `apply` fails, inspect `$work/result.json` and stderr [before retrying](#when-a-save-or-commit-fails).

Use `-` for a plan on stdin. `--expect` checks the exact bytes before locking any target. Even a whitespace change to the plan fails this check. Omit `--expect` only if you intend to apply whichever plan you supply.

`guarded apply` and `guarded patch` take fresh locks. If any file will change, the filesystem must supply a stable identity for every input, including check-only files. Preview and no-op commits do not need this identity.

When files will change, both commands prepare every replacement beside its target. On Unix, they check that they can open each affected directory for syncing while all the files are open.

Both commands save any requested inverse before replacing targets. A failed save stops the edit. A no-op skips replacement preparation but still requires the requested save to succeed.

Before the first replacement, the command rechecks every input, including files that will not change. It checks each later target again just before replacing it. Another writer can still ignore a lock and change a file after its last check.

Read `status` before deciding what to do next:

- `committed`: `changed: false` means the edit succeeded without replacing any files.
- `rejected`: the command detected no target replacements. Inspect the error and current inputs before retrying.
- `rolled_back`: a write became visible, but the command restored and verified the original bytes at every path in `restored`.
- `rollback_failed`: inspect every path in `unresolved` before retrying. The file may already contain the original bytes if a late sync failed. `restored` lists the other writes that the command reversed.

Recovery works backward through visible replacements. It skips a file if it cannot lock it exclusively or verify that both the file identity and contents still match what it installed. If verification of B fails after the command replaces A, `error.origins` identifies B. If recovery cannot restore A, `unresolved` lists A.

### Undo and redo

An inverse is a plan that restores the original bytes. Before undoing an edit, `apply` checks the entire batch, including unchanged and check-only files. A stale input at this stage stops the undo before any writes.

Undo checks the text it would restore. A saved inverse can repair a syntax error even when the edited file no longer parses.

If any target path was relative, run `preview` and `apply` for both undo and redo from the directory where you ran the original `plan` or `patch` command.

Use the digest from the commit receipt to identify the inverse. A different plan can pass the same checks and restore different text. Preview the file and compare its digest before reviewing the diff:

```bash
undo=$(jq -er 'select(.status == "committed") | .inverse.plan_digest' "$work/result.json") &&
cargo run --quiet --features guarded -- guarded preview "$work/undo.plan" > "$work/undo-preview.json" &&
jq -e --arg digest "$undo" 'select(.status == "preview" and .plan_digest == $digest)' "$work/undo-preview.json"
```

If the preview matches and you want to undo the edit, pin those bytes with `--expect`. Request a new inverse to save the redo:

```bash
cargo run --quiet --features guarded -- guarded apply "$work/undo.plan" \
  --expect "$undo" --save-inverse "$work/redo.plan" > "$work/undo.json" &&
redo=$(jq -er 'select(.status == "committed") | .inverse.plan_digest' "$work/undo.json")
```

To redo the edit, use `cargo run --quiet --features guarded -- guarded apply "$work/redo.plan" --expect "$redo"`. Use the new digest even if the redo makes the same edits as the original plan. The saved bytes can differ.

### When a save or commit fails

In a JSON failure, check `status` for the target files and `error.publication` for the plan. If `error.publication` is absent, the command never started saving a plan. Otherwise `output` names the requested path and `published` reports the outcome:

- `false`: the command stopped before trying to install the plan, for example because the path was occupied.
- `null`: the install reported an error. The file might be this plan or someone else’s, or there might be no file.
- `true`: the command installed the plan. A later directory sync, target check or write failed.

Earlier development builds also reported `false` for uncertain installs. Update callers to distinguish `null` from `false` and a missing `publication` object. In jq, `// false` would conflate all three.

The command never removes a published inverse during recovery. Use a new output path for a retry if the entry still exists. Even a successful preview of an inverse cannot prove that the edit committed: a failed recovery can leave the same bytes.

Some filesystems can report a rename error after replacing a file. The command includes that file in recovery if it can still identify it at the target path. If the lookup fails or finds another file, even a `rejected` response can miss a write. On such filesystems, inspect the affected paths after a rename error before retrying.

If you lost the receipt, inspect the current files, especially any unresolved paths. Do not retry or undo automatically. If you kept the inverse digest separately, require a match. Otherwise treat a trusted candidate as a new proposal: review its target paths and diff in a JSON preview, then use that preview’s `plan_digest` with `apply --expect` only if you accept the proposed edit.

The 0.9.0 commands below take changesets, not guarded plans.

## Multi-File Transactions

Compile code or config edits with `edit`, then validate and commit the changeset with `apply`. [Whole-file moves](protocol.md#whole-file-moves) are specified directly in the changeset and use JSON preview, even when combined with text edits to other files.

```bash
# request.json contains the edit request, either single-file or files[] batch shape.
identedit edit --json < request.json > changeset.json

# Validate and preview in JSON without writing.
identedit apply --dry-run changeset.json

# Alternatively, preview a text-only plan as a unified diff.
identedit apply --dry-run --diff --color never changeset.json

# Commit from plan file.
identedit apply changeset.json
```

`apply --dry-run` and `patch --dry-run` (including `--diff`) take apply locks when they reach apply validation. Direct line-target `patch` no-ops skip that stage, but `apply --dry-run` still locks unchanged planned edits. Overlapping identedit previews or apply runs on the same file can return `resource_busy`; preview locks are released before the command returns and do not reserve a later write.

Apply validation opens the file for both reading and writing, so even previews need write access.

On Unix, locks are generally advisory and do not protect against programs that ignore them. On Windows, locks can also deny other programs read/write access.

Wrapped stdin mode:

```bash
jq -n --slurpfile plan changeset.json '{
  command: "apply",
  changeset: $plan[0]
}' | identedit apply --json
```

`apply --json` expects a changeset under `changeset`, not a raw edit request. For code or config edits, pass the output of `identedit edit --json` there.

Successful commits include an uncapped `diff: {text, file_moves}` in JSON. Use `--no-diff` to omit it. The diff describes the committed buffers, not a later file read; failures and rollbacks do not return success diffs. See [change diffs](protocol.md#committed-change-diffs) for rename and coordinate semantics.

If validation fails, no transaction writes begin. If a commit fails after making changes, Identedit attempts to undo those changes and reports incomplete recovery as `rollback_failed`.

## Staging-Only Rollback Drill

```bash
IDENTEDIT_EXPERIMENTAL=1 identedit apply --inject-failure-after-writes 1 changeset.json
```

Use this only for operational drills. It injects a deterministic commit-stage failure before write `N+1`; for `N=1`, one write commits, then rollback is exercised.

## Error Recovery Table

| Error | Meaning | Action |
|---|---|---|
| `precondition_failed` | File changed since read | Re-run read, rebuild edit request, retry once |
| `target_missing` | Structure no longer exists | Re-run read to discover current state |
| `ambiguous_target` | Multiple matches for a selector | Inspect candidates and any `candidate_summary`; for omitted targets, use `read --json` without `--symbol` or filters, adding `--verbose` for bodies. Use the chosen guards and JSON `span_hint` for duplicate identities; see the [candidate contract](protocol.md#ambiguity-candidate-details) |
| `path_changed` | File modified during apply | Re-run full pipeline (`read`, `edit`, `apply`) |
| `resource_busy` | Apply lock held, e.g. by another identedit preview or apply | Wait briefly, then retry once within the [shared target limit](../SKILL.md#recovery-and-output-contracts) |
| `rollback_failed` | Apply failed and rollback was incomplete | Inspect the affected files and rebuild the plan from their current state before retrying |
| `parse_failure`, `error.stage: "source"` | Provider rejected the original source | Repair the source with direct editing, then retry |
| `parse_failure`, `error.stage: "proposed_result"` | Provider rejected the proposed file; no transaction writes started | Correct replacement text or other edits, then retry once with `--dry-run` |
| Other `parse_failure` | Provider setup failed or stage is unspecified | Inspect diagnostics; do not infer that the original file is invalid |
| `no_provider` | Unsupported file type | Use direct editing instead |

Use `error.stage` for this distinction, not message wording or the presence of `suggestion`. See [node-result parsing](protocol.md#node-result-parsing) for the validation boundary.
