use std::fs;

use serde_json::{Value, json};

use super::{patch_json, read, run_identedit, run_identedit_with_stdin};

fn rejected(request: Value) -> Value {
    let output = run_identedit_with_stdin(
        &["guarded", "patch", "--request", "-"],
        &request.to_string(),
    );
    assert!(!output.status.success(), "{output:?}");
    let failure: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(failure["status"], "rejected", "{failure}");
    failure["error"].clone()
}

#[test]
fn a_paged_reference_binds_exactly_but_queries_search_the_entire_original() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "class A:\r\n    def f(self): pass\r\nclass B:\r\n    def f(self): pass\r\n";
    fs::write(path, source).unwrap();
    let page = read(&[
        "--mode",
        "node",
        "--kind",
        "function_definition",
        "--limit",
        "2",
        path,
    ]);
    let base = &page["files"][0]["base"];
    let reference = &page["files"][0]["nodes"][0]["reference"];
    let request = |target: Value, guard: &Value| {
        json!({"version":1,"files":[
            {"file":path,"base":base,"edits":[]},
            {"file":path,"base":guard,"edits":[{"target":target,"op":{"type":"delete"}}]}
        ]})
    };
    for target in [
        json!({"symbol":"f"}),
        json!({"selector":{"kind":"function_definition","name":"f*"}}),
    ] {
        assert_eq!(rejected(request(target, base))["type"], "ambiguous_target");
    }
    let target = json!({"reference":reference});
    assert_eq!(
        rejected(request(target.clone(), &json!("current")))["type"],
        "invalid_request"
    );
    let mut wrong = target.clone();
    wrong["reference"]["spans"][0]["start"] = json!(0);
    assert_eq!(rejected(request(wrong, base))["type"], "invalid_request");
    assert_eq!(fs::read_to_string(path).unwrap(), source);

    let output = run_identedit_with_stdin(
        &[
            "guarded",
            "patch",
            path,
            "--base",
            base.as_str().unwrap(),
            "--reference",
            "-",
            "--replace",
            "def g(self):\n        pass",
        ],
        &reference.to_string(),
    );
    assert!(output.status.success(), "{output:?}");
    let updated = source.replacen("def f(self): pass", "def g(self):\n        pass", 1);
    assert_eq!(fs::read_to_string(path).unwrap(), updated);
    assert_eq!(
        rejected(request(target, base))["type"],
        "precondition_failed"
    );
    assert_eq!(fs::read_to_string(path).unwrap(), updated);
}

#[test]
fn scoped_captures_edit_original_bytes_including_comments_and_strings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "# α12\r\ndef foo():\r\n    # α34\r\n    return 'α56'\r\n";
    fs::write(path, source).unwrap();
    let output = run_identedit(&[
        "guarded",
        "patch",
        path,
        "--current",
        "--kind",
        "function_definition",
        "--name",
        "fo*",
        "--scoped-regex",
        r"(α)(?P<num>\d+)",
        "--scoped-replacement",
        "$num:$1",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "# α12\r\ndef foo():\r\n    # 34:α\r\n    return '56:α'\r\n"
    );
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["locations"]["total"], 2);
    for (i, part) in ["α34", "α56"].iter().enumerate() {
        let start = source.find(part).unwrap();
        assert_eq!(
            receipt["locations"]["entries"][i]["span"],
            json!({"start":start,"end":start+part.len()})
        );
    }
}

#[test]
fn move_flags_use_the_original_line_gap_without_adding_a_break() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "def f(): pass\r\n  # next\r\nx";
    fs::write(path, source).unwrap();
    let page = read(&["--mode", "line", "--anchors", path]);
    let base = page["files"][0]["base"].as_str().unwrap();
    let anchor = page["files"][0]["anchors"][1].as_str().unwrap();
    for (guard, side, line, expected) in [
        (
            &["--base", base][..],
            "--move-after",
            "3",
            "\r\n  # next\r\nxdef f(): pass",
        ),
        (
            &["--current"][..],
            "--move-before",
            anchor,
            "\r\ndef f(): pass  # next\r\nx",
        ),
    ] {
        fs::write(path, source).unwrap();
        let output = run_identedit(
            &[
                &["guarded", "patch", path][..],
                guard,
                &["--symbol", "f", side, line],
            ]
            .concat(),
        );
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn an_empty_code_span_can_locate_a_gap_but_cannot_be_moved() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("empty.sh");
    let code = dir.path().join("code.py");
    let source = "cat <<EOF\nEOF\ntrue\n";
    fs::write(&script, source).unwrap();
    fs::write(&code, "def f(): pass\n").unwrap();
    let page = read(&[
        "--mode",
        "node",
        "--kind",
        "heredoc_body",
        script.to_str().unwrap(),
    ]);
    let file = &page["files"][0];
    let empty = json!({"reference":file["nodes"][0]["reference"]});
    let bad = json!({"version":1,"files":[{"file":script,"base":file["base"],"edits":[
        {"target":empty,"op":{"type":"move","destination":0,"gap":{"boundary":"end"},"prefix":"!"}}
    ]}]});
    assert_eq!(rejected(bad)["type"], "invalid_request");
    assert_eq!(fs::read_to_string(&script).unwrap(), source);
    let request = json!({"version":1,"files":[
        {"file":code,"base":"current","edits":[{"target":{"symbol":"f"},"op":{
            "type":"move","destination":1,"gap":{"after":empty},"suffix":"\n"}}]},
        {"file":script,"base":file["base"],"edits":[]}
    ]});
    let receipt = patch_json(&request);
    assert_eq!(receipt["change_count"], 2);
    assert_eq!(fs::read(&code).unwrap(), b"\n");
    assert_eq!(
        fs::read_to_string(&script).unwrap(),
        "cat <<EOF\ndef f(): pass\nEOF\ntrue\n"
    );
}

