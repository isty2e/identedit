mod common;

use std::fs;
use std::path::Path;

use common::{failure, listed_span, read_file, run_identedit, run_identedit_with_stdin, success};
use serde_json::{Value, json};

fn fixture(name: &str) -> String {
    fs::read_to_string(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("tests/fixtures")
            .join(name),
    )
    .unwrap()
}

fn syntax_text<'a>(source: &'a str, node: &Value) -> &'a str {
    assert_eq!(node["subject"]["type"], "syntax");
    &source[listed_span(source, node)]
}

fn replace(file: &Value, node: &Value, replacement: &str) -> Value {
    let receipt = success(run_identedit_with_stdin(
        &[
            "write",
            "--json",
            file["file"].as_str().unwrap(),
            "--base",
            file["base"].as_str().unwrap(),
            "--ref",
            node["reference"].as_str().unwrap(),
            "--replace",
            "--text-file",
            "-",
        ],
        replacement,
    ));
    assert_eq!(receipt["status"], "committed");
    assert_eq!(receipt["changed"], true, "{}", file["file"]);
    receipt
}

// The edit is selected from an unfiltered inventory. Compare the entire file with
// the fixture, not just the part the provider claimed was in the selected node.
fn check_fixture(
    name: &str,
    provider: &str,
    inventory: &[(&str, Option<&str>)],
    change: (&str, &str, &str),
) {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join(name);
    let source = fixture(name);
    fs::write(&path, &source).unwrap();
    let file = read_file(path.to_str().unwrap(), &["--list", "--lines", "1-"]);
    let nodes = file["nodes"].as_array().unwrap();
    assert_eq!(file["match_count"], nodes.len());
    for &(kind, expected_name) in inventory {
        assert!(
            nodes.iter().any(|node| node["subject"]["kind"] == kind
                && expected_name.is_none_or(|s| node["names"] == json!([s]))),
            "{name}: {kind} {expected_name:?}"
        );
    }
    let (kind, old, new) = change;
    let node = nodes
        .iter()
        .find(|node| node["subject"]["kind"] == kind && syntax_text(&source, node).contains(old))
        .unwrap_or_else(|| panic!("{name}: {kind} containing {old}"));
    let receipt = replace(
        &file,
        node,
        &syntax_text(&source, node).replacen(old, new, 1),
    );
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        source.replacen(old, new, 1),
        "{name}"
    );
    let diagnostics = bundled_diagnostics(&receipt, provider);
    assert_eq!(diagnostics["total"], 0, "{name}: {diagnostics}");
}

fn bundled_diagnostics<'a>(receipt: &'a Value, provider: &str) -> &'a Value {
    let effect = &receipt["file_effects"][0];
    assert_eq!(effect["provider"], format!("tree-sitter-{provider}"));
    assert_eq!(effect["grammar"], "bundled");
    assert_eq!(effect["diagnostics"]["status"], "checked", "{effect}");
    &effect["diagnostics"]
}

#[test]
fn python_py_inventory_and_edit() {
    check_fixture(
        "example.py",
        "python",
        &[
            ("function_definition", Some("process_data")),
            ("function_definition", Some("helper")),
        ],
        ("function_definition", "value + 1", "value + 9"),
    );
}

#[test]
fn bash_sh_inventory_and_edit() {
    check_fixture(
        "example.sh",
        "bash",
        &[
            ("function_definition", Some("process_data")),
            ("if_statement", None),
            ("command", None),
        ],
        ("function_definition", "value + 1", "value + 2"),
    );
}

#[test]
fn zsh_inventory_and_edit() {
    check_fixture(
        "example.zsh",
        "zsh",
        &[
            ("function_definition", Some("process_data")),
            ("if_statement", None),
            ("command", None),
        ],
        ("function_definition", "value + 1", "value + 2"),
    );
}

#[test]
fn fish_inventory_and_edit() {
    check_fixture(
        "example.fish",
        "fish",
        &[
            ("function_definition", Some("process_data")),
            ("if_statement", None),
            ("command", None),
        ],
        ("function_definition", "value + 1", "value + 2"),
    );
}

#[test]
fn c_inventory_and_edit() {
    check_fixture(
        "example.c",
        "c",
        &[
            ("translation_unit", None),
            ("function_definition", None),
            ("struct_specifier", None),
        ],
        ("function_definition", "value + 1", "value - 1"),
    );
}

#[test]
fn cpp_inventory_and_edit() {
    check_fixture(
        "example.cpp",
        "cpp",
        &[
            ("translation_unit", None),
            ("class_specifier", None),
            ("function_definition", None),
        ],
        ("function_definition", "process_data", "process_more"),
    );
}

#[test]
fn csharp_cs_inventory_and_edit() {
    check_fixture(
        "example.cs",
        "c-sharp",
        &[
            ("class_declaration", Some("ExampleService")),
            ("method_declaration", Some("ProcessData")),
            ("field_declaration", None),
        ],
        ("method_declaration", "value + _offset", "value - _offset"),
    );
}

#[test]
fn css_inventory_and_edit() {
    check_fixture(
        "example.css",
        "css",
        &[("stylesheet", None), ("rule_set", None)],
        ("stylesheet", "color: red", "color: green"),
    );
}

#[test]
fn dockerfile_inventory_and_edit() {
    check_fixture(
        "example.dockerfile",
        "dockerfile",
        &[
            ("source_file", None),
            ("from_instruction", None),
            ("run_instruction", None),
        ],
        ("env_instruction", "APP_HOME=/app", "APP_HOME=/opt"),
    );
}

#[test]
fn go_inventory_and_edit() {
    check_fixture(
        "example.go",
        "go",
        &[
            ("function_declaration", Some("processData")),
            ("method_declaration", Some("helper")),
            ("type_spec", Some("Processor")),
            ("struct_type", None),
        ],
        ("function_declaration", "value + 1", "value - 1"),
    );
}

#[test]
fn hcl_inventory_and_edit() {
    check_fixture(
        "example.hcl",
        "hcl",
        &[("config_file", None), ("block", None), ("attribute", None)],
        ("attribute", "us-west-2", "us-east-1"),
    );
}

