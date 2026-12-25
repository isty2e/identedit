#[path = "guarded/code.rs"]
mod code;
mod common;
#[path = "guarded/config.rs"]
mod config;
#[path = "guarded/discovery.rs"]
mod discovery;
#[path = "guarded/nodes.rs"]
mod nodes;
#[path = "guarded/observations.rs"]
mod observations;
#[path = "guarded/plan.rs"]
mod plan;

use std::fs;

use common::{compute_line_hash, run_identedit, run_identedit_with_stdin};
use serde_json::{Value, json};

fn read(args: &[&str]) -> Value {
    let output = run_identedit(&[&["read", "--json"][..], args].concat());
    assert!(output.status.success(), "{output:?}");
    serde_json::from_slice(&output.stdout).unwrap()
}

#[test]
fn windows_keep_original_numbers_whitespace_and_full_file_bases() {
    let dir = tempfile::tempdir().unwrap();
    let a = dir.path().join("a");
    let b = dir.path().join("b");
    fs::write(&a, "zero\r\n\tfirst \r\n\nthird\rfourth").unwrap();
    fs::write(&b, "one\n").unwrap();
    let paths = [a.to_str().unwrap(), b.to_str().unwrap()];
    let args = ["--lines", "2-4", paths[0], paths[1]];
    let page = read(&args);
    let base = read(&["--base-only", paths[0], paths[1]]);
    let files = page["files"].as_array().unwrap();
    assert_eq!(files.len(), 2);
    for (i, file) in files.iter().enumerate() {
        assert_eq!(file["file"], paths[i]);
        assert!(file["base"].is_string());
        assert_eq!(file["base"], base["files"][i]["base"]);
        assert!(file.get("anchors").is_none());
    }
    assert_eq!(files[0]["total"], 5);
    assert_eq!(files[0]["first"], 2);
    assert_eq!(files[0]["lines"], json!(["\tfirst ", "", "third"]));
    assert_eq!(files[1]["total"], 1);
    assert_eq!(files[1].get("first"), Some(&Value::Null));
    assert_eq!(files[1]["lines"], json!([]));

    let anchored = read(&[args.as_slice(), &["--show-anchors"]].concat());
    let anchors = &anchored["files"][0]["anchors"];
    for (i, line) in files[0]["lines"].as_array().unwrap().iter().enumerate() {
        let number = files[0]["first"].as_u64().unwrap() + i as u64;
        assert_eq!(
            anchors[i],
            format!("{number}:{}", compute_line_hash(line.as_str().unwrap()))
        );
    }
    assert_eq!(anchored["files"][1]["anchors"], json!([]));
    let output = run_identedit(&[&["read"][..], &args].concat());
    assert!(output.status.success());
    let display = String::from_utf8(output.stdout).unwrap();
    assert!(display.contains(files[0]["base"].as_str().unwrap()));
    assert!(display.contains("2|\tfirst \n3|\n4|third\n"));
}

#[test]
fn base_only_does_not_decode_binary_input() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data");
    fs::write(&file, [0xff, 0]).unwrap();
    let name = file.to_str().unwrap();
    let base = read(&["--base-only", name]);
    assert!(base["files"][0]["base"].is_string());
    assert!(base["files"][0].get("lines").is_none());
    let request =
        json!({"version":1,"files":[{"file":name,"base":base["files"][0]["base"],"edits":[]}]});
    let receipt = write_json(&request);
    assert_eq!(receipt["changed"], false);
    assert_eq!(receipt["locations"]["total"], 0);

    let error = rejected(
        json!({"version":1,"files":[{"file":name,"base":"current","edits":[
            {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
        ]}]}),
    );
    assert_eq!(error["type"], "invalid_request");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0","file":name,"scope":"source"}])
    );
    assert_eq!(fs::read(&file).unwrap(), [0xff, 0]);
    assert!(!run_identedit(&["read", name]).status.success());
}

fn write_json(request: &Value) -> Value {
    let output = run_identedit_with_stdin(&["write", "--request", "-"], &request.to_string());
    assert!(output.status.success(), "{output:?}");
    let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(receipt["status"], "committed");
    receipt
}

fn rejected(request: Value) -> Value {
    let output = run_identedit_with_stdin(&["write", "--request", "-"], &request.to_string());
    assert!(!output.status.success(), "{output:?}");
    let mut failure: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(failure["status"], "rejected", "{failure}");
    failure["error"].take()
}

