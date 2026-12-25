mod common;

use common::{failure, run_identedit, success};
use std::fs;

fn assert_json_line(bytes: &[u8]) {
    let line = bytes.strip_suffix(b"\n").expect("missing final LF");
    let value: serde_json::Value = serde_json::from_slice(line).unwrap();
    assert!(value.is_object());
    assert_eq!(line.len(), serde_json::to_vec(&value).unwrap().len());
}

#[test]
fn structured_output_is_one_line_even_for_multiline_diffs_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    let saved = dir.path().join("plan");
    fs::write(&file, "a\n").unwrap();
    let edit = [
        file.to_str().unwrap(),
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
        "  b\nc  \n",
    ];
    let run = |args: &[&str]| {
        let output = run_identedit(args);
        assert_json_line(&output.stdout);
        success(output)
    };
    let plan = run(&[&["plan", "-o", saved.to_str().unwrap()][..], &edit].concat());
    let checked = run(&[&["preview"][..], &edit].concat());
    let applied = run(&[
        "apply",
        saved.to_str().unwrap(),
        "--expect",
        plan["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(checked["diff"], applied["diff"]);
    assert!(
        applied["diff"]["text"]
            .as_str()
            .unwrap()
            .contains("+  b\n+c  \n")
    );
    let stale = run_identedit(&["preview", "--plan", saved.to_str().unwrap()]);
    assert_json_line(&stale.stdout);
    assert_eq!(failure(stale)["status"], "rejected");

    for output in [
        run_identedit(&["preview", "--plan", saved.to_str().unwrap(), "--diff"]),
        run_identedit(&["read", dir.path().join("missing").to_str().unwrap()]),
    ] {
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_json_line(&output.stderr);
    }
}
