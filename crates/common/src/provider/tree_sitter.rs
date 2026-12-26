use std::path::Path;

use crate::error::IdenteditError;

mod catalog;
mod header;
mod parser;

use catalog::{C_CPP_HEADER_PROVIDER_NAME, LANGUAGES, LanguageSpec};
pub use header::HeaderDialect;
pub use parser::{Grammar, preorder, visit_nodes};

#[derive(Clone, Copy)]
pub enum Provider {
    Language(&'static LanguageSpec),
    Json,
    COrCpp,
}

impl Provider {
    pub fn for_path(path: &Path) -> Option<Self> {
        let extension = path.extension().and_then(|s| s.to_str());
        if extension.is_some_and(|s| s.eq_ignore_ascii_case("json")) {
            return Some(Self::Json);
        }
        let normalize = |s: &str| s.trim().to_lowercase();
        let extension = extension.map(normalize);
        if extension.as_deref() == Some("h") {
            return Some(Self::COrCpp);
        }
        let basename = path.file_name().and_then(|s| s.to_str()).map(normalize);
        LANGUAGES
            .iter()
            .find(|spec| {
                extension
                    .as_deref()
                    .is_some_and(|s| spec.extensions.contains(&s))
                    || basename
                        .as_deref()
                        .is_some_and(|s| spec.basenames.contains(&s))
            })
            .map(Self::Language)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Language(spec) => spec.name,
            Self::Json => "json",
            Self::COrCpp => C_CPP_HEADER_PROVIDER_NAME,
        }
    }

    pub fn named(name: &str) -> Option<Self> {
        if name == Self::Json.name() {
            Some(Self::Json)
        } else if name == Self::COrCpp.name() {
            Some(Self::COrCpp)
        } else {
            LANGUAGES
                .iter()
                .find(|spec| spec.name == name)
                .map(Self::Language)
        }
    }

    pub fn parse_source(self, source: &[u8]) -> Result<tree_sitter::Tree, IdenteditError> {
        let (grammar, message) = match self {
            Self::Language(spec) => (Grammar::load(spec)?, spec.syntax_error_message),
            Self::Json => (Grammar::json(), "Syntax errors detected in JSON input"),
            Self::COrCpp => {
                return header::parse_c_cpp_header_with_dialect(source).map(|(tree, _)| tree);
            }
        };
        let tree = grammar.parse_tree(source)?;
        if tree.root_node().has_error() {
            return Err(IdenteditError::ParseFailure {
                provider: self.name(),
                message: message.to_owned(),
                line: detection_line(tree.root_node(), source),
            });
        }
        Ok(tree)
    }
}

fn detection_line(root: tree_sitter::Node<'_>, source: &[u8]) -> Option<usize> {
    let text = std::str::from_utf8(source).ok()?;
    let offset = preorder(root)
        .find(|node| node != &root && (node.is_error() || node.is_missing()))?
        .start_byte();
    line_at_detection(text, offset)
}

fn line_at_detection(text: &str, offset: usize) -> Option<usize> {
    // A missing token at EOF can belong to an unterminated line, never a virtual next row.
    crate::source_line_spans(text)
        .position(|span| {
            offset < span.end
                || (offset == text.len() && span.end == offset && !text.ends_with(['\r', '\n']))
        })
        .map(|index| index + 1)
}

#[cfg(test)]
mod tests {
    use super::header::parse_c_cpp_header_with_dialect;
    use super::{HeaderDialect, LanguageSpec, Provider, catalog, visit_nodes};
    use crate::error::IdenteditError;
    use crate::provider::node_text;
    use std::path::Path;

