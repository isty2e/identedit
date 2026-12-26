mod common;

use common::{compute_line_hash, failure, read_file, run_identedit, success};
use serde_json::json;
use std::fs;

#[test]
fn multi_file_filters_keep_empty_results_but_failures_discard_every_partial_result() {
    let dir = tempfile::tempdir().unwrap();
    let [first, second, bad, missing] =
        ["first.py", "./second.PY", "invalid.py", "missing.py"].map(|n| dir.path().join(n));
    fs::write(&first, "def other(): return 1\n").unwrap();
    fs::write(&second, "def target(): return 2\n").unwrap();
    fs::write(&bad, "def broken(: pass").unwrap();
    let list = |a: &std::path::Path, b: &std::path::Path| {
        run_identedit(&[
            "read",
            "--json",
            "--list",
            "--kind",
            "function_definition",
            "--name",
            "tar*",
            first.to_str().unwrap(),
            a.to_str().unwrap(),
            b.to_str().unwrap(),
        ])
    };
    let response = success(list(&second, &first));
    assert_eq!(response["files"][0]["nodes"], json!([]));
    assert_eq!(response["files"][1]["file"], json!(second));
    assert_eq!(response["files"][1]["nodes"][0]["names"], json!(["target"]));
    assert_eq!(response["files"][2], response["files"][0]);
    for (a, b, kind) in [
        (&bad, &missing, "parse_failure"),
        (&missing, &bad, "io_error"),
        (&second, &missing, "io_error"),
    ] {
        let result = failure(list(a, b));
        assert_eq!(result["error"]["type"], kind);
        let operand = if kind == "parse_failure" {
            &bad
        } else {
            &missing
        };
        assert_eq!(result["error"]["file"], json!(operand));
        let message = result["error"]["message"].as_str().unwrap();
        assert_eq!(
            message.contains("--list"),
            kind == "parse_failure",
            "{message}"
        );
        assert!(result.get("files").is_none());
        assert!(!result.to_string().contains("def target"));
    }
    let failure = failure(run_identedit(&[
        "read",
        "--json",
        "--base-only",
        first.to_str().unwrap(),
        missing.to_str().unwrap(),
    ]));
    assert_eq!(failure["error"]["file"], json!(missing));
    assert!(failure.get("files").is_none());
}

#[test]
fn an_invalid_file_operand_appears_once_in_the_message() {
    let dir = tempfile::tempdir().unwrap();
    for path in [".", dir.path().to_str().unwrap()] {
        for args in [
            &["read", "--json", path][..],
            &[
                "preview",
                "--json",
                path,
                "--current",
                "--boundary",
                "end",
                "--insert",
                "--text",
                "!",
            ],
        ] {
            let report = failure(run_identedit(args));
            let message = report["error"]["message"].as_str().unwrap();
            assert_eq!(
                message.matches(&json!(path).to_string()).count(),
                1,
                "{message}"
            );
            assert!(!message.contains("--insert"), "{message}");
        }
    }
}

#[test]
fn syntax_detections_use_read_line_numbers_without_exposing_recovered_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("broken.py");
    let path = file.to_str().unwrap();
    for end in ["\r", "\r\n", "\n"] {
        let source = format!("def ok(): pass{end}x = 1{end}def broken(: pass{end}");
        fs::write(path, &source).unwrap();
        let report = failure(run_identedit(&[
            "read",
            path,
            "--kind",
            "function_definition",
            "--name",
            "ok",
            "--json",
        ]));
        assert_eq!(report["error"]["type"], "parse_failure");
        assert_eq!(report["error"]["line"], 3);
        assert_eq!(report["error"]["file"], path);
        assert!(report.get("files").is_none());
        let lines = read_file(path, &["--lines", "3"]);
        assert_eq!(lines["lines"], json!(["def broken(: pass"]));
        let base = lines["base"].as_str().unwrap();
        let saved = dir.path().join("out");
        let result = failure(run_identedit(&[
            "plan",
            path,
            "--base",
            base,
            "--ref",
            "bad",
            "--delete",
            "--json",
            "-o",
            saved.to_str().unwrap(),
        ]));
        assert_eq!(result["error"]["type"], "parse_failure");
        assert_eq!(result["error"]["line"], 3);
        assert!(!saved.exists());
        success(run_identedit(&[
            "preview", "--json", path, "--base", base, "--lines", "3", "--delete",
        ]));
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }
}

