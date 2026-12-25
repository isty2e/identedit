use std::fs;
use std::io::Seek;
use std::path::Path;
use std::process::Command;

use super::{plan::receipt, read, rejected, run_identedit, run_identedit_with_stdin, write_json};
use serde_json::{Value, json};

fn discover(path: &Path, diff: &str) -> Value {
    let mut result = receipt(run_identedit_with_stdin(
        &["read", "--json", "--from-diff", "-", path.to_str().unwrap()],
        diff,
    ));
    assert_eq!(result["files"].as_array().unwrap().len(), 1);
    assert!(result.get("status").is_none());
    result["files"][0].take()
}

fn select(file: &Value, choices: &[(usize, usize)]) -> Value {
    let edits: Vec<_> = choices
        .iter()
        .map(|&(block, index)| {
            let change = &file["changes"][block];
            json!({"target":change["candidates"][index]["target"],"op":change["op"]})
        })
        .collect();
    json!({"version":1,"files":[{"file":file["file"],"base":file["base"],"edits":edits}]})
}

#[test]
fn choose_a_gap_under_the_base_of_the_entire_file() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let plan = dir.path().join("out.plan");
    let original = "tag\r\nx\ntag\rz\naway\nunseen";
    fs::write(&path, original).unwrap();
    let file = discover(&path, "@@\n+new\n+\n tag\n");
    let change = &file["changes"][0];
    assert_eq!(change["op"], json!({"type":"insert_before","text":"new\n"}));
    assert_eq!(
        change["candidates"],
        json!([
            {"target":{"lines":[1,1]},"context":"matches","before":[],"after":["tag","x"]},
            {"target":{"lines":[3,3]},"context":"matches","before":["tag","x"],"after":["tag","z"]}
        ])
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);

    let second = select(&file, &[(0, 1)]);
    let changed = original.replace("\nunseen", "\r\nunseen");
    fs::write(&path, &changed).unwrap();
    let result = run_identedit_with_stdin(
        &[
            "plan",
            "--json",
            "--request",
            "-",
            "-o",
            plan.to_str().unwrap(),
        ],
        &second.to_string(),
    );
    assert!(!result.status.success());
    let failure: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert_eq!(failure["error"]["type"], "precondition_failed");
    assert!(!plan.try_exists().unwrap());
    assert_eq!(fs::read_to_string(&path).unwrap(), changed);

    fs::write(&path, original).unwrap();
    write_json(&second);
    assert_eq!(
        fs::read(&path).unwrap(),
        b"tag\r\nx\nnew\n\ntag\rz\naway\nunseen"
    );
    fs::write(&path, original).unwrap();
    write_json(&select(&file, &[(0, 0)]));
    assert_eq!(
        fs::read(&path).unwrap(),
        b"new\r\n\r\ntag\r\nx\ntag\rz\naway\nunseen"
    );
}

