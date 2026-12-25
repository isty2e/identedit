# Language support

Identedit selects a bundled parser by filename. It doesn’t inspect the contents to guess the language. If `read notes.txt --list` fails with `no_provider`, run `identedit read notes.txt`. Pass its version token to `--base` with a [line range](line-editing.md). A structural read fails as a whole if any file lacks a parser.

## Bundled languages

To see what the parser found near a line, use `read FILE --list --lines N`. For a file-wide search use `--list --kind KIND` or `--list --name GLOB`. A grammar may omit a name, reject valid code or accept code that won’t compile. Use `--json` to get the [reference and base](structural-pipeline.md#reuse-a-reference) for an exact selection.

Matching ignores case. A name in the last column matches the whole filename, without the directory. For example, `.bashrc` selects Bash, but `script` and `.json` have no matching extension.

| Language | Extensions | Other filenames |
| --- | --- | --- |
| Bash | `.sh`, `.bash` | `.bashrc`, `.bash_profile`, `.bash_login`, `.bash_logout`, `.bash_aliases` |
| C | `.c` | |
| C or C++ | `.h` | |
| C++ | `.cpp`, `.cc`, `.cxx`, `.hpp`, `.hh`, `.hxx` | |
| C# | `.cs` | |
| CSS | `.css` | |
| Dart | `.dart` | |
| Dockerfile | `.dockerfile`, `.containerfile` | `Dockerfile`, `Containerfile` |
| Elixir | `.ex`, `.exs` | |
| Fish | `.fish` | |
| Go | `.go` | |
| Haskell | `.hs` | |
| HCL / Terraform | `.hcl`, `.tf` | |
| HTML | `.html`, `.htm` | |
| Java | `.java` | |
| JavaScript / JSX | `.js`, `.jsx`, `.mjs`, `.cjs` | |
| JSON | `.json` | |
| Kotlin | `.kt`, `.kts` | |
| Lua | `.lua` | |
| Markdown | `.md`, `.markdown` | |
| Perl | `.pl`, `.pm` | |
| PHP | `.php` | |
| Protobuf | `.proto` | |
| Python | `.py`, `.pyi`, `.pyw` | |
| Ruby | `.rb` | |
| Rust | `.rs` | |
| SCSS | `.scss` | |
| SQL | `.sql` | |
| Swift | `.swift` | |
| TOML | `.toml` | |
| TypeScript | `.ts`, `.mts`, `.cts` | |
| TSX | `.tsx` | |
| XML | `.xml` | |
| YAML | `.yaml`, `.yml` | |
| Zig | `.zig` | |
| Zsh | `.zsh` | `.zshrc`, `.zprofile`, `.zshenv`, `.zlogin`, `.zlogout` |

For `.h` files, Identedit tries both C++ and C and uses the C++ tree if both accept the original. Only JSON and TOML support [configuration paths](config-path-patching.md). For YAML, use [syntax nodes](structural-pipeline.md) or lines.

In Dart, `--name bump` can match just `int bump(int n)` in `int bump(int n) => n + 1;`. To include the body, run `read FILE --list --lines N --json`. Choose `method_declaration` for a class method, `function_declaration` for a top-level function or `local_function_declaration` for a local function.

The bundled Elixir grammar has no `name` fields, so `--list --name bump` returns no matches even if `bump` exists. For a `def`, use `read FILE --list --kind call --lines N --json`. Several calls can overlap that line. Choose the reference for the `def` itself, not the surrounding `defmodule` or a nested call.

The bundled Haskell grammar doesn’t support the `Arrows` extension. If it rejects the original file, use [line edits](line-editing.md).

## Migrating from external grammars

Remove `identedit grammar install` from setup scripts, including calls with `--repo`. The current CLI neither reads nor removes old manifests and libraries. An older binary can still load them if you switch back.

Elixir, Zig, Dart and Haskell are now bundled. If you used an external grammar, check the node kinds and ranges again before editing. For private formats, use line edits.

An existing guarded plan or inverse keeps its edits and its original parser policy. Even for a newly supported file, `installed` reports `checker_unavailable` and `no_parser` reports `unsupported_provider`. Review the [diagnostics](protocol.md#syntax-diagnostics) separately from the edit. [v0.9.0 changesets](protocol.md#migration-and-rollback) need the old CLI.
