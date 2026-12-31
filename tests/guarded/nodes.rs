use std::fs;
use std::process::Output;

use serde_json::{Value, json};

use super::{read, run_identedit, write_json};

fn inspect(path: &str, options: &[&str]) -> Value {
    read(&[options, &[path]].concat())["files"][0].take()
}

fn inspect_text(path: &str, options: &[&str]) -> String {
    let output = run_identedit(&[&["read", path][..], options].concat());
    assert!(output.status.success(), "{output:?}");
    String::from_utf8(output.stdout).unwrap()
}

fn reject_path(path: &str, options: &[&str], kind: &str) {
    let args = &["read", "--json", "--config-path"];
    rejected(
        run_identedit(&[args.as_slice(), options, &[path]].concat()),
        kind,
    );
}

fn bind(path: &str, base: &Value, reference: &Value) -> Output {
    run_identedit(&[
        "read",
        "--json",
        "--base",
        base.as_str().unwrap(),
        "--ref",
        reference.as_str().unwrap(),
        path,
    ])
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
    for key in [
        "reference",
        "name",
        "names",
        "subject",
        "covering_lines",
        "first_range",
        "path",
        "path_ambiguous",
        "child_count",
    ] {
        assert_eq!(selected.get(key), hit.get(key), "{key}");
    }
    assert!(selected.get("selection").is_none());
    assert!(selected.get("span_count").is_none());
    let spans = selected["spans"].as_array().unwrap();
    if let Some(count) = hit.get("span_count") {
        assert!(hit.get("spans").is_none());
        assert_eq!(*count, spans.len());
    } else {
        assert_eq!(hit["spans"], selected["spans"]);
    }
    result.take()
}

fn rejected(output: Output, kind: &str) {
    assert!(!output.status.success(), "{output:?}");
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["error"]["type"], kind, "{response}");
    assert!(response.get("files").is_none());
}

