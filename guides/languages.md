# Language support

Identedit picks candidate parsers by filename. If a file lacks a parser (`no_provider`), [edit numbered lines](lines.md) with `--base` and `--lines`. A structural read fails as a whole if any operand lacks a parser.

## Bundled languages

Inspect nodes near a line with `read FILE --list --lines N`, or search file-wide with `--list --kind K` or `--list --name GLOB`. Grammars can omit names, reject valid code, or accept code that fails to compile. Use `--json` to [reuse a match](syntax.md#reuse-a-reference) with its `reference` and `base`.

Filename matching ignores case. Whole-filename entries match the basename without its directory (`.bashrc` selects Bash; `script` and `.json` have no parser).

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

- **`.h`:** tries C++ and C; uses C++ when both accept the original.
- **JSON / TOML:** support [config paths](config.md). **YAML:** [syntax nodes](syntax.md) or lines only.
- **Dart:** `--name bump` may match only `int bump(int n)` in `int bump(int n) => n + 1;`. For the body too, inspect `read FILE --list --lines N --json`. Choose `method_declaration` for a class method, `function_declaration` for a top-level function or `local_function_declaration` for a local one.
- **Elixir:** bundled grammar has no `name` fields (`--list --name` finds nothing). For a `def`, run `read FILE --list --kind call --lines N --json` and pick the `def` itself, not `defmodule` or a nested call.
- **Haskell:** `Arrows` extension is unsupported; use [line edits](lines.md) if parsing fails.

Removing an old `grammar install` step? See [migration from external grammars](migration.md#migrating-from-external-grammars).
