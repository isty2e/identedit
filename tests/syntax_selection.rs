mod common;

use common::{failure, read_file, run_identedit, run_identedit_with_stdin, success};
use serde_json::json;
use std::fs;

#[test]
fn nested_and_opaque_names_resolve_to_the_same_bytes_as_the_read_reference() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, source, kind, name) in [
        (
            "py",
            "class Outer:\n    class Inner:\n        def target(self):\n            return 1\n",
            "function_definition",
            "target",
        ),
        (
            "lua",
            "function api.v1.target()\n    return 1\nend\n",
            "function_declaration",
            "api.v1.target",
        ),
        (
            "lua",
            "function api.v1:target()\n    local function leaf() return 1 end\nend\n",
            "function_declaration",
            "leaf",
        ),
    ] {
        let file = dir.path().join(format!("fixture.{extension}"));
        let file = file.to_str().unwrap();
        fs::write(file, source).unwrap();
        let read = read_file(file, &["--kind", kind, "--name", name]);
        let node = &read["nodes"][0];
        assert_eq!(node["names"], json!([name]));
        assert!(node.get("name").is_none());
        let reference = &node["reference"];
        let span = &node["spans"][0];
        let body = source
            [span["start"].as_u64().unwrap() as usize..span["end"].as_u64().unwrap() as usize]
            .replace("return 1", "return 2");
        let preview = success(run_identedit_with_stdin(
            &[
                "preview",
                "--json",
                file,
                "--base",
                read["base"].as_str().unwrap(),
                "--ref",
                reference.as_str().unwrap(),
                "--replace",
                "--text-file",
                "-",
            ],
            &body,
        ));
        assert_eq!(fs::read_to_string(file).unwrap(), source);
        let write = success(run_identedit(&[
            "write",
            "--json",
            file,
            "--current",
            "--kind",
            kind,
            "--name",
            name,
            "--replace",
            "--text",
            &body,
        ]));
        assert_eq!(write["diff"], preview["diff"]);
        assert_eq!(
            fs::read_to_string(file).unwrap(),
            source.replace("return 1", "return 2")
        );
    }
}

#[test]
fn duplicates_and_overloads_report_ordered_candidates_without_suffix_matching() {
    let dir = tempfile::tempdir().unwrap();
    for (extension, source, kind, query, count) in [
        (
            "py",
            "def target(): return 0\nclass Box:\n    def target(self): return 1\nclass Box:\n    def target(self): return 2\n",
            "function_definition",
            "target",
            3,
        ),
        (
            "py",
            "class Box:\n    def target(self): return 1\nclass Box:\n    def target(self): return 2\n",
            "function_definition",
            "target",
            2,
        ),
        (
            "cs",
            "class Box { int target(int x) { return x; } string target(string x) { return x; } }\n",
            "method_declaration",
            "target",
            2,
        ),
        (
            "cs",
            "class C { void M() { var a = (load: 1, save: 2); var b = (save: 3, other: 4); } }\n",
            "tuple_expression",
            "save",
            2,
        ),
        (
            "scss",
            "@include foo($a: 1, $b: 2);\n@include bar($b: 3, $c: 4);\n",
            "arguments",
            "$b",
            2,
        ),
        (
            "lua",
            "function api.v1.target() return 1 end\n",
            "function_declaration",
            "v1.target",
            0,
        ),
        (
            "py",
            "class Box:\n    def target(self): return 1\n",
            "function_definition",
            "Box.target",
            0,
        ),
    ] {
        let file = dir.path().join(format!("fixture.{extension}"));
        let file = file.to_str().unwrap();
        fs::write(file, source).unwrap();
        let mut expected = None;
        for args in [
            &["read", file, "--json", "--kind", kind, "--name", query][..],
            &[
                "preview",
                "--json",
                file,
                "--current",
                "--kind",
                kind,
                "--name",
                query,
                "--delete",
            ],
            &[
                "write",
                "--json",
                file,
                "--current",
                "--kind",
                kind,
                "--name",
                query,
                "--delete",
            ],
        ] {
            let result = failure(run_identedit(args));
            let error = &result["error"];
            if count == 0 {
                assert_eq!(error["type"], "target_missing");
                assert!(error.get("candidates").is_none());
            } else {
                assert_eq!(error["type"], "ambiguous_target");
                let candidates = error["candidates"].as_array().unwrap();
                assert_eq!(candidates.len(), count);
                let starts: Vec<_> = candidates
                    .iter()
                    .map(|candidate| common::listed_span(source, candidate).start)
                    .collect();
                assert!(starts.windows(2).all(|pair| pair[0] < pair[1]));
                if let Some(previous) = expected.replace(candidates.clone()) {
                    assert_eq!(&previous, candidates);
                }
            }
            assert_eq!(fs::read_to_string(file).unwrap(), source);
        }
    }
}

