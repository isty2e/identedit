use std::fs;

use serde_json::{Value, json};

use super::{read, rejected, run_identedit, run_identedit_with_stdin, write_json};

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
    let saved = super::plan::receipt(run_identedit(&[
        "plan",
        "--json",
        file.to_str().unwrap(),
        "--current",
        "--config-path",
        "n",
        "--replace",
        "--text",
        " 1 ",
        "-o",
        name,
    ]));
    for (args, flag) in [
        (&["preview", "--json", "--plan", name][..], "would_change"),
        (
            &[
                "apply",
                "--json",
                name,
                "--expect",
                saved["plan_digest"].as_str().unwrap(),
            ],
            "changed",
        ),
    ] {
        let result = super::plan::receipt(run_identedit(args));
        assert_eq!(
            super::common::effects_without_base(&result),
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
    let selected = &read(&["--config-path", r#"services[0]["side.port"]"#, path])["files"][0];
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
            write_json(&edit(op));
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
    assert!(clash["message"].as_str().unwrap().contains("final state"));
    for bad in [
        json!({"selector":{"kind":"pair","name":"side.port"}}),
        json!({"config_path":{"path":"services[0].side"}}),
        json!({"config_path":{"path":["debug"],"document_index":0}}),
        json!({"config_path":{"path":["services",-1]}}),
    ] {
        rejected(request(
            path,
            &json!("current"),
            json!([{"target":bad,"op":{"type":"delete"}}]),
        ));
    }
    let result = run_identedit(&[
        "write",
        path,
        "--current",
        "--config-path",
        r#"services[0]["side.port"]"#,
        "--replace",
        "--text",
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
    let page = &read(&["--list", "--kind", "member", path])["files"][0];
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
    write_json(&patch(json!([second, first])));
    assert_eq!(fs::read_to_string(path).unwrap(), r#"{"a":10,"a":20}"#);
    fs::write(path, source).unwrap();
    write_json(&patch(json!([member(0, json!({"type":"delete"}))])));
    assert_eq!(fs::read_to_string(path).unwrap(), r#"{"a":1}"#);
}

#[test]
fn root_appends_accept_queries_and_guarded_references() {
    let dir = tempfile::tempdir().unwrap();
    let (source, item, expected) = (r#"["a"]"#, r#""b""#, r#"["a", "b"]"#);
    let file = dir.path().join("a.json");
    let path = file.to_str().unwrap();
    fs::write(path, source).unwrap();
    let page = &read(&["--config-path", "[]", path])["files"][0];
    let current = ["write", path, "--current", "--config-path", "[]"];
    for args in [
        &["--delete"][..],
        &["--replace", "--text", "[]"],
        &["--replace-or-create", "--text", "1"],
    ] {
        assert!(
            !run_identedit(&[current.as_slice(), args].concat())
                .status
                .success()
        );
    }
    let result = run_identedit_with_stdin(
        &[current.as_slice(), &["--append", "--text-file", "-"]].concat(),
        item,
    );
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(path).unwrap(), expected);
    fs::write(path, source).unwrap();
    write_json(&request(
        path,
        &page["base"],
        json!([{
            "target":{"reference":page["nodes"][0]["reference"]},"op":{"type":"append","text":item}
        }]),
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), expected);
}

#[test]
fn requests_validate_each_encoded_value_before_publishing_or_writing() {
    let dir = tempfile::tempdir().unwrap();
    let [file, other, plan] = ["settings.json", "other", "plan"].map(|n| dir.path().join(n));
    fs::write(&other, "untouched").unwrap();
    for (file, source, expected) in [
        (
            file.clone(),
            r#"{"edition":"2024","list":[]}"#,
            r#"{"edition":2021,"list":["a\"b\\c"],"label":"2021"}"#,
        ),
        (
            file.with_extension("toml"),
            "edition = \"2024\"\nlist = []",
            "edition = 2021\nlist = [\"a\\\"b\\\\c\"]\nlabel = \"2021\"\n",
        ),
    ] {
        fs::write(&file, source).unwrap();
        let request = json!({"version":1,"files":[
            {"file":other,"base":"current","edits":[
                {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
            ]},
            {"file":file,"base":"current","edits":[
                {"target":{"config_path":{"path":["edition"]}},"op":{"type":"replace","text":"2021"}},
                {"target":{"config_path":{"path":["label"]}},"op":{"type":"replace_or_create","text":"\"2021\""}},
                {"target":{"config_path":{"path":["list"]}},"op":{"type":"append","text":r#""a\"b\\c""#}}
            ]}
        ]});
        for (index, value) in [(0, "plain"), (1, ""), (2, "plain")] {
            let mut bad = request.clone();
            bad["files"][1]["edits"][index]["op"]["text"] = json!(value);
            for args in [
                [
                    "plan",
                    "--json",
                    "--request",
                    "-",
                    "-o",
                    plan.to_str().unwrap(),
                ],
                [
                    "write",
                    "--json",
                    "--request",
                    "-",
                    "--save-inverse",
                    plan.to_str().unwrap(),
                ],
            ] {
                let response =
                    super::common::failure(run_identedit_with_stdin(&args, &bad.to_string()));
                let error = &response["error"];
                assert_eq!(error["type"], "invalid_request");
                assert_eq!(
                    error["origins"],
                    json!([{"input":0,"pointer":format!("/files/1/edits/{index}")}])
                );
                assert!(
                    error["message"].as_str().unwrap().contains("\"2021\""),
                    "{error}"
                );
                assert!(!plan.exists());
                assert_eq!(fs::read_to_string(&file).unwrap(), source);
                assert_eq!(fs::read_to_string(&other).unwrap(), "untouched");
            }
        }
        write_json(&request);
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
        assert_eq!(fs::read_to_string(&other).unwrap(), "untouched!");
        fs::write(&other, "untouched").unwrap();
    }
}

#[test]
fn yaml_path_rejection_does_not_publish_or_commit_a_mixed_batch() {
    let dir = tempfile::tempdir().unwrap();
    let [settings, yaml, plan] = ["a.json", "b.yml", "plan"].map(|f| dir.path().join(f));
    let source = r#"{"debug":true}"#;
    fs::write(&settings, source).unwrap();
    fs::write(&yaml, "debug: true\n").unwrap();
    let batch = json!({"version":1,"files":[
        {"file":settings,"base":"current","edits":[
            {"target":{"config_path":{"path":["debug"]}},"op":{"type":"delete"}}
        ]},
        {"file":yaml,"base":"current","edits":[
            {"target":{"config_path":{"path":["debug"]}},"op":{"type":"replace_or_create","text":"false"}}
        ]}
    ]});
    for args in [
        &["preview", "--json", "--request", "-"][..],
        &[
            "plan",
            "--json",
            "--request",
            "-",
            "-o",
            plan.to_str().unwrap(),
        ],
        &["write", "--json", "--request", "-"],
    ] {
        let output = run_identedit_with_stdin(args, &batch.to_string());
        let response = super::common::failure(output);
        assert_eq!(response["error"]["type"], "invalid_request", "{response}");
        assert_eq!(
            response["error"]["origins"],
            json!([{"input":0,"pointer":"/files/1/edits/0/target"}])
        );
        assert_eq!(response["error"]["file"], json!(yaml));
        let message = response["error"]["message"].as_str().unwrap();
        for term in ["JSON", "TOML", "--list", "--lines"] {
            assert!(message.contains(term), "{message}");
        }
        assert!(!plan.exists());
        assert_eq!(fs::read_to_string(&settings).unwrap(), source);
        assert_eq!(fs::read_to_string(&yaml).unwrap(), "debug: true\n");
    }
}
