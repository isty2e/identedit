use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::{read, run_identedit, run_identedit_with_stdin, write_json};

fn inspect(path: &str, options: &[&str]) -> Value {
    read(&[options, &[path]].concat())["files"][0].take()
}

fn reject_path(path: &str, options: &[&str], kind: &str) {
    let args = &["read", "--json", "--config-path"];
    rejected(
        run_identedit(&[args.as_slice(), options, &[path]].concat()),
        kind,
    );
}

fn bind(path: &str, base: &Value, reference: &Value) -> Output {
    run_identedit_with_stdin(
        &[
            "read",
            "--json",
            "--base",
            base.as_str().unwrap(),
            "--reference",
            "-",
            path,
        ],
        &reference.to_string(),
    )
}

fn reopened(file: &Value, hit: &Value) -> Value {
    let output = bind(
        file["file"].as_str().unwrap(),
        &file["base"],
        &hit["reference"],
    );
    assert!(output.status.success(), "{output:?}");
    let mut response: Value = serde_json::from_slice(&output.stdout).unwrap();
    let result = &mut response["files"][0];
    assert_eq!(result["base"], file["base"]);
    let [selected] = result["nodes"].as_array_mut().unwrap().as_mut_slice() else {
        panic!("expected exactly one matching occurrence");
    };
    assert_eq!(selected["reference"], hit["reference"]);
    assert_eq!(selected["name"], hit["name"]);
    assert_eq!(selected.get("covering_lines"), hit.get("covering_lines"));
    selected.take()
}

fn rejected(output: Output, kind: &str) {
    assert!(!output.status.success(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["error"]["type"], kind, "{response}");
    assert!(response.get("files").is_none());
}

fn parts<'a>(source: &'a str, hit: &Value) -> Vec<&'a str> {
    hit["reference"]["spans"]
        .as_array()
        .unwrap()
        .iter()
        .map(|range| {
            &source
                [range["start"].as_u64().unwrap() as usize..range["end"].as_u64().unwrap() as usize]
        })
        .collect()
}

#[test]
fn symbol_lookup_precedes_paging_and_context_uses_original_line_numbers() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("code.py");
    let path = path.to_str().unwrap();
    let source = "class A:\r\n    def f(self):\r\n        return '안녕'\r\nclass B:\r\n    def f(self): pass\r\n";
    fs::write(path, source).unwrap();
    let page = inspect(
        path,
        &[
            "--list",
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--context",
            "3",
            "--lines",
            "1-2",
        ],
    );
    assert_eq!(page["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["nodes"][0]["windows"][0]["lines"],
        json!(["class A:", "    def f(self):"])
    );
    rejected(
        run_identedit(&["read", "--json", "--symbol", "f", "--lines", "1-2", path]),
        "ambiguous_target",
    );

    let file = inspect(
        path,
        &["--symbol", "A.f", "--context", "1", "--show-anchors"],
    );
    let hit = &file["nodes"][0];
    assert_eq!(hit["reference"], page["nodes"][0]["reference"]);
    assert_eq!(
        hit["reference"]["subject"],
        json!({"type":"syntax", "kind":"function_definition"})
    );
    assert_eq!(
        parts(source, hit),
        ["def f(self):\r\n        return '안녕'"]
    );
    let lines = read(&["--lines", "1-4", "--show-anchors", path]);
    let window = &hit["windows"][0];
    for key in ["first", "lines", "anchors"] {
        assert_eq!(window[key], lines["files"][0][key]);
    }
    let bound = reopened(&file, hit);
    assert_eq!(
        bound["windows"],
        json!([{"first":2, "lines":["    def f(self):", "        return '안녕'"]}])
    );

    let both = inspect(
        path,
        &[
            "--list",
            "--kind",
            "function_definition",
            "--context",
            "1",
            "--show-anchors",
        ],
    );
    let hits = both["nodes"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    assert!(hits.contains(hit));
    let other = hits
        .iter()
        .find(|h| parts(source, h) == ["def f(self): pass"])
        .unwrap();
    let second = &other["windows"][0];
    assert_eq!(second["first"], 4);
    assert_eq!(
        second["lines"],
        json!(["class B:", "    def f(self): pass"])
    );
    assert_eq!(window["anchors"][3], second["anchors"][0]);

    let range = &page["nodes"][0]["covering_lines"];
    assert_eq!(range, &json!([2, 3]));
    assert_eq!(hit["covering_lines"], *range);
    write_json(
        &json!({"version":1,"files":[{"file":path,"base":page["base"],"edits":[
            {"target":{"lines":range},"op":{"type":"move","destination":0,"gap":{"after":{"lines":[5,5]}}}}
        ]}]}),
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "class A:\r\nclass B:\r\n    def f(self): pass\r\n    def f(self):\r\n        return '안녕'\r\n"
    );
}

#[test]
fn unsupported_structure_rejects_the_whole_read_but_lines_still_work() {
    let dir = tempfile::tempdir().unwrap();
    let [code, other] = ["example.unknown", "a.py"].map(|name| dir.path().join(name));
    fs::write(&other, "def first(): pass").unwrap();
    let source = "// 앞\r\nfunction first() { return 1; }\r\nfunction second() { return 2; }\r\n";
    fs::write(&code, source).unwrap();
    let path = code.to_str().unwrap();
    let error = crate::common::failure(run_identedit(&[
        "read",
        "--json",
        other.to_str().unwrap(),
        path,
        "--list",
        "--name",
        "first",
    ]));
    assert!(error.get("files").is_none());
    assert_eq!(error["error"]["type"], "no_provider");
    let message = error["error"]["message"].as_str().unwrap();
    for hint in ["example.unknown", "read", "--base", "--lines"] {
        assert!(message.contains(hint), "{message}");
    }
    reject_path(path, &["first"], "no_provider");
    rejected(
        run_identedit(&["read", "--json", path, "--symbol", "first"]),
        "no_provider",
    );

    let file = inspect(path, &[]);
    assert_eq!(file["lines"][1], "function first() { return 1; }");
    let receipt = write_json(
        &json!({"version":1,"files":[{"file":path,"base":file["base"],"edits":[
            {"target":{"lines":[2,2]},"op":{"type":"delete"}}
        ]}]}),
    );
    assert_eq!(receipt["file_effects"][0]["scope"], "out_of_scope");
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "// 앞\r\nfunction second() { return 2; }\r\n"
    );
}