#[test]
fn moving_to_an_alias_of_the_cut_boundary_reports_one_origin() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.py");
    let alias = dir.path().join("./a.py");
    let source = "def f(): pass\n";
    fs::write(&file, source).unwrap();
    let error = rejected(json!({"version":1,"files":[
        {"file":file,"base":"current","edits":[]},
        {"file":alias,"base":"current","edits":[{"target":{"symbol":"f"},"op":{
            "type":"move","destination":0,"gap":{"after":{"symbol":"f"}}}}]}
    ]}));
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/1/edits/0"}])
    );
    assert!(error["message"].as_str().unwrap().contains("13"), "{error}");
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

#[test]
fn rename_and_member_edits_resolve_on_one_original_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let rename = json!({"target":{"symbol":"A"},"op":{"type":"scoped_regex","pattern":"^class A","replacement":"class B"}});
    let member =
        json!({"target":{"symbol":"A.f"},"op":{"type":"replace","text":"def g(self): pass"}});
    for edits in [[&rename, &member], [&member, &rename]] {
        fs::write(&file, "class A:\n    def f(self): pass\n").unwrap();
        let request = json!({"version":1,"files":[{"file":file,"base":"current","edits":edits}]});
        patch_json(&request);
        assert_eq!(
            fs::read_to_string(&file).unwrap(),
            "class B:\n    def g(self): pass\n"
        );
    }
}

#[test]
fn a_match_conflicts_with_the_same_node_through_an_alias_in_input_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let alias = dir.path().join("./example.py");
    let source = "def f(): return 1\n";
    fs::write(&file, source).unwrap();
    let page = read(&["--mode", "node", "--symbol", "f", file.to_str().unwrap()]);
    let selected = &page["files"][0];
    let mut files = vec![json!({"file":file,"base":"current","edits":[]}); 11];
    files[2]["edits"] = json!([{"target":{"symbol":"f"},"op":{"type":"scoped_regex","pattern":"1","replacement":"2"}}]);
    files[10] = json!({"file":alias,"base":selected["base"],"edits":[
        {"target":{"reference":selected["nodes"][0]["reference"]},"op":{"type":"delete"}}
    ]});
    let error = rejected(json!({"version":1,"files":files}));
    assert_eq!(
        error["origins"],
        json!([
            {"input":0,"pointer":"/files/2/edits/0"},
            {"input":0,"pointer":"/files/10/edits/0"}
        ])
    );
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

#[test]
fn incomplete_pairs_cannot_be_ignored_in_favor_of_a_different_edit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "def f(): pass\n";
    fs::write(path, source).unwrap();
    for flags in [
        &["--symbol", "f", "--name", "other", "--delete"][..],
        &["--kind", "function_definition", "--delete"],
        &["--symbol", "f", "--scoped-replacement", "text", "--delete"],
        &["--symbol", "f", "--scoped-regex", "pass"],
    ] {
        let output = run_identedit(&[&["guarded", "patch", path, "--current"][..], flags].concat());
        assert!(!output.status.success(), "{flags:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }
}

#[test]
fn structural_failures_never_commit_valid_siblings_or_fall_back_to_raw_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let other = dir.path().join("other.txt");
    let file = dir.path().join("example.py");
    let config = dir.path().join("settings.json");
    fs::write(&other, "keep").unwrap();
    fs::write(&config, r#"{"a":1}"#).unwrap();
    let page = read(&[
        "--mode",
        "node",
        "--kind",
        "member",
        config.to_str().unwrap(),
    ]);
    let source = "def f(): return 1\n";
    fs::write(&file, source).unwrap();
    let request = |entry: Value| {
        json!({"version":1,"files":[
            {"file":other,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}]},
            entry
        ]})
    };
    let scoped = |pattern: &str| {
        json!({"file":file,"base":"current","edits":[
            {"target":{"symbol":"f"},"op":{"type":"scoped_regex","pattern":pattern,"replacement":"2"}}
        ]})
    };
    for pattern in ["(", "absent"] {
        assert_eq!(
            rejected(request(scoped(pattern)))["type"],
            "invalid_request"
        );
    }
    for target in [
        json!({"reference":page["files"][0]["nodes"][0]["reference"]}),
        json!({"selector":{"kind":"member","name":"a"}}),
    ] {
        let entry = json!({"file":config,"base":page["files"][0]["base"],"edits":[
            {"target":target,"op":{"type":"delete"}}
        ]});
        assert_eq!(rejected(request(entry))["type"], "invalid_request");
    }
    assert_eq!(fs::read_to_string(&config).unwrap(), r#"{"a":1}"#);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    fs::write(&file, "def f(: return 1\n").unwrap();
    assert_eq!(rejected(request(scoped("1")))["type"], "parse_failure");
    assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
}