#[test]
fn repeated_inputs_bind_original_lines_once_per_path() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, check, request] = ["a", "b", "guard", "request"].map(|name| dir.path().join(name));
    fs::write(&check, [0xff]).unwrap();
    for swapped in [false, true] {
        for file in [&a, &b] {
            fs::write(file, "one\ntwo\nthree\n").unwrap();
        }
        let page = read(&["--lines", "1-2", a.to_str().unwrap(), b.to_str().unwrap()]);
        let files = &page["files"];
        assert_ne!(files[0]["base"], files[1]["base"]);
        let edit = |i: usize, line: usize, text: &str| {
            let f = &files[i];
            let n = f["first"].as_u64().unwrap() as usize + line;
            json!({"file":f["file"],"base":f["base"],"edits":[
                {"target":{"lines":[n,n]},"op":{"type":"replace","text":text}}
            ]})
        };
        let mut inputs = [
            json!({"version":1,"files":[edit(0,0,"A\nA"),{"file":check,"base":"current","edits":[]}]}),
            json!({"version":1,"files":[edit(1,0,"B"),edit(0,1,"second")]}),
        ];
        if swapped {
            inputs.reverse();
        }
        fs::write(&request, inputs[0].to_string()).unwrap();
        let run = |command, options: &[&str]| {
            let args = [
                command,
                "--request",
                request.to_str().unwrap(),
                "--request",
                "-",
            ];
            plan::receipt(run_identedit_with_stdin(
                &[&args[..], options].concat(),
                &inputs[1].to_string(),
            ))
        };
        let saved = dir.path().join("change.plan");
        let path = saved.to_str().unwrap();
        let preview = (!swapped).then(|| {
            let mut fresh = run("preview", &[]);
            assert_eq!(fresh["source"], "request");
            assert!(fresh.get("plan_digest").is_none());
            let saved = run("plan", &["-o", path]);
            let checked = plan::receipt(run_identedit(&["preview", "--plan", path]));
            assert_eq!(checked["source"], "plan");
            fresh["source"] = json!("plan");
            fresh["plan_digest"] = saved["plan_digest"].clone();
            assert_eq!(checked, fresh);
            checked
        });
        let receipt = run("write", &[]);
        assert_eq!(receipt["status"], "committed");
        assert_eq!(receipt["checked_files"], 3);
        assert_eq!(
            receipt["file_effects"],
            json!([
                {"file":a,"effect":"different_bytes","scope":"out_of_scope"},
                {"file":b,"effect":"different_bytes","scope":"out_of_scope"},
                {"file":check,"effect":"check_only","scope":"out_of_scope"}
            ])
        );
        assert_eq!(receipt["change_count"], 2);
        let locations = &receipt["locations"]["entries"];
        let first = usize::from(swapped);
        for (i, input, file) in [(0, first, 0), (1, 1 - first, 1), (2, 1 - first, 0)] {
            assert_eq!(
                locations[i]["origin"],
                json!({"input":input,"pointer":format!("/files/{file}/edits/0")})
            );
        }
        let diff = receipt["diff"]["text"].as_str().unwrap();
        assert!(diff.contains("+A\n") && diff.contains("+B\n"));
        let verify = || {
            assert_eq!(fs::read(&a).unwrap(), b"A\nA\nsecond\nthree\n");
            assert_eq!(fs::read(&b).unwrap(), b"B\ntwo\nthree\n");
            assert_eq!(fs::read(&check).unwrap(), [0xff]);
        };
        verify();
        if let Some(preview) = preview {
            fs::remove_file(&request).unwrap();
            for file in [&a, &b] {
                fs::remove_file(file).unwrap();
                fs::write(file, "one\ntwo\nthree\n").unwrap();
            }
            let digest = preview["plan_digest"].as_str().unwrap();
            let mut applied = plan::receipt(run_identedit(&["apply", path, "--expect", digest]));
            assert_eq!(
                applied.as_object_mut().unwrap().remove("plan_digest"),
                Some(json!(digest))
            );
            assert_eq!(applied, receipt);
            assert_eq!(preview["would_change"], applied["changed"]);
            for field in ["checked_files", "change_count", "locations", "diff"] {
                assert_eq!(preview[field], applied[field]);
            }
            verify();
        }
    }
}

