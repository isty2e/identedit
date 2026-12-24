# Lines, anchors and file boundaries

Use lines when you want whole rows, including their indentation. Use a [code reference](structural-pipeline.md) to change only part of a row.

## Read a page

`read FILE...` numbers lines from 1 in each file. `--lines 8` selects one line, `--lines 8-15` an inclusive range and `--lines 8-` the rest of the file. Reads clip at EOF. An edit requires both ends to exist and never accepts an open range.

In JSON, each `files` entry gives `file`, `base`, `total`, `first` and `lines`. `lines[i]` has original number `first + i` and excludes the terminator. An empty page has `first: null`; `total: 0` means the entire file is empty. Keep the base with the page. Pass `--base TOKEN` on a later single-file read to reject a stale continuation.

This Bash example uses `jq` to guard a replacement against changes anywhere in the file, including the third line:

```bash
work=$(mktemp -d) &&
printf 'a\r\nb\r\nc' > "$work/f" &&
identedit read "$work/f" --lines 1-2 --show-anchors --json > "$work/page.json" &&
base=$(jq -er '.files[0].base' "$work/page.json") &&
identedit preview "$work/f" --base "$base" --lines 1-2 --replace --text 'first'
```

With `--show-anchors`, `anchors` parallels `lines`. An anchor is `LINE:HASH` with eight hex digits computed without the terminator. In flags and JSON, copy just the token. Signs, whitespace and a `|source` suffix are invalid, including at move destinations. To check a pair at its original positions instead of requiring the whole original version:

```bash
pair=$(jq -er '.files[0].anchors | join("-")' "$work/page.json") &&
identedit preview "$work/f" --current --anchors "$pair" --delete
```

**`--current` checks only the supplied endpoints.** A changed interior, other lines or line endings may pass. Use the base to guard them. On mismatch, re-read and choose again. There is no automatic remapping.

In a [JSON request](protocol.md#requests), use `{"lines":[1,2]}` or `{"anchors":["1:12345678","2:90abcdef"]}` with real anchors. For one line repeat the endpoint in JSON, or supply it once on the command line.

## Replacement and deletion

A file containing `"a\n"` has one line. A **replacement** containing `"a\n"` supplies two: `"a"` and `""`. Each LF, CRLF or CR in a payload separates lines. Use `--text a` to supply one line. Check the final break when using `--text-file`.

- `--replace --empty-text` replaces the selection with one blank line. `--delete` removes it. Deleting the only line leaves a zero-byte file.
- Line edits keep the file’s final newline convention unless a blank final line needs a terminator. Deleting an unterminated suffix can therefore remove the preceding break. Deleting code bytes alone doesn’t apply these rules.
- New internal breaks use the first selected line’s ending, falling back to the preceding surviving line’s ending or LF. If a bare CR would merge with a blank line’s LF, that blank line gets CRLF so both rows survive.

## Insertions

Select **one** line with `--lines` or `--anchors` for `--insert-before` and `--insert-after`. `--empty-text` adds one blank line, one LF adds two. For literal text, use `--boundary start` or `--boundary end` with `--insert` and nonempty text. This also works on an empty file. Start means byte zero, before any BOM. No separator is added or converted.

Starting from `"a\r\nb"` with no final newline, each of these edits alone has the following effect:

| Flags after `FILE --base TOKEN` | Result |
| --- | --- |
| `--lines 1 --insert-before --text first` | `"first\r\na\r\nb"` |
| `--lines 2 --insert-after --text last` | `"a\r\nb\r\nlast"` |
| `--lines 2 --insert-after --empty-text` | `"a\r\nb\r\n\r\n"` |
| `--boundary end --insert --text=-last` | `"a\r\nb-last"` |

Between lines, insertion uses the preceding line’s ending. Before line 1 it uses that line’s ending. At unterminated EOF it uses the nearest preceding ending, or LF if none exists.

`after 1` and `before 2` denote the same gap. File boundaries coincide with the first and last line gaps. You can’t insert twice at one gap or inside or at either edge of a rewrite. A line replacement blocks insertions through the end of the last line’s terminator, even if the terminator stays in the file.

## Moving whole lines

Use `--move-before` or `--move-after` with one original line number or anchor in the same file. This Bash example moves rows 2–3 after original row 4. No renumbering is necessary.

```bash
work=$(mktemp -d) &&
printf 'names\nb\nc\na\n' > "$work/list" &&
identedit read "$work/list" --json > "$work/page.json" &&
base=$(jq -er '.files[0].base' "$work/page.json") &&
identedit write "$work/list" --base "$base" --lines 2-3 --move-after 4 &&
cmp "$work/list" <(printf 'names\na\nb\nc\n')
```

With `--current`, use anchors at both ends of a line move. With a base, you can also reuse `covering_lines` from a structural read. Check whether you want everything on those lines, including trailing comments or other declarations.

The block keeps indentation and blank lines but takes line endings from the destination. In an empty file, it uses LF between rows and no final break unless the last row is empty. Moving a single blank line there produces `"\n"`.

For another file or a file edge, use a `move` operation in a request. `destination` indexes that request’s `files` array from zero, even for a move within one entry. For example, `{"type":"move","destination":1,"gap":{"boundary":"end"}}` targets the second file. Other gaps include `{"before":{"lines":[5,5]}}` and `{"after":{"anchors":["5:12345678","5:12345678"]}}`. Only [code moves](structural-pipeline.md#moving-a-code-fragment) accept node gaps or literal affixes.