fn parts<'a>(source: &'a str, hit: &Value) -> Vec<&'a str> {
    hit["spans"]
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
fn lookup_precedes_paging_and_overlapping_context_uses_original_line_numbers_once() {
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
        page["windows"][0]["lines"],
        json!(["class A:", "    def f(self):"])
    );
    rejected(
        run_identedit(&[
            "read",
            "--json",
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--lines",
            "1-2",
            path,
        ]),
        "ambiguous_target",
    );

    assert_eq!(page["match_count"], 2);
    assert_eq!(page["displayed_count"], 1);
    assert_eq!(page["nodes"][0]["visibility"], "partial");
    let file = inspect(
        path,
        &[
            "--base",
            page["base"].as_str().unwrap(),
            "--ref",
            page["nodes"][0]["reference"].as_str().unwrap(),
            "--context",
            "1",
            "--show-anchors",
        ],
    );
    let hit = &file["nodes"][0];
    assert_eq!(hit["reference"], page["nodes"][0]["reference"]);
    assert_eq!(
        hit["subject"],
        json!({"type":"syntax", "kind":"function_definition"})
    );
    assert_eq!(
        parts(source, hit),
        ["def f(self):\r\n        return '안녕'"]
    );
    let lines = read(&["--lines", "1-4", "--show-anchors", path]);
    let window = &file["windows"][0];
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
    assert_eq!(hits[0]["reference"], hit["reference"]);
    assert_eq!(reopened(&both, &hits[0])["nodes"][0], *hit);
    assert_eq!(
        parts(source, &reopened(&both, &hits[1])["nodes"][0]),
        ["def f(self): pass"]
    );
    assert_eq!(both["windows"].as_array().unwrap().len(), 1);
    assert_eq!(both["windows"][0]["first"], 1);
    assert_eq!(
        both["windows"][0]["lines"],
        json!(source.lines().collect::<Vec<_>>())
    );
    assert_eq!(both["windows"][0]["anchors"][3], window["anchors"][3]);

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
        run_identedit(&[
            "read",
            "--json",
            path,
            "--kind",
            "function_definition",
            "--name",
            "first",
        ]),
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
    let text = inspect_text(path, &query);
    assert_eq!(
        text.lines().skip(1).collect::<Vec<_>>(),
        [
            r#"2:0..2:15 function_declaration "f""#,
            r#"2:16..2:31 function_declaration "g""#,
        ]
    );
    assert_eq!(file["windows"], json!([]));
    for (hit, start) in hits.iter().zip([0, 16]) {
        assert_eq!(hit["covering_lines"], json!([2, 2]));
        assert_eq!(
            hit["first_range"],
            json!([{"line":2,"byte":start},{"line":2,"byte":start+15}])
        );
        assert_eq!(hit["subject"]["type"], "syntax");
        assert_eq!(hit["span_count"], 1);
        assert!(hit.get("spans").is_none());
        assert!(hit.get("selection").is_none());
        assert!(!text.contains(hit["reference"].as_str().unwrap()));
    }

    let f = hits.iter().find(|h| h["names"] == json!(["f"])).unwrap();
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
    assert_eq!(nodes.len(), 3);
    assert_eq!(nodes[0]["path"], json!(["plugins"]));
    assert_eq!(nodes[0]["child_count"], 1);
    assert_eq!(nodes[0]["path_ambiguous"], false);
    assert!(nodes.iter().all(|n| n.get("covering_lines").is_none()));
    for (role, shape, name, text) in [
        ("root", "mapping", None, source),
        ("member", "sequence", Some("plugins"), r#""plugins":["a"]"#),
        ("element", "scalar", None, r#""a""#),
    ] {
        let page = inspect(path, &["--list", "--kind", role]);
        let hit = &page["nodes"][0];
        assert_eq!(hit["span_count"], 1);
        assert!(hit.get("selection").is_none());
        assert_eq!(
            hit["subject"],
            json!({"type":"config","role":role,"shape":shape})
        );
        assert_eq!(hit.get("name").map(|s| s.as_str().unwrap()), name);
        assert!(hit.get("names").is_none());
        assert_eq!(page["windows"], json!([]));
        assert_eq!(parts(source, &reopened(&page, hit)["nodes"][0]), [text]);
    }
    let duplicates = inspect(path, &["--list", "--kind", "member", "--name", "x"]);
    let entries = duplicates["nodes"].as_array().unwrap();
    assert_eq!(entries.len(), 2);
    assert_ne!(entries[0]["reference"], entries[1]["reference"]);
    for hit in entries {
        assert_eq!(hit["path_ambiguous"], true);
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
    let file = dir.path().join("settings ref=example.json");
    let path = file.to_str().unwrap();
    let source = r#"{"a":{"x":1},
        "\u0061":{"y":2},
        "ports":[{"0":3,"a.b":[4,5]}]}"#;
    fs::write(path, source).unwrap();
    let query = ["--list", "--name", "y", "--lines", "2"];
    let y = inspect(path, &query);
    assert_eq!(y["nodes"][0]["path"], json!(["a", "y"]));
    assert_eq!(y["nodes"][0]["path_ambiguous"], true);
    assert!(inspect_text(path, &query).contains("member scalar a.y (ambiguous path)"));
    rejected(
        run_identedit(&[
            "read",
            "--json",
            "--list",
            "--config-path",
            "a",
            "--lines",
            "2",
            path,
        ]),
        "ambiguous_target",
    );
    reject_path(path, &["a.y", "--lines", "2-"], "ambiguous_target");
    let ambiguous =
        crate::common::text_failure(run_identedit(&["read", path, "--config-path", "a.y"]));
    let (prefix, cause) = crate::common::split_text_path(&ambiguous, path);
    assert_eq!(prefix, "failed: ambiguous_target: ");
    assert!(
        !cause.contains("base=") && !cause.contains("ref=") && !cause.contains(".."),
        "{ambiguous}"
    );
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
        assert_eq!(reopened(&result, hit)["nodes"][0], *hit);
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
        assert_eq!(hit["span_count"], 1);
        assert_eq!(hit["first_range"][0], hit["first_range"][1]);
        assert_eq!(
            reopened(&all, hit)["nodes"][0]["spans"],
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
                    "0",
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
            assert_eq!(listed["windows"], json!([]));
        } else {
            assert_eq!(listed["windows"][0]["first"], owner);
            assert_eq!(listed["windows"][0]["lines"].as_array().unwrap().len(), 1);
        }
    }
}

