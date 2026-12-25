use std::fs;

use serde_json::{Value, json};

use super::{read, rejected, run_identedit, run_identedit_with_stdin, write_json};

#[test]
fn a_paged_reference_binds_exactly_but_queries_search_the_entire_original() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "class A:\r\n    def f(self): pass\r\nclass B:\r\n    def f(self): pass\r\n";
    fs::write(path, source).unwrap();
    let page = read(&[
        "--list",
        "--kind",
        "function_definition",
        "--lines",
        "1-2",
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
        json!({"selector":{"kind":"function_definition","name":"f"}}),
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
    wrong["reference"] = json!(format!("{}0", reference.as_str().unwrap()));
    assert_eq!(rejected(request(wrong, base))["type"], "invalid_request");
    assert_eq!(fs::read_to_string(path).unwrap(), source);

    let output = run_identedit_with_stdin(
        &[
            "write",
            path,
            "--base",
            base.as_str().unwrap(),
            "--ref",
            reference.as_str().unwrap(),
            "--replace",
            "--text-file",
            "-",
        ],
        "def g(self):\n        pass",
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
        "write",
        path,
        "--current",
        "--kind",
        "function_definition",
        "--name",
        "fo*",
        "--scoped-regex",
        r"(α)(?P<num>\d+)",
        "--text",
        "$num:$1",
    ]);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "# α12\r\ndef foo():\r\n    # 34:α\r\n    return '56:α'\r\n"
    );
}

#[test]
fn identical_bytes_do_not_determine_observation_scope() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to] = ["a.py", "b.py"].map(|name| dir.path().join(name));
    let source = "def f(): pass";
    fs::write(&from, source).unwrap();
    let base = &read(&["--base-only", from.to_str().unwrap()])["files"][0]["base"];
    for (target, scope) in [
        (
            json!({"selector":{"kind":"function_definition","name":"f"}}),
            "structural",
        ),
        (json!({"lines":[1,1]}), "out_of_scope"),
    ] {
        fs::write(&from, source).unwrap();
        fs::write(&to, "").unwrap();
        let result = write_json(&json!({"version":1, "files":[
            {"file":from,"base":base,"edits":[{"target":target, "op":{
                "type":"move","destination":1,"gap":{"boundary":"end"}
            }}]},
            {"file":to,"base":"current","edits":[]}
        ]}));
        assert_eq!(fs::read(&from).unwrap(), b"");
        assert_eq!(fs::read_to_string(&to).unwrap(), source);
        for i in 0..2 {
            let row = &result["file_effects"][i];
            assert_eq!(row["scope"], scope);
            if scope == "structural" {
                assert_eq!(row["diagnostics"]["total"], 0);
            } else {
                assert!(row.get("diagnostics").is_none());
            }
        }
    }
}