#[test]
fn html_inventory_and_edit() {
    check_fixture(
        "example.html",
        "html",
        &[("start_tag", None), ("element", None)],
        (
            "start_tag",
            "<section id=\"main\">",
            "<section id=\"next\">",
        ),
    );
}

#[test]
fn java_inventory_and_edit() {
    check_fixture(
        "example.java",
        "java",
        &[
            ("class_declaration", Some("ExampleService")),
            ("method_declaration", Some("processData")),
            ("field_declaration", None),
            ("import_declaration", None),
            ("package_declaration", None),
        ],
        ("method_declaration", "value + 1", "value - 1"),
    );
}

#[test]
fn javascript_js_inventory_and_edit() {
    check_fixture(
        "example.js",
        "javascript",
        &[
            ("function_declaration", Some("processData")),
            ("arrow_function", None),
            ("class_declaration", Some("Processor")),
        ],
        ("function_declaration", "processData", "handleData"),
    );
}

#[test]
fn javascript_jsx_inventory_and_edit() {
    check_fixture(
        "example.jsx",
        "javascript",
        &[
            ("function_declaration", Some("View")),
            ("arrow_function", None),
        ],
        (
            "function_declaration",
            "<div>Hello</div>",
            "<main>Updated</main>",
        ),
    );
}

#[test]
fn typescript_ts_inventory_and_edit() {
    check_fixture(
        "example.ts",
        "typescript",
        &[
            ("function_declaration", Some("processData")),
            ("arrow_function", None),
            ("class_declaration", Some("Processor")),
        ],
        ("arrow_function", "=> value + 1", "=> value - 1"),
    );
}

#[test]
fn tsx_inventory_and_edit() {
    check_fixture(
        "example.tsx",
        "tsx",
        &[
            ("function_declaration", Some("View")),
            ("arrow_function", None),
        ],
        (
            "function_declaration",
            "<div>Hello</div>",
            "<section>Updated</section>",
        ),
    );
}

#[test]
fn kotlin_kt_inventory_and_edit() {
    check_fixture(
        "example.kt",
        "kotlin",
        &[
            ("class_declaration", Some("ExampleService")),
            ("function_declaration", Some("processData")),
            ("property_declaration", None),
            ("package_header", None),
            ("import", None),
        ],
        (
            "function_declaration",
            "abs(value) + offset",
            "abs(value) - offset",
        ),
    );
}

#[test]
fn lua_inventory_and_edit() {
    check_fixture(
        "example.lua",
        "lua",
        &[
            ("chunk", None),
            ("table_constructor", None),
            ("function_declaration", Some("helper")),
        ],
        (
            "function_declaration",
            "value + M.offset",
            "value - M.offset",
        ),
    );
}

#[test]
fn markdown_md_inventory_and_edit() {
    check_fixture(
        "example.md",
        "markdown",
        &[
            ("document", None),
            ("atx_heading", None),
            ("list_item", None),
            ("fenced_code_block", None),
        ],
        ("atx_heading", "## Pipeline", "## Operations"),
    );
}

#[test]
fn perl_pl_inventory_and_edit() {
    check_fixture(
        "example.pl",
        "perl",
        &[
            ("function_definition", Some("process_data")),
            ("if_statement", None),
            ("package_statement", None),
        ],
        ("function_definition", "$value + 1", "$value + 2"),
    );
}

#[test]
fn php_inventory_and_edit() {
    check_fixture(
        "example.php",
        "php",
        &[
            ("function_definition", Some("process_data")),
            ("class_declaration", Some("ExampleService")),
            ("method_declaration", Some("ProcessData")),
        ],
        ("function_definition", "$value + 1", "$value + 2"),
    );
}

#[test]
fn protobuf_proto_inventory_and_edit() {
    check_fixture(
        "example.proto",
        "proto",
        &[
            ("syntax", None),
            ("enum", None),
            ("message", None),
            ("service", None),
            ("rpc", None),
        ],
        ("message", "string id = 1", "string key = 1"),
    );
}

#[test]
fn ruby_rb_inventory_and_edit() {
    check_fixture(
        "example.rb",
        "ruby",
        &[
            ("module", Some("ExampleApp")),
            ("class", Some("ExampleService")),
            ("method", Some("process_data")),
        ],
        ("method", "value + VALUE", "value - VALUE"),
    );
}

#[test]
fn rust_rs_inventory_and_edit() {
    check_fixture(
        "example.rs",
        "rust",
        &[
            ("function_item", Some("process_data")),
            ("function_signature_item", Some("checked")),
            ("static_item", Some("CAPACITY")),
            ("static_item", Some("BUFFER")),
            ("static_item", Some("r#ref")),
            ("struct_item", Some("Processor")),
            ("enum_item", Some("Mode")),
            ("impl_item", None),
        ],
        ("function_item", "process_data", "handle_data"),
    );
}

#[test]
fn rust_foreign_item_deletion_includes_visibility_and_safety() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("ffi.rs");
    let path = path.to_str().unwrap();
    let source = fixture("example.rs");
    for (kind, name, declaration) in [
        (
            "function_signature_item",
            "checked",
            "safe fn checked(value: i32) -> i32;",
        ),
        (
            "static_item",
            "CAPACITY",
            "pub safe static CAPACITY: usize;",
        ),
        ("static_item", "BUFFER", "unsafe static mut BUFFER: u8;"),
    ] {
        fs::write(path, &source).unwrap();
        let receipt = success(run_identedit(&[
            "write",
            "--json",
            path,
            "--current",
            "--kind",
            kind,
            "--name",
            name,
            "--delete",
        ]));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            source.replacen(declaration, "", 1)
        );
        assert_eq!(bundled_diagnostics(&receipt, "rust")["total"], 0);
    }
}

#[test]
fn rust_safe_remains_an_identifier_and_a_macro_path() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("identifiers.rs");
    let source = r#"extern crate self as safe;