#[test]
fn later_import_names_participate_in_file_wide_selection() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("imports.py");
    let path = file.to_str().unwrap();
    let source = "from legacy import load, save\nfrom current import save, load\ndef run(): pass\n";
    fs::write(path, source).unwrap();
    let kind = "import_from_statement";
    let query = ["--kind", kind, "--name", "save"];
    let all = read_file(path, &["--list", "--kind", kind]);
    let page = read_file(path, &[&["--list"][..], &query].concat());
    assert_eq!(page["match_count"], 2);
    assert_eq!(page["nodes"], all["nodes"]);
    assert_eq!(page["nodes"][0]["names"], json!(["load", "save"]));
    assert_eq!(page["nodes"][1]["names"], json!(["save", "load"]));

    let base = page["base"].as_str().unwrap();
    let plan = dir.path().join("edit.plan");
    let request = json!({"version":1, "files":[{"file":path,"base":base,"edits":[{
        "target":{"selector":{"kind":"function_definition","name":"run"}},
        "op":{"type":"move","destination":0,"gap":{"before":{"selector":{"kind":kind,"name":"save"}}},"suffix":"\n"}
    }]}]});
    for output in [
        run_identedit(&[&["read", path, "--json"][..], &query].concat()),
        run_identedit(
            &[
                &["write", path, "--json", "--base", base, "--delete"][..],
                &query,
            ]
            .concat(),
        ),
        run_identedit_with_stdin(
            &[
                "plan",
                "--json",
                "-o",
                plan.to_str().unwrap(),
                "--request",
                "-",
            ],
            &request.to_string(),
        ),
    ] {
        let error = &failure(output)["error"];
        assert_eq!(error["type"], "ambiguous_target");
        assert_eq!(error["candidate_summary"], json!({"total":2,"omitted":0}));
        for i in 0..2 {
            let candidate = &error["candidates"][i];
            assert_eq!(candidate["reference"], page["nodes"][i]["reference"]);
            assert_eq!(candidate["names"], page["nodes"][i]["names"]);
            assert!(candidate.get("name").is_none());
        }
    }
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    assert!(!plan.exists());
}

#[test]
fn matching_one_or_several_names_selects_the_whole_import_once() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("imports.py");
    let path = file.to_str().unwrap();
    let kind = "import_from_statement";
    for query in ["save", "*"] {
        fs::write(path, "from legacy import load, save\npass\n").unwrap();
        let hit = read_file(path, &["--kind", kind, "--name", query]);
        assert_eq!(hit["nodes"][0]["names"], json!(["load", "save"]));
        success(run_identedit(&[
            "write",
            "--json",
            path,
            "--current",
            "--kind",
            kind,
            "--name",
            query,
            "--delete",
        ]));
        assert_eq!(fs::read_to_string(path).unwrap(), "\npass\n");
    }
}

#[test]
fn javascript_name_filters_preserve_backslashes() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("sample.js");
    fs::write(&path, r"function \u0066oo(value) { return value + 1; }").unwrap();
    let page = read_file(
        path.to_str().unwrap(),
        &[
            "--list",
            "--kind",
            "function_declaration",
            "--name",
            r"\u0066*",
        ],
    );
    assert_eq!(page["match_count"], 1);
    assert_eq!(page["nodes"][0]["names"], json!([r"\u0066oo"]));
}

