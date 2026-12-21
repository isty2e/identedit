use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::{patch_json, read, run_identedit, run_identedit_with_stdin};

fn inspect(path: &str, options: &[&str]) -> Value {
    read(&[&["--mode", "node"], options, &[path]].concat())["files"][0].take()
}

fn reject_path(path: &str, options: &[&str], kind: &str) {
    let args = &["guarded", "read", "--mode", "node", "--config-path"];
    rejected(
        run_identedit(&[args.as_slice(), options, &[path]].concat()),
        kind,
    );
}

fn bind(path: &str, base: &Value, reference: &Value) -> Output {
    run_identedit_with_stdin(
        &[
            "guarded",
            "read",
            "--mode",
            "node",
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
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--context",
            "3",
            "--limit",
            "2",
        ],
    );
    assert_eq!(page["nodes"].as_array().unwrap().len(), 1);
    assert_eq!(
        page["nodes"][0]["windows"][0]["lines"],
        json!(["class A:", "    def f(self):"])
    );
    rejected(
        run_identedit(&[
            "guarded", "read", "--mode", "node", "--symbol", "f", "--limit", "2", path,
        ]),
        "ambiguous_target",
    );

    let file = inspect(path, &["--symbol", "A.f", "--context", "1", "--anchors"]);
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
    let lines = read(&["--mode", "line", "--limit", "4", "--anchors", path]);
    let window = &hit["windows"][0];
    for key in ["first", "total", "lines", "anchors"] {
        assert_eq!(window[key], lines["files"][0][key]);
    }
    let bound = reopened(&file, hit);
    assert_eq!(
        bound["windows"],
        json!([{"first":2, "total":5, "lines":["    def f(self):", "        return '안녕'"]}])
    );

    let both = inspect(
        path,
        &[
            "--kind",
            "function_definition",
            "--context",
            "1",
            "--anchors",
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
    patch_json(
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
fn fallback_reads_and_edits_code_without_reinterpreting_configuration() {
    let dir = tempfile::tempdir().unwrap();
    let code = dir.path().join("example.unknown");
    let yaml = dir.path().join("example.yaml");
    let source = "// 앞\r\nfunction first() { return 1; }\r\nfunction second() { return 2; }\r\n";
    fs::write(&code, source).unwrap();
    fs::write(&yaml, source).unwrap();
    let path = code.to_str().unwrap();
    reject_path(path, &["first"], "invalid_request");
    reject_path(yaml.to_str().unwrap(), &["first"], "target_missing");

    let file = inspect(path, &["--symbol", "first"]);
    let reference = &file["nodes"][0]["reference"];
    patch_json(
        &json!({"version":1,"files":[{"file":path,"base":file["base"],"edits":[
            {"target":{"reference":reference},"op":{"type":"delete"}}
        ]}]}),
    );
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
    let query = ["--kind", "function_declaration"];
    let file = inspect(path, &query);
    let hits = file["nodes"].as_array().unwrap();
    assert_eq!(hits.len(), 2);
    let output =
        run_identedit(&[&["guarded", "read", "--mode", "node"][..], &query, &[path]].concat());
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
        patch_json(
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
    let file = inspect(path, &[]);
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
    let duplicates = inspect(path, &["--kind", "member", "--name", "x"]);
    let entries = duplicates["nodes"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(
        entries[0]["reference"]["identity"],
        entries[1]["reference"]["identity"]
    );
    for hit in entries {
        reopened(&file, hit);
    }
    assert_eq!(inspect(path, &["--kind", "array"])["nodes"], json!([]));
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
    reject_path(path, &["a.y", "--offset", "2"], "ambiguous_target");
    reject_path(path, &["ports[0][0]"], "target_missing");
    reject_path(path, &["[]", "--document-index", "0"], "invalid_request");
    reject_path(path, &["  "], "invalid_request");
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
        let all = inspect(path, &["--kind", kind]);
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
                    "--kind",
                    kind,
                    "--offset",
                    &offset.to_string(),
                    "--limit",
                    "1",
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
        &[
            "--name",
            "a",
            "--offset",
            "5",
            "--limit",
            "1",
            "--context",
            "0",
        ],
    );
    let hit = &file["nodes"][0];
    let reference = &hit["reference"];
    assert_eq!(parts(source, hit), ["[a]", "x = 1", "[a.b]", "y = 3"]);
    assert_eq!(
        hit["windows"],
        json!([{"first":5,"total":6,"lines":["[a.b]"]}])
    );
    assert_eq!(
        reopened(&file, hit)["windows"],
        json!([
            {"first":1, "total":6, "lines":["[a]", "x = 1"]},
            {"first":5, "total":6, "lines":["[a.b]", "y = 3"]}
        ])
    );
    let expanded = inspect(path, &["--name", "a", "--context", "2"]);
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
    let file = inspect(a, &["--name", "a", "--context", "0"]);
    let reference = &file["nodes"][0]["reference"];
    rejected(bind(b, &file["base"], reference), "precondition_failed");
    rejected(
        bind(b, &inspect(b, &[])["base"], reference),
        "invalid_request",
    );
    let changed = "a = 1\nb = 2\r\n";
    fs::write(a, changed).unwrap();
    rejected(bind(a, &file["base"], reference), "precondition_failed");
    rejected(
        bind(a, &inspect(a, &[])["base"], reference),
        "invalid_request",
    );
    for args in [&[][..], &["--base", "current"]] {
        let output = run_identedit_with_stdin(
            &[
                &["guarded", "read", "--mode", "node", "--reference", "-", a],
                args,
            ]
            .concat(),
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
    let file = inspect(path, &[]);
    let parents = inspect(path, &["--kind", "member", "--name", "a"]);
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
        let file = inspect(path, &["--name", "a", "--context", "0"]);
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
    let file = inspect(path, &["--kind", "element"]);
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
    let table = inspect(path, &["--name", "items"]);
    let hit = &table["nodes"][0];
    assert_eq!(hit["reference"]["subject"]["shape"], "sequence");
    assert_eq!(parts(source, hit), entries.concat());
    let nested = inspect(path, &["--config-path", "items[1].meta.x"]);
    assert_eq!(parts(source, &nested["nodes"][0]), ["x = 2"]);
    reopened(&table, hit);
}

#[test]
fn yaml_members_without_scalar_keys_are_not_empty_string_matches() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("keys.yml");
    let path = path.to_str().unwrap();
    let source = "?\n: &key implicit\n? *key\n: aliased\n? [a, b]\n: complex\n\"\" : explicit\n";
    fs::write(path, source).unwrap();
    let all = inspect(path, &["--kind", "member"]);
    let entries = all["nodes"].as_array().unwrap();
    assert_eq!(entries.len(), 4);
    let (named, unnamed): (Vec<_>, Vec<_>) = entries.iter().partition(|e| e.get("name").is_some());
    let [explicit] = named.as_slice() else {
        panic!("expected only the empty string key to have a name");
    };
    reopened(&all, unnamed[0]);
    assert_eq!(explicit["name"], "");
    let by_path = inspect(path, &["--config-path", r#"[""]"#]);
    assert_eq!(by_path["nodes"][0]["reference"], explicit["reference"]);
    assert_eq!(parts(source, explicit), ["\"\" : explicit"]);
    for pattern in ["", "*"] {
        let filtered = inspect(path, &["--name", pattern]);
        assert_eq!(filtered["nodes"], json!([explicit]));
    }
}

#[test]
fn yaml_key_names_use_scalar_text_in_the_original_context() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("scalars.yml");
    let path = path.to_str().unwrap();
    let source = concat!(
        "? |-\n  k\n: literal\n",
        "? long\n  key\n: plain\n",
        "---\n? >-\n  long\n  key\n: folded\n",
        "group:\n  ? |2+\n     x  \n\n  : nested\n",
        "  001: plain\n",
    );
    fs::write(path, source).unwrap();
    let all = inspect(path, &["--kind", "member"]);
    let entries = all["nodes"].as_array().unwrap();
    let mut names: Vec<_> = entries
        .iter()
        .map(|e| e["name"].as_str().unwrap())
        .collect();
    names.sort_unstable();
    assert_eq!(
        names,
        [" x  \n\n", "001", "group", "k", "long key", "long key"]
    );
    let page = inspect(
        path,
        &["--name", "long key", "--offset", "9", "--limit", "1"],
    );
    let [folded] = page["nodes"].as_array().unwrap().as_slice() else {
        panic!("expected only the folded key on this page");
    };
    assert_eq!(parts(source, folded), ["? >-\n  long\n  key\n: folded"]);
    assert!(entries.contains(folded));
    reopened(&page, folded);
}

#[test]
fn yaml_document_selection_counts_roots_and_never_guesses_between_matches() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("docs.yaml");
    let path = file.to_str().unwrap();
    let source = "...\n---\n...\n---\nspec: null\n---\nspec: {replicas: 2}\n";
    fs::write(path, source).unwrap();
    let roots = inspect(path, &["--kind", "root"]);
    let [empty, _, _] = roots["nodes"].as_array().unwrap().as_slice() else {
        panic!()
    };
    assert_eq!(empty["reference"]["subject"]["shape"], "scalar");
    let indexed = inspect(path, &["--config-path", "[]", "--document-index", "0"]);
    assert_eq!(indexed["nodes"][0]["reference"], empty["reference"]);
    reject_path(path, &["[]"], "ambiguous_target");
    reject_path(path, &["spec", "--offset", "7"], "ambiguous_target");
    reject_path(path, &["[]", "--document-index", "3"], "invalid_request");
    let hit = inspect(path, &["--config-path", "spec.replicas"]);
    assert_eq!(parts(source, &hit["nodes"][0]), ["replicas: 2"]);
    fs::write(path, "spec: {replicas: 2}\n---\nspec: {}\nspec: null\n").unwrap();
    reject_path(path, &["spec.replicas"], "ambiguous_target");
    let scoped = inspect(
        path,
        &["--config-path", "spec.replicas", "--document-index", "0"],
    );
    assert_eq!(scoped["nodes"][0]["name"], "replicas");
}

#[test]
fn a_missing_root_is_not_an_empty_mapping_or_a_parse_failure() {
    let dir = tempfile::tempdir().unwrap();
    for (file, input) in [("empty.json", " \n"), ("empty.yaml", "# note\n...\n")] {
        let path = dir.path().join(file);
        let path = path.to_str().unwrap();
        fs::write(path, input).unwrap();
        reject_path(path, &["[]"], "target_missing");
        fs::write(path, "[").unwrap();
        reject_path(path, &["[]"], "parse_failure");
    }
    let path = dir.path().join("empty.toml");
    fs::write(&path, "").unwrap();
    let file = inspect(path.to_str().unwrap(), &["--config-path", "[]"]);
    assert_eq!(file["nodes"][0]["reference"]["subject"]["shape"], "mapping");
}

#[test]
fn yaml_documents_keep_sequence_items_separate_from_nested_members() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("docs.yml");
    let path = path.to_str().unwrap();
    let source = "---\n'plugins': &names\n - first\n - {k: [1]}\n - k: 2\n---\n[second, k: 3]\n";
    fs::write(path, source).unwrap();
    let file = inspect(path, &[]);
    let nodes = file["nodes"].as_array().unwrap();
    let shapes = |role| {
        nodes
            .iter()
            .filter(|n| n["reference"]["subject"]["role"] == role)
            .map(|n| n["reference"]["subject"]["shape"].as_str().unwrap())
            .collect::<Vec<_>>()
    };
    assert_eq!(shapes("root"), ["mapping", "sequence"]);
    assert_eq!(
        shapes("element"),
        [
            "scalar", "mapping", "scalar", "mapping", "scalar", "mapping"
        ]
    );
    let named = inspect(path, &["--kind", "member", "--name", "plugins"]);
    let hit = &named["nodes"][0];
    assert_eq!(hit["reference"]["subject"]["shape"], "sequence");
    reopened(&file, hit);
    let members = inspect(path, &["--name", "k"]);
    assert_eq!(members["nodes"].as_array().unwrap().len(), 3);
    for member in members["nodes"].as_array().unwrap() {
        reopened(&file, member);
    }
}