#[macro_export]
macro_rules! safe { ($name:ident) => { fn $name(); } }
pub mod ffi { pub use crate::safe as m; }
unsafe extern "C" {
    safe!(direct);
    safe::safe!(qualified);
    safe::ffi::m!(nested);
    ::safe::safe!(absolute);
}
fn safe() {}
fn run() { safe(); r#safe(); }
mod types { type safe = u8; fn get<'safe>(x: &'safe safe) -> safe { *x } }
struct S { pub safe: bool }
"#;
    fs::write(&path, source).unwrap();
    let file = read_file(path.to_str().unwrap(), &["--list", "--lines", "1-"]);
    let nodes = file["nodes"].as_array().unwrap();
    for kind in ["function_item", "type_item", "field_declaration"] {
        assert!(
            nodes
                .iter()
                .any(|node| node["subject"]["kind"] == kind && node["names"] == json!(["safe"])),
            "{kind}"
        );
    }
    let calls: Vec<_> = nodes
        .iter()
        .filter(|node| node["subject"]["kind"] == "macro_invocation")
        .map(|node| syntax_text(source, node))
        .collect();
    assert_eq!(
        calls,
        [
            "safe!(direct)",
            "safe::safe!(qualified)",
            "safe::ffi::m!(nested)",
            "::safe::safe!(absolute)"
        ]
    );
}

#[test]
fn rust_missing_function_name_reports_source_line_and_proposal_span() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("broken.rs");
    let path = path.to_str().unwrap();
    let broken = "fn before() {}\nfn () {}";
    fs::write(path, "fn before() {}").unwrap();
    let preview = success(run_identedit(&[
        "preview",
        "--json",
        path,
        "--current",
        "--kind",
        "function_item",
        "--name",
        "before",
        "--replace",
        "--text",
        broken,
    ]));
    let diagnostics = bundled_diagnostics(&preview, "rust");
    assert_eq!(diagnostics["total"], 1);
    let finding = &diagnostics["entries"][0];
    assert_eq!(finding["kind"], "syntax_error");
    let span = &finding["span"];
    let start = span["start"].as_u64().unwrap() as usize;
    let end = span["end"].as_u64().unwrap() as usize;
    assert!(
        broken.find('\n').unwrap() < start && start <= end && end <= broken.len(),
        "{span}"
    );

    fs::write(path, broken).unwrap();
    let report = failure(run_identedit(&[
        "read", path, "--json", "--list", "--lines", "1-",
    ]));
    assert_eq!(report["error"]["type"], "parse_failure");
    assert_eq!(report["error"]["line"], 2);
}

#[test]
fn scss_inventory_and_edit() {
    check_fixture(
        "example.scss",
        "scss",
        &[
            ("stylesheet", None),
            ("rule_set", None),
            ("mixin_statement", Some("card")),
            ("function_statement", Some("doubled")),
            ("include_statement", None),
        ],
        ("mixin_statement", "8px", "9px"),
    );
}

#[test]
fn sql_inventory_and_edit() {
    check_fixture(
        "example.sql",
        "sql",
        &[
            ("program", None),
            ("statement", None),
            ("create_table", None),
        ],
        ("statement", "WHERE id = 1", "WHERE id = 2"),
    );
}

#[test]
fn swift_inventory_and_edit() {
    check_fixture(
        "example.swift",
        "swift",
        &[
            ("source_file", None),
            ("import_declaration", None),
            ("protocol_declaration", Some("Processor")),
            ("class_declaration", Some("ExampleService")),
            ("function_declaration", Some("processData")),
        ],
        ("function_declaration", "value + offset", "value - offset"),
    );
}

#[test]
fn xml_inventory_and_edit() {
    check_fixture(
        "example.xml",
        "xml",
        &[
            ("document", None),
            ("element", None),
            ("Attribute", None),
            ("Comment", None),
            ("CDSect", None),
            ("StyleSheetPI", None),
        ],
        ("element", "Agent <safe> content", "Agent <safe> text"),
    );
}

