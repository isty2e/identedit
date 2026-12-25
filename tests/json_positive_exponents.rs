mod common;

use std::fs;

use common::{failure, read_file, run_identedit, run_identedit_with_stdin, success};
use serde_json::json;

#[test]
fn positive_exponents_keep_exact_entry_and_value_spans_without_materializing_numbers() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("numbers.json");
    let path = file.to_str().unwrap();
    let prefix = "{\"label\":\"λ\",";
    let suffix = ",\"escaped\":\"\\u0041\",\"lookalike\":\"1e+09\"}\r\n";
    for number in ["1e+09", "1E+09", "-1.5e+16", "1e+21", "0E+00", "9e+9999"] {
        let before = format!("{prefix}\"value\":{number}{suffix}");
        fs::write(path, &before).unwrap();
        let page = read_file(path, &["--config-path", "value"]);
        let reference = &page["nodes"][0]["reference"];
        let start = prefix.len() + "\"value\":".len();
        let end = start + number.len();
        assert_eq!(
            page["nodes"][0]["spans"],
            json!([{"start":prefix.len(),"end":end}])
        );
        let replacement = format!(" \t{number} \r\n ");
        let request = json!({"version":1, "files":[{"file":file,"base":page["base"],"edits":[{
            "target":{"reference":reference},"op":{"type":"replace","text":replacement}
        }]}]});
        let run = |command| {
            success(run_identedit_with_stdin(
                &[command, "--request", "-"],
                &request.to_string(),
            ))
        };
        let preview = run("preview");
        assert_eq!(fs::read_to_string(path).unwrap(), before);
        assert_eq!(
            preview["locations"]["entries"][0]["span"],
            json!({"start":start,"end":end})
        );
        let receipt = run("write");
        assert_eq!(receipt["diff"], preview["diff"]);
        assert_eq!(receipt["file_effects"][0]["diagnostics"]["total"], 0);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            format!("{prefix}\"value\":{replacement}{suffix}")
        );
    }
}

#[test]
fn append_and_create_preserve_exponents_but_a_spelling_change_invalidates_the_base() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("numbers.json");
    let path = file.to_str().unwrap();
    let before = r#"{"keep":1e+09,"items":[2E+03]}"#;
    for (key, op, expected) in [
        (
            "created",
            "--replace-or-create",
            r#"{"keep":1e+09,"items":[2E+03],"created":3e+08}"#,
        ),
        (
            "items",
            "--append",
            r#"{"keep":1e+09,"items":[2E+03, 3e+08]}"#,
        ),
    ] {
        fs::write(path, before).unwrap();
        let page = read_file(path, &["--base-only"]);
        let write = || {
            run_identedit(&[
                "write",
                path,
                "--base",
                page["base"].as_str().unwrap(),
                "--config-path",
                key,
                op,
                "--text",
                "3e+08",
            ])
        };
        let external = before.replace("1e+09", "1E+09");
        fs::write(path, &external).unwrap();
        assert_eq!(failure(write())["error"]["type"], "precondition_failed");
        assert_eq!(fs::read_to_string(path).unwrap(), external);
        fs::write(path, before).unwrap();
        success(write());
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn malformed_exponents_distinguish_source_errors_from_invalid_payloads() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("numbers.json");
    let path = file.to_str().unwrap();
    for number in ["1e+", "1E+", "1e++2", "1e+-2", "+1"] {
        let malformed = format!("{{\"value\":{number}}}");
        fs::write(path, &malformed).unwrap();
        let result = failure(run_identedit(&["read", path, "--json", "--list"]));
        assert_eq!(result["error"]["type"], "parse_failure");
        assert_eq!(result["error"]["stage"], "source");
        assert_eq!(fs::read_to_string(path).unwrap(), malformed);
        let source = r#"{"keep":1e+09,"value":0}"#;
        fs::write(path, source).unwrap();
        let result = failure(run_identedit(&[
            "write",
            path,
            "--current",
            "--config-path",
            "value",
            "--replace",
            "--text",
            number,
        ]));
        assert_eq!(result["error"]["type"], "invalid_request");
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }
}
