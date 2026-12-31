# Plans, undo, and recovery

Use `write` to commit now. A [request](../skills/identedit/references/requests.md) can cover several files. `preview` checks without saving, but a later `write` rereads inputs, including `--text-file`. To apply exactly what you review, use `plan --preview` and then `apply --expect`.

Choose **new paths** for plans and inverses. Neither `plan -o` nor `--save-inverse` overwrites a file. Redirecting stdout saves the receipt, not the plan. Keep plans, requests, diffs and receipts private: they can contain deleted secrets. Keep the original request for replanning.

## Review a batch

These examples use Bash and `jq`. Run the blocks in order in one shell. Stop if any command fails. Before each `apply`, decide whether you want the changes you just reviewed.

Read a note and a function. Also read the version of a binary dependency without decoding it. Copy each `file` and `base` from the same read. The empty `edits` array makes the dependency a condition of the batch.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'timeout: 10\nseconds\n' > notes.txt &&
printf 'def timeout():\n    return 10\n' > client.py &&
printf '\377' > dependency.bin &&
identedit read notes.txt client.py --lines 1-2 --json > page.json &&
identedit read dependency.bin --base-only --json > guard.json &&
jq -es '.[0].files as $text | .[1].files[0] as $guard |
  {version:1, files:[
    ($text[0] | {file, base, edits:[{target:{lines:[1,1]}, op:{type:"replace", text:"timeout: 30"}}]}),
    ($text[1] | {file, base, edits:[{target:{selector:{kind:"function_definition",name:"timeout"}}, op:{type:"scoped_regex", pattern:"return 10", replacement:"return 30"}}]}),
    ($guard | {file, base, edits:[]})
  ]}' page.json guard.json > request.json