#[test]
fn filtered_references_replace_one_definition_and_report_invalid_results() {
    let dir = tempfile::tempdir().unwrap();
    for (name, provider, kind, definition) in [
        (
            "example.dart",
            "dart",
            "method_declaration",
            "int bump(int n) => n + 1;",
        ),
        (
            "example.ex",
            "elixir",
            "call",
            "def bump(n) when is_integer(n), do: n + 1",
        ),
        ("example.hs", "haskell", "function", "bump n = n + 1"),
        (
            "example.zig",
            "zig",
            "function_declaration",
            "pub fn bump(n: i32) i32 {\n    return n + 1;\n}",
        ),
    ] {
        let path = dir.path().join(name);
        let source = fixture(name).replace("\r\n", "\n");
        for (expression, broken) in [("1 + n", false), ("(", true)] {
            fs::write(&path, &source).unwrap();
            let file = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
            let node = file["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .find(|node| syntax_text(&source, node) == definition)
                .unwrap_or_else(|| panic!("{name}: expected {kind} spanning {definition}"));
            assert_eq!(node["subject"]["kind"], kind);

            let updated = definition.replace("n + 1", expression);
            let receipt = replace(&file, node, &updated);
            assert_eq!(
                fs::read_to_string(&path).unwrap(),
                source.replace("n + 1", expression),
                "{name}"
            );
            let diagnostics = bundled_diagnostics(&receipt, provider);
            if broken {
                assert_eq!(diagnostics["entries"][0]["kind"], "syntax_error", "{name}");
            } else {
                assert_eq!(diagnostics["total"], 0, "{name}: {diagnostics}");
            }
        }
    }
}

#[test]
fn both_yaml_extensions_support_syntax_references() {
    check_fixture(
        "example.yaml",
        "yaml",
        &[("block_mapping_pair", None)],
        ("integer_scalar", "2", "5"),
    );
    check_fixture(
        "example_alias.yml",
        "yaml",
        &[("block_mapping_pair", None)],
        ("boolean_scalar", "true", "false"),
    );
}

#[test]
fn web_fixtures_preserve_nearby_rules_and_elements() {
    for (name, old, new) in [
        ("realistic_normalize.css", "margin: 0;", "margin: 1px;"),
        ("complex_openprops.css", "--space: 1rem", "--space: 2rem"),
        (
            "complex_bootstrap_escape.css",
            "background-repeat: no-repeat",
            "background-repeat: repeat",
        ),
        ("minified_bundle.css", ".mini-card{", ".new-card{"),
    ] {
        check_fixture(name, "css", &[], ("rule_set", old, new));
    }
    for (name, old) in [
        ("realistic_pico.html", "<main class=\"container\">"),
        (
            "complex_bootstrap_dashboard.html",
            "<main id=\"dashboard-main\" class=\"container-fluid py-3\">",
        ),
        (
            "complex_vite_like_webapp.html",
            "<main id=\"app-main\" class=\"app-shell\">",
        ),
        (
            "minified_dashboard.html",
            "<main id=\"mini-main\" class=\"grid\">",
        ),
    ] {
        check_fixture(name, "html", &[], ("start_tag", old, "<main data-updated>"));
    }
}

#[test]
fn type_and_enum_references_exclude_surrounding_declarations() {
    check_fixture(
        "example.go",
        "go",
        &[],
        ("type_spec", "value int", "value int\n\tfactor int"),
    );
    check_fixture(
        "example.rs",
        "rust",
        &[],
        ("enum_item", "Slow,", "Slow,\n    Turbo,"),
    );
}

#[test]
fn mixed_case_extensions_and_basenames_preserve_the_original_byte_ranges() {
    let dir = tempfile::tempdir().unwrap();
    for (fixture_name, alias, kind, token) in [
        ("example.cpp", "test.HPP", "class_specifier", "Processor"),
        (
            "example.sh",
            ".bashrc",
            "function_definition",
            "process_data",
        ),
        (
            "example.zsh",
            ".zshrc",
            "function_definition",
            "process_data",
        ),
        (
            "example.dockerfile",
            "Dockerfile",
            "run_instruction",
            "echo",
        ),
        (
            "example.dockerfile",
            "Containerfile",
            "run_instruction",
            "echo",
        ),
        ("example.hcl", "test.TF", "attribute", "us-west-2"),
        (
            "example.kt",
            "test.KTS",
            "function_declaration",
            "processData",
        ),
        (
            "example.pl",
            "test.PM",
            "function_definition",
            "process_data",
        ),
        ("example.html", "test.HTM", "start_tag", "section"),
        ("example.md", "test.MARKDOWN", "atx_heading", "Pipeline"),
    ] {
        let path = dir.path().join(alias);
        let source = fixture(fixture_name);
        fs::write(&path, &source).unwrap();
        let file = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
        assert!(
            file["nodes"]
                .as_array()
                .unwrap()
                .iter()
                .any(|node| syntax_text(&source, node).contains(token)),
            "{alias}"
        );
    }
}

#[test]
fn references_count_the_bom_and_keep_unedited_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    for (ext, kind, token) in [
        ("c", "function_definition", "process_data"),
        ("cs", "method_declaration", "ProcessData"),
        ("java", "method_declaration", "processData"),
        ("js", "function_declaration", "processData"),
        ("py", "function_definition", "process_data"),
        ("kt", "function_declaration", "processData"),
        ("lua", "function_declaration", "helper"),
        ("rb", "method", "process_data"),
        ("swift", "function_declaration", "processData"),
        ("md", "atx_heading", "Pipeline"),
        ("scss", "mixin_statement", "card"),
        ("sql", "statement", "identedit"),
        ("dockerfile", "run_instruction", "hello"),
        ("xml", "element", "Identedit"),
        ("hcl", "attribute", "us-west-2"),
        ("proto", "message", "Request"),
    ] {
        let path = dir.path().join(format!("test.{}", ext.to_uppercase()));
        let body = fixture(&format!("example.{ext}"))
            .replace("\r\n", "\n")
            .replace('\n', "\r\n");
        let source = format!("\u{feff}{body}");
        fs::write(&path, &source).unwrap();
        let file = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
        let node = file["nodes"]
            .as_array()
            .unwrap()
            .iter()
            .find(|node| syntax_text(&source, node).contains(token))
            .unwrap_or_else(|| panic!("{ext}"));
        let text = syntax_text(&source, node);
        assert!(!text.starts_with('\u{feff}'), "{ext}");
        replace(&file, node, &text.replacen(token, "updated", 1));
        let offset = listed_span(&source, node).start;
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!(
                "{}{}",
                &source[..offset],
                source[offset..].replacen(token, "updated", 1)
            ),
            "{ext}"
        );
    }
}