#[test]
fn empty_payloads_and_deletion_survive_selection_and_joint_planning() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let plan = dir.path().join("changes.plan");
    let original = "x\nkeep\r\ntag";
    fs::write(&path, original).unwrap();
    let file = discover(&path, "@@\n-x\n+\n@@\n-x\n@@\n tag\n+\n");
    let changes = &file["changes"];
    assert_eq!(changes[0]["op"], json!({"type":"replace","text":""}));
    assert_eq!(changes[1]["op"], json!({"type":"delete"}));
    assert_eq!(changes[2]["op"], json!({"type":"insert_after","text":""}));
    let error = rejected(select(&file, &[(0, 0), (1, 0)]));
    assert_eq!(error["origins"].as_array().unwrap().len(), 2);
    assert_eq!(fs::read_to_string(&path).unwrap(), original);

    let output = plan.to_str().unwrap();
    let saved = receipt(run_identedit_with_stdin(
        &["plan", "--json", "--request", "-", "-o", output],
        &select(&file, &[(0, 0), (2, 0)]).to_string(),
    ));
    assert_eq!(fs::read_to_string(&path).unwrap(), original);
    receipt(run_identedit(&[
        "apply",
        "--json",
        output,
        "--expect",
        saved["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read(&path).unwrap(), b"\nkeep\r\ntag\r\n\r\n");
}

#[test]
fn a_crlf_deletion_without_its_final_lf_does_not_take_the_next_blank_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    fs::write(&path, "x\r\n\r\ny\r\n").unwrap();
    let file = discover(&path, "@@ -1 +0,0 @@\r\n-x\r");
    assert_eq!(file, discover(&path, "@@ -1 +0,0 @@\r\n-x\r\n"));
    write_json(&select(&file, &[(0, 0)]));
    assert_eq!(fs::read(&path).unwrap(), b"\r\ny\r\n");
}

#[test]
fn no_context_is_different_from_searching_for_one_blank_row() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    let diff = "@@ -0,0 +1,2 @@\n+new\n+\n@@ -1 +1,2 @@\n\n+\n";
    for original in ["", "\n"] {
        fs::write(&path, original).unwrap();
        let file = discover(&path, diff);
        let blocks = &file["changes"];
        assert_eq!(blocks[0]["added"], json!(["new", ""]));
        assert_eq!(blocks[1]["added"], json!([""]));
        assert_eq!(blocks[0]["reason"], "no_context");
        assert_eq!(blocks[0]["candidates"], json!([]));
        assert!(blocks[0].get("op").is_none());
        if original.is_empty() {
            assert_eq!(blocks[1]["reason"], "not_found");
            assert!(blocks[1].get("op").is_none());
        } else {
            assert!(blocks[1].get("reason").is_none());
            write_json(&select(&file, &[(1, 0)]));
            assert_eq!(fs::read(&path).unwrap(), b"\n\n");
        }
    }
}

#[test]
fn text_and_json_show_locations_without_choosing_for_the_caller() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    let patch = dir.path().join("input.diff");
    let original = "\u{feff}tag\nnew\ntag\nx\nx\n";
    fs::write(&file, original).unwrap();
    fs::write(&patch, format!(
        "\u{feff}*** Begin Patch\n*** Update File: {}\n@@\n \u{feff}tag\n+new\n@@\n+\n tag\n-x\n+\n@@\n-absent\n*** End Patch\n\n",
        file.display(),
    )).unwrap();
    let args = ["--from-diff", patch.to_str().unwrap()];
    let response = read(&args);
    let observed = &response["files"][0];
    assert_eq!(observed["file"], json!(file));
    let changes = &observed["changes"];
    assert_eq!(changes[0]["candidates"][0]["after"], json!(["new", "tag"]));
    assert_eq!(changes[0]["candidates"][0]["context"], "matches");
    assert_eq!(
        changes[1]["candidates"][0]["target"]["lines"],
        json!([3, 3])
    );
    assert_eq!(changes[2]["block_index"], 1);
    let hits = changes[2]["candidates"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert_eq!(hits[0]["context"], "matches");
    assert_eq!(hits[1]["context"], "differs");
    assert_eq!(changes[3]["source_hunk_index"], 2);
    assert_eq!(changes[3]["reason"], "not_found");
    assert_eq!(changes[3]["added"], json!([]));
    let output = run_identedit(&[&["read"][..], &args].concat());
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    assert!(text.contains(observed["base"].as_str().unwrap()));
    let mut rest = text.as_str();
    for part in [
        "after line 1",
        "BOM",
        "2|new",
        "\n+\n",
        "before line 3",
        "2 candidates",
        "\n-x\n+\n",
        "line 4",
        "matches",
        "line 5",
        "differs",
        "not_found",
    ] {
        rest = rest
            .split_once(part)
            .unwrap_or_else(|| panic!("missing {part:?} in {rest:?}"))
            .1;
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
}

#[cfg(unix)]
#[test]
fn a_header_is_a_literal_path_even_when_it_looks_like_a_native_object() {
    let dir = tempfile::tempdir().unwrap();
    let file = r#"{"Unix":[97]}"#;
    fs::write(dir.path().join(file), "old\n").unwrap();
    fs::write(dir.path().join("a"), "other\n").unwrap();
    fs::write(
        dir.path().join("diff"),
        format!("--- {file}\n+++ {file}\n@@ -1 +1 @@\n-old\n+new\n"),
    )
    .unwrap();
    let found = receipt(
        Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(dir.path())
            .args(["read", "--from-diff", "diff", "--json"])
            .output()
            .unwrap(),
    );
    let hit = &found["files"][0];
    assert_eq!(hit["file"], file);
    assert_eq!(hit["changes"][0]["candidates"].as_array().unwrap().len(), 1);
}

#[test]
fn all_headers_and_the_operand_must_name_the_same_source() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::create_dir(root.join("a")).unwrap();
    for path in ["a/f name", "f name"] {
        fs::write(root.join(path), "old\n").unwrap();
    }
    let diff = "diff --git a/a/f name b/a/f name\nindex a123..b456 100644\n--- a/a/f name\t\n+++ b/a/f name\t\n@@ -1 +1 @@\n-old\n+new\n";
    fs::write(root.join("diff"), diff).unwrap();
    let run = |extra: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(root)
            .args(["read", "--from-diff", "diff", "--json"])
            .args(extra)
            .output()
            .unwrap()
    };
    let forward = receipt(run(&[]));
    assert_eq!(forward["files"][0]["file"], "a/f name");
    let alias = "./a/f name";
    let file = receipt(run(&[alias]));
    assert_eq!(file["files"][0]["file"], alias);
    let mismatch = crate::common::failure(run(&["f name"]));
    let error = &mismatch["error"];
    assert_eq!(error["type"], "invalid_request");
    assert!(error.get("file").is_none());
    assert!(
        error["message"].as_str().unwrap().contains("--from-diff"),
        "{error}"
    );

    for headers in [
        "diff --git b/a/f name a/a/f name\n--- b/a/f name\t\n+++ a/a/f name\t",
        "--- a/f name\n+++ a/f name",
        "--- a/f name\t2026-02-01 01:02:03 +0000\n+++ a/f name\t2026-02-02 04:05:06 +0000",
        "*** Update File: a/f name",
    ] {
        fs::write(
            root.join("diff"),
            format!("{headers}\n@@ ... @@\n-old\n+new\n"),
        )
        .unwrap();
        assert_eq!(receipt(run(&[])), forward);
    }

    for headers in [
        "--- a/f name\tother\t\n+++ a/f name",
        "--- a/f name\n+++ a/f name\tother\t",
    ] {
        fs::write(root.join("diff"), format!("{headers}\n@@\n-old\n+new\n")).unwrap();
        let error = crate::common::failure(run(&[]));
        assert_eq!(error["error"]["type"], "invalid_request");
    }

    #[cfg(unix)]
    {
        let name = "a/f name\tother";
        fs::write(root.join(name), "old\n").unwrap();
        fs::write(
            root.join("diff"),
            format!("*** Update File: {name}\n@@\n-old\n+new\n"),
        )
        .unwrap();
        assert_eq!(receipt(run(&[]))["files"][0]["file"], name);
    }

    let mixed = "@@\n-old\n*** Update File: a/f name\n@@\n-old\n";
    fs::write(root.join("diff"), mixed).unwrap();
    assert!(!run(&[]).status.success());
    let repeated = receipt(run(&[alias]));
    let changes = repeated["files"][0]["changes"].as_array().unwrap();
    assert_eq!(changes.len(), 2);
    assert_eq!(changes[0]["candidates"], changes[1]["candidates"]);
    for tail in [
        "diff --git a/empty b/empty\nnew file mode 100644\n",
        "--- a/f name\n+++ a/f name\n@@\n old\n",
        "*** Update File: a/f name\n@@\n old\n*** Update File: a/f name\n@@\n-old\n",
        "--- f name\n+++ f name\n@@\n-old\n",
        "--- b/a/f name\n+++ a/f name\n@@\n-old\n",
        "@@ -1 +1 @@\n-old\n",
        "@@ -1 +1 @@\n-old\r\n+old\n",
        "@@\n-old\n+new\n unchanged\n-missing\n+missing\n",
    ] {
        fs::write(root.join("diff"), format!("{diff}{tail}")).unwrap();
        let result = run(&[]);
        assert!(!result.status.success(), "{tail:?}");
        let error: Value = serde_json::from_slice(&result.stdout).unwrap();
        assert!(error.get("files").is_none());
        assert!(error["error"]["type"].is_string());
    }
}

