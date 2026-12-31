# Syntax nodes, references, and code edits

Start with numbered lines. To inspect grammar kinds near line 8, run `identedit read FILE --list --lines 8`. On [supported code](languages.md), `--list` requires `--lines`, `--kind`, or `--name` (`--lines 1-` requests the full tree).

`--kind` matches exactly; repeat `--exclude-kind KIND` to omit kinds. `--name` and JSON `selector.name` match a glob against **any** of a node's grammar `name` fields. A name can denote a use, not a definition. Identedit does not search source text or build qualified names.

- For `from legacy import load, save`, `--kind import_from_statement --name save` selects the **entire import** (deleting it removes `load` too). Even `--name '*'` counts that statement once. An alias like `save as s` is a single name field, not two.
- **Displayed names can act as globs even in shell quotes.** In JS with `[Symbol.iterator]()` and `t()`, `--kind method_definition --name '[Symbol.iterator]'` selects `t`: brackets match a single character in the set. Reuse the observed `reference`, or escape literals (`'[[]Symbol.iterator[]]'`, `[?]`, `[*]`).

## Find a method

Both classes below have a `process` method. Without `--list`, the kind and name must match uniquely across the file. List both methods and inspect their source. Use Bash and `jq` for the examples. Run each sequence in one shell and stop on failure.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'class A:\n    def process(self, data): return data\nclass B:\n    def process(self, data):\n        return data.strip()\n' > sample.py &&
identedit read sample.py --list --kind function_definition --name 'proc*' --context 1 --json > hit.json &&
jq '.files[0] | {match_count, displayed_count, nodes, windows}' hit.json
```

### Paging and context

`match_count` counts matches across the view before paging; `displayed_count` counts returned rows. `--lines 4-5` narrows display, not uniqueness. A hit appears on every page its spans touch (gaps belong to the next byte's line, the final line at EOF, or page 1 of an empty file).

`4:4..5:27` means line 4 byte 4 (inclusive) through line 5 byte 27 (exclusive); lines are 1-based, byte offsets 0-based. JSON `first_range` marks the first span even when only a later span is paged; text shows the first range and the number of additional spans. In JSON, nonempty code hits also include `covering_lines` (inclusive whole lines touched; two nodes can share them).

Each file has one `base`, `total` line count, `nodes` and shared `windows`. A single lookup shows source by default. Lists need `--context N` (including `0`) or `--show-anchors` to show it. Context adds up to N lines each side, clipped to the page. Overlapping windows show each line once. `partial` and `off_page` describe visibility, not a smaller selection or a failed lookup.

## Reuse a reference

Pass `--json` to get each hit’s `reference` (for example, `12.22b4e41a`) and the file’s eight-digit hex `base`. Copy the reference exactly. The number is the node’s position in the full traversal, not its row on the page. The suffix is a separate checksum computed using the full file version. `subject.type` is `syntax` or `config`.

Lists and ambiguous kind/name candidates give `span_count` instead of `spans`. A single lookup (`identedit read FILE --base B --ref R --json`) gives every span, even on a partial page. Ranges use absolute byte offsets `[start, end)` in source order. Never pass them back as a target.

For `B.process`, use the hit on lines 4–5 from `hit.json`. Read its exact spans and preview a change to both occurrences of `data`:

```bash
base=$(jq -er '.files[0].base' hit.json) &&
ref=$(jq -er '.files[0].nodes[] | select(.covering_lines == [4,5]) | .reference' hit.json) &&
identedit read sample.py --base "$base" --ref "$ref" --json &&
identedit preview sample.py --base "$base" --ref "$ref" \
  --scoped-regex '\bdata\b' --text item
```

`--ref` keeps stdin free for `--text-file -`. In JSON requests, copy `reference` to `target.reference` under that entry's `base` (a move's gap reference needs the destination entry's `base`). Never pair a reference with `--current` or a different base.

### Choose a candidate

Text ambiguity errors print `base=B` once and `ref=R` beside up to 16 candidates; JSON puts them in `error.base` and `error.candidates[].reference`. Replace `--kind`/`--name` (and drop `--current`) with `--base B --ref R`, copying only the values after `=`.

If `error.base` differs from an earlier read, do not trust old line numbers: run `identedit read sample.py --base B --lines 3-4` (or the relevant range) first. On the same line, compare byte offsets. Even `--context 0` on a list can print entire method bodies. If candidates were omitted, run `read FILE --base B --list --kind K --name GLOB --json` without paging. Duplicate config ancestors can leave no complete candidate or base.

## Editing a code node

If the preview changes only `B.process` as intended, commit on the same base:

```bash
identedit write sample.py --base "$base" --ref "$ref" \
  --scoped-regex '\bdata\b' --text item
