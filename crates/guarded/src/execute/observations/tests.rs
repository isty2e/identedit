use super::*;
use serde_json::json;

#[test]
fn a_header_needs_one_acceptance_or_two_rejections() {
    let checker = Checker::resolve("tree-sitter-c-cpp-header", GrammarPolicy::COrCpp);
    let c = b"int target(value)\nint value;\n{\n    return value;\n}";
    let cpp = b"class Target { public: int value() { return 1; } };";
    let bad = b"int f(";
    assert_eq!(json!(checker.diagnose(c))["total"], 0);
    assert_eq!(json!(checker.diagnose(cpp))["total"], 0);
    assert_eq!(
        json!(checker.diagnose(bad))["entries"],
        json!([{"kind":"syntax_error"}])
    );

    let only_c = Checker::Header([None, Some(HeaderDialect::C.grammar().unwrap())]);
    assert_eq!(json!(only_c.diagnose(c))["total"], 0);
    assert_eq!(
        json!(only_c.diagnose(bad)),
        json!({"status":"unavailable","reason":"checker_unavailable"})
    );
}

#[test]
fn empty_suite_spans_count_the_bom_and_bare_carriage_returns() {
    let checker = Checker::resolve("tree-sitter-python", GrammarPolicy::Bundled);
    let suites = "\u{feff}class A:\r    \rclass B:\r    \r";
    let diagnostics = json!(checker.diagnose(suites.as_bytes()));
    assert_eq!(
        diagnostics["entries"],
        json!([
            {"kind":"empty_block","span":{"start":3,"end":11}},
            {"kind":"empty_block","span":{"start":17,"end":25}}
        ])
    );
}