fn invalid_diff(path: &Path, diff: &str) -> String {
    let result = run_identedit_with_stdin(
        &["read", "--from-diff", "-", path.to_str().unwrap(), "--json"],
        diff,
    );
    assert!(!result.status.success(), "{diff:?}");
    let response: Value = serde_json::from_slice(&result.stdout).unwrap();
    assert!(response.get("files").is_none());
    let error = &response["error"];
    assert_eq!(error["type"], "invalid_request", "{error}");
    error["message"].as_str().unwrap().to_owned()
}

#[test]
fn unmatched_paths_require_the_caller_to_identify_the_update() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("f");
    fs::write(&path, "x\n").unwrap();
    let hunk = "@@ -1 +1 @@\n-x\n+y\n";
    let diff = format!("diff --git i/f w/f\n--- i/f\n+++ w/f\n{hunk}");
    let message = invalid_diff(&path, &diff);
    for hint in ["line 2", "paths", "hunks", "FILE"] {
        assert!(message.contains(hint), "{message}");
    }

    let file = discover(&path, hunk);
    assert_eq!(
        file["changes"][0]["candidates"][0]["target"]["lines"],
        json!([1, 1])
    );
}

#[test]
fn end_markers_close_the_file_section() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    fs::write(&path, "one\ntwo\nthree").unwrap();
    let end = "\\ No newline at end of file\n";
    let first = "@@ -1 +1 @@\n-one\n+ONE\n";
    let last = format!("@@ -3 +3 @@\n-three\n{end}+THREE\n{end}");

    invalid_diff(&path, &format!("@@ -1 +1 @@\n-one\n{end}+ONE\n{end}{last}"));
    invalid_diff(
        &path,
        "@@\n-one\n+ONE\n two\n\\ 파일 끝에 줄바꿈 없음\n@@\n-three\n+THREE\n",
    );

    let file = discover(&path, &format!("{first}{last}"));
    assert_eq!(file["changes"][1]["added"], json!(["THREE"]));
}