#[test]
fn the_source_selects_rows_or_literal_bytes_at_the_same_original_gap() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let path = file.to_str().unwrap();
    let source = "def f():\r\n    pass\r\n  # next\r\nx";
    fs::write(path, source).unwrap();
    let page = read(&["--show-anchors", path]);
    let base = page["files"][0]["base"].as_str().unwrap();
    let anchors = &page["files"][0]["anchors"];
    let [first, last, next, eof] = [0, 1, 2, 3].map(|i| anchors[i].as_str().unwrap());
    for (flags, target, expected) in [
        (
            &["--kind", "function_definition", "--name", "f"][..],
            json!({"selector":{"kind":"function_definition","name":"f"}}),
            "\r\n  # next\r\nxdef f():\r\n    pass",
        ),
        (
            &["--lines", "1-2"],
            json!({"lines":[1,2]}),
            "  # next\r\nx\r\ndef f():\r\n    pass",
        ),
    ] {
        fs::write(path, source).unwrap();
        let output = run_identedit(
            &[
                &["write", path, "--base", base][..],
                flags,
                &["--move-after", "4"],
            ]
            .concat(),
        );
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        fs::write(path, source).unwrap();
        write_json(
            &json!({"version":1,"files":[{"file":path,"base":base,"edits":[
                {"target":target,"op":{"type":"move","destination":0,"gap":{"after":{"lines":[4,4]}}}}
            ]}]}),
        );
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
    for (flags, expected) in [
        (
            &[
                "--kind",
                "function_definition",
                "--name",
                "f",
                "--move-before",
                next,
            ][..],
            "\r\ndef f():\r\n    pass  # next\r\nx",
        ),
        (
            &[
                "--anchors",
                &format!("{first}-{last}"),
                "--move-before",
                eof,
            ],
            "  # next\r\ndef f():\r\n    pass\r\nx",
        ),
    ] {
        fs::write(path, source).unwrap();
        let output = run_identedit(&[&["write", path, "--current"][..], flags].concat());
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn line_moves_reject_code_only_options_and_their_own_edges_before_writing() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("example.py");
    let source = "def f(): pass\n# keep\nx";
    fs::write(&path, source).unwrap();
    let page = read(&["--base-only", path.to_str().unwrap()]);
    let op = json!({"type":"move","destination":0,"gap":{"boundary":"start"}});
    let request = |op: &Value| {
        json!({"version":1,"files":[{"file":path,"base":page["files"][0]["base"],"edits":[
            {"target":{"lines":[3,3]},"op":op}
        ]}]})
    };
    for (key, value) in [
        ("prefix", json!("")),
        ("suffix", json!("")),
        (
            "gap",
            json!({"before":{"selector":{"kind":"function_definition","name":"f"}}}),
        ),
    ] {
        let mut bad = op.clone();
        bad[key] = value;
        assert_eq!(rejected(request(&bad))["type"], "invalid_request");
    }
    let mut touching = op.clone();
    touching["gap"] = json!({"after":{"lines":[3,3]}});
    let error = rejected(request(&touching));
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/0"}])
    );
    assert_eq!(fs::read_to_string(&path).unwrap(), source);
    write_json(&request(&op));
    assert_eq!(
        fs::read_to_string(&path).unwrap(),
        "x\ndef f(): pass\n# keep"
    );
}

#[test]
fn an_empty_code_span_can_locate_a_gap_but_cannot_be_moved() {
    let dir = tempfile::tempdir().unwrap();
    let script = dir.path().join("empty.sh");
    let code = dir.path().join("code.py");
    let source = "cat <<EOF\nEOF\ntrue\n";
    fs::write(&script, source).unwrap();
    fs::write(&code, "def f(): pass\n").unwrap();
    let page = read(&["--list", "--kind", "heredoc_body", script.to_str().unwrap()]);
    let file = &page["files"][0];
    let empty = json!({"reference":file["nodes"][0]["reference"]});
    let bad = json!({"version":1,"files":[{"file":script,"base":file["base"],"edits":[
        {"target":empty,"op":{"type":"move","destination":0,"gap":{"boundary":"end"},"prefix":"!"}}
    ]}]});
    let error = rejected(bad);
    assert_eq!(error["type"], "invalid_request");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/0"}])
    );
    assert_eq!(error["file"], json!(script));
    assert_eq!(fs::read_to_string(&script).unwrap(), source);
    let request = json!({"version":1,"files":[
        {"file":code,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{
            "type":"move","destination":1,"gap":{"after":empty},"suffix":"\n"}}]},
        {"file":script,"base":file["base"],"edits":[]}
    ]});
    let receipt = write_json(&request);
    assert_eq!(receipt["change_count"], 2);
    let rows = receipt["file_effects"].as_array().unwrap();
    assert_eq!(rows.len(), 2);
    for (row, file) in rows.iter().zip([&code, &script]) {
        assert_eq!(row["file"], json!(file));
        assert_eq!(row["effect"], "different_bytes");
        assert_eq!(row["scope"], "structural");
        assert_eq!(row["diagnostics"]["status"], "checked");
    }
    assert_eq!(fs::read(&code).unwrap(), b"\n");
    assert_eq!(
        fs::read_to_string(&script).unwrap(),
        "cat <<EOF\ndef f(): pass\nEOF\ntrue\n"
    );
}

