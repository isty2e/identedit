mod common;

use std::fs;
use std::process::Output;

use common::{failure, read_file, run_identedit, run_identedit_with_stdin, success};
use serde_json::json;

fn edit(path: &str, key: &str, verb: &str, text: &str) -> Output {
    let args = [
        "write",
        "--json",
        path,
        "--current",
        "--config-path",
        key,
        verb,
    ];
    if verb == "--delete" {
        assert!(text.is_empty());
        run_identedit(&args)
    } else {
        run_identedit_with_stdin(&[args.as_slice(), &["--text-file", "-"]].concat(), text)
    }
}

#[track_caller]
fn changes(extension: &str, source: &str, key: &str, verb: &str, text: &str, expected: &str) {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("settings.{extension}"));
    let path = file.to_str().unwrap();
    fs::write(path, source).unwrap();
    let output = edit(path, key, verb, text);
    assert!(
        output.status.success(),
        "{source:?} {key} {verb} {text:?}: {output:?}"
    );
    let receipt = success(output);
    assert_eq!(receipt["status"], "committed");
    assert_eq!(
        receipt["file_effects"][0]["diagnostics"]["total"], 0,
        "{receipt}"
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        expected,
        "{key} {verb} {text:?}"
    );
}

#[track_caller]
fn rejects(extension: &str, source: &str, key: &str, verb: &str, text: &str) -> serde_json::Value {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join(format!("settings.{extension}"));
    let path = file.to_str().unwrap();
    fs::write(path, source).unwrap();
    let rejected = failure(edit(path, key, verb, text));
    assert_eq!(rejected["status"], "rejected", "{rejected}");
    assert!(rejected.get("diff").is_none());
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source,
        "{key} {verb} {text:?}"
    );
    rejected
}

#[test]
fn toml_creation_uses_declaration_lines_not_sort_order_or_comment_groups() {
    for (source, key, expected) in [
        (
            "\u{feff}# header\rbeta=1\rdelta=2\rgamma=3\r",
            "alpha",
            "\u{feff}# header\rbeta=1\rdelta=2\rgamma=3\ralpha = 9\r",
        ),
        (
            "[a]\r\napi_host = 1\r\napi_tls = 2\r\nx = '''\r\n# payload''' # keep\r\n\r\n  # b\r\n  [[b]]\r\n",
            "a.api_port",
            "[a]\r\napi_host = 1\r\napi_tls = 2\r\nx = '''\r\n# payload''' # keep\r\napi_port = 9\r\n\r\n  # b\r\n  [[b]]\r\n",
        ),
        (
            "[a] # empty\n# next\n[b]\n",
            "a.y",
            "[a] # empty\ny = 9\n# next\n[b]\n",
        ),
        ("\u{feff}[a]\n", "root", "\u{feff}root = 9\n[a]\n"),
        (
            "# header\n\n# about b\n  [b]\n",
            "root",
            "# header\n\n# about b\nroot = 9\n  [b]\n",
        ),
        (
            "[a]\nx = 1\n\n# about b\n[b]\nz = 1",
            "a.sub.y",
            "[a]\nx = 1\n\n# about b\n[b]\nz = 1\n\n[a.sub]\ny = 9\n",
        ),
    ] {
        changes("toml", source, key, "--replace-or-create", "9", expected);
    }
}

#[test]
fn first_key_preserves_bom_whitespace_comments_and_the_local_terminator() {
    for (prefix, br) in [
        ("", "\n"),
        ("\u{feff}", "\n"),
        ("\u{feff} \n", "\n"),
        (" \t\n \n", "\n"),
        (" \t\r\n \r\n", "\r\n"),
        (" \t\r \r", "\r"),
        ("# no terminator", "\n"),
        ("\u{feff}# header\r\n", "\r\n"),
    ] {
        let separator = if prefix.is_empty() || prefix.ends_with(['\r', '\n']) {
            ""
        } else {
            br
        };
        changes(
            "toml",
            prefix,
            "server.port",
            "--replace-or-create",
            "9",
            &format!("{prefix}{separator}[server]{br}port = 9{br}"),
        );
    }
    for br in ["\n", "\r\n", "\r"] {
        let source = format!("# header{br}[server]{br}host = 'api'");
        changes(
            "toml",
            &source,
            "server.port",
            "--replace-or-create",
            "9",
            &format!("{source}{br}port = 9{br}"),
        );
    }
}

