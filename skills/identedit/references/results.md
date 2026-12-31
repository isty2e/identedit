# Results and recovery

Check Identedit’s exit code **before** parsing, not just the last pipeline stage. With `--json`, expect one compact JSON object plus LF on stdout for exits 0 and 1.

- **0:** result on stdout. Includes no-ops and syntax findings.
- **1:** input or execution failure. JSON error on stdout with `--json`; otherwise text on stderr, empty stdout. Check [recovery](#recovery) before retrying.
- **2:** usage error on stderr, empty stdout even with `--json`. No inputs opened or targets changed by Identedit.
- **3:** output failed, possibly after commit. Don’t parse partial output. Check stderr and follow [recovery](#recovery).

## Read results

`read --json` returns `files` in operand order or fails as a whole (`error`, no `status`). Copy `file` and `base` together into [requests](requests.md). `--base-only` gives just those, even for binary files.

- Lines: `lines[i]` is line `first + i` without its terminator. `anchors` parallel `lines` if requested. `first: null` means an empty page; `total: 0` an empty file.
- Structure: `match_count` before paging, `displayed_count` returned, `nodes` and shared `windows` per file. Add `--context 0` or `--show-anchors` to include source in lists. Paging limits display, not uniqueness or selection.
- Nodes: `subject.type` is `syntax` or `config`. Syntax `names` lists all names in order, omitted if unnamed; config members have one `name`.
- Ranges: lists and ambiguity candidates give `first_range` (line from 1, byte from 0, end exclusive) and `span_count`. Use `read FILE --base B --ref R --json` for all `spans` (absolute byte offsets, end exclusive). Only nonempty syntax hits have `covering_lines` (inclusive).
- `--from-diff`: inspect every `changes[]` block. A candidate’s `context` (`matches`, `differs`, `none`) doesn’t establish intent. Check for duplicate additions. Without a match there’s no `op`; `reason` is `not_found` or `no_context` (insertion without context).

## Edit results

Read top-level `status` on exit 0:

- `planned`: `output` and `plan_digest` identify a saved plan (64 hex digits, BLAKE3 of exact bytes). Only `plan --preview` adds preview effects and `would_change`, without `source`.
- `preview`: `would_change` and `source` (`request` or `plan`; only the latter has `plan_digest`). No commit.
- `committed`: `write` or `apply` succeeded, even if `changed: false`. `apply` includes the consumed `plan_digest`. With `--save-inverse`, keep `inverse.output` and **`inverse.plan_digest`** for undo.

Previews and commits give one `file_effects` row per resolved path in lock order. Match `file` by its first supplied spelling, not request index. `checked_files` counts all rows. `change_count` counts `effect: "different_bytes"`. `same_bytes` means identical output, `check_only` no edit or incoming move.

Each row carries `input_base` on preview (original, never proposal) or `result_base` on commit (installed or verified bytes), even with `--no-diff`. Both use the same eight hex digits as `base` for that path and content. Different versions can share a checksum. After binding, Identedit uses full hashes for file checks, including undo. If a target may have shifted, inspect it with `read FILE --base B` before continuing.

### Syntax diagnostics

Check `scope` per file. `out_of_scope`: checks, lines or boundaries only. `structural`: code, settings or either end of a code move. Inspect `provider`, `grammar` and `diagnostics.status` for the entire proposal, even on no-op:

- `checked`: `total`, `omitted`, up to 16 `entries` (`syntax_error` or Python `empty_block`). Optional `span` is in proposal bytes, end exclusive.
- `unavailable`: `reason` is `unsupported_provider` or `checker_unavailable`. Neither means clean.

Findings don’t block writes. To check before committing, review `plan --preview`. A clean check doesn’t verify placement or behavior.

### Diff output

`diff.text` shows net changes. Receipts omit individual edit ranges and match counts. Headers require the first spelling of each changed path to be Unicode, without ASCII controls or a leading/trailing ASCII space or double quote. Otherwise review separately and use `--no-diff` for the entire batch. Plain `plan` has no diff. `preview --diff` sends only the patch to stdout, warnings and any digest to stderr.

## Recovery

For exit 3, interruption, a lost receipt or a failed downstream command, inspect each target and possible plan output. **Never auto-retry or auto-undo.** Even a valid inverse can match after failed recovery.

On an edit failure with a complete error, check top-level `status` separately from `error.type`:

- `rejected`: no replacement detected. Inspect paths after rename errors; the OS can report failure after replacement.
- `rolled_back`: all detected replacements verified restored (`restored`).
- `rollback_failed`: check every `unresolved` path first, even if bytes look original. `restored` lists verified restorations. Both lists use bound paths, not aliases.

Check `error.publication` independently. Absent: no save started. If present, inspect its `output` and `published`: `false` = installation not attempted, `null` = uncertain, `true` = installed before a later failure. Never default null to false. An inverse can be saved before any target changes. Its existence doesn’t prove commit.

**Undo:** from the original working directory, use `preview --plan UNDO --expect D` with the inverse digest. Review all files, including unchanged dependencies. If intended, `apply UNDO --expect D`. Never bypass a mismatch. If the digest was lost, review a trusted plan as a new proposal (`preview --plan UNDO --json`); use that preview’s digest.

## Error details

Branch on `error.type`, not message. Use `error.file` if present, otherwise `error.origins[].file` only if all origins identify one file. Pair each zero-based `input` with its JSON `pointer`. File `scope`: `entry` for one binding, `source` for a shared original. Plans keep original positions.

- `precondition_failed`: read and reselect. `error.matches_proposed`, when present, compares one file’s bytes with the proposal. It can’t confirm a commit.
- `invalid_request`: check input shape and values. For a digest mismatch, verify the plan and expected digest.
- `target_missing` / `ambiguous_target`: inspect source. For ambiguity use `error.base` and `error.candidates[].reference` when available. If `error.candidate_summary.omitted` is positive, use `--list --json` with `--base` from the error and the original `--kind` and `--name`, without paging.
- `no_provider` / `parse_failure`: inspect numbered lines; optional `error.line` is the detection line. `parser_unavailable`: check build and grammar.
- `resource_busy`: resolve contention. `path_changed`: check what the path names. `io_error`: inspect the failing operation and recovery first.
- `hard_linked`: changes require one link; checks and unchanged bytes allow shared links. `base` doesn’t guard link count. Never overwrite in place: that changes every name. To split intentionally, rule out concurrent edits and verify a new copy’s bytes and link count (1) before replacing one name. Owner, ACLs and extended attributes can change.
- `link_count_unavailable`: count zero or unknown. Copying on the same filesystem won’t help if it can’t report counts.
