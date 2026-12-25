# Rust grammar for Identedit

This is a patched copy of `tree-sitter-rust` 0.24.2 from crates.io (upstream commit
`e2bee853694a1d3e0f6ef308fe3674542fec95d7`). The root Cargo manifest selects this copy.
The scanner, queries and `bindings/rust/lib.rs` are unchanged. The local manifest and
build script generate the C parser from JSON. See [LICENSE](LICENSE) for the grammar and
[the Tree-sitter license](src/tree_sitter/LICENSE) for the generated headers.

Upstream 0.24.2 rejects `safe fn`, `safe static` and `unsafe static` in `unsafe extern`
blocks. That prevents structural edits anywhere in the file. The change in [grammar.js](grammar.js)
keeps each qualifier inside the declaration and still accepts macro paths such as `safe!()`
and `safe::m!()`. Keep `safe` contextual: changing the general identifier rule can hide
missing tokens from error reports.

In `unsafe extern` blocks, reject the `lazy_static!` form `static ref X: T;` and keep `ref`
reserved in the name position: `static r#ref: T;` is valid, but `static ref: T;` is not.
Keep parsing initializers because `rustc` removes items disabled by `#[cfg]` before it
checks for initializers on foreign statics.

## Build and update the grammar

Cargo runs `tree-sitter-generate` on `src/grammar.json` and compiles the resulting
`parser.c` from `OUT_DIR` alongside `src/scanner.c`. Normal builds need neither Node.js
nor the Tree-sitter CLI.

To change the grammar, edit `grammar.js`, then run these commands from the Identedit
root with Node.js and Tree-sitter CLI 0.26.13 on `PATH`:

```sh
(cd crates/tree-sitter-rust && tree-sitter generate --no-parser)
cargo test --locked --test providers
```

Commit `grammar.js` with the updated `src/grammar.json` and `src/node-types.json`.
When upgrading the generator, match the CLI version to the build dependency and check
the C headers in `src/tree_sitter/` against that release.

## Return to upstream

To try a fixed release, remove the `tree-sitter-rust` patch and both `tree-sitter-generate`
profile overrides from the root `Cargo.toml`. Change the exact pin in `crates/common/Cargo.toml`
to the candidate release, update `Cargo.lock` and run the provider tests. Once the release
passes the same edit, identifier and diagnostic cases, remove this directory, its
`.gitignore` exception and the design note about the patch. Restore the usual version
range in `crates/common/Cargo.toml`.
