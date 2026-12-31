# Upgrading Identedit

## From 0.10.0 to 0.10.1

Upgrade commands that consume tokens before those that produce them. Identedit 0.10.1 accepts 0.10.0 tokens unchanged, but 0.10.0 rejects the shorter tokens. If you roll back, run `read` again with 0.10.0. Update scripts that parse the old output.

- `base`, `error.base`, `input_base` and `result_base` now use eight hex digits without `v1:`.
- Copy the whole node `reference`, such as `92.e13b29d9`, including the number and dot. This applies to ambiguity candidates and move destinations too. Line anchors still use a colon, as in `8:af1349b9`.
- Flags and JSON still accept `v1:` followed by exactly 64 hex digits for a base, or a node number followed by a dot and exactly 64 lowercase hex digits for a reference. Identedit checks **all 64 digits** of each long token. You can use a long base with a short reference or vice versa.
- Existing saved plans and inverses keep their full versions. Use all 64 digits of the plan’s own `plan_digest` with `--expect`.

## From 0.9.0 to 0.10.0

**0.10.0 can’t apply 0.9.0 changesets.** Finish pending edits with 0.9.0 or start over with fresh reads after upgrading. Don’t reuse old handles, anchors, hashes or failed-patch handoffs to build new plans.

Upgrade the CLI, scripts and agent skill together:

1. Keep the old binary, scripts and [0.9.0 skill](https://github.com/isty2e/identedit/tree/v0.9.0/skills/identedit) for rollback.
2. [Get the 0.10.0 CLI](https://github.com/isty2e/identedit/tree/v0.10.0#get-the-cli) and update your scripts using the table below.
3. Save any local changes, then replace the entire `skills/identedit/` directory from the matching tag or checkout. Copying over the old skill leaves obsolete files in place. Use the [0.10.0 skill and both of its reference files](https://github.com/isty2e/identedit/tree/v0.10.0/skills/identedit).
4. Run `identedit --version` in the environment your scripts or agent use. It should print `identedit 0.10.0`.

## Command changes

In 0.9.0, `edit --json`, `patch --json` and `apply --json` read **input** from stdin. In 0.10.0, commands print text by default. Use `--json` for **output**. Pass requests to `preview`, `write` or `plan` with `--request PATH` or `--request -`. `apply` takes a saved plan and its digest.

If `jq` fails because it received text, the edit may already have committed. [Inspect the targets and plans](plans.md#lost-receipt) before retrying.

| 0.9.0 | 0.10.0 |
| --- | --- |
| `read FILE` (syntax by default) | `read FILE` now shows numbered lines. For all code nodes, use `read FILE --list --lines 1-` |
| `read --json` with a query on stdin | Pass files and filters as arguments, e.g. `read FILE --list --kind KIND --json` |
| `read --mode line --offset 8 --limit 8` | `read --lines 8-15` (`--show-anchors` if needed; `--list --lines 8` for syntax) |
| Line `--at`, `--auto-repair`, `apply --repair` | [Use `--base B --lines START-END`](lines.md#read-a-page). If the file changed, read it again and select the new range. There’s no automatic repair |
| Node `--at`, `--symbol` / JSON `symbol` | No qualified-name lookup. `--name` / `selector.name` are [globs](syntax.md). Pick a hit from `read FILE --list --lines N --json` and [reuse `--base B --ref R`](syntax.md#reuse-a-reference) |
| `patch --dry-run` / JSON dry run | `preview` with new flags or `--request` (**never just drop `--dry-run`**) |
| Immediate `patch` | `write` with `--base` or `--current` and explicit text source |
| `edit --json`, `merge`, `apply --dry-run` | Repeat `--request` on `plan --preview -o PATH`, review, then `apply PATH --expect DIGEST` |
| `patch --from-diff`, `edit --from-diff` | [Run discovery again](failed-diff.md) with `read --from-diff` |
| JSON/TOML `--set-value`, creation, `--append-value` | `--replace`, `--replace-or-create`, `--append` + `--text`/`--text-file`; requests use path arrays. TOML uses [fixed insertion points](config.md#rules) |
| `grammar install` / inferred formats | Remove install step; use [bundled parsers or lines](#migrating-from-external-grammars) |
| YAML paths | Use a [syntax reference](syntax.md#reuse-a-reference) or [line range](lines.md) with `--base`. `--document-index` and `document_index` are rejected |
| `--scoped-replacement` | `--text`, `--text-file`, or `--empty-text`; unknown captures fail |
| Whole-file move | Rename separately, then read the new path (undo will not rename back). File-start insertion now precedes any BOM |
| Replacing one name of a hard-linked file | Changes now require a single link. [Inspect the links](scripting.md#inspect-hard-links) before deciding whether to separate one name |
| `.transaction.status`, `structure_changes`, `locations`, `diff.file_moves` | Check top-level `status`, per-file diagnostics and the net diff in `diff.text`. The diff doesn’t identify individual edits |
| `error.stage`, `error.request_pointers` | Branch on `error.type` (distinguish `parser_unavailable` from `parse_failure`). When present, [`error.origins`](scripting.md#trace-a-failure) identifies the failing input and address |

**Syntax findings in the proposed result no longer block writes.** If you relied on 0.9.0 rejecting such edits, review the [per-file diagnostics](../skills/identedit/references/results.md#syntax-diagnostics) before applying a [saved plan](plans.md#review-a-batch). An unavailable check doesn’t mean the file passed.

## Earlier source builds with `write`

Some development builds reported `identedit 0.9.0` but had `write` instead of `patch`. If you used one, check the output and error changes above as well as these differences:

- Replace `--reference PATH` with `--base TOKEN --ref R`. Read fresh JSON. `.reference` is a string, `.subject.type` replaces `.selection`, and lists/ambiguity candidates emit `.first_range` + `.span_count` instead of `.spans` (use [single lookup](syntax.md#reuse-a-reference) for `spans`). `windows` moved to file level. Successful text reads omit references; text ambiguity errors append `ref=R`.
- When [comparing preview and commit](plans.md#apply-a-saved-plan), drop only `input_base` (preview) and `result_base` (commit) from `file_effects`.
- Named syntax hits and ambiguity candidates return `names` (array) instead of `name`; JSON/TOML members keep `name`.

## Migrating from external grammars

Remove `identedit grammar install` (including `--repo`) from setup scripts. Identedit neither reads nor deletes old manifests or libraries; an older binary can still load them if you roll back.

Elixir, Zig, Dart, and Haskell are now bundled—recheck node kinds and ranges before editing. Use line edits for private formats.

Saved guarded plans and inverses keep their edits and original parser policy: even for newly bundled formats, `installed` reports `checker_unavailable` and `no_parser` reports `unsupported_provider`. Review [diagnostics](../skills/identedit/references/results.md#syntax-diagnostics) separately. v0.9.0 changesets require the old CLI.

## Check both versions

To compare 0.9.0 and 0.10.1, start at the repository root with the 0.10.1 release build at `target/release/identedit`. Set `IDENTEDIT_090` to the **absolute path** of a separately unpacked, checksum-verified [v0.9.0 executable](https://github.com/isty2e/identedit/releases/tag/v0.9.0). Run these blocks in one Bash session. Stop if any command fails.

```bash
old=${IDENTEDIT_090:?Set IDENTEDIT_090 to the absolute path of the v0.9.0 executable}
new="$PWD/target/release/identedit"
[[ "$old" = /* ]] &&
test "$("$old" --version)" = 'identedit 0.9.0' &&
"$old" patch --help > /dev/null &&
test "$("$new" --version)" = 'identedit 0.10.1' &&
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf '{"port":8000}\n' > settings.json &&
"$old" patch settings.json --config-path port --set-value 8080 --dry-run --diff &&
"$new" preview settings.json --current --config-path port --replace --text 8080 --diff &&
cmp settings.json <(printf '{"port":8000}\n')
```

Both previews should show `8000` changing to `8080` without modifying `settings.json`. Commit with the new CLI only:

```bash
"$new" write settings.json --current --config-path port --replace --text 8080 &&
cmp settings.json <(printf '{"port":8080}\n')
```

To roll back the **tool**, stop callers and inspect any uncertain writes. Set aside plans and requests made with the current CLI. Restore the old binary, scripts and matching skill. Switching binaries doesn’t undo edits. In the same scratch directory, verify that the old CLI reads `8080` and can preview a change without writing:

```bash
"$old" read --mode line settings.json &&
"$old" patch settings.json --config-path port --set-value 8000 --dry-run --diff &&
cmp settings.json <(printf '{"port":8080}\n')
```
