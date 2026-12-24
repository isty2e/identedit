mod common;

use common::{failure, read_file, run_identedit, run_identedit_with_stdin, success};
use std::fs;

#[test]
fn nested_and_opaque_names_resolve_to_the_same_bytes_as_the_read_reference() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, source, query, name) in [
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
    ] {
        let file = dir.path().join(format!("fixture.{extension}"));
        let file = file.to_str().unwrap();
        fs::write(file, source).unwrap();
        let read = read_file(file, &["--symbol", query]);
        let node = &read["nodes"][0];
        assert_eq!(node["name"], name);
        let reference = &node["reference"];
        let span = &reference["spans"][0];
        let body = source
            [span["start"].as_u64().unwrap() as usize..span["end"].as_u64().unwrap() as usize]
            .replace("return 1", "return 2");
        let preview = success(run_identedit_with_stdin(
            &[
                "preview",
                file,
                "--base",
                read["base"].as_str().unwrap(),
                "--reference",
                "-",
                "--replace",
                "--text",
                &body,
            ],
            &reference.to_string(),
        ));
        assert_eq!(fs::read_to_string(file).unwrap(), source);
        let write = success(run_identedit(&[
            "write",
            file,
            "--current",
            "--symbol",
            query,
            "--replace",
            "--text",
            &body,
        ]));
        assert_eq!(write["locations"]["entries"][0]["span"], *span);
        assert_eq!(write["diff"], preview["diff"]);
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            source.replace("return 1", "return 2")
        );
    }
}

#[test]
fn duplicates_and_overloads_report_ordered_candidates_without_suffix_matching() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, source, query, count) in [
        (
            "py",
            "def target(): return 0\nclass Box:\n    def target(self): return 1\nclass Box:\n    def target(self): return 2\n",
            "target",
            3,
        ),
        (
            "py",
            "class Box:\n    def target(self): return 1\nclass Box:\n    def target(self): return 2\n",
            "Box.target",
            2,
        ),
        (
            "cs",
            "class Box { int target(int x) { return x; } string target(string x) { return x; } }\n",
            "Box.target",
            2,
        ),
        (
            "lua",
            "function api.v1.target() return 1 end\nfunction api.v1()\n    local function target() return 2 end\nend\n",
            "api.v1.target",
            2,
        ),
        (
            "lua",
            "function api.v1.target() return 1 end\n",
            "v1.target",
            0,
        ),
        (
            "py",
            "class Box:\n    def target(self): return 1\n",
            "Other.target",
            0,
        ),
    ] {
        let file = dir.path().join(format!("fixture.{extension}"));
        let file = file.to_str().unwrap();
        fs::write(file, source).unwrap();
        let mut expected = None;
        for args in [
            &["read", file, "--json", "--symbol", query][..],
            &["preview", file, "--current", "--symbol", query, "--delete"],
            &["write", file, "--current", "--symbol", query, "--delete"],
        ] {
            let result = failure(run_identedit(args));
            let error = &result["error"];
            if count == 0 {
                assert_eq!(error["type"], "target_missing");
                assert!(error.get("candidates").is_none());
            } else {
                assert_eq!(error["type"], "ambiguous_target");
                let candidates = error["candidates"].as_array().unwrap();
                assert_eq!(candidates.len(), count);
                let starts: Vec<_> = candidates
                    .iter()
                    .map(|candidate| {
                        candidate["reference"]["spans"][0]["start"]
                            .as_u64()
                            .unwrap()
                    })
                    .collect();
                assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
                if let Some(previous) = expected.replace(candidates.clone()) {
                    assert_eq!(&previous, candidates);
                }
            }
            assert_eq!(fs::read_to_string(file).unwrap(), source);
        }
    }
}

#[test]
fn late_qualified_match_is_not_limited_by_the_candidate_display_budget() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("many.py");
    let source: String = (0..150)
        .map(|i| format!("class C{i}:\n    def target(self): return {i}\n"))
        .collect();
    fs::write(&path, &source).unwrap();
    success(run_identedit(&[
        "write",
        path.to_str().unwrap(),
        "--current",
        "--symbol",
        "C149.target",
        "--replace",
        "--text",
        "def target(self): pass",
    ]));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source.replace("return 149", "pass")
    );
}

#[test]
fn fallback_recognizes_extensionless_and_hidden_files_and_preserves_backslashes_in_names() {
    let dir = tempfile::tempdir().unwrap();
    for (name, source, glob, expected) in [
        (
            "script",
            "def process_data(value):\n    return value + 1\n",
            "process_*",
            "process_data",
        ),
        (
            ".json",
            "def process_data(value):\n    return value + 1\n",
            "process_*",
            "process_data",
        ),
        (
            "sample.txt",
            "function \\u0066oo(value) {\n  return value + 1;\n}\n",
            r"\u0066*",
            r"\u0066oo",
        ),
    ] {
        let path = dir.path().join(name);
        fs::write(&path, source).unwrap();
        let page = read_file(
            path.to_str().unwrap(),
            &["--list", "--kind", "function_definition", "--name", glob],
        );
        assert_eq!(page["match_count"], 1);
        assert_eq!(page["nodes"][0]["name"], expected);
    }
}
