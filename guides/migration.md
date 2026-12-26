# Migrating to the current CLI

Check `identedit write --help`. Both the v0.9.0 release and a source build can print `identedit 0.9.0`, but the release uses `patch` instead of `write`. Do not rely on `PATH` or the version string alone.

Keep the binary, scripts, and [v0.9.0 skill](https://github.com/isty2e/identedit/tree/v0.9.0/skills/identedit) together until you switch. Finish old changesets with v0.9.0 or rebuild from fresh reads—never convert old handles, anchors, hashes, handoffs, or changesets into plans.

When updating the agent, set aside any local changes and replace the entire `skills/identedit/` directory from the matching checkout. Copying files over the old skill leaves obsolete references in place. The [skill](../skills/identedit/SKILL.md) now ships with references for [requests](../skills/identedit/references/requests.md) and [results](../skills/identedit/references/results.md). The longer guides stay in the repository.

## v0.9.0 CLI mapping

In v0.9.0, `edit --json`, `patch --json` and `apply --json` read **input** from stdin. Now `--json` selects **output**. Pass requests via `--request PATH` or `--request -`. `apply` takes a saved plan.

| v0.9.0 caller | Current CLI |
| --- | --- |
| `read --mode line --offset 8 --limit 8` | `read --lines 8-15` (`--show-anchors` if needed; `--list --lines 8` for syntax) |
| `--symbol` / JSON `symbol` | No qualified-name lookup. `--name` / `selector.name` are [globs](syntax.md); list with `--json` and reuse `reference` + `base` |
| `patch --dry-run` / JSON dry run | `preview` with new flags or `--request` (**never just drop `--dry-run`**) |
| Immediate `patch` | `write` with `--base` or `--current` and explicit text source |
| `edit --json`, `merge`, `apply --dry-run` | Repeat `--request` on `plan --preview -o PATH`, review, then `apply PATH --expect DIGEST` |
| `patch --from-diff`, `edit --from-diff` | [Run discovery again](failed-diff.md) with `read --from-diff` |
| JSON/TOML `--set-value`, creation, `--append-value` | `--replace`, `--replace-or-create`, `--append` + `--text`/`--text-file`; requests use path arrays. TOML uses [fixed insertion points](config.md#rules) |
| `grammar install` / inferred formats | Remove install step; use [bundled parsers or lines](#migrating-from-external-grammars) |
| YAML paths | Use a [syntax reference](syntax.md#reuse-a-reference) or [line range](lines.md) with `--base`. `--document-index` and `document_index` are rejected |
| `--scoped-replacement` | `--text`, `--text-file`, or `--empty-text`; unknown captures fail |
| Whole-file move | Rename separately, then read the new path (undo will not rename back). File-start insertion now precedes any BOM |
| `.transaction.status`, `structure_changes`, `diff.file_moves` | Top-level `status`, per-file diagnostics, and `diff.text` |

## Earlier source builds with `write`

- Replace `error.stage` with `error.type` (check `parser_unavailable` separately from `parse_failure`). Lookup pointers now identify the failed address, not just the edit.
- Update callers to request `--json` with the new binary if scripts parse output (otherwise text output can break `jq` after a successful write—inspect targets and plans instead of repeating).
- Replace `--reference PATH` with `--base TOKEN --ref R`. Read fresh JSON. `.reference` is a string, `.subject.type` replaces `.selection`, and lists/ambiguity candidates emit `.first_range` + `.span_count` instead of `.spans` (use [single lookup](syntax.md#reuse-a-reference) for `spans`). `windows` moved to file level. Successful text reads omit references; text ambiguity errors append `ref=R`.
- Replace `error.request_pointers` with `error.origins` and review diffs instead of `locations`. When [comparing preview and commit](plans.md#apply-a-saved-plan), drop only `input_base` (preview) and `result_base` (commit).
- Named syntax hits and ambiguity candidates return `names` (array) instead of `name`; JSON/TOML members keep `name`.

## Migrating from external grammars

Remove `identedit grammar install` (including `--repo`) from setup scripts. Identedit neither reads nor deletes old manifests or libraries; an older binary can still load them if you roll back.

Elixir, Zig, Dart, and Haskell are now bundled—recheck node kinds and ranges before editing. Use line edits for private formats.

Saved guarded plans and inverses keep their edits and original parser policy: even for newly bundled formats, `installed` reports `checker_unavailable` and `no_parser` reports `unsupported_provider`. Review [diagnostics](../skills/identedit/references/results.md#syntax-diagnostics) separately. v0.9.0 changesets require the old CLI.

## Check both versions

Start at the repository root with this checkout’s release build at `target/release/identedit`. Set `IDENTEDIT_090` to the **absolute path** of a separately unpacked, checksum-verified [v0.9.0 executable](https://github.com/isty2e/identedit/releases/tag/v0.9.0). Run these blocks in one Bash session. Stop if any command fails.

```bash
old=${IDENTEDIT_090:?Set IDENTEDIT_090 to the absolute path of the v0.9.0 executable}
new="$PWD/target/release/identedit"
[[ "$old" = /* ]] &&
test "$("$old" --version)" = 'identedit 0.9.0' &&
"$old" patch --help > /dev/null && "$new" preview --help > /dev/null &&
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