```

Save the edits and inspect the result:

```bash
identedit plan --preview --json --request request.json -o change.plan > review.json &&
digest=$(jq -er 'select(.status == "planned") | .plan_digest' review.json) &&
jq -r '.file_effects[], .diff.text' review.json
```

Use `plan_digest` only after a successful save. A failed save can leave an older plan at that path. Check all three paths, both changes from `10` to `30`, `check_only` for `dependency.bin`, and the [diagnostics](../skills/identedit/references/results.md#syntax-diagnostics). Plans pin the edits and checker policy, not the parser version or findings.

To separate saving from review, omit `--preview` when saving, then use `identedit preview --plan change.plan --expect "$digest"`. Use the save digest for both preview and apply so neither can silently use a different plan.

## Apply a saved plan

If the review matches your intent, apply it. Here `--save-inverse` also requests an undo plan:

```bash
identedit apply --json change.plan --expect "$digest" --save-inverse undo.plan > result.json &&
jq -e 'select(.status == "committed") | {changed, file_effects, inverse}' result.json
```

Check `status`, not `changed`: a [no-op can commit](../skills/identedit/references/results.md#edit-results). A failed `jq` check cannot cancel a commit. Inspect the receipt and files instead of retrying. When comparing `file_effects`, exclude only `input_base` from preview rows and `result_base` from commit rows. Findings can differ if the checker changed.

`--expect` takes the full 64-digit hex `plan_digest` and checks the exact plan bytes before decoding or locking. Reformatting changes the digest. For stdin, feed those same bytes to `preview --plan - --expect DIGEST` and `apply - --expect DIGEST`. A digest identifies bytes, not authorship.

## Continue from a file version

Request `--json` up front if a later edit needs the eight-digit hex `base`. Take `file` and `input_base` (preview) or `result_base` (commit) from the same `file_effects` row. `read --base-only` observes the file **now** and can pick up someone else's edit. Never repeat a write to recover a token.

Reuse `--base` directly only if the target is still valid. An insertion above `port` shifts its line number. Array indices and names can also point to different entries. When unsure, inspect the target under the returned version:

```bash
base=$(jq -er '.file_effects[] | select(.file == "client.py") | .result_base' result.json) &&
identedit read client.py --base "$base" --lines 1-2
```

## Undo and redo

If you request `--save-inverse` on `write` or `apply`, saving it is a condition of success, even for a no-op. Use the `inverse:` digest (`inverse.plan_digest` in JSON), **not** the forward plan digest. Undo checks the whole batch, including unchanged text and binary dependencies.

```bash
undo=$(jq -er 'select(.status == "committed") | .inverse.plan_digest' result.json) &&
identedit preview --plan undo.plan --expect "$undo"
```

Check that both values would return to `10`. Undo restores bytes even if that reintroduces a syntax error. To accept the preview:

```bash
identedit apply --json undo.plan --expect "$undo" > restored.json &&
jq -e 'select(.status == "committed") | .file_effects' restored.json
```

For redo, review the forward plan with its original digest, or request a new inverse while undoing and review that plan with its own digest. Digests do not prevent repeated application: matching bytes at the bound paths can satisfy a plan again.

### Stale refusal

If only `dependency.bin` changes after the undo, applying `change.plan` again with `--json` exits 1. Check `status: "rejected"`, `error.type: "precondition_failed"` and `error.origins[0].file` (`dependency.bin`). Both text files stay at `10`. Read again and decide whether to rebuild.

For stale **text**, `error.matches_proposed` can tell you whether that file already contains the proposed bytes. It says nothing about other files or who wrote this one. The field is absent for check-only files.

## What the transaction protects

- `--base` checks the resolved path and all file bytes using eight hex digits, or all 64 for a [legacy token](migration.md#from-0100-to-this-checkout). `--current` skips that comparison. A change since `read` can go undetected if the checksums coincide. Once the request binds, Identedit checks full source hashes, including in saved plans and inverses.
- Run from the original working directory for relative paths, including undo. Each spelling must resolve to its bound path. Identical bytes at that path can match again. Several spellings of one resolved path can share an entry in the results. Final symlinks and distinct resolved paths to one underlying file in a batch are rejected.
- `plan`, `preview`, `write` and `apply` require one hard link for each file whose bytes would change, including undo. Reads, checks and unchanged bytes allow shared links. Replacing a file can change its owner, ACL or extended attributes even when the original bytes are restored.
- `plan --preview` releases shared locks before saving. A commit locks afresh: shared for checks, exclusive with read/write access for text edits, even no-ops. Any replacement requires stable identities for all inputs.
- The writer checks link counts before staging replacements, then stages all replacements and publishes any requested inverse. It rechecks the batch before the first replacement and each target just before replacing it, including link counts. A new link during preparation can leave a saved inverse with no target changes.
- The `base` does not cover link counts. Checks rely on accurate metadata and can miss links created after the final check. Other writers can ignore locks, and readers can see intermediate states. There is no crash recovery.

## When a save or commit fails

First check the [exit code, recovery status and plan publication outcome](../skills/identedit/references/results.md#recovery). The cause alone can’t tell you which files changed. For example, a path can change before the first replacement or after another file has already been replaced. An inverse plan can exist in either case.

Automatic recovery needs no inverse. Identedit works backward, verifying the installed identity and bytes before overwriting anything. If it can’t restore a file safely, it reports the path and continues with independent files. Unlike undo, recovery can restore verified bytes even if the link count changed or became unavailable. Other hard links to the edited file can retain the edits.

## Lost receipt

After exit 3, interruption or a missing receipt, **never repeat the write or automatically apply an inverse**. Inspect every target, unresolved path and possible plan output. Even a successful inverse preview can match bytes left by failed recovery.

This separate Bash example deliberately discards a receipt in a fresh directory. Repeating the append would duplicate `!`.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'ready' > state.txt &&
identedit write state.txt --current --boundary end --insert --text '!' \
  --save-inverse candidate.plan > /dev/null
```

If you kept an independent inverse digest, require it with `--expect` and stop on mismatch. Without one, consider only a plan you trust. Continue in the same Bash session with `jq` to review it as a **new proposal**:

```bash
identedit read state.txt &&
identedit preview --json --plan candidate.plan > candidate.json &&
candidate=$(jq -er 'select(.status == "preview") | .plan_digest' candidate.json) &&
jq -e 'select(.status == "preview") | {file_effects, diff, plan_digest}' candidate.json
```

Look for `ready!` in `state.txt` and only a change back to `ready`. If you want that change, apply using the digest from **that same preview**, not from a later reread:

```bash
identedit apply candidate.plan --expect "$candidate"
```