#[test]
fn a_partial_view_reopens_the_whole_table_with_compact_or_legacy_references() {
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
    assert_eq!(
        hit["first_range"],
        json!([{"line":1,"byte":0},{"line":1,"byte":3}])
    );
    assert_eq!(hit["span_count"], 4);
    let full = reopened(&file, hit);
    let selected = &full["nodes"][0];
    assert_eq!(parts(source, selected), ["[a]", "x = 1", "[a.b]", "y = 3"]);
    assert_eq!(hit["visibility"], "partial");
    assert_eq!(file["windows"], json!([{"first":5,"lines":["[a.b]"]}]));
    for (query, visibility) in [
        (&["--list", "--name", "a", "--lines", "5"][..], "partial"),
        (&["--config-path", "a", "--lines", "3"], "off_page"),
    ] {
        let text = inspect_text(path, query);
        assert!(text.contains(&format!(
            "1:0..1:3 +3 more {visibility} member mapping[2] a"
        )));
    }
    for (line, visibility) in [("5", "partial"), ("3", "off_page")] {
        let page = inspect(path, &["--config-path", "a", "--lines", line]);
        let item = &page["nodes"][0];
        assert_eq!(item["visibility"], visibility);
        assert_eq!(item["reference"], *reference);
        assert_eq!(item["first_range"], hit["first_range"]);
        assert_eq!(item["spans"], selected["spans"]);
        assert!(item.get("span_count").is_none());
    }
    assert_eq!(
        full["windows"],
        json!([
            {"first":1, "lines":["[a]", "x = 1"]},
            {"first":5, "lines":["[a.b]", "y = 3"]}
        ])
    );
    let expanded = inspect(path, &["--list", "--name", "a", "--context", "2"]);
    assert_eq!(expanded["nodes"][0]["reference"], *reference);
    assert_eq!(expanded["windows"].as_array().unwrap().len(), 1);
    assert_eq!(
        expanded["windows"][0]["lines"],
        json!(source.lines().collect::<Vec<_>>())
    );

    let token = reference.as_str().unwrap();
    let (ordinal, checksum) = token.split_once('.').unwrap();
    crate::common::assert_short_checksum(checksum);
    let old_base = crate::common::legacy_base(path);
    let legacy = crate::common::legacy_reference(
        &old_base,
        "tree-sitter-toml",
        1,
        r#""config",{"type":"config","role":"member","shape":"mapping"},[{"start":0,"end":3},{"start":4,"end":9},{"start":24,"end":29},{"start":30,"end":35}]"#,
    );
    let response = crate::common::success(bind(path, &json!(old_base), &json!(legacy)));
    assert_eq!(response["files"][0], full);
    for changed in [
        crate::common::changed_last_digit(&legacy),
        format!("{token}0"),
        format!("{ordinal}.{}", &checksum[..7]),
        format!("{token}{}", "0".repeat(55)),
        format!("{legacy}0"),
        format!("{token}{}g", "0".repeat(55)),
        format!("{token}{}\u{e9}", "0".repeat(54)),
        format!("{token}{}A", "0".repeat(55)),
        format!(
            "{ordinal}.{:08x}{}",
            u32::from_str_radix(checksum, 16).unwrap() ^ 1,
            "0".repeat(56)
        ),
        format!("+{legacy}"),
        format!("0{legacy}"),
        token[1..].to_owned(),
        format!("0{token}"),
    ] {
        rejected(
            bind(path, &file["base"], &json!(changed)),
            "invalid_request",
        );
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
}

#[test]
fn structural_labels_keep_unicode_line_breaks_inside_one_row() {
    let dir = tempfile::tempdir().unwrap();
    let key = "a\u{85}b\u{2028}c\u{2029}d ref=x";
    for (name, source, kind, label) in [
        (
            "targets.lua",
            format!("k, xs[\"{key}\"] = 1, 2\nk, x = 3, 4\n"),
            "assignment_statement",
            r#""k" "xs[\"a\u0085b\u2028c\u2029d ref=x\"]""#,
        ),
        (
            "settings.json",
            json!({(key): 0, "other": 1}).to_string(),
            "member",
            r#"["a\u0085b\u2028c\u2029d ref=x"]"#,
        ),
    ] {
        let file = dir.path().join(name);
        let path = file.to_str().unwrap();
        fs::write(path, source).unwrap();
        let list = inspect_text(path, &["--list", "--kind", kind, "--name", "*"]);
        let first = list.lines().nth(1).unwrap();
        assert!(first.ends_with(label), "{list}");

        let message = crate::common::text_failure(run_identedit(&[
            "read", path, "--kind", kind, "--name", "*",
        ]));
        let (_, mut rows) = crate::common::text_candidates(&message);
        let (summary, _) = rows.next().unwrap();
        assert_eq!(summary, first);
    }
}

#[test]
fn text_ambiguity_references_distinguish_imports_on_the_same_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("imports--list.py");
    let path = file.to_str().unwrap();
    let plan = dir.path().join("edit.plan");
    let source = "from legacy import load, save; from current import save\n";
    fs::write(path, source).unwrap();

    let error = crate::common::text_failure(run_identedit(&[
        "plan",
        path,
        "--current",
        "--kind",
        "import_from_statement",
        "--name",
        "save",
        "--delete",
        "-o",
        plan.to_str().unwrap(),
    ]));
    assert!(!plan.exists());
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    let (_, details) = crate::common::split_text_path(&error, path);
    assert!(!details.contains("from legacy") && !details.contains("from current"));
    assert!(!details.contains("--list"));
    let (base, mut rows) = crate::common::text_candidates(details);
    let (first, first_ref) = rows.next().unwrap();
    let (second, reference) = rows.next().unwrap();
    assert_eq!(rows.next(), None, "{error}");
    assert_ne!(first_ref, reference);
    let end = source.find(';').unwrap();
    assert_eq!(
        first,
        format!(r#"1:0..1:{end} import_from_statement "load" "save""#)
    );
    let start = source.find("from current").unwrap();
    assert_eq!(
        second,
        format!(
            r#"1:{start}..1:{} import_from_statement "save""#,
            source.trim_end().len()
        )
    );
    let write = || {
        run_identedit(&[
            "write",
            path,
            "--json",
            "--base",
            base,
            "--ref",
            reference,
            "--replace",
            "--text",
            "from updated import save",
        ])
    };
    crate::common::success(write());
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        source.replace("current", "updated")
    );
    rejected(write(), "precondition_failed");
}