#[test]
fn a_displayed_name_can_match_another_method_as_a_glob() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("methods.js");
    let path = file.to_str().unwrap();
    let source = "class C { [Symbol.iterator]() {} t() {} }\n";
    fs::write(path, source).unwrap();
    let kind = "method_definition";
    let page = read_file(path, &["--list", "--kind", kind]);
    let hit = &page["nodes"][0];
    let name = hit["names"][0].as_str().unwrap();
    assert_eq!(name, "[Symbol.iterator]");
    let base = page["base"].as_str().unwrap();

    let lookup =
        |pattern: &str| read_file(path, &["--base", base, "--kind", kind, "--name", pattern]);
    let other = &lookup(name)["nodes"][0];
    assert_eq!(other["names"], json!(["t"]));
    let escaped = lookup("[[]Symbol.iterator[]]");
    assert_eq!(escaped["nodes"][0]["reference"], hit["reference"]);

    let request = json!({"version":1,"files":[{"file":path,"base":base,"edits":[
        {"target":{"selector":{"kind":kind,"name":name}},"op":{"type":"delete"}}
    ]}]});
    let preview = success(run_identedit_with_stdin(
        &["preview", "--json", "--request", "-"],
        &request.to_string(),
    ));
    assert!(
        preview["diff"]["text"]
            .as_str()
            .unwrap()
            .contains("+class C { [Symbol.iterator]() {}  }\n")
    );

    success(run_identedit(&[
        "write",
        "--json",
        path,
        "--base",
        base,
        "--ref",
        hit["reference"].as_str().unwrap(),
        "--delete",
    ]));
    assert_eq!(fs::read_to_string(path).unwrap(), "class C {  t() {} }\n");
}

#[test]
fn retired_addresses_cannot_edit_or_publish_including_both_ends_of_moves() {
    let dir = tempfile::tempdir().unwrap();
    let [file, plan] = ["a.py", "saved"].map(|n| dir.path().join(n));
    let path = file.to_str().unwrap();
    let saved = plan.to_str().unwrap();
    let source = "def f(): pass\ndef g(): pass\n";
    fs::write(path, source).unwrap();
    let page = read_file(path, &["--kind", "function_definition", "--name", "f"]);
    let base = page["base"].as_str().unwrap();
    for flags in [["--symbol", "f"], ["--symbol", "A.f"], ["--reference", "-"]] {
        for command in [
            &["read"][..],
            &["preview", "--delete"],
            &["write", "--save-inverse", saved, "--delete"],
            &["plan", "-o", saved, "--delete"],
        ] {
            let output = run_identedit(&[command, &[path, "--base", base], &flags].concat());
            assert_eq!(output.status.code(), Some(2), "{output:?}");
            assert!(!plan.exists());
            assert_eq!(fs::read_to_string(path).unwrap(), source);
        }
    }
    let selected = &page["nodes"][0];
    let old = json!({"reference":{"identity":selected["reference"],"subject":selected["subject"],"spans":selected["spans"]}});
    let valid = json!({"selector":{"kind":"function_definition","name":"f"}});
    for (target, gap) in [
        (json!({"symbol":"f"}), json!({"boundary":"end"})),
        (valid.clone(), json!({"before":{"symbol":"g"}})),
        (valid.clone(), json!({"after":{"symbol":"g"}})),
        (old.clone(), json!({"boundary":"end"})),
        (valid.clone(), json!({"before":old})),
        (json!({"reference":"invalid"}), json!({"boundary":"end"})),
    ] {
        let request = json!({"version":1,"files":[{"file":path,"base":base,"edits":[
            {"target":{"boundary":"start"},"op":{"type":"insert","text":"# sibling\n"}},
            {"target":target,"op":{"type":"move","destination":0,"gap":gap}}
        ]}]})
        .to_string();
        for args in [
            ["plan", "--json", "-o", saved, "--request", "-"],
            ["write", "--json", "--save-inverse", saved, "--request", "-"],
        ] {
            let response = failure(run_identedit_with_stdin(&args, &request));
            assert_eq!(response["error"]["type"], "invalid_request");
            assert!(!plan.exists());
            assert_eq!(fs::read_to_string(path).unwrap(), source);
        }
    }
}