#[test]
fn a_missing_nested_path_only_suggests_a_unique_literal_alternative() {
    let source = r#"{"items":[{"a":0,"a\u002eb":{"c":1}}]}"#;
    let key = r#"items[0]["a.b"].c"#;
    let failure = rejects("json", source, "items[0].a.b.c", "--replace", "9");
    assert_eq!(failure["error"]["type"], "target_missing");
    let message = failure["error"]["message"].as_str().unwrap();
    assert!(message.contains(key), "{message}");
    assert!(
        message.contains(r#"{"path":["items",0,"a.b","c"]}"#),
        "{message}"
    );
    changes(
        "json",
        source,
        key,
        "--replace",
        "9",
        &source.replace(":1", ":9"),
    );

    for source in [
        r#"{"a.b":{"c":1},"a":{"b.c":2}}"#,
        r#"{"a.b":{"c":1},"a\u002eb":0}"#,
        r#"{"a.b":{"other":1}}"#,
    ] {
        let failure = rejects("json", source, "a.b.c", "--replace", "9");
        assert_eq!(failure["error"]["type"], "target_missing");
        let message = failure["error"]["message"].as_str().unwrap();
        assert!(
            !message.contains(r#"["a.b"]"#) && !message.contains(r#"["b.c"]"#),
            "{message}"
        );
    }
}

#[test]
fn quoted_toml_tables_distinguish_literal_dots_from_hierarchy() {
    for (source, key, expected) in [
        (
            "# keep\n[tool]\nname = 'app'\n",
            r#"tool["a.b"].port"#,
            "# keep\n[tool]\nname = 'app'\n\n[tool.\"a.b\"]\nport = 9\n",
        ),
        (
            "# keep\n['server.sidecar']\nhost = 'literal'\n",
            "server.sidecar.port",
            "# keep\n['server.sidecar']\nhost = 'literal'\n\n[server.sidecar]\nport = 9\n",
        ),
        (
            "# keep\n['server.sidecar']\nhost = 'literal'\n",
            r#"["server.sidecar"].port"#,
            "# keep\n['server.sidecar']\nhost = 'literal'\nport = 9\n",
        ),
        (
            "# root\n\n# about db\n# and its host\n[server.sidecar.db]\nhost = 'db'\n",
            "server.sidecar.port",
            "# root\n\n# about db\n# and its host\n[server.sidecar.db]\nhost = 'db'\n\n[server.sidecar]\nport = 9\n",
        ),
        (
            "# root\r\n\r\n  # db\r\n[[server.sidecar.db]]\r\nhost = 'db'\r\n",
            "server.sidecar.port",
            "# root\r\n\r\n  # db\r\n[[server.sidecar.db]]\r\nhost = 'db'\r\n\r\n[server.sidecar]\r\nport = 9\r\n",
        ),
        (
            "# header\n[[servers]]\nhost = 'host'\n",
            "port",
            "# header\nport = 9\n[[servers]]\nhost = 'host'\n",
        ),
        (
            "[server]\nhost = 'host' # keep\n# tail\n\n[db]\nurl = 'local'\n",
            "server.port",
            "[server]\nhost = 'host' # keep\nport = 9\n# tail\n\n[db]\nurl = 'local'\n",
        ),
        (
            "[server]\nport = 1 # keep\n",
            "server.port",
            "[server]\nport = 9 # keep\n",
        ),
        (
            "[\"ser\\u0076er\"]\n'port' = 1\n",
            "server.port",
            "[\"ser\\u0076er\"]\n'port' = 9\n",
        ),
        ("['']\n\"\" = 1\n", r#"[""][""]"#, "['']\n\"\" = 9\n"),
        (
            "['local\\dir']\n\"x\\tkey\" = 1\n",
            r#"["local\\dir"]["x\tkey"]"#,
            "['local\\dir']\n\"x\\tkey\" = 9\n",
        ),
    ] {
        changes("toml", source, key, "--replace-or-create", "9", expected);
    }
}

#[test]
fn toml_creation_round_trips_literal_keys_without_confusing_them_with_paths() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.toml");
    let path = file.to_str().unwrap();
    let source = "[data]\nexisting = 1\n";
    for key in [
        "", "a.b", "a\"b", "a\\b", "e\u{301}", "🍁", " padded ", "a/b", "a:b", "a=b", "one\ntwo",
        "one\ttwo", "a\u{7f}b",
    ] {
        fs::write(path, source).unwrap();
        let quoted = serde_json::to_string(key).unwrap();
        let query = format!("data[{quoted}][{quoted}]");
        let output = edit(path, &query, "--replace-or-create", "5");
        assert!(output.status.success(), "{query}: {output:?}");
        let after = fs::read_to_string(path).unwrap();
        assert!(after.starts_with(source), "{query}: {after}");
        assert!(after.ends_with(" = 5\n"), "{query}: {after}");
        let selected = read_file(path, &["--config-path", &query]);
        assert_eq!(selected["nodes"][0]["name"], key);
        success(edit(path, &query, "--replace-or-create", "6"));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            after.replace(" = 5\n", " = 6\n")
        );
    }
}

#[test]
fn toml_edits_preserve_mixed_line_endings() {
    changes(
        "toml",
        "a = 1\r[b]\nx = 1\n",
        "b.x",
        "--replace",
        "2",
        "a = 1\r[b]\nx = 2\n",
    );
    changes(
        "toml",
        "a = 1\rb = 1\r",
        "a",
        "--replace",
        "[1,\n2]",
        "a = [1,\n2]\rb = 1\r",
    );
    changes(
        "toml",
        "x = 1\n\r[a.b]\nz = 1\n",
        "a.y",
        "--replace-or-create",
        "9",
        "x = 1\n\r[a.b]\nz = 1\n\n[a]\ny = 9\n",
    );
}

#[test]
fn config_errors_distinguish_the_original_from_the_value_and_result() {
    for (ext, source, key, value, subject) in [
        ("json", "{} // comment", "service", "2", "original JSON"),
        ("json", "{}", "service", "2 // comment", "JSON value"),
        (
            "toml",
            "[a.b]\nx = 1\n[c]\nk = 1\nk = 2\n",
            "a.y",
            "9",
            "original TOML",
        ),
        ("toml", "a.b = 1\rz = 1\n", "a.y", "9", "new TOML table"),
        ("toml", "[a]\nx = 1\n", "a.y", "[", "TOML value"),
        ("toml", "a = 1\n", "a", "{a =", "TOML value"),
        ("toml", "a = 1\n", "a", "[1,\r2]", "TOML value"),
        ("toml", "a = 1 # existing\n", "a", "9 # note", "comment"),
        ("toml", "a = [1 ,\n]\n", "a[0]", "9 # note", "comment"),
        ("toml", "a = [1, 2]\n", "a[0]", "9 # old", "comment"),
    ] {
        let response = rejects(ext, source, key, "--replace-or-create", value);
        let error = &response["error"];
        assert_eq!(error["type"], "invalid_request");
        let message = error["message"].as_str().unwrap();
        assert!(
            !message.trim_end().ends_with(':') && !message.contains(": ."),
            "{message}"
        );
        assert_eq!(
            message.contains("\"2021\""),
            subject.ends_with(" value"),
            "{message}"
        );
        assert!(
            message.contains(&format!("Config path {key}:")) && message.contains(subject),
            "{message}"
        );
    }
}

#[test]
fn setting_values_take_their_type_from_the_encoded_text() {
    let dir = tempfile::tempdir().unwrap();
    for (file, source) in [
        ("a.json", r#"{"edition":"2024"}"#),
        ("a.toml", "edition = \"2024\""),
    ] {
        let path = dir.path().join(file);
        let path = path.to_str().unwrap();
        fs::write(path, source).unwrap();
        let edit = [
            "write",
            "--json",
            path,
            "--current",
            "--config-path",
            "edition",
            "--replace",
        ];
        for value in ["2021", r#""2021""#, r#""a\"b\\c""#, r#""""#] {
            success(run_identedit(&[&edit[..], &["--text", value]].concat()));
            assert_eq!(
                fs::read_to_string(path).unwrap(),
                source.replace("\"2024\"", value)
            );
        }
        let before = fs::read(path).unwrap();
        for args in [
            &["--text", "plain"][..],
            &["--empty-text"],
            &["--text-file", "-"],
        ] {
            let result = failure(run_identedit_with_stdin(&[&edit[..], args].concat(), ""));
            let error = &result["error"];
            assert_eq!(error["type"], "invalid_request");
            let message = error["message"].as_str().unwrap();
            assert!(
                message.contains("\"\"") && !message.contains(": ."),
                "{error}"
            );
            assert_eq!(fs::read(path).unwrap(), before);
        }
    }
    for (source, key, op, reason) in [
        ("[a]\n", "a", "--replace", "assigned value"),
        ("[[items]]\n", "items", "--append", "inline table"),
    ] {
        let response = rejects("toml", source, key, op, "plain");
        let message = response["error"]["message"].as_str().unwrap();
        assert!(
            message.contains(reason) && !message.contains("\"2021\""),
            "{message}"
        );
    }
}

#[test]
fn table_append_keeps_the_parse_reason_alongside_the_inline_table_hint() {
    let response = rejects(
        "toml",
        "[[items]]\nname = \"a\"\n",
        "items",
        "--append",
        "{ port = 8080, port = 9090 }",
    );
    let error = &response["error"];
    assert_eq!(error["type"], "invalid_request");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/0"}])
    );
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("duplicate key") && message.contains("port"),
        "{message}"
    );
    assert!(
        message.contains("inline table") && !message.contains("\"2021\""),
        "{message}"
    );
}

