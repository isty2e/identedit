use std::{env, error::Error, fs, path::PathBuf};

fn main() -> Result<(), Box<dyn Error>> {
    println!("cargo:rerun-if-changed=src");

    let version = (
        env!("CARGO_PKG_VERSION_MAJOR").parse()?,
        env!("CARGO_PKG_VERSION_MINOR").parse()?,
        env!("CARGO_PKG_VERSION_PATCH").parse()?,
    );
    let grammar = fs::read_to_string("src/grammar.json")?;
    let (_, source) = tree_sitter_generate::generate_parser_for_grammar(&grammar, Some(version))?;
    let parser =
        PathBuf::from(env::var_os("OUT_DIR").expect("Cargo sets OUT_DIR")).join("parser.c");
    fs::write(&parser, source)?;

    let mut c_config = cc::Build::new();
    c_config.std("c11").include("src");

    #[cfg(target_env = "msvc")]
    c_config.flag("-utf-8");

    c_config
        .file(parser)
        .file("src/scanner.c")
        .compile("tree-sitter-rust");
    Ok(())
}
