#![allow(dead_code)]

use std::io::Write;
use std::process::{Command, Output, Stdio};

use serde_json::Value;

pub fn hash_text(text: &str) -> String {
    blake3::hash(text.as_bytes()).to_hex()[..16].to_string()
}

// Keep the wire width independent of the implementation.
pub fn compute_line_hash(line: &str) -> String {
    blake3::hash(line.as_bytes()).to_hex()[..8].to_string()
}

pub fn text_success(output: Output) -> String {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

pub fn text_failure(output: Output) -> String {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stdout.is_empty(), "{output:?}");
    String::from_utf8(output.stderr).unwrap()
}

pub fn split_text_path<'a>(text: &'a str, path: &str) -> (&'a str, &'a str) {
    let (prefix, rest) = text.split_at(text.find('"').unwrap());
    let mut values = serde_json::Deserializer::from_str(rest).into_iter::<String>();
    assert_eq!(values.next().unwrap().unwrap(), path);
    (prefix, &rest[values.byte_offset()..])
}

pub fn text_candidates(message: &str) -> (&str, impl Iterator<Item = (&str, &str)>) {
    let mut rows = message.lines();
    let base = rows
        .find_map(|row| row.strip_prefix("base="))
        .unwrap_or_else(|| panic!("missing candidate base: {message}"));
    let rows = rows.map(|row| {
        row.rsplit_once(" ref=")
            .unwrap_or_else(|| panic!("missing reference: {row}"))
    });
    (base, rows)
}

pub fn success(output: Output) -> Value {
    assert!(output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

pub fn failure(output: Output) -> Value {
    assert_eq!(output.status.code(), Some(1), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(response["error"]["type"].is_string(), "{response}");
    response
}

pub fn effects_without_base(receipt: &Value) -> Value {
    let (key, other) = match receipt["status"].as_str() {
        Some("preview") => ("input_base", "result_base"),
        Some("committed") => ("result_base", "input_base"),
        _ => panic!("expected an edit receipt: {receipt}"),
    };
    let mut rows = receipt["file_effects"].clone();
    for row in rows.as_array_mut().unwrap() {
        assert!(row[key].is_string() && row.get(other).is_none(), "{row}");
        row.as_object_mut().unwrap().remove(key);
    }
    rows
}

pub fn read_file(path: &str, options: &[&str]) -> Value {
    let mut response = success(run_identedit(
        &[&["read", "--json", path][..], options].concat(),
    ));
    assert_eq!(response["files"].as_array().unwrap().len(), 1);
    assert_eq!(response["files"][0]["file"], path);
    response["files"][0].take()
}

pub fn listed_span(source: &str, node: &Value) -> std::ops::Range<usize> {
    assert_eq!(node["span_count"], 1);
    assert!(node.get("spans").is_none());
    let offset = |point: &Value| {
        let line = point["line"].as_u64().unwrap() as usize;
        let byte = point["byte"].as_u64().unwrap() as usize;
        let breaks = source
            .match_indices(['\r', '\n'])
            .filter(|&(i, _)| !source[i..].starts_with("\r\n"))
            .map(|(i, _)| i + 1);
        std::iter::once(0).chain(breaks).nth(line - 1).unwrap() + byte
    };
    let range = &node["first_range"];
    offset(&range[0])..offset(&range[1])
}

pub fn run_identedit(args: &[&str]) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_identedit"));
    command.args(args);
    command.output().expect("failed to run identedit binary")
}

pub fn run_identedit_with_stdin(args: &[&str], input: &str) -> Output {
    let mut command = Command::new(env!("CARGO_BIN_EXE_identedit"));
    command.args(args);
    command.stdin(Stdio::piped());
    command.stdout(Stdio::piped());
    command.stderr(Stdio::piped());

    let mut child = command.spawn().expect("failed to spawn identedit binary");
    let write_result = child
        .stdin
        .take()
        .expect("stdin should be available")
        .write_all(input.as_bytes());

    // Argument validation and help can exit before consuming stdin. Their exit
    // status and output, not successful input delivery, determine the outcome.
    if let Err(error) = write_result {
        assert_eq!(
            error.kind(),
            std::io::ErrorKind::BrokenPipe,
            "stdin write failed: {error}"
        );
    }

    child
        .wait_with_output()
        .expect("failed to read process output")
}
