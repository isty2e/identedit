---
name: identedit
description: "Edit code and configuration with file-version checks. Use for repeated targets, multi-file changes, config paths, moving lines or code, or locating a failed patch. Prefer direct editing for trivial fixes and full rewrites, ast-grep for pattern-wide rewrites, and filesystem tools for renames."
---

# Identedit

Check `identedit plan --help` for `--preview` if unsure which binary is installed. For a version mismatch, [switch the binary and guidance together](references/protocol.md#migration-and-rollback).

## Choose the operation

All five commands default to text, even in a pipe. Add `--json` to the command for structured output, including execution errors. Use it **before** a write if you’ll need file versions. Never repeat a write to get JSON.

- **Commit now** with `write FILE …` or `write --request edits.json` for a batch. No saved plan, `jq` or undo setup is required.
- **Inspect** with `read`. To require what you saw, reuse that file’s `base`. It covers the resolved path and every byte, including line endings and undisplayed content. Never invent a token or silently replace a failed guard with `--current`.
- **Try an edit** with `preview` without saving anything. A later `write` rereads the request and `--text-file`. A target `--base` doesn’t freeze the body. Use `--current` only for a fresh lookup.
- **Commit exactly what you reviewed:** `plan --preview -o PATH` checks the edits and saves a new plan. Review the result, then `apply PATH --expect DIGEST` with the full `plan_digest` from that successful save. Only `write` and `apply` accept `--save-inverse`.

For one edit, use `FILE (--base TOKEN | --current) TARGET OPERATION`. For multiple edits or files use [versioned JSON](references/protocol.md#requests) with `--request PATH`, repeatable. All edits address the originals, never earlier edits in the batch. Use existing files only.

| Need | How to target it | Details |
| --- | --- | --- |
| Line or range | `read FILE --lines 8-15 --json`, then `--base TOKEN --lines 8-15` | [Lines and moves](references/line-editing.md) |
| Literal file start or end | `--boundary end --insert --text-file body.txt` | [File boundaries](references/line-editing.md#insertions) |
| Code | `--kind function_definition --name 'process_*'` or `--base TOKEN --ref REF` | [Structural selection](references/structural-pipeline.md) |
| Settings | `--config-path 'services[0]["sidecar.port"]' --replace --text 8080` | [JSON and TOML](references/config-path-patching.md) |
| Patch lost its context | `read --from-diff failed.diff FILE --json` | [Inspect candidates first](references/failed-diff-handoff.md) |

## Inspect before choosing

Copy [the JSON `file` value](references/protocol.md#file-names) with its `base` into requests. It can be a native path object. Check the first path supplied for each changed file. If it isn’t Unicode, contains an ASCII control character or starts or ends with an ASCII space or double quote, [use `--no-diff`](references/protocol.md#diff-output). Review the edits separately: this hides the diff for the whole batch.

`read FILE...` prints numbered lines. `--lines 8-` reads through EOF. In JSON, line `i` in a page is `.first + i` for a zero-based index. An empty page has `first: null`; check `total` before assuming the file is empty. Use `read --base-only` for a binary check without decoding text.

For [supported code](references/languages.md), use `read FILE --list --lines N` near the text or filter by `--kind` or `--name`. A node can have several names or none. Matching any name selects the **whole node** once. A match doesn’t establish a declaration. For JSON and TOML, `--list` shows the top level, `--list --config-path P` direct children, and kind/name filters search every depth.

Without `--list`, a kind/name pair must match once in the whole file. Paging doesn’t resolve ambiguity. If `ambiguous_target` lists candidates, [choose one](references/structural-pipeline.md#choose-a-candidate) with `--base B --ref R` from the error. If unsure, inspect `read FILE --base B --lines L-M` first. Each step of a configuration path must be unique.

**Don’t copy a displayed name into `--name` or JSON `selector.name`.** Both take globs. Even a quoted `[Symbol.iterator]` can select `t`. Add `--context 0 --json` to the list. Inspect `windows`, `first_range` and `span_count`, then edit with the chosen `reference` and its file’s `base`. If you need all byte ranges, use `read FILE --base B --ref R --json` and inspect `spans`.

After a failed diff, inspect every block’s actual context, even for a single candidate. Pair the chosen candidate’s `target` with its **block’s** `op` under the same `file` and `base`. Never default to the first hit. Discovery doesn’t write.

## Supply the right text

Pick one of `--text TEXT`, `--text-file PATH` (`-` for stdin) or `--empty-text`. Attach text that starts with a hyphen using `=`, as in `--text='- [x] item'`. An empty argument, zero-byte file or exhausted pipe fails. A failed generator can still produce nonempty text: [check it before invoking Identedit](references/protocol.md#edit-text). Deletion and moves take no body.

- **Lines:** `--replace` rewrites an inclusive range. `--insert-before` and `--insert-after` take one line as the target. Empty text supplies one blank line; a trailing break adds one. `--delete` removes the lines. Numeric addresses, including move destinations, need a base. With `--current`, anchors from `--show-anchors` check endpoints only, not earlier interior lines.
- **Code:** only the node bytes change. Start a Python method replacement at `def` if the indentation precedes the node; include the full intended indentation on every following line. No indentation or separators are inferred. `--scoped-regex` matches raw text, including comments and strings. Quote captures literally, e.g. `--text '${1}_new'`. Inspect `covering_lines` for a [whole-line move](references/line-editing.md#moving-whole-lines) instead of a [literal fragment move](references/structural-pipeline.md#moving-a-code-fragment).
- **Settings:** `--replace` changes one encoded value. Use `--text '"2021"'` for a string, `--text 2021` for a number. Use `--append` for one new sequence item, `--replace-or-create` for a path with missing keys, `--delete` for a member or element. Batch distinct keys in one request. For YAML, use `read FILE --list --lines N --context 0 --json` and a syntax reference, or edit lines with the observed base.

## Review and commit

This Bash example uses `jq` and a fresh directory. It updates an existing setting. Run the steps in the same shell and stop on failure.

```bash
work=$(mktemp -d) && cd "$work" &&
printf '{"port":8000}\n' > settings.json &&
printf '%s\n' '{"version":1,"files":[{"file":"settings.json","base":"current","edits":[
  {"target":{"config_path":{"path":["port"]}},"op":{"type":"replace","text":"8080"}}
]}]}' > request.json &&
identedit plan --preview --json --request request.json -o edit.plan > review.json &&
digest=$(jq -er 'select(.status == "planned") | .plan_digest' review.json) &&
jq -r '.file_effects[], .diff.text' review.json
```

Check which files would change, the diagnostics and the diff against the surrounding source. Successful edits don’t list individual input ranges or regex match counts. Use `--no-diff` only for changes you’ve reviewed or checked separately. `preview --diff --color never` prints just the patch on stdout, with warnings and any plan digest on stderr. Preview doesn’t reserve a write. If you accept the changes:

```bash
identedit apply --json edit.plan --expect "$digest" --no-diff --save-inverse undo.plan > result.json &&
jq -e 'select(.status == "committed") | {changed, file_effects, inverse}' result.json
```

`changed: false` means a successful no-op. A finding or unavailable syntax check does **not** prevent a commit. Only structural edits request diagnostics. Verify placement and run the relevant project checks. Correct a bad result or [review the inverse](references/transactions.md#undo-and-redo) with `inverse.plan_digest`, not the forward digest. Don’t repeat a committed edit.

Batch known edits. For a later edit, each JSON `file_effects` row gives the file’s `input_base` on preview or `result_base` on commit. If the target may have moved, [read it under `--base` first](references/transactions.md#continue-from-a-file-version). Don’t pair a new token with old coordinates.

## Handle failure

Check the exit code before parsing. Usage errors go to stderr. With `--json`, execution failures go to stdout. Branch on [`error.type`](references/protocol.md#errors-and-exit-codes), not message text. Look for the target in `error.file`, or in `error.origins` if those entries identify one file. A failed command can still leave a plan or changed files. Once you know a retry is safe, make at most one corrected attempt per target. After a second failure, stop and report it.

- `no_provider` or `parse_failure`: read numbered lines without structural options. For syntax errors, `error.line` can help locate the problem. Verify the intended range before editing with that read’s `--base` and `--lines`. For `parser_unavailable`, check the build and bundled parser.
- Stale base or missing target: re-read and reconsider the edit. Don’t refresh the token under old coordinates. On a path change, verify the intended file first.
- `rejected`, `rolled_back` or `rollback_failed`: inspect the cause, `restored`, `unresolved` and any `error.publication` [before retrying](references/transactions.md#when-a-save-or-commit-fails).
- Exit 3, lost receipt or interrupted command: [inspect targets and artifacts](references/transactions.md#lost-receipt). Never auto-retry or auto-undo.