#[test]
fn a_change_in_another_hunk_cannot_hide_a_context_only_hunk() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    fs::write(&path, "x\nctx\n").unwrap();
    let message = invalid_diff(&path, "@@\n-x\n+y\n@@\n ctx\n new\n");
    assert!(
        message.contains("Hunk 1") && message.contains("change"),
        "{message}"
    );
    let valid = discover(&path, "@@\n-x\n+y\n@@\n ctx\n+new\n");
    assert_eq!(valid["changes"][1]["added"], json!(["new"]));
}

#[test]
fn missing_headers_report_what_can_start_at_the_offending_line() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    fs::write(&path, "x\n").unwrap();
    let file = path.display();
    for (diff, line, hint) in [
        (format!("--- {file}\n+++ {file}\n-x\n+y\n"), 3, "@@"),
        (
            format!("*** Begin Patch\r\n*** Update File: {file}\r\n-x\r\n+y\r\n*** End Patch\r\n"),
            3,
            "@@",
        ),
        (
            format!("*** Update File: {file}\n*** Move to: g\n@@\n-x\n"),
            2,
            "*** Update File:",
        ),
        ("\n@@\n-x\n".to_owned(), 1, "@@"),
    ] {
        let message = invalid_diff(&path, &diff);
        assert!(
            message.contains(&format!("line {line}")) && message.contains(hint),
            "{message}"
        );
    }
    let empty = invalid_diff(&path, "");
    assert!(empty.to_lowercase().contains("empty"), "{empty}");
}