#[test]
fn malformed_sources_fail_structural_reads_and_writes_in_the_selected_provider() {
    let root = tempfile::tempdir().unwrap();
    for (extension, provider, source) in [
        ("sh", "tree-sitter-bash", "broken() {\n  echo \"oops\"\n"),
        ("c", "tree-sitter-c", "int broken( {\n    return 1;\n}\n"),
        (
            "h",
            "tree-sitter-c-cpp-header",
            "int broken( {\n    return 1;\n}\n",
        ),
        (
            "cpp",
            "tree-sitter-cpp",
            "int broken( {\n    return 1;\n}\n",
        ),
        (
            "cs",
            "tree-sitter-c-sharp",
            "public class Broken {\n    public int Run() {\n        return 1\n}\n",
        ),
        ("css", "tree-sitter-css", "body { color: red;\n"),
        ("dart", "tree-sitter-dart", "void main( {\n"),
        (
            "dockerfile",
            "tree-sitter-dockerfile",
            "FROM alpine:3.20\nRUN [\"echo\", \"hello\"\n",
        ),
        (
            "ex",
            "tree-sitter-elixir",
            "defmodule Counter do\n  def broken( do\n",
        ),
        ("fish", "tree-sitter-fish", "function broken\n  echo oops\n"),
        (
            "hs",
            "tree-sitter-haskell",
            "module Counter where\nbump n = (\n",
        ),
        (
            "hcl",
            "tree-sitter-hcl",
            "resource \"aws_s3_bucket\" \"logs\" {\n  bucket = \"identedit-logs\"\n",
        ),
        ("html", "tree-sitter-html", "<html><body><"),
        (
            "java",
            "tree-sitter-java",
            "public class Broken {\n    public void run() {\n        System.out.println(\"x\")\n",
        ),
        (
            "kt",
            "tree-sitter-kotlin",
            "class Broken {\n    fun run(value: Int): Int {\n        return value + 1\n",
        ),
        (
            "lua",
            "tree-sitter-lua",
            "function broken(value)\n  if value > 0 then\n    return value + 1\n",
        ),
        (
            "pl",
            "tree-sitter-perl",
            "sub broken {\n    my ($value) = @_;\n    return $value + 1;\n",
        ),
        (
            "php",
            "tree-sitter-php",
            "<?php\nfunction broken(int $value): int\n{\n    return $value + 1;\n",
        ),
        (
            "proto",
            "tree-sitter-proto",
            "syntax = \"proto3\";\n\nmessage Broken {\n  string id = 1;\n",
        ),
        (
            "rb",
            "tree-sitter-ruby",
            "class Broken\n  def run(value)\n    value + 1\n",
        ),
        (
            "rb",
            "tree-sitter-ruby",
            "class Broken\n  DOC = <<~RUBY\n    this heredoc never terminates\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "unsafe extern \"C\" { fn f() }\nfn broken() {}\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "extern \"C\" { safe fn f(); }\nfn broken() {}\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "unsafe extern \"C\" { safe unsafe fn f(); }\nfn broken() {}\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "unsafe extern \"C\" { safe static ref X: u32; }\nfn broken() {}\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "unsafe extern \"C\" { static ref X: u32; }\nfn broken() {}\n",
        ),
        (
            "rs",
            "tree-sitter-rust",
            "unsafe extern \"C\" { unsafe static ref: u32; }\nfn broken() {}\n",
        ),
        (
            "scss",
            "tree-sitter-scss",
            "$primary: #0a84ff;\n@mixin broken($value) {\n  color: $value;\n",
        ),
        (
            "scss",
            "tree-sitter-scss",
            "/* broken comment\n$primary: #0a84ff;\n",
        ),
        (
            "sql",
            "tree-sitter-sql",
            "CREATE TABLE users (\n  id INTEGER PRIMARY KEY,\n  name TEXT\n",
        ),
        ("sql", "tree-sitter-sql", "/* broken comment\nSELECT 1;\n"),
        (
            "swift",
            "tree-sitter-swift",
            "final class Broken {\n    func run(_ value: Int) -> Int {\n        return value + 1\n",
        ),
        (
            "xml",
            "tree-sitter-xml",
            "<?xml version=\"1.0\"?><root><item><name>broken</name></root>",
        ),
        (
            "yaml",
            "tree-sitter-yaml",
            "service:\n  name: identedit\n  retries: [1,2\n",
        ),
        ("zig", "tree-sitter-zig", "pub fn broken( { return 1;\n"),
        (
            "zsh",
            "tree-sitter-zsh",
            "broken() {\n  print -r -- \"oops\"\n",
        ),
        (
            "js",
            "tree-sitter-javascript",
            "function broken( {\n  return 1;\n}\n",
        ),
        (
            "jsx",
            "tree-sitter-javascript",
            "function View() {\n  return <div>;\n}\n",
        ),
        (
            "ts",
            "tree-sitter-typescript",
            "function broken(value: number {\n  return value;\n}\n",
        ),
        (
            "tsx",
            "tree-sitter-tsx",
            "export function View(): JSX.Element {\n  return <div>;\n}\n",
        ),
        ("py", "tree-sitter-python", "def broken(:\n"),
        (
            "toml",
            "tree-sitter-toml",
            "title = \"broken\"\n[server\nport = 8080\n",
        ),
        ("json", "json", "{\"x\": [1,}\n"),
    ] {
        let file = root.path().join(format!("source.{extension}"));
        let path = file.to_str().unwrap();
        fs::write(path, source).unwrap();
        let targets = if matches!(extension, "json" | "toml") {
            &["--config-path", "x"][..]
        } else if extension == "rs" {
            &["--kind", "function_item", "--name", "broken"]
        } else {
            &["--kind", "function_definition", "--name", "broken"]
        };
        let edit = [
            &["write", "--json", path, "--current"][..],
            targets,
            &["--delete"],
        ]
        .concat();
        for args in [
            &["read", path, "--json", "--list", "--lines", "1-"][..],
            &edit,
        ] {
            let result = failure(run_identedit(args));
            let error = &result["error"];
            assert_eq!(error["type"], "parse_failure", "{extension}: {result}");
            assert!(error.get("stage").is_none());
            assert!(error.get("candidates").is_none());
            let message = error["message"].as_str().unwrap();
            for term in ["unsupported", "--base", "--lines"] {
                assert!(message.contains(term), "{message}");
            }
            assert!(
                error["message"].as_str().unwrap().contains(provider),
                "{result}"
            );
            assert!(result.get("files").is_none());
            assert_eq!(fs::read_to_string(path).unwrap(), source);
        }
    }
}

#[test]
fn malformed_text_is_not_a_missing_match_and_binary_reads_need_no_parser() {
    let root = tempfile::tempdir().unwrap();
    for (ext, text) in [
        ("js", "function f() {}\0\n"),
        ("jsx", "function f() {}\0\n"),
        ("ts", "function f() {}\0\n"),
        ("tsx", "function f() {}\0\n"),
        ("py", "\u{feff}def f(): pass\0\n"),
        ("cs", "class Broken {\0}\n"),
        ("java", "class Broken {\0}\n"),
        ("sql", "\u{feff}SELECT 1;\0\n"),
        ("fish", "function run\n  echo ok\nend\0"),
        ("php", "<?php\nfunction run(): int {\n    return 1;\n}\0"),
        (
            "rb",
            "class Example\n\0def process_data(value)\n  value + 1\nend\n",
        ),
        ("scss", "$primary: #0a84ff;\n\0@mixin card($x){color:$x;}"),
    ] {
        let path = root.path().join(format!("sample.{ext}"));
        let path = path.to_str().unwrap();
        fs::write(path, text).unwrap();
        let malformed = failure(run_identedit(&[
            "read", path, "--list", "--lines", "1-", "--json",
        ]));
        assert_eq!(malformed["error"]["type"], "parse_failure", "{ext}");
        let bytes = [text.as_bytes(), &[0xff]].concat();
        fs::write(path, &bytes).unwrap();
        let base = read_file(path, &["--base-only"]);
        assert!(base["base"].is_string());
        for args in [
            &["read", path, "--list", "--lines", "1-", "--json"][..],
            &[
                "write",
                "--json",
                path,
                "--current",
                "--kind",
                "function_definition",
                "--name",
                "f",
                "--delete",
            ],
        ] {
            let result = failure(run_identedit(args));
            assert_eq!(
                result["error"]["type"], "invalid_request",
                "{ext}: {result}"
            );
            assert_eq!(fs::read(path).unwrap(), bytes);
        }
    }
}