#[test]
fn a_partial_second_method_can_be_replaced_by_flags_or_json_without_replaying_the_query() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.py");
    let path = file.to_str().unwrap();
    let source =
        "class A:\n    def f(self): return 1\nclass B:\n    def f(self):\n        return 2\n";
    fs::write(path, source).unwrap();
    let page = read_file(path, &["--list", "--name", "f", "--lines", "5"]);
    let hit = &page["nodes"][0];
    assert_eq!(page["match_count"], 2);
    assert_eq!(hit["visibility"], "partial");
    let base = page["base"].as_str().unwrap();
    let token = hit["reference"].as_str().unwrap();
    assert!(
        token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b"._:-".contains(&b))
    );
    let body = "def g(self):\n        return 3";
    let flags = [
        path,
        "--base",
        base,
        "--ref",
        token,
        "--replace",
        "--text-file",
        "-",
    ];
    let preview = success(run_identedit_with_stdin(
        &[&["preview", "--json"][..], &flags].concat(),
        body,
    ));
    assert_eq!(fs::read_to_string(path).unwrap(), source);
    let request = json!({"version":1,"files":[{"file":path,"base":base,"edits":[
        {"target":{"reference":token},"op":{"type":"replace","text":body}}
    ]}]})
    .to_string();
    for (args, input) in [
        ([&["write", "--json"][..], &flags].concat(), body),
        (vec!["write", "--json", "--request", "-"], request.as_str()),
    ] {
        fs::write(path, source).unwrap();
        let commit = success(run_identedit_with_stdin(&args, input));
        assert_eq!(commit["diff"], preview["diff"]);
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            source.replace("def f(self):\n        return 2", body)
        );
    }
}

#[test]
fn unnamed_c_and_cpp_definitions_can_be_inspected_then_edited_individually() {
    let dir = tempfile::tempdir().unwrap();
    for name in ["a.c", "a.cpp"] {
        let file = dir.path().join(name);
        let path = file.to_str().unwrap();
        let source = "void first(void) {}\nvoid process_data(void) {}\n";
        fs::write(path, source).unwrap();
        let miss = failure(run_identedit(&[
            "read",
            path,
            "--json",
            "--kind",
            "function_definition",
            "--name",
            "process_data",
        ]));
        assert_eq!(miss["error"]["type"], "target_missing");
        let page = read_file(
            path,
            &["--list", "--kind", "function_definition", "--context", "0"],
        );
        assert_eq!(page["match_count"], 2);
        assert_eq!(page["windows"][0]["lines"][1], "void process_data(void) {}");
        let hit = &page["nodes"][1];
        assert!(hit.get("names").is_none());
        assert!(hit.get("name").is_none());
        let nearby = read_file(path, &["--list", "--lines", "2"]);
        assert!(nearby["nodes"].as_array().unwrap().contains(hit));
        success(run_identedit(&[
            "write",
            "--json",
            path,
            "--base",
            page["base"].as_str().unwrap(),
            "--ref",
            hit["reference"].as_str().unwrap(),
            "--replace",
            "--text",
            "void next(void) {}",
        ]));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            source.replace("process_data", "next")
        );
    }
}

#[test]
fn syntax_edits_do_not_absorb_export_or_neighboring_methods() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.tsx");
    let path = file.to_str().unwrap();
    let source = include_str!("fixtures/example.tsx");
    fs::write(path, source).unwrap();
    let query = ["--kind", "function_declaration", "--name", "View"];
    let page = read_file(path, &query);
    let hit = &page["nodes"][0];
    let start = hit["spans"][0]["start"].as_u64().unwrap() as usize;
    let end = hit["spans"][0]["end"].as_u64().unwrap() as usize;
    assert_eq!(&source[..start], "export ");
    let args = [
        "write",
        "--json",
        path,
        "--base",
        page["base"].as_str().unwrap(),
        "--replace",
    ];
    let copy = success(run_identedit(
        &[&args[..], &query, &["--text", &source[start..end]]].concat(),
    ));
    assert_eq!(copy["changed"], false);
    success(run_identedit(
        &[
            &args[..],
            &["--ref", hit["reference"].as_str().unwrap(), "--empty-text"],
        ]
        .concat(),
    ));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("export {}", &source[end..])
    );
    fs::write(path, "class Remote { fetch() {} reset() {} }").unwrap();
    success(run_identedit(&[
        "write",
        "--json",
        path,
        "--current",
        "--kind",
        "method_definition",
        "--name",
        "reset",
        "--delete",
    ]));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "class Remote { fetch() {}  }"
    );
}

