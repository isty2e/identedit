mod common;

use common::{failure, run_identedit, run_identedit_with_stdin, success, text_success};
use serde_json::json;
use std::fs;

#[test]
fn top_level_version_reports_package_version() {
    let output = run_identedit(&["--version"]);
    assert!(output.status.success());
    assert!(output.stderr.is_empty());
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        concat!("identedit ", env!("CARGO_PKG_VERSION"))
    );
}

#[test]
fn notices_print_the_embedded_document_as_plain_text() {
    let expected = include_str!("../THIRD-PARTY-NOTICES.txt");
    let notices = text_success(run_identedit(&["--notices"]));
    assert!(!notices.is_empty());
    assert_eq!(notices, expected);
}

#[test]
fn notices_cannot_be_combined_with_json_or_an_edit() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("target");
    fs::write(&file, "original").unwrap();
    for args in [
        &["--notices", "--json"][..],
        &[
            "--notices",
            "write",
            file.to_str().unwrap(),
            "--current",
            "--boundary",
            "end",
            "--insert",
            "--text",
            "unexpected",
        ],
    ] {
        let output = run_identedit(args);
        assert_eq!(output.status.code(), Some(2), "{output:?}");
        assert!(output.stdout.is_empty());
    }
    assert_eq!(fs::read(file).unwrap(), b"original");
}

#[test]
fn early_usage_and_help_do_not_need_to_consume_stdin() {
    let input = " ".repeat(2 * 1024 * 1024);
    let output = run_identedit_with_stdin(&["write", "--request", "-", "--request", "-"], &input);
    assert_eq!(output.status.code(), Some(2), "{output:?}");
    assert!(output.stdout.is_empty());
    assert!(!output.stderr.is_empty());
    let output = run_identedit_with_stdin(&["--help"], &input);
    assert!(output.status.success());
    assert!(!output.stdout.is_empty());
    assert!(output.stderr.is_empty());
}

#[test]
fn valid_requests_consume_large_input_and_keep_literal_paths() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("$HOME 한글.txt");
    fs::write(&file, "x").unwrap();
    let request = json!({"version":1,"files":[{"file":file,"base":"current","edits":[
        {"target":{"boundary":"end"},"op":{"type":"insert","text":"\r\nvalue"}}
    ]}]});
    let input = format!("\t\n{request}{}", " ".repeat(2 * 1024 * 1024));
    let receipt = success(run_identedit_with_stdin(
        &["write", "--json", "--request", "-"],
        &input,
    ));
    assert_eq!(receipt["status"], "committed");
    assert_eq!(fs::read(file).unwrap(), b"x\r\nvalue");
}

#[test]
fn invalid_text_files_are_not_silently_decoded_or_treated_as_empty() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("target");
    let body = root.path().join("body");
    fs::write(&file, "original").unwrap();
    let write = || {
        run_identedit(&[
            "write",
            "--json",
            file.to_str().unwrap(),
            "--current",
            "--boundary",
            "end",
            "--insert",
            "--text-file",
            body.to_str().unwrap(),
        ])
    };
    assert_eq!(failure(write())["error"]["type"], "io_error");
    fs::write(&body, [0x61, 0xff]).unwrap();
    assert_eq!(failure(write())["error"]["type"], "invalid_request");
    assert_eq!(fs::read(&file).unwrap(), b"original");
    let payload = "\u{feff}one\0two\r\n";
    fs::write(&body, payload).unwrap();
    success(write());
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        format!("original{payload}")
    );
}
