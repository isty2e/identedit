# Rust grammar for Identedit

This is a patched copy of `tree-sitter-rust` 0.24.2 from crates.io (upstream commit
`e2bee853694a1d3e0f6ef308fe3674542fec95d7`). The root Cargo manifest selects this copy.
The Rust bindings, scanner, queries and original manifest (`Cargo.toml.orig` in the
published crate) are unchanged. See [LICENSE](LICENSE) for the grammar and
[the Tree-sitter license](src/tree_sitter/LICENSE) for the generated headers.

The 0.24.2 grammar rejects `safe fn`, `safe static` and `unsafe static` in `unsafe extern`
blocks. That prevents structural edits anywhere in the file. The change in [grammar.js](grammar.js)
keeps each qualifier inside the declaration and still accepts macro paths such as `safe!()`
and `safe::m!()`. Keep `safe` contextual: changing the general identifier rule can hide
missing tokens from error reports.

In `unsafe extern` blocks, reject the `lazy_static!` form `static ref X: T;` and keep `ref`
reserved in the name position: `static r#ref: T;` is valid, but `static ref: T;` is not.
Keep parsing initializers because `rustc` removes items disabled by `#[cfg]` before it
checks for initializers on foreign statics.

## Regenerate the parser

Normal builds compile the checked-in C files. To change the grammar, edit `grammar.js`, then
run these commands from the Identedit root with Node.js and Tree-sitter CLI 0.26.13 on `PATH`:

```sh
(cd crates/tree-sitter-rust && tree-sitter generate --abi 15)
cargo test --locked --test providers
```

Keep `src/parser.c`, `src/grammar.json`, `src/node-types.json` and the headers in
`src/tree_sitter/` together. Review the grammar change against the original `grammar.js`,
not the generated parse tables.

## Return to upstream

To try a fixed release, remove the root `[patch.crates-io]` entry, change the exact pin in
`crates/common/Cargo.toml` to the candidate release and update `Cargo.lock`. Run the provider
tests against that release. Once it passes the same edit, identifier and diagnostic cases,
remove this directory, its `.gitignore` exception and the design note about the patch.
Restore the usual version range in `crates/common/Cargo.toml`.