#[test]
fn the_location_limit_does_not_hide_file_effects() {
    let dir = tempfile::tempdir().unwrap();
    let files: Vec<_> = (0..17)
        .map(|i| dir.path().join(format!("{i:02}")))
        .collect();
    let original = "x\n".repeat(16);
    for file in &files {
        fs::write(file, &original).unwrap();
    }
    let mut args = vec!["--base-only"];
    args.extend(files.iter().map(|p| p.to_str().unwrap()));
    let page = read(&args);
    let replace = |n: usize| json!({"target":{"lines":[n,n]},"op":{"type":"replace","text":"x"}});
    for edited in [1, 2] {
        let mut requests = Vec::new();
        let mut effects = Vec::new();
        for (i, file) in files.iter().enumerate() {
            let edits: Vec<_> = if i == 0 {
                (1..=16).rev().map(replace).collect()
            } else if i == edited {
                vec![replace(1)]
            } else {
                vec![]
            };
            let effect = if edits.is_empty() {
                "check_only"
            } else {
                "same_bytes"
            };
            effects.push(json!({"file":file,"effect":effect,"scope":"out_of_scope"}));
            requests.push(json!({"file":file,"base":page["files"][i]["base"],"edits":edits}));
        }
        let receipt = plan::receipt(run_identedit_with_stdin(
            &["write", "--request", "-", "--no-diff"],
            &json!({"version":1,"files":requests}).to_string(),
        ));
        assert_eq!(receipt["file_effects"], json!(effects));
        assert_eq!(receipt["checked_files"], 17);
        assert_eq!(receipt["change_count"], 0);
        assert_eq!(receipt["changed"], false);
        let locations = &receipt["locations"];
        assert_eq!(locations["total"], 17);
        assert_eq!(locations["omitted"], 1);
        let entries = locations["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 16);
        for (i, entry) in entries.iter().enumerate() {
            assert_eq!(entry["file"], json!(files[0]));
            assert_eq!(
                entry["origin"]["pointer"],
                format!("/files/0/edits/{}", 15 - i)
            );
            assert_eq!(entry["span"]["start"], 2 * i);
        }
        for file in &files {
            assert_eq!(fs::read(file).unwrap(), original.as_bytes());
        }
    }
}

#[test]
fn bad_siblings_keep_their_own_guards_and_input_coordinates() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, request] = ["a", "b", "request"].map(|name| dir.path().join(name));
    fs::write(&a, "old\n").unwrap();
    fs::write(&b, "top\nchanged\n").unwrap();
    let page = read(&["--lines", "1", a.to_str().unwrap(), b.to_str().unwrap()]);
    let files = &page["files"];
    let deletion = json!({"target":{"lines":[1,1]},"op":{"type":"delete"}});
    let original = json!({"file":a,"base":files[0]["base"],"edits":[deletion]});
    fs::write(
        &request,
        json!({"version":1,"files":[original]}).to_string(),
    )
    .unwrap();
    fs::write(&b, "top\nchanged\r\n").unwrap();
    for (siblings, origins) in [
        (json!([]), json!([{"input":1,"pointer":"/files"}])),
        (
            json!([{"file":a,"base":"current","edits":[deletion]}]),
            json!([{"input":1,"pointer":"/files/0/edits/0/target"}]),
        ),
        (
            json!([{"file":a,"base":files[1]["base"],"edits":[]}]),
            json!([{"input":1,"pointer":"/files/0","file":a,"scope":"entry"}]),
        ),
        (
            json!([{"file":b,"base":files[1]["base"],"edits":[]}]),
            json!([{"input":1,"pointer":"/files/0","file":b,"scope":"entry"}]),
        ),
        (
            json!([original]),
            json!([{"input":0,"pointer":"/files/0/edits/0"},{"input":1,"pointer":"/files/0/edits/0"}]),
        ),
    ] {
        let output = run_identedit_with_stdin(
            &[
                "write",
                "--request",
                request.to_str().unwrap(),
                "--request",
                "-",
            ],
            &json!({"version":1,"files":siblings}).to_string(),
        );
        assert!(!output.status.success());
        let failure: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(failure["status"], "rejected");
        assert_eq!(failure["error"]["origins"], origins);
        assert!(failure["error"].get("request_pointers").is_none());
        assert!(failure.get("file_effects").is_none());
        assert_eq!(fs::read(&a).unwrap(), b"old\n");
        assert_eq!(fs::read(&b).unwrap(), b"top\nchanged\r\n");
    }
}

