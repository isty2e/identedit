# Identedit

[![CI](https://github.com/isty2e/identedit/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/isty2e/identedit/actions/workflows/ci.yml)

Identedit is a command-line editor for agents. You can change a function, a range of lines and a configuration value together, even across files. Give it the file versions you read and it will refuse the batch if any path or file content no longer matches. Or ask it to look up a target by its syntax kind and name at edit time.

Structural edits use [bundled parsers](skills/identedit/references/languages.md). For other UTF-8 files, read numbered lines and edit them with the file version you observed.

## Get the CLI

These examples use the **source checkout**. If you use [v0.9.0](https://github.com/isty2e/identedit/tree/v0.9.0), follow that tag’s instructions or [migrate your scripts and skill together](skills/identedit/references/protocol.md#migration-and-rollback). The command sets and saved edits are incompatible.

With Rust 1.90 or newer and Cargo installed, run this from the repository root:

```bash
cargo build --release --locked &&
export PATH="$PWD/target/release:$PATH" &&
identedit write --help
```

Cargo may fetch the [JSON](https://github.com/tree-sitter/tree-sitter-json/commit/f1e41601eccfb5864e6eb90d23a2f21087f67d9f) and [Elixir](https://github.com/elixir-lang/tree-sitter-elixir/commit/cb32ccbe17c67037b09e31bf9beb22cdae6ed8e9) grammars from pinned GitHub commits at build time. For a persistent install, use `cargo install --locked --path .`.

For a published version, choose a matching archive and `.sha256` file from [GitHub Releases](https://github.com/isty2e/identedit/releases). Verify the checksum before extracting `identedit` onto your `PATH`. The release archives target x86-64 and ARM64 on Linux (GNU) and macOS. Use the documentation at the same tag as the binary.

Run `identedit --notices` to read the [third-party licenses and notices](THIRD-PARTY-NOTICES.txt) offline. The executable includes the full text.

## Try an edit

Use `write` to commit a single edit or `write --request edits.json` to commit [a batch across files](skills/identedit/references/protocol.md#requests) in one call. You don’t need a saved plan, `jq` or an undo file.

All five commands print text by default, even through a pipe. Add `--json` when a script needs the result.

Run these examples in the same Bash session. Start with two files in a new directory:

```bash
work=$(mktemp -d) && cd "$work" &&
printf 'def timeout():\n    return 10\n' > client.py &&
printf '{"server":{"port":8000}}\n' > settings.json &&
identedit read client.py settings.json --lines 1-2
```

Here each `write` uses `--current` to find a unique match at edit time. The regex searches just the selected function, including any comments and strings in it. To try either edit without saving anything, substitute `preview` for `write`. For a patch alone, add `--diff --color never` to `preview`.

```bash
identedit write client.py --current --kind function_definition --name timeout \
  --scoped-regex 'return 10' --text 'return 30' &&
identedit write settings.json --current --config-path server.port --replace --text 8080
```

A successful write reports `committed` before the diff. Repeating the **port assignment** reports `unchanged` because the bytes already match. Repeating the regex fails because `return 10` no longer occurs.

## Apply exactly what you reviewed

A `write` after `preview` reads the request and replacement text again. Even `--base` pins only the target version, not the contents of `--text-file`.

Use `plan --preview` to check and save the same edits. Choose a new plan path and keep the plan and receipt private: both can contain source text. This example uses `jq` to copy the version from a read and show the review.

```bash
identedit read client.py --lines 2 --json > page.json &&
base=$(jq -er '.files[0].base' page.json) &&
identedit plan --preview --json client.py --base "$base" --lines 2 \
  --replace --text '    return 45' -o timeout.plan > review.json &&
digest=$(jq -er 'select(.status == "planned") | .plan_digest' review.json) &&
jq -r '.file_effects[], .diff.text' review.json
```

Review the paths and the diff before continuing. The `base` covers the resolved path and **all** file bytes, even outside line 2. `apply` verifies the exact plan bytes against the saved digest and checks the targets again. To commit and optionally save an undo plan:

```bash
identedit apply timeout.plan --expect "$digest" --no-diff --save-inverse undo.plan
```

For undo, keep the digest on the `inverse:` line (`inverse.plan_digest` in JSON). Choose new paths for both plans. Identedit won’t overwrite an existing plan. See the [multi-file walkthrough](skills/identedit/references/transactions.md#review-a-batch) to edit a line and a function, check a binary dependency, undo both edits and test a stale refusal.

[Copy `file` and `base` from `read --json`](skills/identedit/references/protocol.md#file-names) without converting the path to a string. [Diff headers](skills/identedit/references/protocol.md#diff-output) use the first path you supply for each changed file.

Use `--no-diff` with `preview`, `plan --preview`, `write` or `apply` if any of those paths isn’t Unicode, contains an ASCII control character or starts or ends with an ASCII space or double quote. This hides the diff for **every file** in the batch. Check the edits separately.

If two names are hard links to one file, replacing just one would separate them. Identedit [checks for a single hard link](skills/identedit/references/transactions.md#what-the-transaction-protects) before changing a file, including during undo.

## What to check after a command

- **Exit code and status.** `preview` and `plan` don’t commit. A successful `write` or `apply` can report a no-op or [syntax findings](skills/identedit/references/protocol.md#syntax-diagnostics). Findings don’t block commits. Check the diff and run the project’s tests. Line edits alone don’t request syntax checks.
- **Failures.** If a later replacement fails, Identedit tries to restore the files it already changed. Inspect `restored` and `unresolved`. This isn’t crash recovery or protection against a writer that ignores locks.
- **Failed lookup.** The error names the file and suggests what to inspect. For scripts, use [`error.type` and the target and request positions](skills/identedit/references/protocol.md#errors-and-exit-codes). If a file version changed, read again and confirm the target before rebuilding the edit.
- **Missing receipt.** A broken pipe or a failed `jq` command doesn’t undo a write. [Inspect the files and any saved plans](skills/identedit/references/transactions.md#lost-receipt) before deciding what to do. Don’t repeat an append just because the response is missing.

## Guides

- [Agent skill](skills/identedit/SKILL.md) and [CLI, request JSON, results and errors](skills/identedit/references/protocol.md)
- [Line ranges, anchors and whole-line moves](skills/identedit/references/line-editing.md)
- [Syntax nodes, references and literal code moves](skills/identedit/references/structural-pipeline.md)
- [JSON and TOML paths](skills/identedit/references/config-path-patching.md). For YAML, select a [syntax node](skills/identedit/references/structural-pipeline.md#reuse-a-reference) or a line range.
- [Find candidate locations after a patch fails](skills/identedit/references/failed-diff-handoff.md)
- [Plans, undo and recovery](skills/identedit/references/transactions.md)
- [Supported filenames and migration from external grammars](skills/identedit/references/languages.md)

Use `identedit --help` for commands and `identedit read --help` for read options. The supported interface is the CLI, not a Rust library API.

[Report an issue](https://github.com/isty2e/identedit/issues) with your version, the command, what you expected and what happened. Redact private paths and source text.