#[test]
fn headers_can_switch_dialects_and_report_joint_rejection_without_a_spurious_span() {
    let root = tempfile::tempdir().unwrap();
    let path = root.path().join("source.H");
    let path = path.to_str().unwrap();
    let c = "int configure(value)\rint value;\r{\r    return value;\r}\r";
    let cpp = "class Target { public: int value() { return 1; } };\n";
    for (source, kind) in [
        (c, "function_definition"),
        (
            "void configure(int values[static 4]);\n",
            "function_declarator",
        ),
        (
            "\u{feff}class HeaderValue { public: int value; };\n",
            "class_specifier",
        ),
        ("", "translation_unit"),
    ] {
        fs::write(path, source).unwrap();
        assert_eq!(
            read_file(path, &["--list", "--kind", kind])["match_count"],
            1,
            "{source:?}"
        );
    }
    for (before, after, valid) in [
        (c, cpp, true),
        (cpp, c, true),
        (cpp, "int broken( {", false),
    ] {
        fs::write(path, before).unwrap();
        let file = read_file(path, &["--list", "--kind", "translation_unit"]);
        let receipt = replace(&file, &file["nodes"][0], after);
        let row = &receipt["file_effects"][0];
        assert_eq!(row["grammar"], "c_or_cpp");
        assert_eq!(
            row["diagnostics"]["entries"],
            if valid {
                json!([])
            } else {
                json!([{"kind":"syntax_error"}])
            }
        );
        assert_eq!(
            fs::read_to_string(path).unwrap().trim_end(),
            after.trim_end()
        );
        if !valid {
            let report = failure(run_identedit(&[
                "read", path, "--list", "--lines", "1-", "--json",
            ]));
            assert_eq!(report["error"]["type"], "parse_failure");
            assert!(report["error"].get("line").is_none());
        }
    }
}

#[test]
fn strings_comments_and_embedded_languages_do_not_invent_nodes() {
    let dir = tempfile::tempdir().unwrap();
    for (ext, kind, token, source) in [
        (
            "fish",
            "function_definition",
            "real_function",
            "# function fake\n#   echo no\n# end\n\nfunction real_function\n  echo yes\nend\n",
        ),
        (
            "fish",
            "switch_statement",
            "case run",
            "switch $argv[1]\ncase run\n  echo run\ncase '*'\n  echo other\nend\n",
        ),
        (
            "php",
            "function_definition",
            "render_title",
            "<html><body><?php\nfunction render_title(string $text): string\n{\n    return strtoupper($text);\n}\n?></body></html>\n",
        ),
        (
            "php",
            "function_definition",
            "real_function",
            "<?php\n$template = <<<HTML\nfunction fake(int $x): int { return $x; }\nHTML;\n\nfunction real_function(int $value): int\n{\n    return $value + 1;\n}\n",
        ),
        (
            "proto",
            "message",
            "message Real",
            "syntax = \"proto3\";\n\n// message Fake { string x = 1; }\n/*\nmessage AlsoFake {\n  string y = 1;\n}\n*/\nmessage Real {\n  string id = 1;\n}\n",
        ),
        (
            "md",
            "atx_heading",
            "Real Heading",
            "# Real Heading\n\n```python\n# fake heading\ndef helper():\n    return 1\n```\n",
        ),
        (
            "rb",
            "method",
            "def real",
            "class Example\n  def real(value)\n    value + 1\n  end\n\n  DOC = <<~RUBY\n    def fake(value)\n      value + 2\n    end\n  RUBY\nend\n",
        ),
        (
            "rb",
            "singleton_method",
            "self.build",
            "class Builder\n  def self.build(value)\n    value + 1\n  end\nend\n",
        ),
        (
            "scss",
            "mixin_statement",
            "@mixin real",
            "/*\n@mixin fake($x) {\n  color: $x;\n}\n*/\n\n@mixin real($x) {\n  color: $x;\n}\n",
        ),
        (
            "xml",
            "EmptyElemTag",
            "<real/>",
            "<root><!-- <ghost/> --><![CDATA[<ghost/>]]><real/></root>",
        ),
        (
            "py",
            "function_definition",
            "def real",
            "s = \"\"\"\ndef fake(): pass\n\"\"\"\ndef real():\n    return 1\n",
        ),
    ] {
        let path = dir.path().join(format!("test.{ext}"));
        fs::write(&path, source).unwrap();
        let page = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
        assert_eq!(page["match_count"], 1, "{source}: {page}");
        assert!(
            syntax_text(source, &page["nodes"][0]).contains(token),
            "{source}"
        );
    }
}