#[test]
fn a_move_distinguishes_the_failed_source_from_the_edit_that_requested_it() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to, alias] = ["a.py", "b.py", "./b.py"].map(|p| dir.path().join(p));
    let request = json!({"version":1,"files":[
        {"file":alias,"base":"current","edits":[]},
        {"file":from,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{
            "type":"move","destination":2,"gap":{"before":{"selector":{"kind":"function_definition","name":"g"}}}
        }}]},
        {"file":to,"base":"current","edits":[]}
    ]});
    let attempt = |a: &str, b: &str| {
        fs::write(&from, a).unwrap();
        fs::write(&to, b).unwrap();
        let error = rejected(request.clone());
        assert_eq!(fs::read_to_string(&from).unwrap(), a);
        assert_eq!(fs::read_to_string(&to).unwrap(), b);
        error
    };
    let a = "def f(): pass\n";
    let b = "def g(): pass\n";
    let broken = "def bad(:\n";
    for (error, file, pointer) in [
        (attempt(broken, b), &from, "/files/1"),
        (attempt(a, broken), &alias, "/files/0"),
    ] {
        assert_eq!(error["type"], "parse_failure");
        assert!(error.get("stage").is_none());
        assert!(error.get("file").is_none());
        assert!(
            error["message"]
                .as_str()
                .unwrap()
                .contains(&json!(file).to_string()),
            "{error}"
        );
        assert_eq!(error["line"], 1);
        assert_eq!(
            error["origins"],
            json!([{"input":0,"pointer":pointer,"file":file,"scope":"source"}])
        );
    }

    let missing = attempt(b, b);
    assert_eq!(missing["file"], json!(from));
    assert_eq!(
        missing["origins"],
        json!([{"input":0,"pointer":"/files/1/edits/0/target"}])
    );
    let base = read(&["--base-only", to.to_str().unwrap()])["files"][0]["base"].clone();
    for (error, kind) in [
        (attempt(a, "def h(): pass\n"), "target_missing"),
        (attempt(a, &b.repeat(2)), "ambiguous_target"),
    ] {
        assert_eq!(error["type"], kind);
        assert_eq!(error["file"], json!(alias));
        assert_eq!(error.get("base").is_some(), kind == "ambiguous_target");
        assert_eq!(
            error.get("candidates").is_some(),
            kind == "ambiguous_target"
        );
        assert_eq!(
            error["origins"],
            json!([{"input":0,"pointer":"/files/1/edits/0/op/gap/before"}])
        );
    }
    let mut stale = request;
    stale["files"][2]["base"] = base;
    let error = rejected(stale);
    assert_eq!(error["type"], "precondition_failed");
    assert!(error.get("file").is_none());
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/2","file":to,"scope":"entry"}])
    );
    assert_eq!(fs::read_to_string(&from).unwrap(), a);
    assert_eq!(fs::read_to_string(&to).unwrap(), b.repeat(2));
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
        {"file":alias,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{
            "type":"move","destination":0,"gap":{"after":{"selector":{"kind":"function_definition","name":"f"}}}}}]}
    ]}));
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/1/edits/0"}])
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("does not touch")
    );
    assert!(error["message"].as_str().unwrap().contains("13"), "{error}");
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

