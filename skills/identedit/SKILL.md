---
name: identedit
description: "Use for version-checked edits, batches within or across files, JSON/TOML paths, code or line moves, or ambiguous targets (including failed patches). Prefer direct edits for trivial fixes and full rewrites, ast-grep for pattern-wide rewrites, filesystem tools for renames."
---

# Identedit

`write` commits now; `preview` checks without saving. Text by default. For scripts or committed versions (`file_effects[].result_base`), request `--json` up front. Never repeat a write for JSON. Unsure of flags? `identedit COMMAND --help`. If the commands differ, check `identedit --version` and use the skill from that release.

## Edit existing files

Check line 2. Replace A with the whole token after `base=`. This build prints eight hex digits. Different versions can share a short checksum. Pass 0.10.0 `v1:` bases and long node references intact to check all 64 digits.

```sh
identedit read client.py --lines 1-8
identedit write client.py --base A --lines 2 --replace --text '    return 30'
```

Or batch the line and a setting. Use original positions and each file’s own base (A, B in order).

```sh
identedit read client.py settings.json --lines 1-8
identedit write --request - <<'JSON'
{"version":1,"files":[
  {"file":"client.py","base":"A","edits":[{"target":{"lines":[2,2]},"op":{"type":"replace","text":"    return 30"}}]},
  {"file":"settings.json","base":"B","edits":[{"target":{"config_path":{"path":["server","timeout"]}},"op":{"type":"replace","text":"30"}}]}
]}
JSON
```

`--current` looks up the target afresh. With `--anchors` it checks only the endpoints. Never bypass a stale base: read and choose again. A new base doesn’t update old coordinates.

Multiline: `--text="$body"` or `--text-file PATH` (`-` for stdin). When replacing or inserting lines, a final newline adds a blank line. Unlike a here-doc, `printf '%s' "$body"` adds no newline of its own. Don’t pipe a generator into `write`: it can fail after sending partial text. Pass a file only after generation succeeds.

For other batches and cross-file moves, see [requests](references/requests.md).

## Choose a target

- Lines: `--lines 8-12` includes both ends. Numeric edits require `--base`.
- JSON/TOML: `--config-path server.timeout --replace --text 30` writes a number; `--text '"30"'` a string. `'["editor.tabSize"]'` targets one key, `editor.tabSize` nested keys. `--replace-or-create` only if creation is intended. YAML: use nodes or lines.
- Code: `read FILE --list --lines N --context 0 --json`. Inspect source and ranges. Copy `base` and `reference` as `--base B --ref R` (R looks like `12.22b4e41a`). Ambiguous `--kind K --name GLOB`? Use the error’s base and candidate refs. If unsure or the base changed, inspect `read FILE --base B --lines L-M` first.
  - `--name` and `selector.name` are globs even in quotes: `[Symbol.iterator]` can select `t`. Any matching name selects the whole node, not necessarily a definition (Dart: sometimes just a signature). Names can be absent (Elixir, C/C++). `.h` prefers C++ if both parse. For unsupported syntax (e.g. Haskell Arrows), inspect numbered lines.
  - Nodes can exclude decorators, `export` and indentation. No separators or indentation inferred. If spaces precede `def`, start at `def`; indent later lines fully. Use whole lines to move surrounding text too.
  - `--scoped-regex` includes comments and strings. Quote replacements like `'${1}_new'`; unmatched groups expand to empty.
- [Failed patch](references/requests.md#failed-patches): `read --from-diff PATCH FILE --json`. Check each block’s context and whether additions already exist, even for one hit. Pair chosen `target` with its block’s `op` and the same read’s `file` and `base`.

## Review and recover

`write` after `preview` rereads inputs, including `--text-file`. To freeze edits, `plan --preview -o PLAN`, review, then `apply PLAN --expect DIGEST` with the full 64-digit `plan_digest` from that successful save. Use new private plan paths.

For undo add `--save-inverse UNDO` to `write` or `apply`. Take D from `inverse:` (`inverse.plan_digest` in JSON), not the applied plan: `preview --plan UNDO --expect D`, review, then `apply UNDO --expect D` only if intended.

Check exit status, diff and diagnostics. `--no-diff` hides all diffs; review separately first. Line edits alone skip syntax checks. Findings and unavailable checks don’t block commits. Unavailable doesn’t mean clean. Run relevant project checks.

Check exit status before parsing [JSON results](references/results.md). Branch on `error.type`. Failed save or commit, exit 3, interruption or missing receipt? [Inspect files and plans](references/results.md#recovery). Never auto-retry or auto-undo.
