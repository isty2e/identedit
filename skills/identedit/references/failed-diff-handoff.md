# Failed Diff Handoff

Use failed-diff handoff after a direct unified patch fails because its context no longer identifies one location.

## Guarded discovery (development builds only)

In a checkout, use `guarded read --from-diff PATH [FILE]` instead of `--mode`.
Use `-` for stdin or `./-` for a diff file named `-`. Supply `FILE` for bare hunks. A unified header pair or `*** Update File:` can name the file instead.

All sections and any explicit `FILE` must name the same existing UTF-8 file. A malformed or unsupported section invalidates the whole diff. The reader rejects file creation, deletion and renames.
Resolve relative paths from the current directory. For repository-relative Git paths, run from the repository root. The reader recognizes identical paths and Git's paired `a/` and `b/` prefixes in either order.
If the paths are quoted or use other prefixes such as `i/` and `w/`, first check that the diff updates one file. Then pass only its `@@` hunks and name `FILE` explicitly.

Each file section needs at least one hunk. Start every hunk with `@@` and include at least one addition or removal. A hunk with only context invalidates the whole diff. Check for a missing `+` or `-` before retrying.

For an unnumbered hunk, `@@`, `@@ ... @@` and `@@ - name: build @@` all mean the same thing. The label never supplies context.
If the header starts with a signed number or a pair of range fields, the reader requires a full numbered header such as `@@ -5,2 +8,3 @@`. An omitted count means one. If a label looks like a range, drop the label and use `@@`.

Use a numbered hunk when `--- old` and `+++ new` appear on consecutive lines in the body. With `@@ -1 +1 @@`, those rows replace `-- old` with `++ new`. Once both counts run out, such a pair starts the next file section. Without counts the reader rejects the pair, even at the end of the diff.

A line starting with `***` is a patch directive. Only `*** Update File:` can introduce a file section. To add the literal line `*** Delete File: g`, write `+*** Delete File: g`.

Unlike the 0.9.0 commands, the reader checks the whole input. Omit the commit message from `git show` output and supply only content changes, without file mode changes. Do not stack labels above one body.
Prefix unchanged lines with a space, including blank lines. A bare blank line counts as context only when both hunk counts still have room for it. Remove extra blank lines rather than increasing the counts: extra context can change the matches.

For a missing row prefix, the error gives the line in the diff, counting the wrapper and file headers.

The reader ignores one optional UTF-8 byte order mark (BOM) at the start of the diff and preserves any BOM in the rows. It accepts LF and CRLF records. If a shell strips the final LF, the remaining CR still ends the record.
The message in `\ No newline at end of file` can be in any language. The marker must follow the last row on both sides, either once after shared context or separately after each side's last row.

Each run of changes between unchanged lines is a separate block. If any block repeats the same lines or changes only their endings, the reader rejects the whole diff. For content changes the target file supplies the line endings.

The reader checks the row counts but ignores the starting line numbers when searching. It lists all matches in the same original file in source order without writing a file or choosing an edit.
Hunk and block indices start at zero. Line numbers start at one.

- For replacements and deletions, all removed lines must match exactly. Check `context`: `matches` means all adjacent context agrees, `differs` means some is missing or different, and `none` means the diff supplied none.
- For insertions, all unchanged lines immediately before and after the addition must meet at the same gap. The reader checks the full context you supply but shows at most two lines on each side. Even with one match, check whether the new lines are already there.
- Without a match, the block has no `op`. Its `reason` is `not_found` if the pattern was absent or `no_context` if an insertion supplied no context, even in an empty file.

Spaces and tabs count. Text output shows a leading BOM as `[BOM]`. An insertion before that line moves the mark away from the start.
In `--json` output, every block keeps both `removed` and `added`, even without a match. An empty array `[]` means no lines, while `[""]` means one blank line.
Use the JSON to copy a selected location. This Bash example needs `jq`:

```bash
work=$(mktemp -d)
printf 'tag\r\nx\r\ntag\r\n' > "$work/f"
printf '@@\n+new\n tag\n' |
  cargo run --quiet --features guarded -- guarded read --from-diff - "$work/f" --json > "$work/hits.json" &&
  jq '.files[0].changes' "$work/hits.json"
```

