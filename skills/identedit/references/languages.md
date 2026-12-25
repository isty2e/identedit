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
| Dockerfile | `.dockerfile`, `.containerfile` | `Dockerfile`, `Containerfile` |
| Fish | `.fish` | |
| Go | `.go` | |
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
| Zsh | `.zsh` | `.zshrc`, `.zprofile`, `.zshenv`, `.zlogin`, `.zlogout` |

For `.h` files, Identedit tries both C++ and C and uses the C++ tree if both accept the original. Only JSON and TOML support [configuration paths](config-path-patching.md). For YAML, use [syntax nodes](structural-pipeline.md) or lines.

## Migrating from external grammars

Remove `identedit grammar install` from setup scripts, including calls with `--repo`. The current CLI neither reads nor removes old manifests and libraries. An older binary can still load them if you switch back.

Elixir, Zig and Dart were available through the installer. They aren’t bundled in this checkout. Use lines for those languages and for private formats.

An existing guarded plan or inverse keeps its recorded edits. An `installed` check reports `checker_unavailable` even if a bundled parser has the same name. Review the [diagnostics](protocol.md#syntax-diagnostics) separately from the edit. [v0.9.0 changesets](protocol.md#migration-and-rollback) need the old CLI.