#[test]
fn a_move_binds_the_gap_to_its_own_entry_before_parsing_or_publishing() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, saved] = ["a.py", "b.py", "plan"].map(|n| dir.path().join(n));
    let [from, to, plan] = [&a, &b, &saved].map(|p| p.to_str().unwrap());
    let first = "def f(): pass\n";
    let second = "def g(): pass\n";
    fs::write(from, first).unwrap();
    fs::write(to, second).unwrap();
    let [f, g] = [from, to].map(|p| read_file(p, &["--list", "--kind", "function_definition"]));
    let request = |guard: &serde_json::Value, gap_ref: &serde_json::Value| {
        json!({"version":1,"files":[
        {"file":from,"base":f["base"],"edits":[{"target":{"reference":f["nodes"][0]["reference"]},"op":{
            "type":"move","destination":1,"gap":{"before":{"reference":gap_ref}},"suffix":"\n"
        }}]},
        {"file":to,"base":guard,"edits":[]}
    ]}).to_string()
    };
    let args = ["plan", "--json", "--request", "-", "-o", plan];
    let gap = &g["nodes"][0]["reference"];
    let (ordinal, checksum) = gap.as_str().unwrap().split_once('.').unwrap();
    common::assert_short_checksum(checksum);
    let legacy = common::legacy_python_function(&common::legacy_base(to));
    let stale = json!(common::changed_last_digit(&legacy));
    let malformed = json!(format!("{ordinal}.{checksum}{}g", "0".repeat(55)));
    for (bytes, guard, reference, cause) in [
        (second, json!("current"), gap, "invalid_request"),
        (second, g["base"].clone(), &malformed, "invalid_request"),
        (second, g["base"].clone(), &stale, "invalid_request"),
        (
            "def broken(:",
            g["base"].clone(),
            gap,
            "precondition_failed",
        ),
    ] {
        fs::write(to, bytes).unwrap();
        let result = failure(run_identedit_with_stdin(&args, &request(&guard, reference)));
        assert_eq!(result["error"]["type"], cause);
        assert!(!saved.exists());
        assert_eq!(fs::read_to_string(from).unwrap(), first);
        assert_eq!(fs::read_to_string(to).unwrap(), bytes);
    }
    fs::write(to, second).unwrap();
    let receipt = success(run_identedit_with_stdin(
        &args,
        &request(&g["base"], &json!(legacy)),
    ));
    success(run_identedit(&[
        "apply",
        "--json",
        plan,
        "--expect",
        receipt["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read_to_string(from).unwrap(), "\n");
    assert_eq!(fs::read_to_string(to).unwrap(), format!("{first}{second}"));
}

#[test]
fn decorated_syntax_starts_at_the_at_sign_while_a_line_move_keeps_indentation() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("group.py");
    let path = file.to_str().unwrap();
    let first = "    @cache\n    def first(self):\n        return 1\n";
    let second = "    def second(self):\n        return 2\n";
    let source = format!("class Box:\n{first}\n{second}");
    fs::write(path, &source).unwrap();
    let page = read_file(
        path,
        &["--list", "--kind", "decorated_definition", "--lines", "2"],
    );
    let hit = &page["nodes"][0];
    assert_eq!(hit["first_range"][0], json!({"line":2,"byte":4}));
    assert_eq!(hit["covering_lines"], json!([2, 4]));
    let base = page["base"].as_str().unwrap();
    let preview = success(run_identedit(&[
        "preview",
        "--json",
        path,
        "--base",
        base,
        "--ref",
        hit["reference"].as_str().unwrap(),
        "--move-after",
        "7",
    ]));
    assert!(
        preview["diff"]["text"]
            .as_str()
            .unwrap()
            .contains("\n+@cache\n")
    );
    success(run_identedit(&[
        "write",
        "--json",
        path,
        "--base",
        base,
        "--lines",
        "2-4",
        "--move-after",
        "7",
    ]));
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        format!("class Box:\n\n{second}{first}")
    );
}
