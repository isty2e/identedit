# CLI and protocol reference

Use `write` for a fresh edit or batch, `read` to inspect files and `preview` to try an edit without saving. To commit exactly what you review, use `plan --preview` followed by `apply`. See [review a batch](transactions.md#review-a-batch).

## Command forms

`REQUEST` means either `FILE (--base TOKEN | --current) TARGET OPERATION` with any required text, or one or more `--request PATH` inputs in order. Brackets below mark optional arguments.

```text
identedit read FILE... [VIEW] [--json]
identedit read --from-diff PATH [FILE] [--json]
identedit preview REQUEST [REPORT | --diff [--color WHEN]]
identedit preview --plan PATH [--expect DIGEST] [REPORT | --diff [--color WHEN]]
identedit write REQUEST [--save-inverse PATH] [REPORT]
identedit plan REQUEST -o PATH [--json]
identedit plan --preview REQUEST -o PATH [REPORT]
identedit apply PATH --expect DIGEST [--save-inverse PATH] [REPORT]
```

All commands print text by default, even to a pipe. `--json` selects output, never input. `REPORT` allows `--json`, `--no-diff` or both. Neither combines with `--diff`.

Don’t mix flags for a single target with `--request`, or either form with `--plan`. `-o` means `--output`.

Only the exact token `-` selects stdin for a request, plan input, diff or text file. Use stdin at most once. `./-` names a literal file. A target always names a file. Plan outputs must be new files, never `-`.

### Read views

- Default: [numbered lines](line-editing.md). Add `--lines 8`, `--lines 8-15` or `--lines 8-` to page each file independently. `--show-anchors` adds line anchors.
- `--list`: [syntax nodes and configuration entries](structural-pipeline.md). For syntax, give `--kind`, `--name` or `--lines`. For JSON and TOML, list the top level, give `--config-path` for direct children or use kind/name filters at all depths. Repeat `--exclude-kind` to remove kinds from the list.
- For one occurrence per file, omit `--list` and use `--kind` with `--name`, `--ref R`, or `--config-path` for JSON and TOML. Only structural views take `--context N`.
- `--base-only`: paths and tokens without text decoding. `--from-diff`: [locations for one failed patch](failed-diff-handoff.md). Neither accepts paging, a base or other selectors.

A successful JSON read returns `files` in operand order. One failed lookup fails the command rather than returning partial results. For a line or structural read of **one** file, pass `--base TOKEN` to require the earlier version. `--ref` requires it. Reads don’t take `--current`.

For syntax hits and ambiguity candidates, read `names` (an array even for one name) instead of `name`. The array includes all names in source order, even when the glob matches only one. Unnamed nodes omit it. JSON and TOML members still return a single `name`, and requests still take one glob in `selector.name`.

## File names

Copy `file` and `base` together from `read --json` into a request. Keep `file` as JSON. A Unicode name is a string, including any `./` prefix. Other names use one of these objects:

- Unix: `{"Unix":[255,46,112,121]}` names the byte `FF` followed by `.py`.
- Windows: `{"Windows":[55296,46,112,121]}` starts with the unpaired UTF-16 surrogate `0xD800`.

Requests accept the local format even for a Unicode name. Use unsigned bytes on Unix or unsigned 16-bit units on Windows. Empty names, NUL units and foreign tags fail before Identedit opens the targets. Run the edit from the same directory if the name is relative.

Targets and plan outputs must end in a file name. `./f` and `dir/../f` can name a file; `f/` and `f/.` cannot. On Windows, Identedit rejects alternate data streams and paths that change meaning when it resolves the parent separately. To select a literal `report.` instead of `report`, use a verbatim path such as `\\?\C:\work\report.`.

This Bash example uses a tab in the file name. `jq` copies the path without turning it into a shell argument. Use `--no-diff` when a changed file’s name cannot go in a [diff header](#diff-output).

```bash
(
work=$(mktemp -d) && cd "$work" &&
file=$'log\t1.txt' &&
printf 'old\n' > "$file" &&
identedit read --json --lines 1 "$file" > page.json &&
jq -e '{version:1,files:[.files[0] | {file,base,edits:[
  {target:{lines:[1,1]},op:{type:"replace",text:"new"}}
]}]}' page.json > request.json &&
identedit preview --request request.json --no-diff
)
```

Text reads also print a JSON path, as in `# "task.go" base=…`. Read headers, diagnostic notices and error messages escape controls such as newlines. Use the JSON fields rather than parsing these lines.

## Requests

Supply one JSON object per input, even for one edit. This example previews edits to a function and a setting in a fresh directory:

```bash
(
work=$(mktemp -d) && cd "$work" &&
printf 'def timeout():\n    return 10\n' > client.py &&
printf '{"server":{"port":8000}}\n' > settings.json &&
identedit preview --request - <<'JSON'
{"version":1,"files":[
  {"file":"client.py","base":"current","edits":[
    {"target":{"selector":{"kind":"function_definition","name":"timeout"}},"op":{"type":"scoped_regex","pattern":"return 10","replacement":"return 30"}}
  ]},
  {"file":"settings.json","base":"current","edits":[
    {"target":{"config_path":{"path":["server","port"]}},"op":{"type":"replace","text":"8080"}}
  ]}
]}
JSON
)
```

Use `--request first.json --request second.json` to combine requests. Keep requests for replanning. A receipt or a saved plan is not a request. Unknown, repeated, null and incompatible fields fail. Each request needs at least one file. Every entry supplies `file`, `base` and `edits`, including `edits: []` for a check or move destination.

- Use an observed `base` for **any** address to require the same resolved path and complete bytes. It’s mandatory for bare line numbers and references, even at a move destination. Each entry needs its own binding, including aliases.
- `"base":"current"` (`--current`) accepts the version at lookup. It works with queries, anchors, file boundaries and checks. Only the supplied anchors are compared with earlier lines. Once bound, even a current lookup becomes a fixed edit in a saved plan.

| Target JSON example | Operation types |
| --- | --- |
| `{"lines":[8,15]}` or `{"anchors":["8:0123abcd","15:4567efab"]}` | `replace`, `delete`, `move`; `insert_before` or `insert_after` at one line |
| `{"boundary":"end"}` or `{"boundary":"start"}` | `insert` literal text |
| `{"selector":{"kind":"function_definition","name":"fetch*"}}` or `{"reference":"<string from read>"}` | `replace`, `delete`, `insert_before`, `insert_after`, `scoped_regex`, `move` on code |
| `{"config_path":{"path":["servers",0,"port"]}}` | JSON and TOML only: `replace`, `delete`, `append`, `replace_or_create` subject to [configuration rules](config-path-patching.md#rules) |

Copy real anchors from `read --show-anchors`. Repeat a single endpoint in JSON. For `target.reference`, use the [observed string](structural-pipeline.md#reuse-a-reference) under the file’s `base`. Both `selector` and `reference` can select code or configuration entries. The subject determines the operations; only a path permits creation.

All edits address the **same originals**. Overlapping rewrites conflict, even on a no-op. An insertion conflicts with another insertion at the same gap or with a rewrite touching that gap. Only distinct mapping keys can share insertion points or meet at the edge of a replacement or deletion. One conflict rejects the batch. Disjoint substitutions inside one node can compose. See [line boundaries](line-editing.md#insertions) and [configuration batches](config-path-patching.md#combining-edits) for what each edit reserves.

## Edit text

Choose exactly one source for an operation that takes a body:

- `--text TEXT` for a nonempty argument. Use `--text=-value` for option-like text. `--text -` is a literal dash.
- `--text-file PATH` for a nonempty UTF-8 file, or `--text-file -` for stdin. Spaces and trailing breaks count.
- `--empty-text` for deliberate empty text. In JSON use `""`. This supplies one blank line for a line replacement or insertion, but zero bytes for a code replacement. It’s not a valid encoded setting or literal insertion.

To remove lines, use `--delete`. To set an empty JSON or TOML string, pass `--text '""'`. A missing argument to `--text` and `--text ''` are distinct usage errors. If `--text-file` reads zero bytes, check the file or pipe and its producer before changing the edit.

JSON uses `op.text` except for `scoped_regex`, which uses `pattern` and `replacement`. `delete` and `move` take no body. A move can have [literal affixes for code](structural-pipeline.md#moving-a-code-fragment).

A failed generator can leave a nonempty prefix. Run it first and only pass the file on success. This Bash example generates a function without a trailing newline. It changes only the scratch file.

```bash
work=$(mktemp -d) &&
printf 'def answer(): return 0\n' > "$work/demo.py" &&
printf '%s' 'def answer(): return 42' > "$work/body" &&
identedit write "$work/demo.py" --current --kind function_definition --name answer --replace --text-file "$work/body"
```

With an external generator, keep the `&&` after the generation step. Testing a pipeline’s status after `write` is too late. Check variables **before** constructing JSON if empty should mean “skip”. A target base doesn’t cover the payload file. To freeze it, [save a plan](transactions.md#review-a-batch).

## Completion and file effects

Check the exit code first. The default text starts with the outcome. A one-file edit names the file on that line. A batch reports how many files would change or changed and lists every file. `unchanged` means the edit reproduced the original bytes. `check only` means no edit targeted the file.

Plain `plan` prints only the `planned` line with the saved path and full digest. `plan --preview` adds the preview summary, file effects, diagnostics and diff after that line. The targets haven’t changed. `preview --plan` labels the digest it read; `apply` labels the one it applied. Use the separately labeled `inverse:` path and digest for undo.

On exit 0 with `--json`:

| Command | `status` | What to inspect |
| --- | --- | --- |
| `plan` | `planned` | `output`, `plan_digest` (BLAKE3 of the exact saved bytes) |
| `plan --preview` | `planned` | The same save fields plus `would_change`, `checked_files`, `change_count`, `file_effects` and optional `diff` at the top level. No `source`. |
| `preview` | `preview` | `would_change`; `source: "request"` without a digest, or `source: "plan"` with `plan_digest` |
| `write`, `apply` | `committed` | `changed`; `apply` also reports the consumed `plan_digest`. Both report `inverse.output` and `inverse.plan_digest` only when requested. |

For JSON preview and commit, `file_effects` has one row per resolved path in lock order. `file` uses the first supplied spelling. `checked_files` counts rows. `change_count` counts rows with `effect: "different_bytes"`; only a positive count sets `would_change` or `changed` to true. `same_bytes` means a text edit reproduced the original bytes. `check_only` means no edits or incoming moves, possibly a binary file.

Each row carries one token you can use with `--base`:

- `plan --preview` and `preview` (fresh or saved): `input_base` for the original, not the proposal.
- Successful `write` or `apply`, including undo: `result_base` for the bytes installed or, for `same_bytes` and `check_only`, the bytes verified.

The token covers the resolved path and complete file, including line endings. It’s neither a plan digest nor a guarantee that the file is still current. [Check the target before reusing a version](transactions.md#continue-from-a-file-version).

**A no-op is a successful commit.** This example checks the receipt with `jq`:

```bash
work=$(mktemp -d) &&
printf '{"port":8080}\n' > "$work/server.json" &&
identedit write --json "$work/server.json" --current --config-path port --replace --text 8080 > "$work/result.json" &&
jq -e '.status == "committed" and .changed == false and
  .file_effects[0].effect == "same_bytes"' "$work/result.json"
```

### Resolved edit locations

Successful edits don’t list individual input ranges or regex match counts. A move can touch two ranges and leave the file unchanged. A scoped regex can match a comment as well as code. Review `diff.text` before committing, or check the original and intended edits separately. A later read may no longer show the original.

### Syntax diagnostics

The text report shows the finding count, including zero, or why a check was unavailable. It lists up to 16 findings per file with any known byte ranges in the proposal and says how many it omitted. A file outside the scope of syntax checks has no syntax label.

In JSON, inspect `scope` on each `file_effects` row. `out_of_scope` means checks, lines or file boundary edits only. `structural` means a code or configuration operation, including either end of a code move. Even on a no-op, the row gives `provider`, `grammar` and `diagnostics` for the **complete proposed file**, including any raw edits.

- `status: "checked"`: `total`, `omitted` and the first 16 `entries` per file. `syntax_error` reports one finding when all candidate grammars reject the proposal. Either grammar can accept a C/C++ header. Bundled Python also reports `empty_block` for each empty required suite in an accepted tree, even pre-existing ones. A `span`, when available, uses zero-based bytes in the **proposal**, including a BOM, from `start` up to but excluding `end`.
- `status: "unavailable"`: `unsupported_provider` means the plan recorded `provider: "fallback"` and `grammar: "no_parser"`, for example when moving code to the end of `notes.txt`. `checker_unavailable` means no grammar accepted and at least one checker couldn’t load or return a tree. This includes every saved `installed` check. Neither reason means the file passed.

**A finding doesn’t reject or undo a commit.** This deliberately leaves an empty class in a scratch file using bundled Python:

```bash
work=$(mktemp -d) &&
printf 'class A:\n    def f(self): pass\n' > "$work/example.py" &&
identedit write --json "$work/example.py" --current --kind function_definition --name f --delete > "$work/result.json" &&
jq -e '.status == "committed" and .changed and
  .file_effects[0].diagnostics.entries[0].kind == "empty_block"' "$work/result.json"
```

To stop on findings, review the saved plan’s JSON preview first. Decide separately how to handle an unavailable check. A clean check doesn’t establish compilation, correct nesting or intended behavior.

### Diff output

The full uncolored unified diff comes last in text and appears in `diff.text` in JSON. `--no-diff` omits only the diff in either format. On success `preview --diff` prints only the diff on stdout, possibly zero bytes. Stderr carries `plan_digest=D` for a saved plan and `diagnostic:` summaries for findings or unavailable checks. Only this view takes `--color always|auto|never` (default `auto`). `never` gives the exact bytes of `diff.text`. Hunk numbers count LF, not standalone CR; don’t use them as line addresses.

A diff header uses the first path you supplied for each file whose bytes change. Check the entire path, not just the file name. It must be Unicode and contain no ASCII control characters (including tabs, newlines and DEL). An ASCII space or double quote is allowed inside the path but not at either end. Plain `plan`, checks and byte-for-byte no-ops require no header.

If any header would be invalid, `preview`, `plan --preview`, `write` and `apply` reject the batch before writing files or saving a plan. Use `--no-diff` to skip **all** headers and hunks, even for files with ordinary names. Check the listed paths and review the replacement text separately before committing. Plain `plan` rejects `--no-diff`.

## Errors and exit codes

These rules cover `read`, `preview`, `write`, `plan` and `apply`. With `--json` each success or execution error is one compact JSON object followed by a newline. This doesn’t change the saved plan format.

| Exit | Result |
| --- | --- |
| 0 | Selected result on stdout, including no-ops and findings. |
| 1 | Input or execution failure. With `--json`, a typed error on stdout. Otherwise, including `preview --diff`, a text error on stderr and empty stdout. Not a safe-retry signal. |
| 2 | Invalid invocation. Usage diagnostic on stderr, empty stdout. No inputs opened or files changed by Identedit. |
| 3 | Output delivery failed. Output may be partial. Check stderr, targets and artifact paths. The command may already have committed. |

For example, a missing or malformed `apply --expect` is usage error 2. A well-formed but wrong digest is exit 1, as are an empty text file, malformed request or unknown capture. Don’t infer success or failure from the amount of output. See [recovery and lost receipts](transactions.md#when-a-save-or-commit-fails).

In JSON, branch on `error.type`, not `error.message`. Each entry in `error.origins` pairs a zero-based `input` with a JSON `pointer` in that request. Two inputs can both point to `/files/0/edits/0`. Flag edits have equivalent JSON positions, but text errors name the actual options. A decoder can report coordinates relative to the indicated object. Saved plans and inverses retain their original positions.

**Find the target.** Use `error.file` if present. Otherwise use the `file` in the origins only if they identify one file. Keep native path objects intact. A request, replacement, diff or plan input isn’t a target. A path gives neither permission to read nor a version. For an authorized read, `read FILE --base B` requires version B. Without a base you get a fresh observation.

For example, entry 0 checks `./b.py`, and entry 1 moves a function from `a.py` before another function in entry 2, `b.py`:

- If the destination function is missing, `error.file` is `./b.py` and the pointer is `/files/1/edits/0/op/gap/before`. A missing source function points to `/files/1/edits/0/target` instead.
- If the parser rejects `b.py`, the origin names `./b.py` at `/files/0` with `scope: "source"`, the first spelling of the shared file.
- If the base on entry 2 is stale, the origin names `b.py` at `/files/2` with `scope: "entry"`. Neither file-level error repeats `error.file`.

**Choose the next check.**

- `precondition_failed`: read again and confirm the target. Reusing an old line number with a new base can change the wrong line. An `--expect` mismatch is `invalid_request`: check the trusted plan and reviewed digest. Review a replacement anew. Neither error returns the mismatched tokens.
- `path_changed`: verify what the path names. For `resource_busy`, resolve contention first. For `ambiguous_target`, [choose a candidate](structural-pipeline.md#choose-a-candidate) using the base and reference in the error. A duplicate configuration ancestor can prevent a complete match.
- `no_provider`: check the [supported filenames](languages.md). `parser_unavailable` means a required parser could not start or returned no tree. Check the build and bundled grammar.
- `parse_failure`: the parser rejected the original, possibly because it doesn’t support the syntax. `error.line`, when present, is the one-based line of detection, not necessarily the cause. Inspect numbered lines with `read FILE --lines N-M`. For an explicit line edit, use that read’s base. No structural results are available. Proposal [diagnostics](#syntax-diagnostics) are separate.

For either hard-link error, first check [what was saved or restored](transactions.md#when-a-save-or-commit-fails).

- `hard_linked`: replacing this file would separate it from its other names. On macOS or with GNU `find`, `find . -samefile ./a.txt` lists matching names under the current directory. Other names may be outside the search or in inaccessible directories. On Windows (NTFS), use `fsutil hardlink list a.txt`.
- `link_count_unavailable`: the count was zero or the query failed. Check whether the path still names the intended file. If the filesystem doesn’t report link counts, making a copy there won’t help.

If you intend to separate one name, copy the contents to a **new** file. Writing over the shared file in place would change it under every name. Verify that the bytes match and the copy has exactly one link. On macOS and Linux, `cmp ./a.txt ./copy.txt` compares the bytes and `ls -li ./copy.txt` shows the link count after the permissions. Once you’ve ruled out concurrent changes, replace only the intended name with the verified copy and preview again.

## Migration and rollback

If an earlier build emitted `error.stage`, switch to `error.type`. Check for `parser_unavailable` separately from `parse_failure`. Fresh lookup pointers now identify the failed address rather than just the edit.

If your script parses output from an earlier source build, add `--json` before switching binaries. A successful write can be followed by a `jq` failure if it receives text. Inspect the targets and any saved plans instead of repeating the write. In v0.9.0, `edit --json`, `patch --json` and `apply --json` selected **input** from stdin. The current CLI takes requests via `--request PATH` or `--request -`; `apply` takes a saved plan.

If you used an earlier source build, replace `--reference PATH` with `--base TOKEN --ref R`. Read fresh JSON: `.reference` is now a string and `.subject.type` replaces `.selection`. Lists and ambiguous kind/name candidates report `.first_range` and `.span_count` instead of `.spans`. To get every absolute byte range, [look up a single occurrence](structural-pipeline.md#reuse-a-reference). Source windows moved from each hit to its file. Successful text reads omit references. Text ambiguity errors include `ref=R` on each candidate row.

For scripts that used earlier edit receipts, replace `error.request_pointers` with `error.origins` and review the diff instead of relying on `locations`. When [comparing preview and commit](transactions.md#apply-a-saved-plan), exclude only `input_base` from preview rows and `result_base` from commit rows. Comparing whole rows now fails even after a successful commit.

Keep the binary, scripts and [v0.9.0 skill](https://github.com/isty2e/identedit/tree/v0.9.0/skills/identedit) together until you switch. Finish old changesets with that CLI or rebuild supported edits from fresh reads. Don’t translate old handles, anchor metadata, hashes, handoffs or changesets into plans.

| v0.9.0 caller | Current CLI |
| --- | --- |
| `read --mode line --offset 8 --limit 8` | `read --lines 8-15`; use `--show-anchors` if needed. For syntax near a line, use `--list --lines 8`. |
| `--symbol` or JSON `symbol` | No qualified-name lookup. `--name` and `selector.name` take [glob patterns](structural-pipeline.md), so copying a name can select a different node. List by kind or line with `--json` and reuse the chosen `reference` with its `base`. |
| `patch --dry-run` or JSON dry run | `preview` with new flags or `--request`. **Never just remove the dry-run option.** |
| Immediate `patch` | `write` with an explicit base or current lookup and separate text source. |
| `edit --json`, `merge`, `apply --dry-run` | Keep requests. Repeat `--request` on `plan --preview -o PATH`, review the result, then `apply PATH --expect DIGEST` with the saved digest. |
| `patch --from-diff`, `edit --from-diff` | [Run discovery again](failed-diff-handoff.md) with `read --from-diff`. |
| JSON and TOML: `--set-value`, creation, `--append-value` | `--replace`, `--replace-or-create`, `--append` plus `--text` or `--text-file`. In requests, use an array of path segments. TOML creation uses [fixed insertion points](config-path-patching.md#rules) instead of sorting keys or grouping them with comments. |
| `grammar install` or inferred matches in unknown formats | Remove the installation step. Use [bundled parsers or lines](languages.md#migrating-from-external-grammars). |
| YAML paths | Read the file again and use a [syntax reference](structural-pipeline.md#reuse-a-reference) or [line range](line-editing.md) with its base. `--document-index` and `document_index` are no longer accepted. |
| `--scoped-replacement` | `--text`, `--text-file` or `--empty-text`. Unknown captures fail. |
| Whole-file move | Rename separately, then read the new path. Undo won’t rename it back. File-start insertion now precedes any BOM. |
| `.transaction.status`, `structure_changes`, `diff.file_moves` | Check top-level `status`, per-file diagnostics and `diff.text`. No name-count or file-move summary. |

### Check both versions

From the repository root, use the current checkout’s release build and set `IDENTEDIT_090` to the **absolute path** of a separately unpacked, checksum-verified [v0.9.0 binary](https://github.com/isty2e/identedit/releases/tag/v0.9.0). Don’t rely on `PATH` or the version string alone. These Bash commands compare a preview on a scratch file and commit only with the new CLI:

```bash
old=${IDENTEDIT_090:?Set IDENTEDIT_090 to the v0.9.0 executable}
new="$PWD/target/release/identedit"
test "$("$old" --version)" = 'identedit 0.9.0' &&
"$old" patch --help > /dev/null && "$new" preview --help > /dev/null &&
work=$(mktemp -d) && cd "$work" &&
printf '{"port":8000}\n' > settings.json &&
"$old" patch settings.json --config-path port --set-value 8080 --dry-run --diff &&
"$new" preview settings.json --current --config-path port --replace --text 8080 --diff &&
cmp settings.json <(printf '{"port":8000}\n')
```

```bash
"$new" write settings.json --current --config-path port --replace --text 8080 &&
cmp settings.json <(printf '{"port":8080}\n')
```

To roll back the **tool**, stop callers, inspect any uncertain writes and restore the previous executable, scripts and matching skill. Set incompatible plans and requests aside. Switching binaries doesn’t undo edits. In the same scratch directory, verify the old caller sees `8080` and can preview a change without writing:

```bash
"$old" read --mode line settings.json &&
"$old" patch settings.json --config-path port --set-value 8000 --dry-run --diff &&
cmp settings.json <(printf '{"port":8080}\n')
```
