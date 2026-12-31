# Lines, anchors, and file boundaries

Use line edits for whole rows including indentation. Use a [code reference](syntax.md) to edit only part of a line.

## Read a page

`read FILE...` numbers lines from 1 per file. `--lines 8` picks one line, `--lines 8-15` an inclusive range, and `--lines 8-` through EOF. Reads clip at EOF; edits require both ends to exist and reject open ranges.

In JSON, each `files` entry reports `file`, `base`, `total`, `first`, and `lines`. `lines[i]` has line number `first + i` without its terminator. An empty page sets `first: null`; `total: 0` means an empty file. Pass `--base TOKEN` on a later single-file read to reject a different checksum. The eight hex digits cover the resolved path and the whole file, including line endings. Different versions can share a checksum.

Run both previews in the same Bash session with `jq`. Stop if a command fails. The first preview replaces the first two lines, leaving `c` as the second line.

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf 'a\r\nb\r\nc' > "$work/f" &&
identedit read "$work/f" --lines 1-2 --show-anchors --json > "$work/page.json" &&
base=$(jq -er '.files[0].base' "$work/page.json") &&
identedit preview "$work/f" --base "$base" --lines 1-2 --replace --text 'first'
```

`--show-anchors` adds parallel `anchors` (`LINE:HASH`, eight hex digits computed without the terminator). Copy only the token—signs, whitespace, and `|source` suffixes are rejected (including at move destinations). With `--current`, anchors check only the endpoints:

```bash
pair=$(jq -er '.files[0].anchors | join("-")' "$work/page.json") &&
identedit preview "$work/f" --current --anchors "$pair" --delete
```

**`--current` does not guard the interior, other lines, or line endings.** Use `--base` to guard the whole file. Mismatches never remap; re-read and choose again.

In a [JSON request](../skills/identedit/references/requests.md), write `{"lines":[1,2]}` or `{"anchors":["1:12345678","2:90abcdef"]}` (repeat the endpoint for one line).

## Replacement and deletion

`"a\n"` has one line, while a **replacement** payload `"a\n"` supplies two (`"a"` and `""`). LF, CRLF, and CR all separate lines in a payload. Use `--text a` for one line, and watch trailing newlines in `--text-file`.

- `--replace --empty-text` leaves one blank line. `--delete` removes the selection (deleting the only line leaves zero bytes).
- Line edits preserve the file's final newline convention unless a blank final line needs a terminator. Deleting an unterminated suffix can remove the preceding break. Deleting code bytes alone skips these rules.
- New internal breaks use the first selected line's ending, falling back to the preceding surviving line's ending or LF. If bare CR would merge with a blank line's LF, that blank line gets CRLF so both rows stay distinct.

## Insertions

`--insert-before` and `--insert-after` take **one** line (`--lines` or `--anchors`). `--empty-text` adds one blank line; a single LF adds two. For literal text (including on an empty file), use `--boundary start` (byte 0, before any BOM) or `--boundary end` with `--insert` and nonempty text; no separator is added or converted.

Starting from `"a\r\nb"` (no final newline):

| Flags after `FILE --base TOKEN` | Result |
| --- | --- |
| `--lines 1 --insert-before --text first` | `"first\r\na\r\nb"` |
| `--lines 2 --insert-after --text last` | `"a\r\nb\r\nlast"` |
| `--lines 2 --insert-after --empty-text` | `"a\r\nb\r\n\r\n"` |
| `--boundary end --insert --text=-last` | `"a\r\nb-last"` |

Between lines, insertion uses the preceding line's ending; before line 1, line 1's ending; at unterminated EOF, the nearest preceding ending or LF.

`after 1` and `before 2` name the same gap, and file boundaries coincide with the first and last gaps. Two insertions at one gap—or an insertion inside or at either edge of a rewrite—conflict. A line replacement blocks insertions through the end of the last line's terminator, even if that terminator survives.

## Moving whole lines

Use `--move-before` or `--move-after` with one original line number or anchor in the same file (no renumbering needed). This Bash example uses `jq`:

```bash
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") &&
printf 'names\nb\nc\na\n' > "$work/list" &&
identedit read "$work/list" --json > "$work/page.json" &&
base=$(jq -er '.files[0].base' "$work/page.json") &&
identedit write "$work/list" --base "$base" --lines 2-3 --move-after 4 &&
cmp "$work/list" <(printf 'names\na\nb\nc\n')
```

With `--current`, pass anchors for both source and destination. With `--base`, you can reuse `covering_lines` from a structural read—check whether trailing comments or other declarations share those lines.

Moved rows keep indentation and blank lines, adopting the destination's line endings. Into an empty file, Identedit uses LF between rows and no final break unless the last row is empty (one blank line yields `"\n"`).

For cross-file moves or file edges, use a [JSON move](../skills/identedit/references/requests.md#moves). Only [code moves](syntax.md#moving-a-code-fragment) accept node gaps or literal text before or after the fragment.