#[test]
fn an_unparseable_table_append_is_not_a_source_error() {
    let source = "[[items]]\nname = \"a\"\n";
    let text = "{ name = \"\"\"a \\ \nb\"\"\" }";
    let response = rejects("toml", source, "items", "--append", text);
    let error = &response["error"];
    assert_eq!(error["type"], "invalid_request");
    assert!(error.get("stage").is_none());
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/0"}])
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Config path items:")
    );
}

#[test]
fn config_refusals_keep_the_actual_address_and_skip_unrelated_inputs() {
    let dir = tempfile::tempdir().unwrap();
    let [file, alias, check, other] =
        ["a.toml", "./a.toml", "check", "other"].map(|n| dir.path().join(n));
    let source = "c = 1\n[server]\nport = 80 # keep\n";
    fs::write(&file, source).unwrap();
    let page = read_file(file.to_str().unwrap(), &["--config-path", "server.port"]);
    fs::write(
        &check,
        json!({"version":1,"files":[{"file":alias,"base":"current","edits":[]}]}).to_string(),
    )
    .unwrap();
    fs::write(
        &other,
        json!({"version":1,"files":[{"file":file,"base":"current","edits":[
            {"target":{"config_path":{"path":["c"]}},"op":{"type":"replace","text":"2"}}
        ]}]})
        .to_string(),
    )
    .unwrap();
    for (target, op, has_path) in [
        (
            json!({"config_path":{"path":["server","port"]}}),
            "replace_or_create",
            true,
        ),
        (
            json!({"reference":page["nodes"][0]["reference"]}),
            "replace",
            false,
        ),
        (
            json!({"selector":{"kind":"member","name":"port"}}),
            "replace",
            false,
        ),
    ] {
        let last = json!({"version":1,"files":[{"file":file, "base":page["base"], "edits":[
            {"target":target,"op":{"type":op,"text":"1\nextra = 2"}}
        ]}]});
        let response = failure(run_identedit_with_stdin(
            &[
                "write",
                "--json",
                "--request",
                check.to_str().unwrap(),
                "--request",
                other.to_str().unwrap(),
                "--request",
                "-",
            ],
            &last.to_string(),
        ));
        let error = &response["error"];
        assert_eq!(error["type"], "invalid_request");
        assert_eq!(
            error["origins"],
            json!([{"input":2,"pointer":"/files/0/edits/0"}])
        );
        assert_eq!(
            error["message"].as_str().unwrap().contains("server.port"),
            has_path
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }
}

#[test]
fn toml_can_replace_but_not_create_through_an_existing_index() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("items.toml");
    let path = file.to_str().unwrap();
    let source = "[[items]]\nname = 'a'\n";
    fs::write(path, source).unwrap();
    let response = failure(edit(path, "items[0].port", "--replace-or-create", "80"));
    let error = &response["error"];
    assert_eq!(error["type"], "invalid_request");
    let message = error["message"].as_str().unwrap();
    assert!(
        message.contains("items[0].port") && message.contains("array index"),
        "{message}"
    );
    assert!(!message.contains("append"), "{message}");
    assert_eq!(fs::read_to_string(path).unwrap(), source);

    success(edit(path, "items[0].name", "--replace-or-create", "'b'"));
    assert_eq!(fs::read_to_string(path).unwrap(), "[[items]]\nname = 'b'\n");
}

