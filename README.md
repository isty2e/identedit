# Identedit

[![CI](https://github.com/isty2e/identedit/actions/workflows/ci.yml/badge.svg?branch=main)](https://github.com/isty2e/identedit/actions/workflows/ci.yml)

Identedit is a command-line editor for coding agents and scripts. Change a function, a range of lines and a setting in one batch, even across files. Pass the checksums from `read` and Identedit refuses the batch if any file’s checksum differs.

## Get the CLI

This checkout prints eight hex digits for file and node checksums. It still accepts **Identedit 0.10.0** tokens and checks all 64 digits when you supply them. For the published CLI, use the [0.10.0 documentation](https://github.com/isty2e/identedit/tree/v0.10.0). When switching versions, [update the CLI, scripts and skill together](guides/migration.md).

**Prebuilt binary.** Look for a `v0.10.0` archive on [GitHub Releases](https://github.com/isty2e/identedit/releases) for Linux (GNU) or macOS on x86-64 or ARM64. Verify the `.tar.gz` against its matching `.sha256` before extracting `identedit` onto your `PATH`. The archive contains only the executable. If there’s no matching archive, build from source.

**Build from source.** With Rust 1.90 or newer, Cargo and a native compiler toolchain, run this from the repository root:

```bash
cargo build --release --locked &&
export PATH="$PWD/target/release:$PATH" &&
identedit --version
```

Cargo may fetch the pinned [JSON](https://github.com/tree-sitter/tree-sitter-json/commit/f1e41601eccfb5864e6eb90d23a2f21087f67d9f) and [Elixir](https://github.com/elixir-lang/tree-sitter-elixir/commit/cb32ccbe17c67037b09e31bf9beb22cdae6ed8e9) grammars from GitHub during the build. For a persistent install, run `cargo install --locked --path .`.

Read the [third-party licenses and notices](THIRD-PARTY-NOTICES.txt) offline with `identedit --notices`.

**Agent setup.** If your agent supports directory skills, copy the entire [`skills/identedit/`](skills/identedit/) directory from the same release tag or checkout as the executable on the agent’s `PATH`. When upgrading, [replace the old directory](guides/migration.md) so obsolete files don’t carry over.

## Try a scoped edit

Both functions below contain `return 10`. Run this in Bash to change only `timeout` in a temporary file:

```bash
(
work=$(mktemp -d "${TMPDIR:-/tmp}/identedit.XXXXXXXX") && cd "$work" &&
printf 'def timeout():\n    return 10\n\ndef retries():\n    return 10\n' > client.py &&
identedit write client.py --current --kind function_definition --name timeout \
  --scoped-regex 'return 10' --text 'return 30'
)
```

Look for `committed` and a diff changing only `timeout`. `--current` looks up the function at edit time. The regex searches its entire text, including comments and strings. Running just the `write` command again on that file would fail: `return 10` remains in `retries` but not in `timeout`. Rerunning the whole example creates a fresh file.

Use `preview` instead of `write` to inspect the change without saving. Add `--diff --color never` to `preview` for just the patch on stdout.

## Choosing how to write

- **Commit now:** `write` takes flags for one edit or a [JSON request](skills/identedit/references/requests.md) for a batch. All positions refer to the originals. No plan or undo file is required.
- **Guard an earlier read:** `read` returns an eight-digit hex `base` computed from the resolved path and every file byte. Pass it to `write` with `--base` instead of `--current`. Different versions can share a short checksum. Once Identedit accepts the request, it uses the full hash for subsequent checks.
- **Apply exactly what you reviewed:** `write` after `preview` rereads the request and any `--text-file`. A file version doesn’t freeze the replacement text. [Save and review a batch](guides/plans.md#review-a-batch) with `plan --preview`, then `apply` it with the saved digest.
- **Undo later:** add [`--save-inverse`](guides/plans.md#undo-and-redo) to `write` or `apply`. Choose new, private plan paths. Plans and receipts can contain deleted text.

## Before automating writes

Commands print text by default, even in a pipe. Pass `--json` up front for [structured results](skills/identedit/references/results.md), including committed file versions. A write can succeed without changing any bytes.

- [Syntax findings](skills/identedit/references/results.md#syntax-diagnostics) don’t block writes. Line edits alone skip syntax checks. Review the diff and run your project’s tests.
- Identedit [checks for a single hard link](guides/plans.md#what-the-transaction-protects) before changing a file. If a path can’t appear in a [diff header](skills/identedit/references/results.md#diff-output), review separately before using `--no-diff` for the whole batch.
- If a batch fails partway through replacing files, Identedit tries to restore the ones it already replaced. Check [what was saved or restored](skills/identedit/references/results.md#recovery). Identedit can’t prevent races with writers that ignore locks or recover from a crash.
- A broken pipe, a failed `jq` step or a [missing receipt](guides/plans.md#lost-receipt) can follow a successful commit. Inspect targets and plan files before you decide what to do. Never repeat a write just to get its output.

## Guides

- **Select a target:** [numbered lines and whole-line moves](guides/lines.md) for UTF-8 text, [syntax nodes and code moves](guides/syntax.md) in [supported languages](guides/languages.md), or [JSON and TOML paths](guides/config.md). For YAML, use syntax nodes or lines.
- **Recover a failed patch:** [find possible locations](guides/failed-diff.md) and choose which ones to edit.
- **Write a script:** [build requests and check results](guides/scripting.md), [review plans and undo edits](guides/plans.md), or [migrate older scripts](guides/migration.md).

Use `identedit --help` and `identedit <command> --help` for flag details. The supported interface is the CLI, not a Rust library API.

[Report an issue](https://github.com/isty2e/identedit/issues) with the release tag or source revision, command, expected behavior, and actual output. Redact private paths and source text.