```

- `--scoped-regex` matches the selected UTF-8 text, including comments and strings. It uses Rust regex syntax, not semantic rename rules. In single-quoted replacement text, `$1` or `$name` expands a capture, `${1}_new` separates a suffix and `$$` inserts `$`. Unmatched declared groups expand to empty. Invalid patterns, unknown captures and zero matches reject the batch. `--empty-text` deletes matches.
- `--replace` and `--delete` affect only selected bytes. `--insert-before` and `--insert-after` require nonempty text at node edges. No indentation, separators or trailing breaks are inferred. Here the first four spaces precede `def`: start a replacement at `def` and indent `return` by eight spaces. A trailing newline in `--text-file` can add a blank line before the retained newline.
- If the original fails to parse, repair it with a [line edit](lines.md) first. Use lines for files without a parser. Check [diagnostics](../skills/identedit/references/results.md#syntax-diagnostics) and placement separately. A clean parse can still put a method outside its class.

### C and C++ functions without names

Even a named function like `process_data` can lack a grammar `name` on `function_definition`. Inspect the functions rather than assuming a `--name` miss means the function is absent:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'void first(void) {}\nvoid process_data(void) {}\n' > a.c &&
identedit read a.c --list --kind function_definition --context 0 --json > functions.json &&
jq '.files[0] | {nodes, windows}' functions.json
```

After confirming only the second function occupies line 2, replace just its span:

```bash
b=$(jq -er '.files[0].base' functions.json) &&
r=$(jq -er '.files[0].nodes[] | select(.covering_lines == [2,2]) | .reference' functions.json) &&
identedit write a.c --base "$b" --ref "$r" --replace --text 'void next(void) {}'
```

## Moving a code fragment

A code move cuts only the selected nonempty span. Everything outside it stays behind. In `export function View() {}`, the inner function excludes `export `. On a decorated Python method, `function_definition` starts at `def` (or `async`), but `decorated_definition` starts at the first `@`. Neither takes preceding indentation. For whole rows, including decorators or comments you want to keep with the function, use a [line move](lines.md#moving-whole-lines).

`--move-before LINE` or `--move-after LINE` takes one original line number with `--base`, or an anchor with either binding. A line starts before indentation and ends after its terminator, if any. A fragment inserted after an unterminated line joins directly to the preceding text.

Use `--request` for cross-file moves, file edges, node gaps or literal `prefix` and `suffix` (default `""`). Code can move to a line or file edge even in `notes.txt`. A destination **node** requires a parser and valid original. The [syntax check](../skills/identedit/references/results.md#syntax-diagnostics) covers both files and can be unavailable.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'def f(): pass\n' > a.py &&
printf 'def g(): pass\n' > b.py &&
identedit write --request - <<'JSON'
{"version":1,"files":[
  {"file":"a.py","base":"current","edits":[
    {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"move","destination":1,
      "gap":{"before":{"selector":{"kind":"function_definition","name":"g"}}},"suffix":"\n"}}
  ]},
  {"file":"b.py","base":"current","edits":[]}
]}
JSON
```

`a.py` retains one blank line. `b.py` contains `f` then `g` on separate lines. [`destination: 1`](../skills/identedit/references/requests.md#moves) means the second file in this request, even when combining requests. It receives the insertion despite `edits: []`. Node gaps are exact start/end bytes (possibly before the line break). Replacing all of `g` in the same batch conflicts with the gap.

## Looking up configuration

For JSON and TOML, [list entries](config.md#list-entries) or [select a path](config.md#path-syntax). One TOML table can span assignments separated by unrelated keys. For YAML, run `read app.yaml --list --lines 8 --context 0 --json` and use a syntax reference or [line edit](lines.md); Identedit doesn’t resolve YAML aliases or offer configuration paths for YAML.