#[test]
fn line_pages_clip_extreme_bounds_without_losing_empty_or_duplicate_rows() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("lines");
    let path = file.to_str().unwrap();
    let max = usize::MAX;
    for end in ["", "\n", "\r\n", "\r"] {
        let lines = ["\u{feff}one", "", "한글", "한글", "\tlast "];
        let text = format!("\u{feff}one\n\r\n한글\r한글\n\tlast {end}");
        fs::write(path, text).unwrap();
        let base = read_file(path, &["--base-only"]);
        for (range, first, last) in [
            ("1".to_string(), 0, 1),
            ("2-4".into(), 1, 4),
            ("4-".into(), 3, 5),
            (format!("3-{max}"), 2, 5),
            (max.to_string(), 5, 5),
        ] {
            let page = read_file(path, &["--lines", &range, "--show-anchors"]);
            assert_eq!(page["total"], 5);
            assert_eq!(page["base"], base["base"]);
            assert_eq!(page["first"], json!((first < last).then_some(first + 1)));
            assert_eq!(page["lines"], json!(&lines[first..last]));
            let anchors: Vec<_> = (first..last)
                .map(|i| format!("{}:{}", i + 1, compute_line_hash(lines[i])))
                .collect();
            assert_eq!(page["anchors"], json!(anchors));
        }
    }
}

#[test]
fn text_renders_original_indentation_once_and_context_anchors_are_usable() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.py");
    let path = file.to_str().unwrap();
    let source = "class Box:\r\n    # 한글\n    def get(self):\r\n        return 1\n";
    fs::write(path, source).unwrap();
    let output = run_identedit(&[
        "read",
        path,
        "--kind",
        "function_definition",
        "--name",
        "get",
        "--context",
        "1",
    ]);
    assert!(output.status.success(), "{output:?}");
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(
        text.ends_with("2|    # 한글\n3|    def get(self):\n4|        return 1\n"),
        "{text}"
    );
    assert_eq!(text.matches("def get").count(), 1);
    let selected = read_file(
        path,
        &[
            "--kind",
            "function_definition",
            "--name",
            "get",
            "--context",
            "1",
            "--show-anchors",
        ],
    );
    let anchor = selected["windows"][0]["anchors"][0].as_str().unwrap();
    let write = || {
        run_identedit(&[
            "write",
            "--json",
            path,
            "--current",
            "--anchors",
            anchor,
            "--replace",
            "--text",
            "    # edited",
        ])
    };
    success(write());
    assert_eq!(failure(write())["error"]["type"], "invalid_request");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source.replace("한글", "edited")
    );
}

#[test]
fn long_literal_configuration_names_are_not_truncated_or_split_at_dots() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("names.JSON");
    let name = format!("literal.{}", "한".repeat(130));
    let members = (0..18)
        .map(|i| format!("\"{name}\":{i}"))
        .collect::<Vec<_>>()
        .join(",");
    let source = format!("{{{members}}}\n");
    fs::write(&path, &source).unwrap();
    let result = failure(run_identedit(&[
        "read",
        "--json",
        path.to_str().unwrap(),
        "--kind",
        "member",
        "--name",
        &name,
    ]));
    let error = &result["error"];
    assert_eq!(error["type"], "ambiguous_target");
    assert_eq!(error["candidate_summary"], json!({"total":18,"omitted":2}));
    let candidates = error["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 16);
    for (i, node) in candidates.iter().enumerate() {
        assert_eq!(node["name"], name);
        assert_eq!(
            &source[common::listed_span(&source, node)],
            format!("\"{name}\":{i}")
        );
    }
}
