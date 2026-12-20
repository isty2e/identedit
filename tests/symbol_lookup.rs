use std::fs;
use std::process::Output;

use serde_json::{Value, json};
use tempfile::tempdir;

mod common;

fn successful_json(output: &Output) -> Value {
    assert!(
        output.status.success(),
        "{} {}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr),
    );
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn symbol_targets_preserve_nested_and_provider_names_across_commands() {
    let fixtures = [
        (
            "py",
            "class Outer:\n    class Inner:\n        def target(self):\n            return 1\n",
            " Outer.Inner.target ",
            "target",
        ),
        (
            "lua",
            "function api.v1.target()\n    return 1\nend\n",
            "api.v1.target",
            "api.v1.target",
        ),
        (
            "lua",
            "function api.v1:target()\n    local function leaf() return 1 end\nend\n",
            "api.v1:target.leaf",
            "leaf",
        ),
    ];
    let dir = tempdir().unwrap();

    for (extension, source, query, name) in fixtures {
        let file = dir.path().join(format!("fixture.{extension}"));
        fs::write(&file, source).unwrap();
        let file = file.to_str().unwrap();
        let read = successful_json(&common::run_identedit(&[
            "read",
            file,
            "--symbol",
            query,
            "--json",
            "--verbose",
        ]));
        assert_eq!(read["summary"]["matches"], 1);
        let handle = &read["handles"][0];
        assert_eq!(handle["name"], name);
        let identity = handle["identity"].as_str().unwrap();
        let replacement = handle["text"].as_str().unwrap();

        for command in ["edit", "patch"] {
            let mut args = vec![command, file, "--replace", replacement];
            if command == "patch" {
                args.push("--dry-run");
            }
            let mut by_identity = args.clone();
            by_identity.extend(["--at", identity]);
            args.extend(["--symbol", query]);

            let actual = successful_json(&common::run_identedit(&args));
            let expected = successful_json(&common::run_identedit(&by_identity));
            assert_eq!(actual, expected, "{command}: {query}");
            if command == "edit" {
                assert_eq!(
                    actual["files"][0]["operations"][0]["target"]["identity"],
                    identity
                );
            }
            assert_eq!(fs::read_to_string(file).unwrap(), source);
        }
    }
}

#[test]
fn symbol_errors_preserve_ordered_duplicate_and_overload_candidates_across_commands() {
    let fixtures: &[(&str, &str, &str, &[&str])] = &[
        (
            "py",
            "def target():\n    return 0\nclass Box:\n    def target(self):\n        return 1\nclass Box:\n    def target(self):\n        return 2\n",
            "target",
            &["target", "Box.target", "Box.target"],
        ),
        (
            "py",
            "class Box:\n    def target(self):\n        return 1\nclass Box:\n    def target(self):\n        return 2\n",
            "Box.target",
            &["Box.target", "Box.target"],
        ),
        (
            "cs",
            "class Box { int target(int x) { return x; } string target(string x) { return x; } }\n",
            "Box.target",
            &["Box.target", "Box.target"],
        ),
        (
            "json",
            "{\"outer.part\":{\"inner::target\":1}}\n",
            "outer.part.inner::target",
            &["outer.part.inner::target", "outer.part.inner::target"],
        ),
        (
            "json",
            "{\"literal.dot\":1}\n",
            "literal.dot",
            &["literal.dot", "literal.dot"],
        ),
        (
            "lua",
            "function api.v1.target() return 1 end\nfunction api.v1()\n    local function target() return 2 end\nend\n",
            "api.v1.target",
            &["api.v1.target", "api.v1.target"],
        ),
        (
            "lua",
            "function api.v1.target() return 1 end\n",
            "v1.target",
            &[],
        ),
        (
            "py",
            "class Box:\n    def target(self):\n        return 1\n",
            "Other.target",
            &[],
        ),
    ];
    let dir = tempdir().unwrap();

    for (extension, source, query, qualified_names) in fixtures {
        let file = dir.path().join(format!("fixture.{extension}"));
        fs::write(&file, source).unwrap();
        let file = file.to_str().unwrap();
        let mut expected_error = None;

        for command in ["read", "edit", "patch"] {
            let mut args = vec![command, file, "--symbol", query];
            if command == "read" {
                args.push("--json");
            } else {
                args.extend(["--replace", "unused"]);
            }
            let output = common::run_identedit(&args);
            assert!(!output.status.success(), "{command}: {query}");
            let response: Value = serde_json::from_slice(&output.stdout).unwrap();
            let error = &response["error"];
            if qualified_names.is_empty() {
                assert_eq!(error["type"], "target_missing");
            } else {
                assert_eq!(error["type"], "ambiguous_target");
                let candidates = error["candidates"].as_array().unwrap();
                let actual_names = candidates
                    .iter()
                    .map(|candidate| candidate["qualified_name"].as_str().unwrap())
                    .collect::<Vec<_>>();
                assert_eq!(&actual_names, qualified_names, "{command}: {query}");
                assert!(
                    candidates
                        .windows(2)
                        .all(|pair| pair[0]["span"]["start"].as_u64()
                            < pair[1]["span"]["start"].as_u64())
                );
            }
            if let Some(expected) = &expected_error {
                assert_eq!(error, expected, "{command}: {query}");
            } else {
                expected_error = Some(error.clone());
            }
            assert_eq!(fs::read_to_string(file).unwrap(), *source);
        }
    }
}

#[test]
fn identical_top_level_symbols_report_the_first_sixteen_occurrences_without_writing() {
    let dir = tempdir().unwrap();
    let file = dir.path().join("duplicates.py");
    let file = file.to_str().unwrap();
    let source = "def duplicate(): return 0\n".repeat(17);
    fs::write(file, &source).unwrap();

    for (command, flag) in [
        ("read", "--json"),
        ("edit", "--delete"),
        ("patch", "--delete"),
    ] {
        let output = common::run_identedit(&[command, file, "--symbol", "duplicate", flag]);
        assert_eq!(output.status.code(), Some(1), "{command}");
        assert!(output.stderr.is_empty(), "{command}");
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let error = &response["error"];
        assert_eq!(error["type"], "ambiguous_target");
        assert_eq!(
            error["candidate_summary"],
            json!({"total": 17, "omitted": 1})
        );
        let candidates = error["candidates"].as_array().unwrap();
        assert_eq!(candidates.len(), 16);
        for (index, candidate) in candidates.iter().enumerate() {
            assert_eq!(candidate["qualified_name"], "duplicate");
            assert_eq!(candidate["line"], index + 1);
        }
        assert_eq!(fs::read_to_string(file).unwrap(), source);
    }
}