#[test]
fn compact_hits_on_one_line_offer_both_the_shared_range_and_distinct_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("both.js");
    let path = file.to_str().unwrap();
    let source = "// header\nfunction f() {} function g() {}\n";
    fs::write(path, source).unwrap();
    let query = ["--list", "--kind", "function_declaration"];
    let file = inspect(path, &query);
    let hits = file["nodes"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    let output = run_identedit(&[&["read"][..], &query, &[path]].concat());
    assert!(output.status.success());
    let text = String::from_utf8(output.stdout).unwrap();
    let headers: Vec<Value> = text
        .lines()
        .filter_map(|s| s.strip_prefix("# node "))
        .map(|s| serde_json::from_str(s).unwrap())
        .collect();
    for hit in hits {
        assert_eq!(hit["windows"], json!([]));
        assert_eq!(hit["covering_lines"], json!([2, 2]));
        let header = headers
            .iter()
            .find(|h| h["reference"] == hit["reference"])
            .unwrap();
        assert_eq!(header["covering_lines"], hit["covering_lines"]);
    }

    let f = hits.iter().find(|h| h["name"] == "f").unwrap();
    for (target, expected) in [
        (
            json!({"reference":f["reference"]}),
            "// header\n function g() {}\n",
        ),
        (json!({"lines":f["covering_lines"]}), "// header\n"),
    ] {
        fs::write(path, source).unwrap();
        write_json(
            &json!({"version":1,"files":[{"file":path,"base":file["base"],"edits":[
                {"target":target,"op":{"type":"delete"}}
            ]}]}),
        );
        assert_eq!(fs::read_to_string(path).unwrap(), expected);
    }
}