#[test]
fn unquoted_key_errors_report_the_character_and_its_byte_offset() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let path = file.to_str().unwrap();
    fs::write(path, r#"{"é":{"한":1}}"#).unwrap();
    let prefix = r#"["é"]."#;
    let bad = run_identedit(&["read", path, "--config-path", &format!("{prefix}한")]);
    assert_eq!(bad.status.code(), Some(2));
    let message = String::from_utf8(bad.stderr).unwrap();
    assert!(
        message.contains("'한'") && message.contains(&format!("byte offset {}", prefix.len())),
        "{message}"
    );
    let entry = read_file(path, &["--config-path", r#"["é"]["한"]"#]);
    assert_eq!(entry["nodes"][0]["name"], "한");
}

#[test]
fn toml_creation_never_extends_an_inline_table_redefines_a_parent_or_invents_an_index() {
    for (source, key) in [
        ("server = { host = 'local' }\n", "server.port"),
        ("server = { host = 'local' }\n", "server.nested.port"),
        ("server.host = 'local'\n", "server.port"),
        ("server.sidecar.host = 'local'\n", "server.sidecar.port"),
        ("server = 1979-05-27\n", "server.port"),
        ("server = [{ host = 'local' }]\n", "server.port"),
        (
            "server.sidecar = [{ host = 'local' }]\n",
            "server.sidecar.port",
        ),
        ("[[server]]\nhost = 'local'\n", "server.port"),
        ("[[server]]\nhost = 'local'\n", "server.sidecar.port"),
        (
            "[['server.name']]\nhost = 'local'\n",
            r#"["server.name"].port"#,
        ),
        ("[[server]]\nhost = 'local'\n", "server[2].port"),
    ] {
        rejects("toml", source, key, "--replace-or-create", "9");
    }
}

#[test]
fn toml_comments_keep_trailing_padding_from_the_request_or_file() {
    changes(
        "toml",
        "a = 1\n",
        "a",
        "--replace-or-create",
        "9 # note ",
        "a = 9 # note \n",
    );
    changes(
        "toml",
        "a = 1 \n",
        "a",
        "--replace",
        "9 # note",
        "a = 9 # note \n",
    );
    changes(
        "toml",
        "a = [1  \n]\n",
        "a",
        "--append",
        "9 # note\t",
        "a = [1,\n  9 # note\t  \n]\n",
    );
}

#[test]
fn toml_fragments_allow_comments_and_nested_values_but_not_sibling_injection() {
    let source = "# header\n[server]\nhost = 'local'\n";
    for value in [
        "9090 # generated ",
        "9090\n# generated",
        "9090\r\n# generated",
        "{ port = 9090, enabled = true }",
        "[{ name = 'a' }, { name = 'b' }]",
        "[8000, 9000] # ports",
        "[[1, 2], [3, 4]]",
        "1979-05-27",
        "+inf",
        "'# not a comment = value'",
        r#""line\nbreak""#,
        "\"\"\"first\nsecond\"\"\"",
    ] {
        changes(
            "toml",
            source,
            "server.value",
            "--replace-or-create",
            value,
            &format!("{source}value = {value}\n"),
        );
    }
    for value in [
        "{invalid",
        "1\nevil = 1",
        "1\nevil.path = 1",
        "1\n\"evil.key\" = 1",
        "1\n[evil]\nx = 1",
        "1\n[[evil]]\nx = 1",
        "1\n__identedit_tmp__ = 1",
        "[evil]\nx = 1\n1",
        "evil.key = 1\n1",
    ] {
        for (key, op) in [
            ("server.value", "--replace-or-create"),
            ("server.host", "--replace"),
        ] {
            rejects("toml", source, key, op, value);
        }
    }
}

#[test]
fn json_creation_traverses_an_existing_element_but_never_invents_an_index() {
    changes(
        "json",
        "[{}]",
        "[0].b.c",
        "--replace-or-create",
        "2",
        r#"[{"b":{"c":2}}]"#,
    );
    for path in ["[1].b", "[0].b[0]"] {
        rejects("json", "[{}]", path, "--replace-or-create", "2");
    }
}

#[test]
fn delete_and_append_keep_delimiters_indentation_and_comments() {
    for (ext, source, key, verb, value, expected) in [
        (
            "json",
            "{\"items\":[1, 2, 3]}",
            "items[1]",
            "--delete",
            "",
            "{\"items\":[1, 3]}",
        ),
        (
            "toml",
            "[x]\ntags = ['a'] # keep\n",
            "x.tags",
            "--append",
            "'b'\n",
            "[x]\ntags = ['a', 'b'] # keep\n",
        ),
        (
            "toml",
            "[x]\na = 1\nb = true\n",
            "x.a",
            "--delete",
            "",
            "[x]\nb = true\n",
        ),
    ] {
        changes(ext, source, key, verb, value, expected);
    }
}

#[test]
fn repeated_entries_and_table_arrays_select_by_reference_not_value() {
    let dir = tempfile::tempdir().unwrap();
    for (fixture, key, old, new) in [
        ("duplicate_pairs.toml", "enabled", "true", "false"),
        (
            "duplicate_table_array_elements.toml",
            "name",
            "\"edge\"",
            "\"other\"",
        ),
    ] {
        let file = dir.path().join(fixture);
        let path = file.to_str().unwrap();
        let source = fs::read_to_string(
            std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                .join("tests/fixtures")
                .join(fixture),
        )
        .unwrap();
        fs::write(path, &source).unwrap();
        let page = read_file(path, &["--list", "--kind", "member", "--name", key]);
        assert_eq!(page["match_count"], 2);
        let reference = &page["nodes"][1]["reference"];
        assert_ne!(page["nodes"][0]["reference"], *reference);
        success(run_identedit(&[
            "write",
            "--json",
            path,
            "--base",
            page["base"].as_str().unwrap(),
            "--ref",
            reference.as_str().unwrap(),
            "--replace",
            "--text",
            new,
        ]));
        let mut expected = source.clone();
        let offset = source.rfind(old).unwrap();
        expected.replace_range(offset..offset + old.len(), new);
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn paths_traverse_inline_tables_dotted_keys_and_array_elements() {
    let source = include_str!("fixtures/stress_inline_table.toml");
    changes(
        "TOML",
        source,
        "env.servers.alpha.metadata.zone",
        "--replace",
        "'west'",
        &source.replacen("\"us-east-1\"", "'west'", 1),
    );
    changes(
        "TOML",
        source,
        "deploy.targets[1].labels.tier",
        "--replace",
        "'web'",
        &source.replace("\"frontend\"", "'web'"),
    );
    for (ext, source, key, old, new) in [
        (
            "TOML",
            include_str!("fixtures/example.toml"),
            "pipelines[1].steps[1]",
            "\"integration\"",
            "'ci'",
        ),
        (
            "JSON",
            include_str!("fixtures/example.json"),
            "config.retries",
            "\"retries\": 3",
            "\"retries\": 5",
        ),
    ] {
        let value = if ext == "JSON" { "5" } else { new };
        changes(
            ext,
            source,
            key,
            "--replace",
            value,
            &source.replace(old, new),
        );
    }
}
