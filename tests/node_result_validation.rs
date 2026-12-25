mod common;

use common::{read_file, run_identedit_with_stdin, success};
use serde_json::json;
use std::fs;

#[test]
fn observations_use_the_entire_composed_file_even_when_the_structural_edit_is_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.js");
    let function = "function target() { return 1; }";
    let source = format!("{function}\nconst stable = 2;\n");
    let bad_line =
        json!({"target":{"lines":[2,2]},"op":{"type":"replace","text":"const stable = ;"}});
    let bad_end =
        json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"function broken("}});
    let close = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"}\n"}});
    for (replacement, raw, expected, clean) in [
        (function, bad_line, source.replace("2;", ";"), false),
        (
            function,
            bad_end,
            format!("{source}function broken("),
            false,
        ),
        (
            "function target() { return 9;",
            close,
            "function target() { return 9;\nconst stable = 2;\n}\n".to_owned(),
            true,
        ),
    ] {
        fs::write(&file, &source).unwrap();
        let base = read_file(file.to_str().unwrap(), &["--base-only"]);
        let request = json!({"version":1,"files":[{"file":file,"base":base["base"],"edits":[
            {"target":{"selector":{"kind":"function_declaration","name":"target"}},"op":{"type":"replace","text":replacement}},raw
        ]}]})
        .to_string();
        let submit = |cmd: &str| {
            success(run_identedit_with_stdin(
                &[cmd, "--json", "--request", "-"],
                &request,
            ))
        };
        let preview = submit("preview");
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        let result = submit("write");
        assert_eq!(
            common::effects_without_base(&result),
            common::effects_without_base(&preview)
        );
        let row = &result["file_effects"][0];
        assert_eq!(row["scope"], "structural");
        assert_eq!(row["provider"], "tree-sitter-javascript");
        if clean {
            assert_eq!(row["diagnostics"]["total"], 0);
        } else {
            assert_eq!(row["diagnostics"]["entries"][0]["kind"], "syntax_error");
        }
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    }
}