    fn routed(path: &str) -> Option<&'static str> {
        Provider::for_path(Path::new(path)).map(Provider::name)
    }

    #[test]
    fn eof_detections_name_only_real_source_lines() {
        for (text, expected) in [
            ("", None),
            ("x\r\n", None),
            ("x\n", None),
            ("x\r", None),
            ("x\r\n\r한", Some(3)),
        ] {
            assert_eq!(
                super::line_at_detection(text, text.len()),
                expected,
                "{text:?}"
            );
        }
    }

    #[test]
    fn bundled_extensions_select_the_expected_provider() {
        for (provider, extensions) in [
            ("tree-sitter-python", "py pyi pyw"),
            ("tree-sitter-c", "c"),
            ("tree-sitter-cpp", "cpp cc cxx hpp hh hxx"),
            ("tree-sitter-javascript", "js jsx mjs cjs"),
            ("tree-sitter-typescript", "ts mts cts"),
            ("tree-sitter-tsx", "tsx"),
            ("tree-sitter-rust", "rs"),
            ("tree-sitter-go", "go"),
            ("tree-sitter-dart", "dart"),
            ("tree-sitter-elixir", "ex exs"),
            ("tree-sitter-haskell", "hs"),
            ("tree-sitter-zig", "zig"),
            ("tree-sitter-dockerfile", "dockerfile containerfile"),
            ("tree-sitter-bash", "sh bash"),
            ("tree-sitter-zsh", "zsh"),
            ("tree-sitter-fish", "fish"),
            ("tree-sitter-php", "php"),
            ("tree-sitter-perl", "pl pm"),
            ("tree-sitter-ruby", "rb"),
            ("tree-sitter-html", "html htm"),
            ("tree-sitter-css", "css"),
            ("tree-sitter-scss", "scss"),
            ("tree-sitter-markdown", "md markdown"),
            ("tree-sitter-java", "java"),
            ("tree-sitter-kotlin", "kt kts"),
            ("tree-sitter-hcl", "hcl tf"),
            ("tree-sitter-lua", "lua"),
            ("tree-sitter-c-sharp", "cs"),
            ("tree-sitter-swift", "swift"),
            ("tree-sitter-sql", "sql"),
            ("tree-sitter-proto", "proto"),
            ("tree-sitter-xml", "xml"),
            ("tree-sitter-toml", "toml"),
            ("tree-sitter-yaml", "yaml yml"),
            ("tree-sitter-c-cpp-header", "h"),
            ("json", "json"),
        ] {
            for extension in extensions.split_whitespace() {
                let file = format!("fixture.{extension}");
                assert_eq!(routed(&file), Some(provider), "{file}");
                assert_eq!(routed(&file.to_uppercase()), Some(provider), "{file}");
            }
        }
    }

    #[test]
    fn special_filenames_and_unknown_files() {
        for (provider, names) in [
            ("tree-sitter-dockerfile", "Dockerfile Containerfile"),
            (
                "tree-sitter-bash",
                ".bashrc .bash_profile .bash_login .bash_logout .bash_aliases",
            ),
            (
                "tree-sitter-zsh",
                ".zshrc .zprofile .zshenv .zlogin .zlogout",
            ),
        ] {
            for name in names.split_whitespace() {
                assert_eq!(
                    routed(&format!("dir/ {} ", name.to_uppercase())),
                    Some(provider),
                    "{name}"
                );
            }
        }
        assert_eq!(routed("a.b.Py "), Some("tree-sitter-python"));
        assert_eq!(routed("Doc\u{212A}erfile"), Some("tree-sitter-dockerfile"));
        for path in [
            "script",
            "a.unknown",
            ".json",
            "a.",
            "a.  ",
            "a.json ",
            "Dockerfile.test",
        ] {
            assert_eq!(routed(path), None, "{path}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn only_the_matching_part_of_the_filename_needs_to_be_unicode() {
        use std::ffi::OsStr;
        use std::os::unix::ffi::OsStrExt;
        let provider =
            |s: &[u8]| Provider::for_path(Path::new(OsStr::from_bytes(s))).map(Provider::name);
        assert_eq!(provider(b"\xff.py"), Some("tree-sitter-python"));
        assert_eq!(provider(b"a.\xff"), None);
    }

    #[test]
    fn loading_a_panicking_bundled_grammar_returns_a_setup_error() {
        for (load, expected) in [
            (
                (|| panic!("broken grammar")) as fn() -> tree_sitter::Language,
                "broken grammar",
            ),
            (|| std::panic::panic_any(123usize), "unknown panic payload"),
        ] {
            let spec = LanguageSpec { load, ..catalog::C };
            let err = spec.language().unwrap_err();
            assert!(
                matches!(err, IdenteditError::ParserUnavailable { message, .. } if message.contains(expected))
            );
        }
    }

    #[derive(Debug)]
    struct ObservedNode {
        kind: &'static str,
        names: Vec<String>,
        text: String,
    }

    fn parse(path: &Path, source: &[u8]) -> Result<Vec<ObservedNode>, IdenteditError> {
        let tree = Provider::for_path(path).unwrap().parse_source(source)?;
        let mut nodes = Vec::new();
        assert!(visit_nodes(tree.root_node(), source, &mut |node, names| {
            nodes.push(ObservedNode {
                kind: node.kind(),
                names,
                text: node_text(node, source).unwrap(),
            });
        }));
        Ok(nodes)
    }

    #[test]
    fn projection_preserves_unicode_and_bare_cr_offsets() {
        let source = "def 이름(value):\r    return value\r".as_bytes();
        let nodes = parse(Path::new("fixture.py"), source).unwrap();
        let function = nodes
            .iter()
            .find(|node| node.kind == "function_definition")
            .unwrap();
        assert_eq!(function.names, ["이름"]);
        assert_eq!(function.text, "def 이름(value):\r    return value");
    }

    #[test]
    fn name_fields_preserve_occurrences_but_not_delimiters() {
        for (file, source, kind, expected) in [
            (
                "f.py",
                "from p import a, b as c, a\n",
                "import_from_statement",
                &["a", "b as c", "a"][..],
            ),
            (
                "f.go",
                "package p\nconst A, B, C = 1, 2, 3\n",
                "const_spec",
                &["A", "B", "C"],
            ),
            (
                "f.go",
                "package p\ntype S struct { Count, Value int }\n",
                "field_declaration",
                &["Count", "Value"],
            ),
            (
                "f.dart",
                "class Pair { Pair.right(); }\n",
                "constructor_signature",
                &["Pair", "right"],
            ),
            (
                "f.dart",
                "class Pair { Pair.new(); }\n",
                "constructor_signature",
                &["Pair", "new"],
            ),
            (
                "f.lua",
                "local x, y = 1, 2\n",
                "assignment_statement",
                &["x", "y"],
            ),
            ("f.lua", "function f(a,b) end\n", "parameters", &["a", "b"]),
            (
                "f.cs",
                "class C { void M() { var t = (1, save: F(inner: 2), pair: (x: 3, y: 4)); } }",
                "tuple_expression",
                &["save", "pair"],
            ),
            (
                "f.scss",
                "@include foo(1, $save: mix(3, 5), $other: 4);",
                "arguments",
                &["$save", "$other"],
            ),
            (
                "f.hs",
                "type family F a where { F Int = Bool; F Char = Double }\n",
                "equations",
                &["F", "F"],
            ),
            (
                "f.cs",
                "class C { unsafe ~C(\n#if false\nint a, int b, params int[] rest\n#endif\n) {} }",
                "parameter_list",
                &["a", "b", "rest"],
            ),
            (
                "f.cs",
                "class C { void M(int a, int b) {} }",
                "parameter_list",
                &[],
            ),
            ("f.sql", "UPDATE t SET a = b;", "assignment", &["a"]),
            (
                "f.cs",
                "class C { void M() { F(x: 1); } }",
                "argument_list",
                &[],
            ),
            ("f.php", "<?php f(x: 1);", "arguments", &[]),
            (
                "f.swift",
                "let t = (a: 1, b: 2)\n",
                "tuple_expression",
                &["a", "b"],
            ),
            ("f.zsh", "echo \"${n[1]:-abc}\"\n", "expansion", &["n"]),
        ] {
            let nodes = parse(Path::new(file), source.as_bytes()).unwrap();
            let node = nodes.iter().find(|n| n.kind == kind).unwrap();
            assert_eq!(node.names, expected, "{source}");
        }
    }

    #[test]
    fn swift_distinguishes_names_from_types_in_mixed_fields() {
        let source = b"struct Cache { init() {} }\n\
            func +(a: Cache, b: Cache) -> Cache { a }\n\
            func send() -> @Sendable () -> Int { { 1 } }\n\
            typealias Index = [Int?: String]\n";
        let nodes = parse(Path::new("f.swift"), source).unwrap();
        let names = |kind| {
            nodes
                .iter()
                .filter(|n| n.kind == kind)
                .map(|n| n.names.as_slice())
                .collect::<Vec<_>>()
        };
        assert_eq!(names("init_declaration"), [["init"]]);
        assert_eq!(names("function_declaration"), [["+"], ["send"]]);
        assert_eq!(names("parameter"), [["a"], ["b"]]);
        assert_eq!(names("typealias_declaration"), [["Index"]]);
        assert_eq!(names("dictionary_type"), [["Int?", "String"]]);
    }

    #[test]
    fn parse_extracts_function_and_class_symbol_names() {
        let source =
            b"class Processor:\n    pass\n\n\ndef process_data(value):\n    return value + 1\n";

        let handles = parse(Path::new("fixture.py"), source).expect("python parse should succeed");

        let class_handle = handles
            .iter()
            .find(|handle| handle.kind == "class_definition" && handle.names == ["Processor"])
            .expect("class handle should exist");
        assert!(class_handle.text.contains("class Processor"));

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_definition" && handle.names == ["process_data"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("def process_data"));
    }

    #[test]
    fn parse_extracts_unicode_identifier_name() {
        let source = "def 변수(value):\n    return value\n".as_bytes();

        let handles = parse(Path::new("fixture.py"), source).expect("python parse should succeed");

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_definition" && handle.names == ["변수"])
            .expect("unicode-named function handle should exist");
        assert!(function_handle.text.contains("def 변수"));
    }

    #[test]
    fn parse_extracts_javascript_function_and_class_symbol_names() {
        let source =
            b"class Processor {\n}\n\nfunction processData(value) {\n  return value + 1;\n}\n";

        let handles =
            parse(Path::new("fixture.js"), source).expect("javascript parse should succeed");

        let class_handle = handles
            .iter()
            .find(|handle| handle.kind == "class_declaration" && handle.names == ["Processor"])
            .expect("class handle should exist");
        assert!(class_handle.text.contains("class Processor"));

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_declaration" && handle.names == ["processData"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("function processData"));
    }

    #[test]
    fn parse_extracts_typescript_symbol_names() {
        let source =
            b"class Processor<T> {\n}\n\nfunction processData(value: number): number {\n  return value + 1;\n}\n";

        let handles =
            parse(Path::new("fixture.ts"), source).expect("typescript parse should succeed");

        let class_handle = handles
            .iter()
            .find(|handle| handle.kind == "class_declaration" && handle.names == ["Processor"])
            .expect("class handle should exist");
        assert!(class_handle.text.contains("class Processor"));

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_declaration" && handle.names == ["processData"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("function processData"));
    }

    #[test]
    fn parse_accepts_tsx_function_with_jsx_return() {
        let source = b"export function View(): JSX.Element {\n  return <div>Hello</div>;\n}\n";

        let handles = parse(Path::new("fixture.tsx"), source).expect("tsx parse should succeed");

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_declaration" && handle.names == ["View"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("return <div>Hello</div>;"));
    }

    #[test]
    fn parse_accepts_jsx_function_with_jsx_return() {
        let source = b"function View() {\n  return <div>Hello</div>;\n}\n";

        let handles = parse(Path::new("fixture.jsx"), source).expect("jsx parse should succeed");

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_declaration" && handle.names == ["View"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("return <div>Hello</div>;"));
    }

    #[test]
    fn parse_extracts_rust_function_and_struct_symbol_names() {
        let source = b"struct Processor {\n    value: i32,\n}\n\nfn process_data(value: i32) -> i32 {\n    value + 1\n}\n";

        let handles = parse(Path::new("fixture.rs"), source).expect("rust parse should succeed");

        let struct_handle = handles
            .iter()
            .find(|handle| handle.kind == "struct_item" && handle.names == ["Processor"])
            .expect("struct handle should exist");
        assert!(struct_handle.text.contains("struct Processor"));

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_item" && handle.names == ["process_data"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("fn process_data"));
    }

    #[test]
    fn parse_extracts_go_function_and_method_symbol_names() {
        let source = b"type Processor struct {\n    value int\n}\n\nfunc processData(value int) int {\n    return value + 1\n}\n\nfunc (p Processor) helper() int {\n    return p.value + 1\n}\n";

        let handles = parse(Path::new("fixture.go"), source).expect("go parse should succeed");

        let function_handle = handles
            .iter()
            .find(|handle| handle.kind == "function_declaration" && handle.names == ["processData"])
            .expect("function handle should exist");
        assert!(function_handle.text.contains("func processData"));

        let method_handle = handles
            .iter()
            .find(|handle| handle.kind == "method_declaration" && handle.names == ["helper"])
            .expect("method handle should exist");
        assert!(method_handle.text.contains("func (p Processor) helper"));
    }

    #[test]
    fn parse_extracts_html_start_tag_text() {
        let source =
            b"<html>\n  <body>\n    <section id=\"main\">Hello</section>\n  </body>\n</html>\n";

        let handles = parse(Path::new("fixture.html"), source).expect("html parse should succeed");

        let section_start_tag = handles
            .iter()
            .find(|handle| {
                handle.kind == "start_tag" && handle.text.starts_with("<section id=\"main\">")
            })
            .expect("section start_tag handle should exist");
        assert!(section_start_tag.text.contains("<section id=\"main\">"));
    }

    #[test]
    fn parse_extracts_css_rule_text() {
        let source = b"body {\n  color: red;\n}\n";

        let handles = parse(Path::new("fixture.css"), source).expect("css parse should succeed");

        let stylesheet_handle = handles
            .iter()
            .find(|handle| handle.kind == "stylesheet")
            .expect("stylesheet handle should exist");
        assert!(stylesheet_handle.text.contains("color: red;"));
    }

    #[test]
    fn parse_extracts_markdown_heading_and_list_item_text() {
        let source = b"# Overview\n\n- item one\n- item two\n";

        let handles =
            parse(Path::new("fixture.md"), source).expect("markdown parse should succeed");

        let heading = handles
            .iter()
            .find(|handle| handle.kind == "atx_heading")
            .expect("atx_heading handle should exist");
        assert!(heading.text.starts_with("# Overview"));

        let list_item = handles
            .iter()
            .find(|handle| handle.kind == "list_item")
            .expect("list_item handle should exist");
        assert!(list_item.text.contains("item one"));
    }

    #[test]
    fn parse_extracts_protobuf_message_and_service_text() {
        let source = b"syntax = \"proto3\";\n\nmessage Request {\n  string id = 1;\n}\n\nservice Api {\n  rpc Get(Request) returns (Request);\n}\n";

        let handles =
            parse(Path::new("fixture.proto"), source).expect("protobuf parse should succeed");

        let message = handles
            .iter()
            .find(|handle| handle.kind == "message")
            .expect("message handle should exist");
        assert!(message.text.contains("message Request"));

        let service = handles
            .iter()
            .find(|handle| handle.kind == "service")
            .expect("service handle should exist");
        assert!(service.text.contains("service Api"));
    }

    #[test]
    fn parse_extracts_xml_element_and_attribute_text() {
        let source = b"<?xml version=\"1.0\"?><root><item id=\"first\">value</item></root>";

        let handles = parse(Path::new("fixture.xml"), source).expect("xml parse should succeed");

        let element = handles
            .iter()
            .find(|handle| handle.kind == "element")
            .expect("element handle should exist");
        assert!(element.text.contains("<item id=\"first\">value</item>"));

        let attribute = handles
            .iter()
            .find(|handle| handle.kind == "Attribute")
            .expect("Attribute handle should exist");
        assert!(attribute.text.contains("id=\"first\""));
    }

    #[test]
    fn parse_rejects_invalid_python_syntax() {
        let source = b"def broken(:\n    return 1\n";

        let error =
            parse(Path::new("fixture.py"), source).expect_err("invalid python should fail parse");

        match error {
            IdenteditError::ParseFailure {
                provider,
                message,
                line,
            } => {
                assert_eq!(provider, "tree-sitter-python");
                assert_eq!(line, Some(1));
                assert!(message.contains("Syntax errors"));
            }
            other => panic!("unexpected error variant: {other}"),
        }
    }

    #[test]
    fn parse_c_cpp_header_prefers_cpp_when_both_parsers_succeed() {
        let source = b"int configure(int value);\n";
        let (_tree, dialect) = parse_c_cpp_header_with_dialect(source)
            .expect("dual parser should succeed when both grammars accept source");
        assert_eq!(dialect, HeaderDialect::Cpp);
    }

    #[test]
    fn parse_c_cpp_header_falls_back_to_c_when_cpp_has_errors() {
        let source = b"int configure(value)\nint value;\n{\n    return value;\n}\n";
        let (_tree, dialect) = parse_c_cpp_header_with_dialect(source)
            .expect("dual parser should fall back to C for C-only header syntax");
        assert_eq!(dialect, HeaderDialect::C);
    }

    #[test]
    fn parse_c_cpp_header_returns_parse_failure_when_both_grammars_fail() {
        let source = b"int broken( {\n";
        let error = parse_c_cpp_header_with_dialect(source)
            .expect_err("invalid header source should fail under both grammars");

        match error {
            IdenteditError::ParseFailure {
                provider,
                message,
                line,
            } => {
                assert_eq!(provider, "tree-sitter-c-cpp-header");
                assert_eq!(line, None);
                assert!(message.contains("C/C++ header"));
            }
            other => panic!("unexpected error variant: {other}"),
        }
    }
}