#[test]
fn sql_statement_ranges_follow_the_tree_not_semicolons_or_display_columns() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.sql");
    for (source, token, count) in [
        (
            "WITH ranked AS (\n  SELECT id, ROW_NUMBER() OVER (ORDER BY id) AS rn FROM users\n)\nSELECT id FROM ranked WHERE rn = 1;\n",
            "FROM ranked",
            2,
        ),
        (
            "SELECT \"Display Name\", '한글😀' AS label FROM \"User Events\";\n",
            "'한글😀'",
            1,
        ),
        (
            "INSERT INTO logs(message) VALUES ('alpha;beta');\nSELECT count(*) FROM logs;\n",
            "'alpha;beta'",
            2,
        ),
        (
            "CREATE TABLE users (\rid INTEGER PRIMARY KEY,\rname TEXT NOT NULL\r);\rSELECT id FROM users;\r",
            "\rname TEXT",
            2,
        ),
        ("SELECT 1; -- ; ; ;\nSELECT 2;\n", "SELECT 1", 2),
    ] {
        fs::write(&file, source).unwrap();
        let page = read_file(file.to_str().unwrap(), &["--list", "--kind", "statement"]);
        let nodes = page["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), count);
        assert!(syntax_text(source, &nodes[0]).contains(token));
        assert!(
            nodes
                .windows(2)
                .all(|w| listed_span(source, &w[0]).start < listed_span(source, &w[1]).start)
        );
    }
}

#[test]
fn filtered_edits_preserve_module_syntax_and_literal_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    for (suffix, kind, source, old, new) in [
        (
            "pyi",
            "function_definition",
            "from typing import overload\n@overload\ndef fetch(key: str) -> bytes: ...\n@overload\ndef fetch(key: int) -> str: ...\n",
            "-> bytes",
            "-> str",
        ),
        (
            "pyw",
            "function_definition",
            "import tkinter as tk\ndef main():\n    tk.Tk().title('편집')\nmain()\n",
            "'편집'",
            "'설정'",
        ),
        (
            "mjs",
            "function_declaration",
            "export async function load(path) { return import(path); }\n",
            "import(path)",
            "import(path.href)",
        ),
        (
            "cjs",
            "function_declaration",
            "function load(path) { return require(path); }\nmodule.exports = load;\n",
            "require(path)",
            "require(path.name)",
        ),
        (
            "mts",
            "function_declaration",
            "export function identity<T>(value: T): T { return value; }\n",
            "return value",
            "return (value)",
        ),
        (
            "cts",
            "function_declaration",
            "function trim(s: string): string { return s; }\nexport = trim;\n",
            "return s;",
            "return s.trim();",
        ),
        (
            "exs",
            "call",
            "fun.(a) do\n  a\nend\n",
            "fun.(a)",
            "fun.(b)",
        ),
        (
            "tsx",
            "function_declaration",
            "type Box<T> = { value: T };\n\nconst identity = <T,>(value: T): T => value;\n\nexport function View<T extends { id: number }>(props: T): JSX.Element {\n  return <section>{identity<Box<number>>({ value: props.id }).value}</section>;\n}\n",
            "section",
            "article",
        ),
        (
            "tsx",
            "function_declaration",
            "function View(): JSX.Element {\r  return <div>Hello</div>;\r}\rconst untouched = () => <span>ok</span>;\r",
            "div",
            "main",
        ),
        (
            "ts",
            "function_declaration",
            "function processData(value: number): number {\r\n  return value + 1;\r\n}\r\nfunction untouched(value: number): number {\r\n  return value + 2;\r\n}\r\n",
            "+ 1",
            "- 1",
        ),
        (
            "css",
            "rule_set",
            "\u{feff}.token{color:red}\r.panel{padding:1rem}\r",
            "red",
            "#0f172a",
        ),
    ] {
        let path = dir.path().join(format!("sample.{suffix}"));
        fs::write(&path, source).unwrap();
        let path = path.to_str().unwrap();
        let file = read_file(path, &["--list", "--kind", kind]);
        assert_eq!(file, read_file(path, &["--list", "--kind", kind]));
        if suffix == "tsx" {
            assert_eq!(
                read_file(path, &["--list", "--kind", "arrow_function"])["match_count"],
                1
            );
            assert_eq!(file["nodes"][0]["names"], json!(["View"]));
        }
        let node = &file["nodes"][0];
        let receipt = replace(&file, node, &syntax_text(source, node).replace(old, new));
        let diagnostics = &receipt["file_effects"][0]["diagnostics"];
        assert_eq!(diagnostics["status"], "checked", "{suffix}");
        assert_eq!(diagnostics["total"], 0, "{suffix}: {diagnostics}");
        assert_eq!(fs::read_to_string(path).unwrap(), source.replace(old, new));
    }
}

