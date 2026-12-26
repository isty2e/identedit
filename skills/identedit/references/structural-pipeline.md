# Syntax nodes, references and code edits

Start with numbered lines. If you don’t know the grammar’s names for the nodes near line 8, try `identedit read FILE --list --lines 8`. On [supported code files](languages.md), `--list` needs a line range, a kind or a name filter. `--list --lines 1-` requests the whole tree. Even a single line can contain many nodes.

`--kind` matches exactly. Repeat `--exclude-kind KIND` to remove kinds from a list. `--name` and JSON `selector.name` match a glob against **any** of a node’s names. The grammar can omit a name or report a use rather than a definition. Identedit doesn’t search the source or build qualified names.

For `from legacy import load, save`, `--kind import_from_statement --name save` selects the **entire import**. Deleting it also removes `load`. Even `--name '*'` counts that statement just once. If another `import_from_statement` also matches, [choose a candidate](#choose-a-candidate). An alias such as `save as s` is one name on the statement, not two.

**A displayed name can be a pattern for another node.** Shell quotes stop the shell from expanding a glob, but Identedit still interprets it. Given JavaScript methods `[Symbol.iterator]()` and `t()`, `--kind method_definition --name '[Symbol.iterator]'` selects `t` because brackets match one character from the set. To edit the method you saw, [reuse its reference](#reuse-a-reference). For a literal search, write `--name '[[]Symbol.iterator[]]'`. Use `[?]` and `[*]` for literal `?` and `*`.

Use `--kind` and `--name` together without `--list` to require a unique match in the entire file. In this Bash example both classes have a method called `process`. Inspect the results before choosing one:

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'class A:\n    def process(self, data): return data\nclass B:\n    def process(self, data):\n        return data.strip()\n' > sample.py &&
identedit read sample.py --list --kind function_definition --name 'proc*' --context 1 --json > hit.json &&
jq '.files[0] | {match_count, displayed_count, nodes, windows}' hit.json
```

### Paging and context

`match_count` counts all matches in the requested view before paging. `displayed_count` counts the rows shown. `--lines 4-5` would show one of the two methods, not make its name unique. A list shows a hit on each page its spans touch. A gap belongs to the next byte’s line, the last line at EOF, or the first page of an empty file.

Read `4:4..5:27` as line 4, byte 4 through line 5, just before byte 27. Lines start at one, byte offsets at zero. JSON `first_range` locates the first span of the whole selection, even if only a later span is visible. Text shows this range and the number of **additional** spans. A nonempty code hit also gives `covering_lines` in JSON, the inclusive range of **whole lines** touched by the node. Two nodes can share those lines.

Each file has one `base`, `total` line count, `nodes` and shared `windows`. Lists omit source unless you request `--context N` (including zero) or `--show-anchors`. A single lookup includes source by default. Context adds up to N lines on each side, clipped to the page. Overlapping windows show each [original line](line-editing.md#read-a-page) once. `partial` and `off_page` describe visibility, not a shorter selection or a failed lookup.

## Reuse a reference

For a successful read, use `--json` to get references. Copy the file’s `base` and the chosen hit’s `reference` string. You can edit with this pair directly. `subject.type` tells you whether the target is `syntax` or `config`.

Lists and ambiguous kind/name candidates give `span_count`, the **total** number of spans. For exact boundaries, run `identedit read FILE --base B --ref R --json`. A single lookup gives `spans` instead of `span_count`. Each range uses absolute byte offsets from the start of the file, with `start` inclusive and `end` exclusive. Ranges follow source order. Even a partial page gives the complete array. Don’t pass the ranges back as a target.

Here the method in `B` covers lines 4–5. Check its exact byte range on the observed version, then preview a substitution:

```bash
base=$(jq -er '.files[0].base' hit.json) &&
ref=$(jq -er '.files[0].nodes[] | select(.covering_lines == [4,5]) | .reference' hit.json) &&
identedit read sample.py --base "$base" --ref "$ref" --json &&
identedit preview sample.py --base "$base" --ref "$ref" \
  --scoped-regex '\bdata\b' --text item
```

`--ref` leaves stdin free for `--text-file -`. In a request, copy the string to `target.reference` and the observed version to the file entry’s `base`. A move’s gap reference needs the destination entry’s base. Never use `current` or pair an old reference with a new base. If either check fails, read again and choose on that version.

### Choose a candidate

For an ambiguous kind/name pair, the text error shows `base=B` once and `ref=R` beside each of up to 16 locations. Scripts can use `error.base` and `error.candidates[].reference` in JSON. If you know which occurrence you want on **that version**, use `--base B --ref R` instead of `--kind` and `--name`. Drop `--current` if present. Copy the values after `=`, not the labels.

If the base differs from an earlier read, don’t rely on the old line numbers. For the two `process` methods above, `identedit read sample.py --base B --lines 3-4` shows the second class and method header. Inspect more lines if needed. For matches on the same line, compare byte positions. `--context 0` on a list can print entire method bodies.

If the error omits a candidate you need, run `read FILE --base B --list --kind K --name GLOB --json` without paging to see every match. A duplicate key during configuration path traversal may leave no complete candidate or base.

### Looking up a configuration path

For JSON and TOML, `--list` shows the top level. `--list --config-path P` lists direct children. To expand a root array use `--list --config-path '[]'`. `--list --kind member --name 'port*'` finds matching keys at any depth. Other roles are `element` and `root`. A TOML table can have separate spans for declarations on either side of unrelated entries. See [paths and duplicate keys](config-path-patching.md#path-syntax).

For YAML, use `identedit read app.yaml --list --lines 8 --context 0 --json` near the relevant line. Choose a syntax reference or [edit lines](line-editing.md). Neither resolves YAML paths or aliases.

## Editing a code node

To write the example change after inspecting the preview, use the same base and reference:

```bash
identedit write sample.py --base "$base" --ref "$ref" \
  --scoped-regex '\bdata\b' --text item
```

This changes both `data` occurrences in `B.process`. The regex also matches comments and strings inside the span. It isn’t a semantic rename. For a fresh lookup on a file with a **unique** match, use `--current --kind function_definition --name process`.

- `--scoped-regex` uses Rust regex syntax. In single-quoted replacement text, `$1` or `$name` expands a group, `${1}_new` separates a group from a suffix and `$$` inserts a literal dollar. A defined but unmatched group expands to empty. Invalid patterns, unknown captures and zero matches reject the whole batch. Use `--empty-text` to remove matches.
- `--replace` and `--delete` affect exactly the selected bytes. `--insert-before` and `--insert-after` require nonempty text at the node edges. No indentation, separators or final line breaks are inferred. In the sample above a replacement should start at `def` because the first four spaces precede the method. Include eight spaces before `return`. A trailing newline in a replacement file can add a blank line before the retained source newline.
- If the original doesn’t parse, repair it with a line edit first. If the [filename has no parser](languages.md), use lines instead of a node. Check [proposed syntax](protocol.md#syntax-diagnostics) and placement separately. Even a clean parse can put a method outside its class.

### C and C++ functions without names

The parser can report a `function_definition` without a name even when the source says `process_data`. A `--name` miss doesn’t mean the function is absent. In this example, inspect line 2, then list functions with their source. The same steps work for `a.cpp`.

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'void first(void) {}\nvoid process_data(void) {}\n' > a.c &&
identedit read a.c &&
identedit read a.c --list --lines 2 &&
identedit read a.c --list --kind function_definition --context 0 --json > functions.json &&
jq '.files[0] | {nodes, windows}' functions.json
```

After checking that the second function alone occupies line 2, replace just its span:

```bash
b=$(jq -er '.files[0].base' functions.json) &&
r=$(jq -er '.files[0].nodes[] | select(.covering_lines == [2,2]) | .reference' functions.json) &&
identedit write a.c --base "$b" --ref "$r" --replace --text 'void next(void) {}'
```

The first function stays unchanged. If you intend to change complete lines instead, use the same `--base` with `--lines`.

## Moving a code fragment

A code move cuts **only** the selected nonempty span. Indentation, decorators, attributes, comments and newlines outside it stay behind. For example, the inner function in `export function View()` starts after `export `. A decorated Python method can start at `@cache`, four bytes after the line starts. Moving that node can put `@cache` at column zero even with no parser findings. Inspect adjacent lines and use a [line move](line-editing.md#moving-whole-lines) to take whole rows with their indentation and destination line endings.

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
    {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"move","destination":1,
      "gap":{"before":{"selector":{"kind":"function_definition","name":"g"}}},"suffix":"\n"}}
  ]},
  {"file":"b.py","base":"current","edits":[]}
]}
JSON
```

`a.py` retains one blank line. `b.py` contains `f` then `g` on separate lines. `destination: 1` means the second entry of **this request**, even when combining requests. It supplies its own base and receives an edit despite `edits: []`.

`prefix` and `suffix` default to `""`. A node gap is the exact start or end byte, which can precede the line break. Both the cut and the insertion must be conflict-free. Replacing all of `g` in the same batch would touch the insertion gap and reject both edits.