#[test]
fn invalid_rows_and_directives_report_the_original_diff_line_and_no_partial_results() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("source");
    fs::write(&path, "x\n").unwrap();
    for (header, invalid, hint) in [
        ("@@ -42 +6 @@", "", "blank"),
        ("@@ -42 +6 @@", "}", "prefix"),
        ("@@", "*** Delete File: g", "*** Update File:"),
        ("@@ -42 +6 @@", "*** Unknown: g", "*** Update File:"),
        ("@@", "--- a/g\n+++ b/g", "counts"),
    ] {
        let diff = format!(
            "apply_patch failed:\n*** Begin Patch\n*** Update File: {}\n\
             @@ first\n-x\n+y\n{header}\n-a\rb\n+c\n{invalid}\n*** End Patch\n",
            path.display()
        );
        let message = invalid_diff(&path, &diff);
        assert!(
            message.contains("line 10") && message.contains(hint),
            "{message}"
        );
    }
}

#[test]
fn diff_inputs_are_not_target_files() {
    let dir = tempfile::tempdir().unwrap();
    let missing = dir.path().join("missing");
    let path = missing.to_str().unwrap();
    let aux = super::common::failure(run_identedit(&["read", "--json", "--from-diff", path]));
    assert!(aux["error"].get("file").is_none());
    assert!(
        aux["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--from-diff")
    );
    let diff = format!("--- {path}\n+++ {path}\n@@\n-x\n+y\n");
    let report = super::common::failure(run_identedit_with_stdin(
        &["read", "--json", "--from-diff", "-"],
        &diff,
    ));
    assert_eq!(report["error"]["type"], "io_error");
    assert_eq!(report["error"]["file"], path);
    assert!(
        !report["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--from-diff"),
        "{report}"
    );

    let target = dir.path().join("source");
    fs::write(&target, "x\n").unwrap();
    let report = super::common::failure(run_identedit_with_stdin(
        &[
            "read",
            "--json",
            "--from-diff",
            "-",
            target.to_str().unwrap(),
        ],
        &diff,
    ));
    let error = &report["error"];
    assert_eq!(error["type"], "io_error");
    assert!(error.get("file").is_none(), "{error}");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("--from-diff") && message.contains("header"),
        "{message}"
    );
    for name in [&target, &missing] {
        assert!(message.contains(&json!(name).to_string()), "{message}");
    }
}

#[test]
fn invalid_options_and_failed_file_reads_leave_stdin_untouched() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("input");
    fs::write(&path, "@@\n-old\n+new\n").unwrap();
    let base = read(&["--base-only", path.to_str().unwrap()]);
    let token = base["files"][0]["base"].as_str().unwrap();
    let check = |source: &str, args: &[&str]| {
        let mut input = fs::File::open(&path).unwrap();
        let result = Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(dir.path())
            .args(["read", source])
            .args(args)
            .stdin(input.try_clone().unwrap())
            .output()
            .unwrap();
        assert!(!result.status.success(), "{args:?}");
        assert_eq!(input.stream_position().unwrap(), 0, "{args:?}");
    };
    check("--from-diff=-/", &["input"]);
    for args in [
        &["--list"][..],
        &["--base", token, "--ref", "bad"],
        &["--kind", "function_definition"],
        &["--lines", "1-2"],
        &["--lines", "1-"],
        &["--show-anchors"],
        &["--insert-after", "--text", "x"],
        &["--save-inverse", "inv"],
        &["a", "b"],
    ] {
        check("--from-diff=-", args);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
}
