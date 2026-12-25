# JSON and TOML paths

Use `--config-path` to edit one setting without replacing its surrounding block. This Bash example changes the literal key `sidecar.port` in the first service:

```bash
work=$(mktemp -d) &&
printf '%s\n' '{"services":[{"sidecar.port":8080}]}' > "$work/app.json" &&
identedit read "$work/app.json" --config-path 'services[0]["sidecar.port"]' &&
identedit write "$work/app.json" --current --config-path 'services[0]["sidecar.port"]' \
  --replace --text 9090
```

`--current` deliberately looks up the path again. Use `--base TOKEN` from the read if you require that version. Use a [reference with its observed base](structural-pipeline.md#reuse-a-reference) to reuse a specific entry. `--kind member --name GLOB` matches a pattern against decoded keys. Shell quotes don’t make the pattern literal. Only a path permits creation.

`read FILE --list` shows the top level, with child counts for mappings and sequences. `--list --config-path P` lists direct children. For a root array use `--list --config-path '[]'`. A kind or name filter searches every depth instead.

If a search led you to line 8, `read FILE --list --lines 8` still shows only top-level entries touching that line. Use `read FILE --list --kind member --lines 8` to see nested keys and their paths, or `--kind element` for array items.

## Path syntax

| CLI expression | JSON `config_path.path` | Meaning |
| --- | --- | --- |
| `service.retries` | `["service","retries"]` | Nested keys |
| `services[0]["sidecar.port"]` | `["services",0,"sidecar.port"]` | Literal dotted key in the first item |
| `[0]` | `[0]` | First sequence item |
| `["0"]` | `["0"]` | Key named `0` |
| `[""]` | `[""]` | Empty string key |
| `[]` | `[]` | Document root |

Bare keys use ASCII letters, digits, `_` and `-`. For other characters use a bracketed JSON string, e.g. `root["quote\"key"]`. Quote the whole path in the shell. A missing or blank expression doesn’t select the root.

Each step must be unique. In `{"a":{"x":1},"a":{"y":2}}`, `a.y` fails even though only one `a` has a `y`. Run `read FILE --list --name y --context 0 --json`. Check the full `path`, `path_ambiguous` and source before choosing a reference. An ambiguous path can still have a unique reference. A member reference identifies the entry, not its key or just its value. Use a raw line edit to rename a key.

## Rules

Supply **one encoded value** in the target format via `--text` or `--text-file`. In JSON requests `op.text` is a string containing that encoding. For example, `--text '""'` supplies an empty quoted string; `--empty-text` supplies no value and fails. Write `null` explicitly where supported.

- `--replace` (`replace`) changes the value of a mapping member or sequence element. `--delete` (`delete`) removes the whole entry and needed separators, with no body. Neither acts on a document root.
- `--append` (`append`) adds one element to an existing sequence. A nested collection counts as one value. Use `--config-path '[]'` for a root sequence.
- `--replace-or-create` (`replace_or_create`) replaces on a match. Otherwise it adds missing keys under a supported mapping. It never invents sequence elements, grows an array by index or turns a scalar into a mapping.

**JSON.** A replacement preserves the supplied spelling, including escapes, number notation and surrounding whitespace. A file’s trailing newline can land before a comma or closing delimiter. Missing-key creation requires a comment-free single document. A new member goes after the last member or immediately after `{` in an empty object. In an empty or whitespace-only file with an optional BOM, creation starts a mapping at EOF without discarding existing bytes.

**TOML.** Replace an assigned value, not a table header. Creation can add standard table parents, not keys inside inline tables or through array indices. It won’t add a header that redefines a table, such as `[server]` after `server.host = 'local'`. To append to `[[items]]`, supply an inline table like `{ name = "b" }` without a trailing comment. The new table starts after the previous element’s subtables. Deleting the last field leaves an explicit table header; delete `items[0]` to remove the table element itself.

A TOML value can include a trailing comment, as in `9 # note`. When replacing a value or appending to an ordinary array, only spaces or tabs may follow the new comment on that line. Identedit keeps them. It rejects the edit if the comment would hide a comma, a closing bracket or an existing comment. To change an existing comment too, use [a line edit](line-editing.md).

Identedit recognizes LF, CRLF and bare CR in existing TOML files, even when mixed. The value you supply must still be valid TOML. If a configuration edit brings a CR and an LF together, they form one line ending. Use [line edits](line-editing.md) to preserve blank lines.

New TOML keys go on the line after the section’s last assignment, or after its header if it has no assignments. If the file has no root assignments, a new root key goes before the first table header or at the end of the file if there are no tables. New table sections go at the end of the file.

Creation preserves existing bytes but doesn’t sort new keys or decide which key a comment describes. A new root key can separate a comment from the first table header. For exact placement, read the file and use [a line edit](line-editing.md) with its `--base` token.

## Combining edits

In this [request](protocol.md#requests), the implicit TOML table `a` spans two assignments separated by an unrelated one. Preview shows that deleting `a` and replacing `other` leaves just `other = 4`:

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'a.x = 1\nother = 3\na.y = 2\n' > settings.toml &&
identedit preview --request - <<'JSON'
{"version":1,"files":[{"file":"settings.toml","base":"current","edits":[
  {"target":{"config_path":{"path":["a"]}},"op":{"type":"delete"}},
  {"target":{"config_path":{"path":["other"]}},"op":{"type":"replace","text":"4"}}
]}]}
JSON
```

All paths address the original. Deleting `[0]` doesn’t renumber later targets. You can’t edit a newly created key or create the same missing parent twice in one batch. If later edits need the earlier result, commit first and read again.

You can create `[0].aliases` and `[1].aliases` together in a JSON array of objects, or add `dependencies.serde` while changing `package.version` by path or line in `Cargo.toml`.

Two insertions at the same position conflict. That rules out adding two members to the same JSON object or two assignments to the same TOML section in one batch. An insertion also conflicts if it falls inside another edit or at either end, even if that edit leaves the text unchanged.

- **JSON:** In `{"a":1,"b":2}`, you can add `c` and replace `a` together. Replacing `b` instead conflicts because the new member starts exactly where `2` ends.
- **TOML:** In `[a]\nx = 1\n`, you can replace `a.x` by path and add `a.y` together. The newline separates the value from the insertion. Replacing all of line 2 includes that newline, so the edits conflict. If the file ends immediately after `1`, even the path edit conflicts.

Sibling deletions can share separator removal, but a raw edit can’t overwrite a claimed comma or value.

The format checks cover the configuration edits together, not independent raw edits. Inspect the final diff and [diagnostics](protocol.md#syntax-diagnostics), especially if placement depends on comments or formatting.