#[test]
fn write_uses_the_read_version_and_the_original_request_positions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a\nb\nc\n").unwrap();
    let page = read(&["--lines", "1-2", file.to_str().unwrap()]);
    let window = &page["files"][0];
    assert_eq!(window["lines"], json!(["a", "b"]));
    let first = window["first"].as_u64().unwrap();
    let request = json!({"version":1,"files":[{"file":window["file"],"base":window["base"],"edits":[
        {"target":{"lines":[first+1,first+1]},"op":{"type":"delete"}},
        {"target":{"lines":[first,first]},"op":{"type":"replace","text":"a\nz"}}
    ]}]});
    let result = write_json(&request);
    assert_eq!(result["changed"], true);
    assert_eq!(
        result["locations"]["entries"][0]["origin"],
        json!({"input":0,"pointer":"/files/0/edits/1"})
    );
    assert!(result["diff"]["text"].as_str().unwrap().contains("+z\n"));
    assert_eq!(fs::read(&file).unwrap(), b"a\nz\nc\n");
    assert_eq!(rejected(request)["type"], "precondition_failed");
    assert_eq!(fs::read(&file).unwrap(), b"a\nz\nc\n");
}

#[test]
fn reject_positional_operations_without_committing_valid_siblings() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "one\ntwo\n").unwrap();
    let page = read(&["--base-only", file.to_str().unwrap()]);
    let request = json!({"version":1,"files":[{"file":file,"base":page["files"][0]["base"],"edits":[
        {"target":{"lines":[1,1]},"op":{"type":"replace","text":"new"}},
        {"target":{"lines":[2,2]},"op":["delete"]}
    ]}]});
    assert_eq!(
        rejected(request)["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/1"}])
    );
    assert_eq!(fs::read(&file).unwrap(), b"one\ntwo\n");
}

#[test]
fn replacing_an_unterminated_range_preserves_the_last_payload_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let name = file.to_str().unwrap();
    for (payload, expected, lines) in [
        ("", "a\n\n", json!(["a", ""])),
        ("x\n", "a\nx\r\r", json!(["a", "x", ""])),
    ] {
        fs::write(&file, "a\nb\rc").unwrap();
        let page = read(&["--base-only", name]);
        let base = page["files"][0]["base"].as_str().unwrap();
        let body = if payload.is_empty() {
            &["--empty-text"][..]
        } else {
            &["--text-file", "-"]
        };
        let output = run_identedit_with_stdin(
            &[
                &["write", name, "--base", base, "--lines", "2-3", "--replace"][..],
                body,
            ]
            .concat(),
            payload,
        );
        assert!(output.status.success(), "{output:?}");
        assert_eq!(fs::read(&file).unwrap(), expected.as_bytes());
        let page = read(&[name]);
        assert_eq!(page["files"][0]["lines"], lines);
    }
}

#[test]
fn current_moves_the_new_interior_only_if_all_three_anchors_match() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("test");
    let path = file.to_str().unwrap();
    fs::write(path, "one\nold\nthree\nfour\nfive").unwrap();
    let page = read(&["--show-anchors", path]);
    let anchors = &page["files"][0]["anchors"];
    let request = |base: &Value| {
        json!({"version":1,"files":[{"file":path,"base":base,"edits":[
            {"target":{"anchors":[anchors[0],anchors[2]]},"op":{"type":"move","destination":0,
                "gap":{"after":{"anchors":[anchors[4],anchors[4]]}}}}
        ]}]})
    };
    let current = request(&json!("current"));
    for changed in [
        "x\nnew\nthree\nfour\nfive",
        "one\nnew\nx\nfour\nfive",
        "one\nnew\nthree\nfour\nx",
    ] {
        fs::write(path, changed).unwrap();
        assert_eq!(rejected(current.clone())["type"], "invalid_request");
        assert_eq!(fs::read_to_string(path).unwrap(), changed);
    }
    fs::write(path, "one\nnew\nthree\nfour\nfive").unwrap();
    assert_eq!(
        rejected(request(&page["files"][0]["base"]))["type"],
        "precondition_failed"
    );
    write_json(&current);
    assert_eq!(
        fs::read_to_string(path).unwrap(),
        "four\nfive\none\nnew\nthree"
    );
}

