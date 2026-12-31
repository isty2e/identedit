# JSON and TOML paths

This Bash example changes one JSON value by path. The brackets keep `sidecar.port` together as one key:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf '%s\n' '{"services":[{"sidecar.port":8080}]}' > "$work/app.json" &&
identedit read "$work/app.json" --config-path 'services[0]["sidecar.port"]' &&
identedit write "$work/app.json" --current --config-path 'services[0]["sidecar.port"]' \
  --replace --text 9090
```

Use `--base TOKEN` instead of `--current` to check the [eight-digit file checksum](plans.md#what-the-transaction-protects). To select a particular entry, use a [reference with its base](syntax.md#reuse-a-reference). Use `--replace` for an existing value. Use `--config-path` with `--replace-or-create` only if a missing key should be created: `editor.tabSize` can create a nested setting while leaving a literal `"editor.tabSize"` key untouched.

## List entries

- `read FILE --list` shows the members of a nonempty root mapping, otherwise the root itself if present. Collections show child counts.
- `--list --config-path P` lists direct children. Use `--config-path '[]'` to expand a root array.
- `--list --kind member --name 'port*'` searches decoded keys at all depths. Shell quotes don’t disable `--name` globbing. Other roles: `element`, `root`.
- `--lines 8` filters the chosen view. To include nested entries on line 8, use `--list --lines 8` with `--kind member` or `--kind element`.

## Path syntax

| CLI expression | JSON `config_path.path` | Meaning |
| --- | --- | --- |
| `service.retries` | `["service","retries"]` | Nested keys |
| `services[0]["sidecar.port"]` | `["services",0,"sidecar.port"]` | Literal dotted key in first item |
| `[0]` | `[0]` | First sequence item |
| `["0"]` | `["0"]` | Key named `0` |
| `[""]` | `[""]` | Empty string key |
| `[]` | `[]` | Document root |

Bare keys allow ASCII letters, digits, `_`, and `-`. Bracket and JSON-quote everything else (e.g. `root["quote\"key"]`), and quote the whole path in the shell. Missing or blank paths never select the root.

Every step must be unique: `a.y` fails in `{"a":{"x":1},"a":{"y":2}}` even if only one `a` has `y`. Run `read FILE --list --name y --context 0 --json`, inspect `path`, `path_ambiguous`, and source, then edit by reference. A member reference covers the entry, not just its key or value—use a line edit to rename a key.

## Rules

Supply **one encoded value** in the target format; the supplied value sets the type even when replacing a string.

| Wanted value | Bash/zsh flag | JSON request field |
| --- | --- | --- |
| Integer | `--text '2021'` | `"text":"2021"` |
| String of digits | `--text '"2021"'` | `"text":"\"2021\""` |
| Empty string | `--text '""'` | `"text":"\"\""` |
| String `a"b\c` | `--text '"a\"b\\c"'` | `"text":"\"a\\\"b\\\\c\""` |

`--text-file PATH` or `--text-file -` takes the raw encoded value directly (no outer shell quotes or extra JSON escaping). `--empty-text` and `"text":""` fail as empty values. For JSON null use `--text null` or `"text":"null"`.

- `--replace` (`replace`): replaces a member or element value (not a document root).
- `--delete` (`delete`): removes an entry and needed separators, with no body (not a document root).
- `--append` (`append`): adds one element to an existing sequence (nested collection counts as one; `'[]'` for a root sequence).
- `--replace-or-create` (`replace_or_create`): replaces an existing value. For a missing path, it creates mapping keys only. It never makes room by converting a scalar parent to a mapping or growing a sequence by index.

**JSON.** Replacements preserve the supplied spelling, escapes, number notation, and surrounding whitespace (trailing newlines can sit before a comma or closing delimiter). Missing-key creation requires a comment-free single document. New members follow the last member or `{` in an empty object; in an empty/whitespace-only file (optional BOM), creation starts a mapping at EOF while keeping existing bytes.

**TOML.** Replace assigned values, not table headers. Creation adds standard table parents—never keys inside inline tables, through array indices, or headers redefining dotted tables (e.g. `[server]` after `server.host = 'local'`). Append to `[[items]]` with an inline table like `{ name = "b" }` without a trailing comment (placed after the previous element's subtables). Deleting the last field leaves an explicit table header; delete `items[0]` to remove the table element.

- When replacing a value or appending to an ordinary array, a trailing comment (`9 # note`) may be followed only by spaces or tabs on that line. Identedit keeps that whitespace and rejects comments that would hide a comma, bracket or existing comment. Use a [line edit](lines.md) to edit existing comments.
- Existing TOML accepts mixed LF, CRLF, and bare CR (new values must still be valid TOML). Bringing a CR and LF together merges them into one ending; use line edits to keep blank lines.
- New keys go after the section's last assignment (or after an empty header). With no root assignments, a new root key precedes the first table header (or EOF). New table sections go at EOF. Keys are never sorted and comment ownership is never inferred—a new root key can separate a comment from the first header. Use a [line edit](lines.md) with `--base` for exact placement.

## Combining edits

Here the TOML table `a` spans two dotted assignments with `other` between them. This [request](../skills/identedit/references/requests.md) previews both edits without changing the file:

```bash
(
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'a.x = 1\nother = 3\na.y = 2\n' > settings.toml &&
identedit preview --request - <<'JSON'
{"version":1,"files":[{"file":"settings.toml","base":"current","edits":[
  {"target":{"config_path":{"path":["a"]}},"op":{"type":"delete"}},
  {"target":{"config_path":{"path":["other"]}},"op":{"type":"replace","text":"4"}}
]}]}
JSON
)
```

Deleting `a` removes both dotted assignments while leaving `other = 4`. Paths refer to the original file. Deleting `[0]` doesn’t shift the indices used by other edits, and you can’t target a key another edit is about to create.

New keys can share an insertion point or touch another key’s replacement or deletion. Creating `a.x` and `a.y` creates a missing `a` once. Creating both `a` and `a.x` fails: `a` can’t be both a supplied value and a new parent. Editing the same entry twice also fails. If you replace or delete a parent, you can’t edit anything inside it in the same batch.

Order follows `--request` arguments, then `files`, then `edits` (preserved across entries for the same file):

- **JSON:** new members append in order of first need (`a.x`, `b.z`, `a.y` → `a: {x, y}, b: {z}`). To reorder existing keys (e.g. putting `import` before `default` in `package.json` `exports`), replace the containing object or edit lines.
- **TOML:** `server.timeout` finishes `[server]` before a new `[log]` header even if `log.level` came first. New sections follow first direct assignment order (`a.sub.x`, `b.z`, `a.y`, `a.sub.q` → `[a.sub]` with `x, q`, then `[b]` with `z`, then `[a]` with `y`).

An array append can coexist with an element edit. In `[1,2,3]`, you can append `4` and delete `[0]` together. Deleting `[2]` instead touches the append point and conflicts.

Line edits, raw insertions, and moves also need separate gaps. In `[a]\nx = 1`, with or without a final line break, replacing `a.x` by path and adding `a.y` compose; replacing line 2 instead conflicts with that insertion. Raw edits cannot overwrite claimed commas or values. Format checks cover config edits together, not independent raw edits—check the final diff and [diagnostics](../skills/identedit/references/results.md#syntax-diagnostics).
