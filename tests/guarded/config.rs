use std::fs;

use serde_json::{Value, json};

use super::{patch_json, read, rejected, run_identedit, run_identedit_with_stdin};

fn request(file: &str, base: &Value, edits: Value) -> Value {
    json!({"version":1,"files":[{"file":file,"base":base,"edits":edits}]})
}

#[test]
fn equal_json_values_can_still_change_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("cfg.json");
    fs::write(&file, r#"{"n":1}"#).unwrap();
    let plan = dir.path().join("change");
    let name = plan.to_str().unwrap();
    super::plan::receipt(run_identedit(&[
        "guarded",
        "plan",
        file.to_str().unwrap(),
        "--current",
        "--config-path",
        "n",
        "--replace",
        " 1 ",
        "-o",
        name,
    ]));
    for (command, flag) in [("preview", "would_change"), ("apply", "changed")] {
        let result = super::plan::receipt(run_identedit(&["guarded", command, name]));
        assert_eq!(
            result["file_effects"],
            json!([{
                "file":file,"effect":"different_bytes","scope":"structural","provider":"json","grammar":"bundled",
                "diagnostics":{"status":"checked","total":0,"omitted":0,"entries":[]}
            }])
        );
        assert_eq!(result["change_count"], 1);
        assert_eq!(result[flag], true);
    }
    assert_eq!(fs::read_to_string(file).unwrap(), r#"{"n": 1 }"#);
}

#[test]
fn only_the_selected_entry_and_operation_determine_the_effect() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.json");
    let path = file.to_str().unwrap();
    let source = r#"{"services":[{"side.port":[1]}],"debug":true}"#;
    fs::write(path, source).unwrap();
    let selected = &read(&[
        "--mode",
        "node",
        "--config-path",
        r#"services[0]["side.port"]"#,
        path,
    ])["files"][0];
    let target = json!({"config_path":{"path":["services",0,"side.port"]}});
    for address in [
        target.clone(),
        json!({"reference":selected["nodes"][0]["reference"]}),
        json!({"selector":{"kind":"member","name":"side.port"}}),
    ] {
        let edit =
            |op: Value| request(path, &selected["base"], json!([{"target":address,"op":op}]));
        for (op, expected) in [
            (
                json!({"type":"replace","text":"[]"}),
                source.replace("[1]", "[]"),
            ),
            (
                json!({"type":"delete"}),
                source.replace(r#""side.port":[1]"#, ""),
            ),
            (
                json!({"type":"append","text":"2"}),
                source.replace("[1]", "[1, 2]"),
            ),
        ] {
            patch_json(&edit(op));
            assert_eq!(fs::read_to_string(path).unwrap(), expected);
            fs::write(path, source).unwrap();
        }
        rejected(edit(json!({"type":"replace","text":""})));
        rejected(edit(json!({"type":"append","text":"2,3"})));
        assert_eq!(fs::read_to_string(path).unwrap(), source);
    }
    let clash = rejected(request(
        path,
        &selected["base"],
        json!([
            {"target":target,"op":{"type":"delete"}},
            {"target":{"reference":selected["nodes"][0]["reference"]},"op":{"type":"replace","text":"[1]"}}
        ]),
    ));
    assert_eq!(
        clash["origins"],
        json!([
            {"input":0,"pointer":"/files/0/edits/0"},
            {"input":0,"pointer":"/files/0/edits/1"}
        ])
    );
    for bad in [
        json!({"selector":{"kind":"pair","name":"side.port"}}),
        json!({"config_path":{"path":"services[0].side"}}),
        json!({"config_path":{"path":["debug"],"document_index":null}}),
        json!({"config_path":{"path":["services",-1]}}),
    ] {
        rejected(request(
            path,
            &json!("current"),
            json!([{"target":bad,"op":{"type":"delete"}}]),
        ));
    }
    let result = run_identedit(&[
        "guarded",
        "patch",
        path,
        "--current",
        "--config-path",
        r#"services[0]["side.port"]"#,
        "--replace",
        "[]",
    ]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source.replace("[1]", "[]")
    );
}

#[test]
fn identical_members_remain_independent_across_processes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.json");
    let path = file.to_str().unwrap();
    let source = r#"{"a":1,"a":1}"#;
    fs::write(path, source).unwrap();
    let page = &read(&["--mode", "node", "--kind", "member", path])["files"][0];
    let member =
        |i: usize, op: Value| json!({"target":{"reference":page["nodes"][i]["reference"]},"op":op});
    let patch = |edits| request(path, &page["base"], edits);
    let first = member(0, json!({"type":"replace","text":"10"}));
    let second = member(1, json!({"type":"replace","text":"20"}));
    let extra = member(0, json!({"type":"replace","text":r#"10, "a":99"#}));
    rejected(patch(json!([extra, second])));
    rejected(patch(
        json!([{"target":{"config_path":{"path":["a"]}},"op":{"type":"replace_or_create","text":"3"}}]),
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    patch_json(&patch(json!([second, first])));
    assert_eq!(fs::read_to_string(path).unwrap(), r#"{"a":10,"a":20}"#);
    fs::write(path, source).unwrap();
    patch_json(&patch(json!([member(0, json!({"type":"delete"}))])));
    assert_eq!(fs::read_to_string(path).unwrap(), r#"{"a":1}"#);
}

#[test]
fn root_appends_accept_queries_and_guarded_references_even_at_column_zero() {
    let dir = tempfile::tempdir().unwrap();
    for (name, source, item, expected) in [
        ("a.json", r#"["a"]"#, r#""b""#, r#"["a", "b"]"#),
        ("a.yml", "- a\n", "b\n", "- a\n- b\n"),
    ] {
        let file = dir.path().join(name);
        let path = file.to_str().unwrap();
        fs::write(path, source).unwrap();
        let page = &read(&["--mode", "node", "--config-path", "[]", path])["files"][0];
        let current = ["guarded", "patch", path, "--current", "--config-path", "[]"];
        for args in [
            &["--delete"][..],
            &["--replace", "[]"],
            &["--replace-or-create", "1"],
        ] {
            assert!(
                !run_identedit(&[current.as_slice(), args].concat())
                    .status
                    .success()
            );
        }
        let result = run_identedit_with_stdin(
            &[current.as_slice(), &["--append-file", "-"]].concat(),
            item,
        );
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
        fs::write(path, source).unwrap();
        patch_json(&request(
            path,
            &page["base"],
            json!([{
                "target":{"reference":page["nodes"][0]["reference"]},"op":{"type":"append","text":item}
            }]),
        ));
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn yaml_creation_uses_the_selected_document_and_preserves_collection_style() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a.yml");
    let path = file.to_str().unwrap();
    let patch = |query: &str, args: &[&str]| {
        run_identedit(
            &[
                &[
                    "guarded",
                    "patch",
                    path,
                    "--current",
                    "--config-path",
                    query,
                ][..],
                args,
            ]
            .concat(),
        )
    };
    fs::write(path, "replicas: 1\n---\n{}\n").unwrap();
    assert!(
        !patch("replicas", &["--replace-or-create", "2"])
            .status
            .success()
    );
    assert!(patch("replicas", &["--replace", "3"]).status.success());
    let create = |index: usize, key: &str, value: &str| {
        request(
            path,
            &json!("current"),
            json!([{
                "target":{"config_path":{"document_index":index,"path":[key]}},
                "op":{"type":"replace_or_create","text":value}
            }]),
        )
    };
    rejected(create(1, "replicas", "|\n  block"));
    patch_json(&create(1, "replicas", "2"));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "replicas: 3\n---\n{replicas: 2}\n"
    );
    assert!(
        patch("replicas", &["--document-index", "0", "--delete"])
            .status
            .success()
    );
    patch_json(&create(0, "a", "1"));
    patch_json(&create(0, "b", "2"));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "{a: 1, b: 2}\n---\n{replicas: 2}\n"
    );

    fs::write(path, "%TAG !e! tag:example.org,2026:\n---\nx: 1\n---\n{}\n").unwrap();
    rejected(create(0, "y", "2"));
    patch_json(&create(1, "y", "2"));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "%TAG !e! tag:example.org,2026:\n---\nx: 1\n---\n{y: 2}\n"
    );

    for query in ["[1].b", "[0].b[0]"] {
        fs::write(path, "[{}]").unwrap();
        assert!(!patch(query, &["--replace-or-create", "2"]).status.success());
    }
    for (source, expected) in [
        ("- a: 1\n", "- a: 1\n  b:\n    c: 2\n"),
        (
            "- d: 1\n  e: 2\n  f: 3\n",
            "- b:\n    c: 2\n  d: 1\n  e: 2\n  f: 3\n",
        ),
        ("[a: 1]", "[{a: 1, b: {c: 2}}]"),
        ("[{a: 1, # keep\n  }]", "[{a: 1, # keep\n  b: {c: 2}\n  }]"),
        ("[{}]", "[{b: {c: 2}}]"),
    ] {
        fs::write(path, source).unwrap();
        let result = patch("[0].b.c", &["--replace-or-create", "2"]);
        assert!(result.status.success(), "{result:?}");
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
    fs::write(path, "items:\n- a\n").unwrap();
    assert!(patch("items[0]", &["--delete"]).status.success());
    assert!(patch("items", &["--append", "b"]).status.success());
    assert_eq!(fs::read_to_string(path).unwrap(), "items:\n  [b]\n");
}
