# Plans, undo and recovery

Use `write --request request.json` to commit a batch now. `preview` checks it without saving, but a later `write` reads the request and replacement text again. To review fixed edits, use `plan --preview` and then `apply`. Keep the original [requests](protocol.md#requests) to combine or revise them later.

Keep plans, diffs and receipts private. An inverse can contain deleted secrets. Choose **new** plan paths outside the target list. `plan -o` and `--save-inverse` never overwrite an existing entry. Redirecting stdout saves the result, not a plan. Use `--json` to capture either a receipt or an execution error on stdout.

## Review a batch

This Bash walkthrough uses `jq`. Run the blocks in order in the same shell, stopping on failure. Start in a fresh directory. Change the first line of a note and a function in a second file, but only if a binary dependency also stays unchanged.

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'timeout: 10\nseconds\n' > notes.txt &&
printf 'def timeout():\n    return 10\n' > client.py &&
printf '\377' > dependency.bin &&
identedit read notes.txt client.py --lines 1-2 --json > page.json &&
identedit read dependency.bin --base-only --json > guard.json &&
jq . page.json guard.json
```

Check the line numbers and function body. Copy `file` and `base` together from each read. An entry with no edits and no incoming move checks the file without decoding it as text.

```bash
jq -es '.[0].files as $text | .[1].files[0] as $guard |
  {version:1, files:[
    ($text[0] | {file, base, edits:[
      {target:{lines:[1,1]}, op:{type:"replace", text:"timeout: 30"}}
    ]}),
    ($text[1] | {file, base, edits:[
      {target:{selector:{kind:"function_definition",name:"timeout"}}, op:{type:"scoped_regex", pattern:"return 10", replacement:"return 30"}}
    ]}),
    ($guard | {file, base, edits:[]})
  ]}' page.json guard.json > request.json
```

`plan --preview` checks the whole batch before saving it. It reports the proposal it checked, without reading the plan back. Use the digest only after a successful save. A failed save can leave an older, valid plan at that path.

```bash
identedit plan --preview --json --request request.json -o change.plan > review.json &&
digest=$(jq -er 'select(.status == "planned") | .plan_digest' review.json) &&
jq -r '.file_effects[], .diff.text' review.json
```

Review all three paths. Expect `different_bytes` for `client.py` and `notes.txt`, `check_only` for `dependency.bin`, and both changes from 10 to 30 in `diff.text`. Inspect the [diagnostics](protocol.md#syntax-diagnostics) on `client.py`. Findings and unavailable checks don’t block writes. A plan fixes which checker to use, not its version or findings. An older plan that requests an external grammar still applies its fixed edits, but that check is unavailable.

To save and review separately, use `plan` without `--preview`, then `preview --plan change.plan --expect "$digest"`. Pass the digest from the save to **both** preview and apply. Otherwise another plan could occupy the path just during review.

## Apply a saved plan

If you accept that review, apply the plan with the **same digest**. This example saves an inverse. It compares the effects and diagnostics without the phase-specific versions, then checks the diff and the files:

```bash
identedit apply --json change.plan --expect "$digest" --save-inverse undo.plan > result.json &&
jq -es '.[1].status == "committed" and .[1].changed and
  .[1].plan_digest == .[0].plan_digest and .[1].change_count == 2 and
  (.[1].file_effects | map(del(.result_base))) ==
  (.[0].file_effects | map(del(.input_base))) and
  .[1].diff == .[0].diff' review.json result.json &&
cmp notes.txt <(printf 'timeout: 30\nseconds\n') &&
cmp client.py <(printf 'def timeout():\n    return 30\n') &&
cmp dependency.bin <(printf '\377')
```

A failed comparison **after** `apply` doesn’t cancel the commit. Inspect `result.json` instead of repeating the command. In general, test `.status == "committed"`, not `.changed`: [no-ops succeed too](protocol.md#completion-and-file-effects).

`--expect` checks the exact plan bytes before decoding or locking targets. Reformatting the plan will change its digest. For stdin, use `preview --plan -` and `apply - --expect DIGEST` with the same original bytes; preview consumes its stream. A digest identifies bytes, not their author.

## Continue from a file version

Batch edits you already know about. If you’ll need a version for a later edit, request `--json` up front. Take `file` and its version from the same `file_effects` row. Preview gives you the `input_base` it checked. A successful commit gives you the `result_base` to use next. `read --base-only` observes the file **now** and can silently pick up someone else’s edit. Never repeat a write to recover a token.

Use `--base` directly only if you know the target in that version. For example, inserting a line above `host` and `port` can move `port` from line 3 to 4. With the new version, targeting line 3 now edits `host`. An old structural reference fails, but an array index or reused name can still select the wrong item.

If unsure, read just the relevant lines or selector under `--base` first. To check the result of the example above before undoing it:

```bash
base=$(jq -er '.file_effects[] | select(.file == "client.py") | .result_base' result.json) &&
identedit read client.py --base "$base" --lines 1-2
```

## Undo and redo

`write` and `apply` save no inverse unless requested. If requested, the inverse must be saved even for a no-op. On success use the digest on the `inverse:` line, **`inverse.plan_digest`** in JSON. The top-level digest identifies the plan you just applied. Undo checks the whole batch, including unchanged text and the binary dependency.

```bash
undo=$(jq -er 'select(.status == "committed") | .inverse.plan_digest' result.json) &&
identedit preview --plan undo.plan --expect "$undo"
```

Check that both files will go back to 10. An inverse restores bytes, even if that brings back a syntax error. To accept the restoration:

```bash
identedit apply --json undo.plan --expect "$undo" > restored.json &&
jq -e '.status == "committed"' restored.json &&
cmp notes.txt <(printf 'timeout: 10\nseconds\n') &&
cmp client.py <(printf 'def timeout():\n    return 10\n')
```

For redo, review the retained forward plan again with its original digest. Or request a new inverse while applying the undo plan and use the **new** `inverse.plan_digest`. Matching bytes at matching paths can satisfy a plan again; a digest isn’t an idempotency key.

### Test a stale refusal

From the restored originals, preview the forward plan again. Change **only** the binary file, then try to commit. This time `apply` should exit 1 and name `dependency.bin` without changing either text file.

```bash
identedit preview --plan change.plan --expect "$digest" --diff --color never &&
printf '\376' > dependency.bin
```

```bash
rc=0
identedit apply --json change.plan --expect "$digest" > stale.json || rc=$?
test "$rc" -eq 1 &&
jq -e '.status == "rejected" and .error.type == "precondition_failed" and
  .error.origins[0].file == "dependency.bin"' stale.json &&
cmp notes.txt <(printf 'timeout: 10\nseconds\n') &&
cmp client.py <(printf 'def timeout():\n    return 10\n') &&
cmp dependency.bin <(printf '\376')
```

Read the changed inputs and decide whether to rebuild the request. For stale **text**, `error.matches_proposed` can say whether that file already has the proposed bytes. Even `true` tells you nothing about the other files or who wrote this one. The field is absent for checks like this binary file.

## What the transaction protects

- Keep the original working directory for relative target paths, including during undo. Every spelling must still resolve to its bound path. A byte-identical file in another checkout won’t do. An identical replacement at the same path between commands can match. Final symlinks and distinct paths to the same underlying file in one batch are rejected.
- If `a` and `b` are hard links to one file, replacing `a` would leave `b` with the old bytes. Even if you name only `a`, `plan`, `preview`, `write` and `apply` require a link count of one for each file whose bytes would change. This includes undo. You can still read a shared file, check it or leave its bytes unchanged.
- Replacing a file can change its owner, access control list (ACL) or extended attributes, even if undo or automatic recovery restores the original bytes.
- Preview releases its shared locks before `plan --preview` saves the plan. A file can change in the meantime. `apply` rechecks the paths and versions, including check-only inputs. A commit takes fresh locks: shared for checks, exclusive with read/write access for text edits, even on a no-op. If any file needs replacement, the filesystem must supply stable identities for **every** input.
- The writer prepares all replacements and publishes any requested inverse before replacing a target. It rechecks the whole batch before the first replacement and each target before replacing it. Another writer can still ignore a lock and change a file after the last check. Other processes can see intermediate states. There is no crash recovery.

The file version doesn’t include the link count. The writer checks the count under lock before preparing replacements. It checks again after saving any inverse, finishing with the first file to replace. It rechecks each later file just before replacing it. A new link during preparation can therefore leave a saved inverse but no target changes. The check relies on accurate filesystem metadata and can miss a link created after the final check.

## When a save or commit fails

First check the [exit code and error channel](protocol.md#errors-and-exit-codes). On execution failure, the text on stderr lists any unresolved or restored paths and the plan installation outcome before the cause. With `--json`, inspect `error` for the cause and `status` for what happened to the targets:

- `rejected`: no replacement detected. After a rename error, inspect the paths. Some filesystems can report an error after replacing a file; the writer can only include that file in recovery if it can still identify it.
- `rolled_back`: the writer verified restoration of every visible replacement. See `restored`.
- `rollback_failed`: inspect every `unresolved` path, even if the contents look original. A late sync or verification may have failed. `restored` lists the verified restorations.

Automatic recovery doesn’t require `--save-inverse`. It works backward through visible replacements and won’t overwrite a file if it can’t verify its installed identity and bytes. It continues with independent files. Recovery lists bound paths, not potentially redirected aliases. Read these paths and plan output names as [JSON path values](protocol.md#file-names). Keep the original plan bytes: reformatting the JSON changes the digest.

Unlike applying an undo plan, automatic recovery can restore a verified file even if its link count changed or is unavailable. It restores the bytes at the bound path, not the link relationships. Another name added to the edited file can retain the edits.

In JSON, check `error.publication` separately. Absent means no save started. If present, `output` names the path. `published: false` means no install attempted, `null` means the outcome is unknown, and `true` means installed before a later failure. Don’t collapse these with `// false` in `jq`. Recovery never removes a published inverse. Its existence doesn’t establish that the edit committed.

## Lost receipt

An interrupted process, missing response or exit 3 leaves you without a reliable receipt. **Don’t repeat the write or automatically apply an inverse.** Inspect every target, unresolved path and possible plan output. A successful inverse preview can also match bytes left by failed recovery.

This separate Bash example deliberately discards a receipt in a fresh directory. Repeating the append would duplicate `!`.

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'ready' > state.txt &&
identedit write state.txt --current --boundary end --insert --text '!' \
  --save-inverse candidate.plan > /dev/null
```

If you kept an independent inverse digest, require it with `--expect` and stop on mismatch. Without one, only consider a file you trust. Review it as a **new proposal**:

```bash
identedit read state.txt &&
identedit preview --json --plan candidate.plan > candidate.json &&
jq -e 'select(.status == "preview") | {file_effects, diff, plan_digest}' candidate.json
```

Here the file should contain `ready!`, and the only proposed change should restore `ready` at `state.txt`. If you want that change, pin the digest from **that same preview**, not from a later reread:

```bash
candidate=$(jq -er 'select(.status == "preview") | .plan_digest' candidate.json) &&
identedit apply candidate.plan --expect "$candidate" &&
cmp state.txt <(printf 'ready')
```
