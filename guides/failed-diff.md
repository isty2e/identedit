# Find locations after a patch fails

`identedit read --from-diff PATH [FILE]` finds candidate locations without choosing an edit or writing targets. Add `--json` to reuse results.

## Diff input

Use `-` for stdin or `./-` for a file named `-`. Supply `FILE` for bare hunks; otherwise a unified header pair or `*** Update File:` names the file.

All sections and any explicit `FILE` must name one existing UTF-8 file. Diff headers carry literal text, not [JSON path objects](../skills/identedit/references/requests.md#files-and-versions)—for non-Unicode names, pass bare hunks with explicit `FILE`. Malformed/unsupported sections, file creation, deletion, and renames reject the whole diff.

- Resolve relative paths from the current directory (run from repo root for Git paths). Identical paths and paired `a/`/`b/` prefixes work in either order. For quoted paths or other prefixes (`i/`, `w/`), confirm the diff updates one file, then pass only its `@@` hunks with explicit `FILE`.
- Tabs end paths in `---`/`+++` headers (timestamps after one tab are ignored; a second tab fails). For filenames containing tabs, use `*** Update File:` or bare hunks with explicit `FILE`.
- Each section needs a hunk. Start each hunk with `@@` and include a `+` or `-` row. A context-only hunk invalidates the whole diff. Unnumbered `@@`, `@@ ... @@` and `@@ - name: build @@` are equivalent. Labels never supply context.
- If a header starts with a signed number or a pair of range fields, supply a full numbered header like `@@ -5,2 +8,3 @@`. An omitted count means one. Drop range-like labels to use `@@`.
- For consecutive `--- old` and `+++ new` body rows, use a numbered hunk. `@@ -1 +1 @@` makes them replace `-- old` with `++ new`. After both counts run out, the pair starts another section. Without counts the pair is rejected.
- Of the `***` directives, only `*** Update File:` introduces a file section. To add a literal `*** Delete File: g`, write `+*** Delete File: g`.
- Omit commit messages and file mode changes. Don’t stack labels above one body. Prefix unchanged lines (including blank ones) with a space. A bare blank line counts as context only while both counts allow. Remove extra blank lines rather than increasing the counts: added context can change the matches. Errors count lines from the start of the diff, including headers.
- The reader ignores one leading UTF-8 BOM on the diff, but keeps BOMs in rows. LF and CRLF records work. If the final LF was stripped, the remaining CR still ends the record. `\ No newline at end of file` can be in any language. Use it once after shared final context or after each side’s last row.

## Interpret candidates

Each run of changes between unchanged lines is one block. Identical replacements or line-ending-only changes reject the whole diff. Target files supply line endings for content changes.

Starting line numbers are ignored when searching, though row counts are checked. All matches appear in source order (hunk/block indices are 0-based; line numbers are 1-based).

- **Replacements/deletions:** removed lines must match exactly. `context` is `matches` (all adjacent context agrees), `differs` (some missing/different), or `none` (no context supplied).
- **Insertions:** unchanged lines immediately before and after must meet at the same gap. Full context is checked, at most two lines per side are shown. Even with one match, verify the lines are not already present.
- **No match:** `op` is absent and `reason` is `not_found` (pattern absent) or `no_context` (insertion lacked context, even in an empty file).

Spaces and tabs count. Text shows a leading BOM as `[BOM]`. Inserting before it moves the mark away from the start. In JSON, every block keeps `removed` and `added` (`[]` = no lines, `[""]` = one blank line).

## Choose a location

Run both examples in the same Bash session with `jq`. Stop on failure. The first command sequence finds two possible locations, before lines 1 and 3. Inspect the context of every block, even if there’s only one match.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf 'tag\r\nx\r\ntag\r\n' > "$work/f" &&
printf '@@\n+new\n tag\n' |
  identedit read --from-diff - "$work/f" --json > "$work/hits.json" &&
  jq -e '.files[0].changes' "$work/hits.json"
```

Pair the chosen candidate's `target` (here the second `tag`, index `1`) with the block's full JSON `op` (never shell command substitution, which strips trailing newlines) and the same read's `file` and `base`:

```bash
jq -e '.files[0] | .changes[0] as $change |
  {version:1, files: [{file, base, edits: [
    {target: $change.candidates[1].target, op: $change.op}
  ]}]}' "$work/hits.json" > "$work/request.json" &&
identedit preview --request "$work/request.json" --diff --color never
```

The preview adds `new` between `x` and the second `tag`, keeps CRLF and leaves the file untouched. Each bare `+` in an insertion adds one blank line; the file supplies [line endings](lines.md#insertions). Combine related edits in one [request](../skills/identedit/references/requests.md). If `base` goes stale, re-run discovery and review the new locations.