#[test]
fn ambiguous_inline_tables_offer_references_to_exact_noncontiguous_entries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("inline ref=example.toml");
    let path = file.to_str().unwrap();
    let source = "x = {a.b=1, other=2, a.c=3}\ny.a.d=4\n";
    fs::write(path, source).unwrap();
    let response = crate::common::failure(run_identedit(&[
        "read", path, "--json", "--kind", "member", "--name", "a",
    ]));
    let error = &response["error"];
    assert_eq!(error["type"], "ambiguous_target");
    let candidates = error["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 2);
    let first = &candidates[0];
    assert_eq!(first["path"], json!(["x", "a"]));
    let listing = inspect_text(path, &["--list", "--kind", "member", "--name", "a"]);
    let message = crate::common::text_failure(run_identedit(&[
        "read", path, "--kind", "member", "--name", "a",
    ]));
    let (base, rows) = crate::common::text_candidates(&message);
    assert_eq!(base, error["base"]);
    crate::common::assert_short_checksum(base);
    let first_row = listing.lines().nth(1).unwrap();
    assert!(
        first_row.contains("+1 more") && first_row.contains("x.a"),
        "{listing}"
    );
    let references = candidates.iter().map(|c| c["reference"].as_str().unwrap());
    assert!(
        rows.eq(listing.lines().skip(1).zip(references)),
        "{message}"
    );
    for (candidate, count) in candidates.iter().zip([2, 1]) {
        assert_eq!(candidate["span_count"], count);
        assert_eq!(candidate["subject"]["type"], "config");
        let reference = candidate["reference"].as_str().unwrap();
        crate::common::assert_short_checksum(reference.split_once('.').unwrap().1);
        assert!(candidate.get("spans").is_none());
        assert!(candidate.get("selection").is_none());
    }
    let result = reopened(error, first);
    assert_eq!(parts(source, &result["nodes"][0]), ["a.b=1", "a.c=3"]);

    write_json(
        &json!({"version":1,"files":[{"file":error["file"],"base":error["base"],"edits":[
            {"target":{"reference":first["reference"]},"op":{"type":"delete"}}
        ]}]}),
    );
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "x = {other=2}\ny.a.d=4\n"
    );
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
    rejected(bind(a, &file["base"], &json!("bad")), "precondition_failed");
    rejected(
        bind(a, &inspect(a, &["--list"])["base"], reference),
        "invalid_request",
    );
    for args in [&[][..], &["--base", "current"]] {
        let output =
            run_identedit(&[&["read", "--ref", reference.as_str().unwrap(), a], args].concat());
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
    assert_eq!(outer["subject"], inner["subject"]);
    assert_ne!(outer["reference"], inner["reference"]);
    for entry in [outer, inner, root] {
        assert_eq!(parts(source, entry), [source]);
        reopened(&file, entry);
    }
    assert_ne!(outer["reference"], root["reference"]);
    assert_ne!(inner["reference"], root["reference"]);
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
        assert_eq!(
            parts(&source, &reopened(&file, hit)["nodes"][0]),
            [first, second]
        );
        assert_eq!(
            file["windows"].as_array().unwrap().len(),
            if gap == "\r\n" { 1 } else { 2 }
        );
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
        .map(|n| parts(source, &reopened(&file, n)["nodes"][0]))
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
    assert_eq!(hit["subject"]["shape"], "sequence");
    assert_eq!(
        parts(source, &reopened(&table, hit)["nodes"][0]),
        entries.concat()
    );
    let nested = inspect(path, &["--config-path", "items[1].meta.x"]);
    assert_eq!(parts(source, &nested["nodes"][0]), ["x = 2"]);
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
    assert_eq!(file["nodes"][0]["subject"]["shape"], "mapping");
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

#[test]
fn syntax_lists_require_explicit_scope_even_in_a_mixed_read() {
    let dir = tempfile::tempdir().unwrap();
    let [settings, code] = ["a.toml", "b.py"].map(|n| dir.path().join(n));
    fs::write(&settings, "port = 80").unwrap();
    fs::write(&code, "def f():\n    return 3\n").unwrap();
    let [a, b] = [&settings, &code].map(|p| p.to_str().unwrap());
    for args in [&[b][..], &[b, "--exclude-kind", "comment"], &[a, b]] {
        let output = run_identedit(&[&["read", "--json", "--list"][..], args].concat());
        let result = crate::common::failure(output);
        assert!(result.get("files").is_none());
        assert_eq!(result["error"]["type"], "invalid_request");
        let message = result["error"]["message"].as_str().unwrap();
        for hint in ["b.py", "--kind", "--name", "--lines"] {
            assert!(message.contains(hint), "{message}");
        }
    }
    let full = inspect(b, &["--list", "--lines", "1-", "--context", "0"]);
    assert_eq!(full["view"], "syntax");
    assert_eq!(full["match_count"], full["displayed_count"]);
    assert!(full["nodes"].as_array().unwrap().len() > 2);
    assert_eq!(
        full["windows"],
        json!([{"first":1,"lines":["def f():","    return 3"]}])
    );
    let page = inspect(b, &["--list", "--lines", "2"]);
    assert_eq!(page["match_count"], full["match_count"]);
    assert!(page["displayed_count"].as_u64() < full["displayed_count"].as_u64());
    assert_eq!(page["windows"], json!([]));
}

#[test]
fn config_top_and_direct_children_are_not_recursive_searches() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("settings.json");
    let path = file.to_str().unwrap();
    for (source, shape, count) in [
        ("3", "scalar", None),
        ("[]", "sequence", Some(0)),
        ("{}", "mapping", Some(0)),
        (r#"[{"key":1},2]"#, "sequence", Some(2)),
    ] {
        fs::write(path, source).unwrap();
        let top = inspect(path, &["--list"]);
        assert_eq!(top["match_count"], 1);
        let root = &top["nodes"][0];
        assert_eq!(root["path"], json!([]));
        assert_eq!(root["span_count"], 1);
        assert!(root.get("spans").is_none());
        assert_eq!(root["subject"]["shape"], shape);
        assert_eq!(root["child_count"], json!(count));
        let children = inspect(path, &["--list", "--config-path", "[]"]);
        assert_eq!(children["match_count"], count.unwrap_or(0));
        if count == Some(2) {
            assert_eq!(children["nodes"][1]["path"], json!([1]));
            assert_eq!(children["nodes"][0]["child_count"], 1);
        }
    }
    let file = dir.path().join("settings.toml");
    let path = file.to_str().unwrap();
    fs::write(
        path,
        "workspace.package.edition = 2024\npackage.edition.workspace = true\n",
    )
    .unwrap();
    let top = inspect(path, &["--list"]);
    assert_eq!(top["match_count"], 2);
    assert_eq!(top["nodes"][0]["path"], json!(["workspace"]));
    let edition = inspect(path, &["--list", "--name", "edition"]);
    assert_eq!(edition["match_count"], 2);
    assert_eq!(
        edition["nodes"][0]["path"],
        json!(["workspace", "package", "edition"])
    );
    assert_eq!(edition["nodes"][0]["subject"]["shape"], "scalar");
    assert_eq!(edition["nodes"][1]["subject"]["shape"], "mapping");
    let child = inspect(path, &["--list", "--config-path", "package"]);
    assert_eq!(child["nodes"], json!([edition["nodes"][1]]));
    assert_eq!(child["nodes"][0]["span_count"], 1);
    assert!(child["nodes"][0].get("spans").is_none());
    let text = inspect_text(path, &["--list", "--name", "edition"]);
    assert!(text.contains("member scalar workspace.package.edition"));
    assert!(text.contains("member mapping[1] package.edition"));
    assert!(
        text.lines()
            .skip(1)
            .all(|line| !line.contains("2024") && !line.contains("true"))
    );
}
