# JSON requests

`preview`, `write`, `plan`: one object per `--request PATH`. Repeat `--request` to combine inputs in order. Use `-` for stdin at most once. Don’t mix with flag edits or `--plan`. `--json` selects [output](results.md), not input.

```json
{"version":1,"files":[
  {"file":"a.py","base":"current","edits":[
    {"target":{"selector":{"kind":"function_definition","name":"f"}},
     "op":{"type":"move","destination":1,"gap":{"boundary":"end"},"suffix":"\n"}}
  ]},
  {"file":"b.py","base":"current","edits":[]}
]}
```

This moves `f` from `a.py` to the end of `b.py`, then adds LF. Check that `b.py` is empty or ends in a line break: no separator is inferred. To protect earlier reads, replace `"current"` with each file’s observed base.

## Files and versions

At least one file per request; all must exist. Supply `file`, `base`, `edits` per entry. Extra, duplicate, null or incompatible fields fail.

- Copy `file` and `base` together from `read --json`, even for aliases. Keep `file` as JSON: string or native object (`{"Unix":[255]}` bytes, `{"Windows":[55296]}` UTF-16 units). Run from the same directory for relative paths.
- Numeric lines and `reference` require that entry’s observed `base` from the same read. `"current"` accepts fresh selectors, paths, anchors (endpoints only), boundaries and checks. A saved plan freezes even fresh lookups.
- Pass 0.10.0 tokens intact: `v1:` plus 64 hex digits for `base`, or a node number, dot and 64 lowercase hex digits for `reference`. All 64 digits must match. Line anchors still require exactly eight.
- `edits: []` adds a check. A file can still receive a move or edits from another entry. Binary files: `read --base-only --json`, checks only.

## Targets and operations

Each edit has one `target` and one `op`. Set `op.type` and supply `op.text` as a string, except for `delete` (no body), `move` and `scoped_regex` (below).

| `target` example | `op.type` |
| --- | --- |
| `{"lines":[8,15]}` or `{"anchors":["8:0123abcd","15:4567efab"]}` | `replace`, `delete`, `move`; `insert_before` or `insert_after` at one line |
| `{"boundary":"end"}` or `{"boundary":"start"}` | `insert` nonempty literal text; start precedes any BOM |
| `{"selector":{"kind":"function_definition","name":"fetch*"}}` or `{"reference":"R"}` | Code: `replace`, `delete`, `insert_before`, `insert_after`, `scoped_regex`, `move`. Settings: follow the selected entry’s rules below |
| `{"config_path":{"path":["servers",0,"port"]}}` | JSON/TOML: `replace`, `delete`, `append`, `replace_or_create` |

- Lines: 1-based, inclusive. Copy anchors from `read --show-anchors`. Repeat the endpoint for one line, e.g. `{"lines":[8,8]}`. When replacing or inserting lines, `""` supplies one blank line; a trailing LF, CRLF or CR adds one.
- A selector’s exact `kind` and `name` glob must match one node file-wide. For `target.reference`, copy the entire string (e.g. `12.22b4e41a`) and file `base` from `read --json` or an ambiguity error. Never target byte offsets. Code: `replace` with `""` removes the selected bytes; insertions require nonempty text.
- `{"type":"scoped_regex","pattern":"(old)","replacement":"${1}_new"}` replaces all matches in one code node. Use Rust regex syntax; `$$` inserts `$`. Unknown captures or zero matches reject the batch; empty replacement removes matches.

## Moves

`destination` indexes **this request’s** `files` from zero. Earlier requests never shift it. Supply it even within one file. The destination’s own `base` guards the gap.

- `gap`: `{"boundary":"start"}`, `{"boundary":"end"}`, or `before` / `after` around a single line or anchor, e.g. `{"before":{"lines":[5,5]}}`. Moved lines take destination line endings.
- Code only: node gaps by `selector` or `reference` (e.g. `{"after":{"reference":"R"}}`) and literal `prefix` / `suffix`. Move only the nonempty node’s bytes; indentation and line breaks outside it stay behind.

## Settings

- `path` is an array of literal keys and zero-based indices. `["editor.tabSize"]` is one key, `["editor","tabSize"]` two levels. `[]` selects the root. Duplicate ancestors can make a path ambiguous; inspect `path_ambiguous` and select by reference.
- Encode one JSON/TOML value as text: `"text":"30"` for a number, `"text":"\"30\""` for a string. Replace an assigned value or delete a member/element, not the root. `append` adds one value to an existing sequence, including a root array.
- Only `config_path` allows `replace_or_create`. Create mapping keys, never array slots. JSON creation needs one comment-free document or a blank file (optional BOM).
- TOML: new keys follow the section’s last assignment or empty header. With no root assignments, add root keys before the first header or at EOF if none. New sections go at EOF. Don’t create keys inside inline tables, through array indices or by redeclaring dotted tables. Append to `[[items]]` with an inline table without a trailing comment.

## Combining edits

Address originals throughout, in `--request`, `files`, then `edits` order. Overlapping rewrites conflict even on no-ops. Two insertions in the same gap or one inside or touching a rewrite conflict. A line replacement blocks insertions through the end of its last terminator (or EOF). Disjoint regex matches can compose. One conflict rejects the batch.

Exception: distinct key creations can share a gap or touch another key’s replacement or deletion. Identedit creates shared missing parents once. New JSON siblings follow first use; new TOML sections follow first direct assignment.

Conflicts: editing the same setting twice, replacing or deleting an ancestor of another edit, or creating a key as both a value and a parent. An array append can coexist with an element edit that doesn’t touch the append point.

## Failed patches

`read --from-diff PATCH [FILE] --json` accepts changes to one existing UTF-8 file. For quoted or non-Unicode paths, pass bare hunks with explicit `FILE`. For tabs, do the same or use `*** Update File:`. A tab ends the path in `---` / `+++` headers. Each `@@` hunk needs a `+` or `-` row. Prefix context (even blank) with a space. Consecutive `---` / `+++` body rows need numbered headers with counts.

Inspect each block’s context. Even for a single candidate, check that additions aren’t already present. Pair chosen `candidates[i].target` with that block’s entire `op` and the same read’s `file` and `base`. Don’t strip newlines or pick the first hit by default.