#[test]
fn rename_and_member_edits_resolve_on_one_original_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let rename = json!({"target":{"selector":{"kind":"class_definition","name":"A"}},"op":{"type":"scoped_regex","pattern":"^class A","replacement":"class B"}});
    let member = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"replace","text":"def g(self): pass"}});
    for edits in [[&rename, &member], [&member, &rename]] {
        fs::write(&file, "class A:\n    def f(self): pass\n").unwrap();
        let request = json!({"version":1,"files":[{"file":file,"base":"current","edits":edits}]});
        write_json(&request);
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
    let page = read(&[
        "--kind",
        "function_definition",
        "--name",
        "f",
        file.to_str().unwrap(),
    ]);
    let selected = &page["files"][0];
    let mut files = vec![json!({"file":file,"base":"current","edits":[]}); 11];
    files[2]["edits"] = json!([{"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"scoped_regex","pattern":"1","replacement":"2"}}]);
    files[10] = json!({"file":alias,"base":selected["base"],"edits":[
        {"target":{"reference":selected["nodes"][0]["reference"]},"op":{"type":"delete"}}
    ]});
    let error = rejected(json!({"version":1,"files":files}));
    assert_eq!(error["file"], json!(file));
    assert!(error["message"].as_str().unwrap().contains("separate"));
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
        &["--config-path", "f", "--name", "other", "--delete"][..],
        &["--kind", "function_definition", "--delete"],
        &[
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--text",
            "text",
            "--delete",
        ],
        &[
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--scoped-regex",
            "pass",
        ],
    ] {
        let output = run_identedit(&[&["write", path, "--current"][..], flags].concat());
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
    let page = read(&["--list", "--kind", "member", config.to_str().unwrap()]);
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
            {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"scoped_regex","pattern":pattern,"replacement":"2"}}
        ]})
    };
    let blank_insert = json!({"file":file,"base":"current","edits":[
        {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"insert_after","text":""}}
    ]});
    assert_eq!(rejected(request(blank_insert))["type"], "invalid_request");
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
            {"target":target,"op":{"type":"insert_before","text":"!"}}
        ]});
        assert_eq!(rejected(request(entry))["type"], "invalid_request");
    }
    assert_eq!(fs::read_to_string(&config).unwrap(), r#"{"a":1}"#);
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    fs::write(&file, "def f(: return 1\n").unwrap();
    assert_eq!(rejected(request(scoped("1")))["type"], "parse_failure");
    assert_eq!(fs::read_to_string(&other).unwrap(), "keep");
}

#[test]
fn an_explicit_move_gap_does_not_need_a_valid_original_tree() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to, alias] = ["z.py", "a.py", "./a.py"].map(|name| dir.path().join(name));
    let source = "def f(): pass";
    let broken = "def bad(:\n";
    fs::write(&from, source).unwrap();
    fs::write(&to, broken).unwrap();
    let mut request = json!({"version":1,"files":[
        {"file":alias,"base":"current","edits":[]},
        {"file":from,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},
            "op":{"type":"move","destination":2,"gap":{"boundary":"end"}}}]},
        {"file":to,"base":"current","edits":[]}
    ]});
    request["files"][0]["edits"] = json!([{"target":{"selector":{"kind":"function_definition","name":"bad"}},"op":{"type":"delete"}}]);
    let error = rejected(request.clone());
    assert_eq!(error["type"], "parse_failure");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0","file":alias,"scope":"source"}])
    );
    assert_eq!(fs::read_to_string(&from).unwrap(), source);
    assert_eq!(fs::read_to_string(&to).unwrap(), broken);

    request["files"][0]["edits"] = json!([]);
    let receipt = write_json(&request);
    let destination = &receipt["file_effects"][0];
    assert_eq!(destination["file"], json!(alias));
    assert_eq!(destination["grammar"], "bundled");
    assert_eq!(destination["diagnostics"]["status"], "checked");
    assert_eq!(
        destination["diagnostics"]["entries"][0]["kind"],
        "syntax_error"
    );
    assert_eq!(fs::read(&from).unwrap(), b"");
    assert_eq!(
        fs::read_to_string(&to).unwrap(),
        format!("{broken}{source}")
    );
}