The block offers `insert_before` at lines 1 and 3. Suppose you want `new` between `x` and the second `tag`.
Pair the second candidate's `target` with the block's `op`. Keep `file` and `base` from that same read.
Copy the whole `op` as JSON. Shell command substitution strips trailing line breaks, which can change the number of blank lines.

```bash
jq '.files[0] | .changes[0] as $change |
  {version: 1, files: [{file, base, edits: [
    {target: $change.candidates[1].target, op: $change.op}
  ]}]}' "$work/hits.json" |
  cargo run --quiet --features guarded -- guarded plan --request - -o "$work/change.plan" &&
  cargo run --quiet --features guarded -- guarded preview "$work/change.plan" --diff --color never
```

The preview adds `new` before line 3 and keeps CRLF. The source stays untouched.
Each bare `+` in an insertion adds one blank line. The file supplies the [line endings](line-editing.md#guarded-insertions).
Submit related choices in one [request](protocol.md#guarded-line-requests-development-builds-only) so the planner checks for conflicts.
If the base is stale, repeat discovery and review the new locations.

## Installed 0.9.0 commands

### Preview

```bash
identedit patch --from-diff /tmp/failed.diff src/example.py > /tmp/handoff.json
```

Use `-` to read the diff from stdin:

```bash
cat /tmp/failed.diff |
  identedit patch --from-diff - src/example.py > /tmp/handoff.json
```

`edit --from-diff` is an equivalent discovery entry point and returns the same JSON. Both commands are preview-only and never write files.

`FILE` may be omitted when a one-file unified diff header or `*** Update File: ...` wrapper identifies it. If both are present, they must resolve to the same existing file.

### Accepted Input

- One-file numbered or unnumbered unified diff hunks.
- Git-style `--- a/path` and `+++ b/path` headers.
- `apply_patch` `*** Update File: path` wrappers.
- Bare `@@` hunks when `FILE` is explicit.
- `-` as the diff path for stdin.

The prototype rejects:

- Multi-file diffs.
- File creation, deletion, or rename diffs.
- Quoted diff paths.
- Malformed hunk counts or body lines.
- Final-newline-only changes.
- Ordinary target, operation, text-source, or patch execution flags mixed with `--from-diff`.

### Response

```json
{
  "mode": "failed_diff_handoff",
  "file": "src/example.py",
  "preview_only": true,
  "changes": [
    {
      "change_index": 0,
      "source_hunk_index": 0,
      "block_index": 0,
      "status": "unique",
      "old_line_count": 1,
      "new_line_count": 1,
      "candidates": [
        {
          "candidate_index": 0,
          "target": {
            "type": "line",
            "anchor": "12:01234567"
          },
          "op": {
            "type": "replace",
            "new_text": "new value"
          },
          "preview": {
            "before": [],
            "matched": [
              {
                "line": 12,
                "content": "old value"
              }
            ],
            "matched_lines_omitted": 0,
            "after": []
          }
        }
      ]
    }
  ],
  "summary": {
    "source_hunks": 1,
    "changes": 1,
    "unique": 1,
    "ambiguous": 0,
    "missing": 0,
    "candidates": 1
  }
}
```

Status meanings:

- `unique`: exactly one byte-exact logical-line candidate.
- `ambiguous`: multiple exact candidates; all are returned in deterministic source order.
- `missing`: no exact candidate; refresh the source or rebuild the diff.

No status causes an implicit write. `ambiguous` is not an error because the response exists to preserve and expose ambiguity.

### Explicit Apply

Only promote a candidate after inspecting its preview. For a response with one unique changed block:

```bash
jq '{
  command: "patch",
  file,
  target: .changes[0].candidates[0].target,
  op: .changes[0].candidates[0].op
}' /tmp/handoff.json |
  identedit patch --json
```

For an ambiguous changed block, inspect every `candidate.preview`, select the intended candidate explicitly, and use its `target` and `op`. Do not select candidate zero by convention.

Handoff candidates are discovery results. To apply several selected edits as a transaction, compile them into one changeset with `edit --json`.
