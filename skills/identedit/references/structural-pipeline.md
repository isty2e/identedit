# Symbols, references and code edits

Use an exact local or qualified `--symbol` for a unique function or method. Use `--kind` and `--name` together for a kind-specific glob. Use `--list` when you want to see every match instead of requiring one.

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'class A:\n    def process(self, data):\n        return data.strip()\n' > sample.py &&
identedit read sample.py --list --kind function_definition --name 'proc*' &&
identedit read sample.py --symbol A.process --context 1 --json > hit.json &&
jq . hit.json
```

`--list` accepts either filter alone, both or neither, plus repeatable `--exclude-kind`. Kinds match exactly. A glob applies to a named occurrence, not its qualified path. Quote the glob so the shell doesn’t expand it.

### Paging and context

A list reports `match_count` across the file before paging. A page with no hits and a positive count has matches elsewhere. A list hit appears on each page touched by its spans. A gap belongs to the next byte’s line, the last line at EOF, or the first page of an empty file.

In JSON, each `files` entry has `total` lines and a `nodes` array. Each hit has a `reference` and `windows`. Lists omit source (`windows: []`) unless you request `--context N` (including zero) or `--show-anchors`. A single lookup includes source by default and resolves across the file before paging. Even when the page hides all source, you still get its reference.

Context adds up to N lines on each side, clipped to `--lines` if supplied. Each window uses [original coordinates](line-editing.md#read-a-page). Boundaries can include source outside the selected span. A nonempty code hit also gives `covering_lines`, the inclusive range touched by the **full** node. Gaps and configuration entries omit it. Two functions on one line can share that range but have different references.

## Reuse a reference

For the single lookup above, copy the whole `.reference` and its file’s `base`. The base covers the resolved path and every byte. The reference includes `subject`, `identity` and ordered half-open byte `spans`. Never turn a displayed window, line number or name into a reference.

```bash
base=$(jq -er '.files[0].base' hit.json) &&
jq -e '.files[0].nodes[0].reference' hit.json > method.json &&
identedit read sample.py --base "$base" --reference method.json &&
identedit preview sample.py --base "$base" --reference method.json \
  --scoped-regex '\bdata\b' --text item
```

`--reference -` reads the object from stdin. In a request, put that object in `target.reference` with the observed token in the file entry’s `base`. Neither accepts `current` for a reference.

For `ambiguous_target` on a symbol or kind/name pair, use `error.file` and `error.base`. `error.candidates` gives up to 16 headers with references but no windows. `error.candidate_summary` counts `total` and `omitted`. Inspect candidates under that base. If the right one is missing, run `read FILE --base TOKEN --list` without paging. Look at the context before choosing. Ambiguity during config path traversal may have no complete candidate at all.

### Looking up a configuration path

Use `--config-path` on JSON and TOML. `--list --kind member --name 'port*'` instead finds matching keys across the file. Other roles are `element` and `root`. Only members can have names. A reference identifies the entry, not a raw key token. A TOML table can have one span per contributing declaration with unrelated entries between them. Keep **all** spans even on a partial page. See [paths and duplicate keys](config-path-patching.md#path-syntax).

For YAML, use `identedit read app.yaml --list --context 0 --json` to find a syntax node, then [reuse its reference](#reuse-a-reference) with the observed base. You can also [edit lines](line-editing.md). These edits change the selected text without resolving YAML paths or aliases.

## Editing a code node

To write the example change after inspecting the preview, use the same base and reference:

```bash
identedit write sample.py --base "$base" --reference method.json \
  --scoped-regex '\bdata\b' --text item
```

This changes both `data` occurrences in `A.process`. It also matches comments and strings within the selected bytes. It isn’t a semantic rename. To look up a target afresh, use `--current --symbol A.process` or `--current --kind function_definition --name 'proc*'` instead of a reference.

- `--scoped-regex` uses Rust regex syntax. In single-quoted replacement text, `$1` or `$name` expands a group, `${1}_new` separates a group from a suffix and `$$` inserts a literal dollar. A defined but unmatched group expands to empty. Invalid patterns, unknown captures and zero matches reject the whole batch. Use `--empty-text` to remove matches.
- `--replace` and `--delete` affect exactly the selected bytes. `--insert-before` and `--insert-after` require nonempty text at the node edges. No indentation, separators or final line breaks are inferred. In the sample above a replacement should start at `def` because the first four spaces precede the method. Include eight spaces before `return`. A trailing newline in a replacement file can add a blank line before the retained source newline.
- If the original doesn’t parse, repair it with a line edit first. If the [filename has no parser](languages.md), use lines instead of a node. Check [proposed syntax](protocol.md#syntax-diagnostics) and placement separately. Even a clean parse can put a method outside its class.

## Moving a code fragment

A code move cuts **only** the selected nonempty span and inserts those literal bytes. Indentation, decorators, comments and newlines outside the span stay behind. Use a [line move](line-editing.md#moving-whole-lines) if you want whole rows and destination line endings instead.

`--move-before LINE` or `--move-after LINE` takes one original line number with `--base`, or an anchor with either binding. A line starts before indentation and ends after its terminator, if any. After an unterminated line, the fragment would join directly to the preceding text.

For another file, a file edge, a code-node gap or literal affixes, use `--request`. You can move code to a line or file edge even in `notes.txt`. Locating a destination **node** requires a parser and a valid original in that file. The destination’s [syntax check](protocol.md#syntax-diagnostics) covers the result and can be unavailable.

This example moves `f` before `g` and adds one LF. Both files already exist when the edit starts.

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'def f(): pass\n' > a.py &&
printf 'def g(): pass\n' > b.py &&
identedit write --request - <<'JSON'
{"version":1,"files":[
  {"file":"a.py","base":"current","edits":[
    {"target":{"symbol":"f"},"op":{"type":"move","destination":1,
      "gap":{"before":{"symbol":"g"}},"suffix":"\n"}}
  ]},
  {"file":"b.py","base":"current","edits":[]}
]}
JSON
```

`a.py` retains one blank line. `b.py` contains `f` then `g` on separate lines. `destination: 1` means the second entry of **this request**, even when combining requests. It supplies its own base and receives an edit despite `edits: []`.

`prefix` and `suffix` default to `""`. A node gap is the exact start or end byte, which can precede the line break. Both the cut and the insertion must be conflict-free. Replacing all of `g` in the same batch would touch the insertion gap and reject both edits.