#[test]
fn duplicates_with_identical_source_have_independently_editable_references() {
    let dir = tempfile::tempdir().unwrap();
    for (name, source, kind, token, expected_count) in [
        ("a.c", fixture("duplicate_functions.c"), "function_definition", "configure", 2),
        ("a.java", fixture("duplicate_methods.java"), "method_declaration", "configure", 2),
        ("a.py", fixture("ambiguous.py"), "function_definition", "duplicate", 2),
        ("a.xml", fixture("example.xml"), "element", "<name>Identedit</name>", 2),
        ("a.css", fixture("complex_bootstrap_escape.css"), "rule_set", r".btn\:primary", 2),
        ("a.css", fixture("complex_openprops.css"), "rule_set", ".chip", 2),
        ("a.css", fixture("stress_css_duplicate_media.css"), "rule_set", ".alert-pill", 3),
        ("a.html", fixture("stress_html_duplicate_sections.html"), "element", "<li class=\"dup-item\"", 12),
        ("a.html", fixture("complex_bootstrap_dashboard.html"), "element", "<li class=\"nav-item\"><a href=\"#overview\"", 2),
        ("a.html", fixture("complex_vite_like_webapp.html"), "element", "<li class=\"queue-item\"><button type=\"button\">Retry", 3),
        ("a.dockerfile", "FROM alpine:3.20\nRUN echo hello\nRUN echo hello\n".into(), "run_instruction", "RUN echo", 2),
        ("a.md", "## Repeat\n\nalpha\n\n".repeat(2), "atx_heading", "Repeat", 2),
        ("a.sql", "SELECT id FROM users WHERE id = 1;\n".repeat(2), "statement", "SELECT id", 2),
        ("a.hcl", "locals {\n  project = \"identedit\"\n}\n\n".repeat(2), "attribute", "project", 2),
        ("a.kt", "fun configure(value: Int): Int {\n    return value + 1\n}\n\n".repeat(2), "function_declaration", "configure", 2),
        ("a.lua", "function helper(value)\n  return value + 1\nend\n\n".repeat(2), "function_declaration", "helper", 2),
        ("a.fish", "function configure\n  echo ok\nend\n\n".repeat(2), "function_definition", "configure", 2),
        ("a.scss", "@mixin configure($value) {\n  color: $value;\n}\n\n".repeat(2), "mixin_statement", "configure", 2),
        ("a.scss", "@function tone($value) {\n  @return $value * 2;\n}\n\n".repeat(2), "function_statement", "tone", 2),
        ("a.php", format!("<?php\n{}", "function configure() { return 1; }\n".repeat(2)), "function_definition", "configure", 2),
        ("a.proto", format!("syntax = \"proto3\";\n{}", "message Repeat { string value = 1; }\n".repeat(2)), "message", "Repeat", 2),
        ("a.js", "function configure() { return 1; }\n".repeat(2), "function_declaration", "configure", 2),
        ("a.ts", "function configure(): number { return 1; }\n".repeat(2), "function_declaration", "configure", 2),
        ("a.cs", "public class First { private void Configure() {} }\npublic class Second { private void Configure() {} }\n".into(), "method_declaration", "Configure", 2),
        ("a.swift", "class A { func configure() {} }\nclass B { func configure() {} }\n".into(), "function_declaration", "configure", 2),
        ("a.rb", "class Service\n  def configure(value)\n    value + 1\n  end\nend\n\n".repeat(2), "method", "configure", 2),
    ] {
        let file = dir.path().join(name);
        fs::write(&file, &source).unwrap();
        let page = read_file(file.to_str().unwrap(), &["--list", "--kind", kind]);
        let nodes: Vec<_> = page["nodes"].as_array().unwrap().iter().filter(|node| {
            let text = syntax_text(&source, node);
            if kind == "element" { text.starts_with(token) } else { text.contains(token) }
        }).collect();
        assert_eq!(nodes.len(), expected_count, "{name}: {token}");
        let selected = nodes.last().unwrap();
        assert_ne!(nodes[0]["reference"], selected["reference"], "{name}");
        let replacement = syntax_text(&source, selected).replacen(token, "updated", 1);
        replace(&page, selected, &replacement);
        let mut expected = source.clone();
        let start = source.rfind(token).unwrap();
        expected.replace_range(start..start + token.len(), "updated");
        assert_eq!(fs::read_to_string(file).unwrap(), expected, "{name}");
    }
}

#[test]
fn nested_rules_and_web_landmarks_are_syntax_not_substrings_of_a_parent() {
    let dir = tempfile::tempdir().unwrap();
    for (name, kind, needles) in [
        ("realistic_normalize.css", "rule_set", &[".dashboard"][..]),
        (
            "complex_openprops.css",
            "rule_set",
            &[
                ".dashboard :where(.card)",
                ".dashboard > .card",
                ".card-grid > .card",
            ],
        ),
        (
            "complex_bootstrap_escape.css",
            "rule_set",
            &[r".icon\+badge", r".menu\@panel", r".grid\@md > .card\+card"],
        ),
        (
            "realistic_pico.html",
            "start_tag",
            &["<nav", "<main", "<form", "<table", "<footer"],
        ),
        (
            "complex_bootstrap_dashboard.html",
            "start_tag",
            &["<template", "<main"],
        ),
        (
            "complex_vite_like_webapp.html",
            "start_tag",
            &[
                "<style",
                "<script type=\"importmap\"",
                "<script type=\"module\"",
                "<template",
                "<noscript",
            ],
        ),
    ] {
        let path = dir.path().join(name);
        let source = fixture(name);
        fs::write(&path, &source).unwrap();
        let page = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
        for &needle in needles {
            assert!(
                page["nodes"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .any(|node| syntax_text(&source, node).starts_with(needle)),
                "{name}: {needle}"
            );
        }
    }
    let source = "@media screen and (min-width: 768px) {\n  .dashboard {\n    .card {\n      color: red;\n    }\n  }\n}\n";
    let path = dir.path().join("nested.scss");
    fs::write(&path, source).unwrap();
    let page = read_file(path.to_str().unwrap(), &["--list", "--kind", "rule_set"]);
    assert_eq!(page["match_count"], 2);
    assert!(syntax_text(source, &page["nodes"][1]).starts_with(".card"));
}

#[test]
fn nameless_nodes_do_not_borrow_a_name_from_another_node() {
    let dir = tempfile::tempdir().unwrap();
    for (name, kind) in [
        ("example.dart", "method_declaration"),
        ("example.js", "arrow_function"),
        ("example.tsx", "arrow_function"),
        ("example.css", "rule_set"),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, fixture(name)).unwrap();
        let path = path.to_str().unwrap();
        let page = read_file(path, &["--list", "--kind", kind]);
        let nodes = page["nodes"].as_array().unwrap();
        assert!(!nodes.is_empty());
        assert!(nodes.iter().all(|n| n.get("names").is_none()));
        assert_eq!(
            read_file(path, &["--list", "--kind", kind, "--name", "*"])["match_count"],
            0
        );
    }
}

#[test]
fn large_minified_sources_keep_every_hit_on_the_same_line() {
    let dir = tempfile::tempdir().unwrap();
    let css = (0..400)
        .map(|i| format!(".card{i}{{padding:1rem;border:1px solid #cbd5e1;color:#0f172a}}"))
        .collect::<String>();
    let html = (0..300)
        .map(|i| format!("<section class=\"card\"><h2>item-{i}</h2><p>ok</p></section>"))
        .collect::<String>();
    for (name, kind, source, count) in [
        (
            "large.css",
            "rule_set",
            format!(":root{{--ink:#111}}{css}"),
            401,
        ),
        (
            "large.html",
            "start_tag",
            format!("<main>{html}</main>"),
            901,
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, &source).unwrap();
        let page = read_file(path.to_str().unwrap(), &["--list", "--kind", kind]);
        assert_eq!(page["match_count"], count);
        let nodes = page["nodes"].as_array().unwrap();
        assert_eq!(nodes.len(), count);
        assert!(nodes.iter().all(|n| n["covering_lines"] == json!([1, 1])));
    }
}