#[test]
fn configuration_entries_are_not_raw_syntax_or_last_key_wins_values() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("settings.json");
    let path = path.to_str().unwrap();
    let source = r#"{"plugins":["a"], "x":1, "x":1}"#;
    fs::write(path, source).unwrap();
    let file = inspect(path, &["--list"]);
    let nodes = file["nodes"].as_array().unwrap();
    assert_eq!(nodes.len(), 5);
    assert!(nodes.iter().all(|n| n.get("covering_lines").is_none()));
    for (role, shape, name, text) in [
        ("root", "mapping", None, source),
        ("member", "sequence", Some("plugins"), r#""plugins":["a"]"#),
        ("element", "scalar", None, r#""a""#),
    ] {
        let hit = nodes.iter().find(|n| parts(source, n) == [text]).unwrap();
        assert_eq!(
            hit["reference"]["subject"],
            json!({"type":"config","role":role,"shape":shape})
        );
        assert_eq!(hit.get("name").map(|s| s.as_str().unwrap()), name);
        assert_eq!(hit["windows"], json!([]));
        reopened(&file, hit);
    }
    let duplicates = inspect(path, &["--list", "--kind", "member", "--name", "x"]);
    let entries = duplicates["nodes"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(
        entries[0]["reference"]["identity"],
        entries[1]["reference"]["identity"]
    );
    for hit in entries {
        reopened(&file, hit);
    }
    assert_eq!(
        inspect(path, &["--list", "--kind", "array"])["nodes"],
        json!([])
    );
}

#[test]
fn config_paths_use_literal_keys_and_check_each_step_before_paging() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let path = file.to_str().unwrap();
    let source = r#"{"a":{"x":1},
        "\u0061":{"y":2},
        "ports":[{"0":3,"a.b":[4,5]}]}"#;
    fs::write(path, source).unwrap();
    reject_path(path, &["a.y", "--lines", "2-"], "ambiguous_target");
    reject_path(path, &["ports[0][0]"], "target_missing");
    let blank_path = run_identedit(&["read", path, "--json", "--config-path", "  "]);
    assert_eq!(blank_path.status.code(), Some(2));
    assert!(blank_path.stdout.is_empty());
    for (query, value) in [
        (r#"ports[0]["0"]"#, r#""0":3"#),
        (r#"ports[0]["a.b"][1]"#, "5"),
    ] {
        let result = inspect(path, &["--config-path", query]);
        let hit = &result["nodes"][0];
        assert_eq!(parts(source, hit), [value]);
        assert_eq!(reopened(&result, hit), *hit);
    }
}

#[test]
fn zero_width_spans_belong_to_one_page_without_inventing_lines() {
    let dir = tempfile::tempdir().unwrap();
    for (file, kind, before, after, owner) in [
        ("empty.toml", "root", "", "", 1),
        ("comment.toml", "root", "# only", "", 1),
        ("comments.toml", "root", "# first\r\n# last\r\n", "", 2),
        ("empty.sh", "heredoc_body", "cat <<EOF\n", "EOF\ntrue\n", 2),
    ] {
        let path = dir.path().join(file);
        let path = path.to_str().unwrap();
        fs::write(path, format!("{before}{after}")).unwrap();
        let all = inspect(path, &["--list", "--kind", kind]);
        let [hit] = all["nodes"].as_array().unwrap().as_slice() else {
            panic!("expected one {kind} in {file}");
        };
        assert_eq!(
            hit["reference"]["spans"],
            json!([{"start":before.len(), "end":before.len()}])
        );
        let page = |offset: usize| {
            inspect(
                path,
                &[
                    "--list",
                    "--kind",
                    kind,
                    "--lines",
                    &offset.to_string(),
                    "--context",
                    "1",
                ],
            )
        };
        let listed = page(owner);
        let [visible] = listed["nodes"].as_array().unwrap().as_slice() else {
            panic!("expected one {kind} on page {owner} of {file}");
        };
        assert_eq!(visible["reference"], hit["reference"]);
        assert!(visible.get("covering_lines").is_none());
        assert_eq!(page(owner + 1)["nodes"], json!([]));
        if owner > 1 {
            assert_eq!(page(owner - 1)["nodes"], json!([]));
        }
        if before.is_empty() && after.is_empty() {
            assert_eq!(visible["windows"], json!([]));
        }
    }
}

#[test]
fn a_partial_view_reopens_the_whole_table_and_rejects_edited_references() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sections.toml");
    let path = path.to_str().unwrap();
    let source = "[a]\nx = 1\n[other]\nz = 2\n[a.b]\ny = 3\n";
    fs::write(path, source).unwrap();
    let file = inspect(
        path,
        &["--list", "--name", "a", "--lines", "5", "--context", "0"],
    );
    let hit = &file["nodes"][0];
    let reference = &hit["reference"];
    assert_eq!(parts(source, hit), ["[a]", "x = 1", "[a.b]", "y = 3"]);
    assert_eq!(hit["windows"], json!([{"first":5,"lines":["[a.b]"]}]));
    assert_eq!(
        reopened(&file, hit)["windows"],
        json!([
            {"first":1, "lines":["[a]", "x = 1"]},
            {"first":5, "lines":["[a.b]", "y = 3"]}
        ])
    );
    let expanded = inspect(path, &["--list", "--name", "a", "--context", "2"]);
    assert_eq!(expanded["nodes"][0]["reference"], *reference);
    assert_eq!(expanded["nodes"][0]["windows"].as_array().unwrap().len(), 1);
    assert_eq!(
        expanded["nodes"][0]["windows"][0]["lines"],
        json!(source.lines().collect::<Vec<_>>())
    );

    let spans = reference["spans"].as_array().unwrap();
    let [a, b, c, d] = spans.as_slice() else {
        panic!()
    };
    for ranges in [
        json!([]),
        json!([a, b]),
        json!([b, a, c, d]),
        json!([a, b, b, c, d]),
        json!([{"start":a["start"],"end":d["end"]}]),
        json!([{"start":a["start"],"end":b["end"]},c,d]),
        json!([a,{"start":b["start"],"end":c["start"]},c,d]),
        json!([[a["start"], a["end"]], b, c, d]),
    ] {
        let mut changed = reference.clone();
        changed["spans"] = ranges;
        rejected(bind(path, &file["base"], &changed), "invalid_request");
    }
    for (key, value) in [
        ("identity", json!("different")),
        (
            "subject",
            json!({"type":"config","role":"member","shape":"scalar"}),
        ),
        ("subject", json!(["config", "member", "mapping"])),
        (
            "subject",
            json!({"type":"config","role":{"member":null},"shape":"mapping"}),
        ),
        ("name", json!("a")),
    ] {
        let mut changed = reference.clone();
        changed[key] = value;
        rejected(bind(path, &file["base"], &changed), "invalid_request");
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn a_reference_cannot_borrow_another_version_or_path() {
    let dir = tempfile::tempdir().unwrap();
    let paths = [
        dir.path().join("first.toml"),
        dir.path().join("second.toml"),
    ];
    let [a, b] = paths.each_ref().map(|p| p.to_str().unwrap());
    for path in [a, b] {
        fs::write(path, "a = 1\nb = 2\n").unwrap();
    }
    let file = inspect(a, &["--list", "--name", "a", "--context", "0"]);
    let reference = &file["nodes"][0]["reference"];
    rejected(bind(b, &file["base"], reference), "precondition_failed");
    rejected(
        bind(b, &inspect(b, &["--list"])["base"], reference),
        "invalid_request",
    );
    let changed = "a = 1\nb = 2\r\n";
    fs::write(a, changed).unwrap();
    rejected(bind(a, &file["base"], reference), "precondition_failed");
    rejected(
        bind(a, &inspect(a, &["--list"])["base"], reference),
        "invalid_request",
    );
    for args in [&[][..], &["--base", "current"]] {
        let output = run_identedit_with_stdin(
            &[&["read", "--reference", "-", a], args].concat(),
            &reference.to_string(),
        );
        assert!(!output.status.success());
    }
    assert_eq!(fs::read_to_string(a).unwrap(), changed);
}

#[test]
fn coincident_root_and_same_named_parents_bind_to_distinct_occurrences() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("parents.toml");
    let path = file.to_str().unwrap();
    let source = "a.a.b = 1";
    fs::write(path, source).unwrap();
    let file = inspect(path, &["--list"]);
    let parents = inspect(path, &["--list", "--kind", "member", "--name", "a"]);
    let root = &inspect(path, &["--config-path", "[]"])["nodes"][0];
    let outer = &inspect(path, &["--config-path", "a"])["nodes"][0];
    let inner = &inspect(path, &["--config-path", "a.a"])["nodes"][0];
    let members = parents["nodes"].as_array().unwrap();
    assert_eq!(members.len(), 2);
    for hit in [outer, inner] {
        assert!(members.iter().any(|m| m["reference"] == hit["reference"]));
    }
    assert_eq!(outer["reference"]["subject"], inner["reference"]["subject"]);
    assert_ne!(
        outer["reference"]["identity"],
        inner["reference"]["identity"]
    );
    for entry in [outer, inner, root] {
        assert_eq!(parts(source, entry), [source]);
        reopened(&file, entry);
    }
    let mut mixed = outer["reference"].clone();
    mixed["subject"] = root["reference"]["subject"].clone();
    rejected(bind(path, &file["base"], &mixed), "invalid_request");
}

#[test]
fn adjacent_and_separated_assignments_keep_individual_byte_ranges() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("adjacent.toml");
    let path = path.to_str().unwrap();
    for gap in ["\r\n", "\r\n\r\n# note\r\n"] {
        let first = "a.x = 1";
        let second = "\"a\".y = \"\"\"한\r\n글\"\"\"";
        let source = format!("{first}{gap}{second} # tail\r\n");
        fs::write(path, &source).unwrap();
        let file = inspect(path, &["--list", "--name", "a", "--context", "0"]);
        let hit = &file["nodes"][0];
        assert_eq!(parts(&source, hit), [first, second]);
        assert_eq!(
            hit["windows"].as_array().unwrap().len(),
            if gap == "\r\n" { 1 } else { 2 }
        );
        let mut merged = hit["reference"].clone();
        merged["spans"] = json!([{"start":0, "end":source.len()-" # tail\r\n".len()}]);
        rejected(bind(path, &file["base"], &merged), "invalid_request");
        reopened(&file, hit);
    }
}

#[test]
fn array_tables_extend_only_the_current_element_of_their_own_parent() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("groups.toml");
    let path = path.to_str().unwrap();
    let source = "[[items]]\nid = 1\n[other]\nx = 0\n[items.meta]\nx = 1\n[[items]]\nid = 2\n[items.meta]\nx = 2";
    fs::write(path, source).unwrap();
    let file = inspect(path, &["--list", "--kind", "element"]);
    let mut entries: Vec<_> = file["nodes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| parts(source, n))
        .collect();
    entries.sort();
    assert_eq!(
        entries,
        [
            ["[[items]]", "id = 1", "[items.meta]", "x = 1"],
            ["[[items]]", "id = 2", "[items.meta]", "x = 2"]
        ]
    );
    let table = inspect(path, &["--list", "--name", "items"]);
    let hit = &table["nodes"][0];
    assert_eq!(hit["reference"]["subject"]["shape"], "sequence");
    assert_eq!(parts(source, hit), entries.concat());
    let nested = inspect(path, &["--config-path", "items[1].meta.x"]);
    assert_eq!(parts(source, &nested["nodes"][0]), ["x = 2"]);
    reopened(&table, hit);
}

#[test]
fn a_missing_root_is_not_an_empty_mapping_or_a_parse_failure() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("empty.json");
    let path = path.to_str().unwrap();
    fs::write(path, " \n").unwrap();
    reject_path(path, &["[]"], "target_missing");
    fs::write(path, "[").unwrap();
    reject_path(path, &["[]"], "parse_failure");

    let path = dir.path().join("empty.toml");
    fs::write(&path, "").unwrap();
    let file = inspect(path.to_str().unwrap(), &["--config-path", "[]"]);
    assert_eq!(file["nodes"][0]["reference"]["subject"]["shape"], "mapping");
}

#[test]
fn yaml_requires_an_explicit_syntax_or_line_address_even_for_json_content() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("ports.yaml");
    let path = file.to_str().unwrap();
    let source = r#"{"port":80}"#;
    fs::write(path, source).unwrap();
    for query in ["port", "[]"] {
        reject_path(path, &[query], "invalid_request");
    }
    let page = inspect(path, &["--lines", "1"]);
    assert_eq!(page["lines"], json!([source]));
    let result = run_identedit(&[
        "write",
        path,
        "--base",
        page["base"].as_str().unwrap(),
        "--lines",
        "1",
        "--replace",
        "--text",
        "port: 81",
    ]);
    assert!(result.status.success(), "{result:?}");
    assert_eq!(fs::read_to_string(path).unwrap(), "port: 81");
}