#[test]
fn anchored_numbered_and_literal_insertions_use_different_separator_rules() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let name = file.to_str().unwrap();
    fs::write(&file, "a\r\nb").unwrap();
    let page = read(&["--show-anchors", name]);
    let base = page["files"][0]["base"].as_str().unwrap();
    let anchor = page["files"][0]["anchors"][1].as_str().unwrap();
    for flags in [
        &[
            "--base",
            base,
            "--lines",
            "1-2",
            "--insert-after",
            "--text",
            "x",
        ][..],
        &["--current", "--anchors", anchor, "--insert-before"],
        &["--current", "--boundary", "end", "--insert", "--empty-text"],
        &["--current", "--boundary", "start", "--delete"],
        &["--base", base, "--lines", "1", "--insert", "--text", "x"],
    ] {
        assert!(
            !run_identedit(&[&["write", name][..], flags].concat())
                .status
                .success()
        );
        assert_eq!(fs::read(&file).unwrap(), b"a\r\nb");
    }
    for (flags, offset, result) in [
        (
            &[
                "--current",
                "--anchors",
                anchor,
                "--insert-before",
                "--empty-text",
            ][..],
            3,
            "a\r\n\r\nb",
        ),
        (
            &[
                "--base",
                base,
                "--lines",
                "2",
                "--insert-after",
                "--empty-text",
            ],
            4,
            "a\r\nb\r\n\r\n",
        ),
        (
            &[
                "--base",
                base,
                "--lines",
                "1",
                "--insert-before",
                "--text",
                "first",
            ][..],
            0,
            "first\r\na\r\nb",
        ),
        (
            &[
                "--current",
                "--anchors",
                anchor,
                "--insert-after",
                "--text",
                "last",
            ],
            4,
            "a\r\nb\r\nlast",
        ),
        (
            &["--current", "--boundary", "end", "--insert", "--text=-last"],
            4,
            "a\r\nb-last",
        ),
    ] {
        fs::write(&file, "a\r\nb").unwrap();
        let output = run_identedit(&[&["write", name][..], flags].concat());
        assert!(output.status.success(), "{output:?}");
        let receipt: Value = serde_json::from_slice(&output.stdout).unwrap();
        assert_eq!(
            receipt["locations"]["entries"][0]["span"],
            json!({"start":offset,"end":offset})
        );
        assert_eq!(fs::read(&file).unwrap(), result.as_bytes());
    }
}

#[test]
fn a_missing_insert_payload_is_not_a_blank_line() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let plan = dir.path().join("test.plan");
    let name = file.to_str().unwrap();
    fs::write(&file, "old\nnext\n").unwrap();
    let page = read(&["--show-anchors", name]);
    let anchor = &page["files"][0]["anchors"][1];
    let target = json!({"anchors":[anchor,anchor]});
    for op in [
        json!({"type":"insert_after"}),
        json!({"type":"insert_after","text":null}),
    ] {
        let request = json!({"version":1,"files":[{"file":name,"base":"current","edits":[
            {"target":{"boundary":"start"},"op":{"type":"insert","text":"prefix"}},
            {"target":target,"op":op}
        ]}]});
        let result = run_identedit_with_stdin(
            &["plan", "--request", "-", "-o", plan.to_str().unwrap()],
            &request.to_string(),
        );
        assert!(!result.status.success());
        assert!(!plan.try_exists().unwrap());
        assert_eq!(rejected(request)["type"], "invalid_request");
        assert_eq!(fs::read(&file).unwrap(), b"old\nnext\n");
    }
    write_json(
        &json!({"version":1,"files":[{"file":name,"base":"current","edits":[
            {"target":target,"op":{"type":"insert_after","text":""}}
        ]}]}),
    );
    assert_eq!(fs::read(&file).unwrap(), b"old\nnext\n\n");
}

#[test]
fn single_target_flags_and_rejections_preserve_payload_boundaries() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let name = file.to_str().unwrap();
    fs::write(&file, "old\r\nnext").unwrap();
    let page = read(&["--show-anchors", name]);
    let base = page["files"][0]["base"].as_str().unwrap();
    for flags in [
        &["--lines", "1", "--delete"][..],
        &["--current", "--lines", "1", "--delete"],
        &["--base", base, "--lines", "1", "--lines", "2", "--delete"],
        &["--base", base, "--lines", "1", "--replace", "--delete"],
        &[
            "--base",
            base,
            "--lines",
            "1",
            "--replace",
            "--text",
            "a",
            "--text-file",
            "-",
        ],
    ] {
        let output = run_identedit(&[&["write", name][..], flags].concat());
        assert!(!output.status.success(), "{flags:?}");
        assert_eq!(fs::read(&file).unwrap(), b"old\r\nnext");
    }
    let flags = [
        "write",
        name,
        "--base",
        base,
        "--lines",
        "1",
        "--replace",
        "--text=-new",
    ];
    let output = run_identedit(&flags);
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(&file).unwrap(), b"-new\r\nnext");
    let last = page["files"][0]["anchors"][1].as_str().unwrap();
    let output = run_identedit_with_stdin(
        &[
            "write",
            name,
            "--current",
            "--anchors",
            last,
            "--replace",
            "--text-file",
            "-",
        ],
        "one\ntwo",
    );
    assert!(output.status.success(), "{output:?}");
    assert_eq!(fs::read(&file).unwrap(), b"-new\r\none\r\ntwo");
}
