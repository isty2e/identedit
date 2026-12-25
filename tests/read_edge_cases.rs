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
    assert_eq!(response["files"][1]["nodes"][0]["name"], "target");
    assert_eq!(response["files"][2], response["files"][0]);
    for (a, b, kind) in [
        (&bad, &missing, "parse_failure"),
        (&missing, &bad, "io_error"),
        (&second, &missing, "io_error"),
    ] {
        let result = failure(list(a, b));
        assert_eq!(result["error"]["type"], kind);
        assert!(result.get("files").is_none());
        assert!(!result.to_string().contains("def target"));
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
        let span = &node["spans"][0];
        let start = span["start"].as_u64().unwrap() as usize;
        let end = span["end"].as_u64().unwrap() as usize;
        assert_eq!(&source[start..end], format!("\"{name}\":{i}"));
    }
}
