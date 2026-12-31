use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::{Value, json};

use super::common::effects_without_base;
use super::{run_identedit, run_identedit_with_stdin};

fn rejected(output: Output) -> Value {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let mut response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["status"], "rejected");
    assert!(response.get("plan_digest").is_none());
    assert!(response.get("inverse").is_none());
    assert!(response.get("would_change").is_none());
    assert!(response.get("changed").is_none());
    for field in ["diff", "file_effects", "checked_files", "change_count"] {
        assert!(response.get(field).is_none());
    }
    response["error"].take()
}

#[test]
fn only_a_complete_batch_gets_a_plan_and_a_separate_receipt() {
    let dir = tempfile::tempdir().unwrap();
    let [file, check, request, output] =
        ["file", "check", "request", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, "original").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let edit = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":" private"}});
    let first = json!({"version":1,"files":[{"file":file,"base":"current","edits":[edit]}]});
    let first = format!("{first}\n");
    fs::write(&request, &first).unwrap();
    let plan = |second: &str| {
        run_identedit_with_stdin(
            &[
                "plan",
                "--json",
                "--request",
                request.to_str().unwrap(),
                "--request",
                "-",
                "-o",
                output.to_str().unwrap(),
            ],
            second,
        )
    };

    let error = rejected(plan(r#"{"version":1,"files":[]}"#));
    assert_eq!(error["origins"], json!([{"input":1,"pointer":"/files"}]));
    assert!(error.get("publication").is_none());
    assert!(!output.try_exists().unwrap());

    let second =
        json!({"version":1,"files":[{"file":check,"base":"current","edits":[]}]}).to_string();
    let planned = receipt(plan(&second));
    let bytes = fs::read(&output).unwrap();
    assert_eq!(
        planned,
        json!({"status":"planned","output":output,"plan_digest":blake3::hash(&bytes).to_string()})
    );
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["sources"].as_array().unwrap().len(), 2);
    let inputs = saved["inputs"].as_array().unwrap();
    assert_eq!(inputs.len(), 2);
    for (input, request) in inputs.iter().zip([&first, &second]) {
        assert_eq!(input["digest"], json!(blake3::hash(request.as_bytes())));
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(&output).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    fs::remove_file(request).unwrap();
    let preview = || run_identedit(&["preview", "--json", "--plan", output.to_str().unwrap()]);
    let checked = receipt(preview());
    assert_eq!(checked["status"], "preview");
    assert_eq!(checked["plan_digest"], planned["plan_digest"]);
    assert_eq!(checked["checked_files"], 2);
    assert_eq!(checked["change_count"], 1);
    assert_eq!(checked["would_change"], true);
    assert!(checked.get("changed").is_none());
    assert_eq!(fs::read(&check).unwrap(), [0xff]);

    let digest = checked["plan_digest"].as_str().unwrap();
    let apply =
        |plan: &str| run_identedit_with_stdin(&["apply", "--json", "-", "--expect", digest], plan);
    let artifact = std::str::from_utf8(&bytes).unwrap();
    fs::write(&check, [0xfe]).unwrap();
    for output in [preview(), apply(artifact)] {
        let error = rejected(output);
        assert_eq!(error["type"], "precondition_failed");
        assert!(error.get("matches_proposed").is_none());
        assert_eq!(
            error["origins"],
            json!([{"input":1,"pointer":"/files/0","file":check,"scope":"source"}])
        );
    }
    assert_eq!(fs::read(&check).unwrap(), [0xfe]);
    assert_eq!(fs::read(&file).unwrap(), b"original");

    fs::write(&check, [0xff]).unwrap();
    let committed = receipt(apply(artifact));
    assert_eq!(committed["status"], "committed");
    assert_eq!(committed["changed"], true);
    assert!(committed.get("inverse").is_none());
    assert_eq!(
        effects_without_base(&committed),
        effects_without_base(&checked)
    );
    assert_eq!(fs::read(file).unwrap(), b"original private");
}

pub(super) fn receipt(result: Output) -> Value {
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[cfg(any(unix, windows))]
#[test]
fn a_hard_link_blocks_changed_bytes_even_when_the_other_name_is_not_in_the_request() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, alias, saved] = ["a", "b", "z", "plan"].map(|p| dir.path().join(p));
    fs::write(&a, "x\n").unwrap();
    fs::write(&b, "y\n").unwrap();
    fs::hard_link(&b, &alias).unwrap();
    let page = super::read(&["--base-only", a.to_str().unwrap()]);
    let mut request = json!({"version":1,"files":[
        {"file":a,"base":page["files"][0]["base"],"edits":[
            {"target":{"lines":[1,1]},"op":{"type":"move","destination":1,"gap":{"boundary":"end"}}}
        ]},
        {"file":b,"base":"current","edits":[]}
    ]});
    let output = saved.to_str().unwrap();
    let plan = ["plan", "--json", "--request", "-", "-o", output];
    let review = [
        "plan",
        "--preview",
        "--json",
        "--request",
        "-",
        "-o",
        output,
    ];
    for args in [
        &plan[..],
        &review,
        &["preview", "--json", "--request", "-"],
        &[
            "write",
            "--json",
            "--request",
            "-",
            "--save-inverse",
            output,
        ],
    ] {
        let error = rejected(run_identedit_with_stdin(args, &request.to_string()));
        assert_eq!(error["type"], "hard_linked");
        assert_eq!(
            error["origins"],
            json!([{"input":0,"pointer":"/files/1","file":b,"scope":"source"}])
        );
        assert!(error.get("publication").is_none());
        assert!(!saved.exists());
    }
    request["files"]
        .as_array_mut()
        .unwrap()
        .push(json!({"file":alias,"base":"current","edits":[]}));
    let message = crate::common::text_failure(run_identedit_with_stdin(
        &["plan", "--request", "-", "-o", output],
        &request.to_string(),
    ));
    assert!(message.ends_with(&format!(
        "input=0 pointer=\"/files/1\" file={} scope=source\ninput=0 pointer=\"/files/2\" file={} scope=source\n",
        json!(b), json!(alias)
    )), "{message}");
    for args in [&plan[..], &review] {
        let conflict = rejected(run_identedit_with_stdin(args, &request.to_string()));
        assert_eq!(conflict["type"], "invalid_request");
        assert!(conflict.get("file").is_none());
        assert!(conflict.get("publication").is_none());
        assert_eq!(
            conflict["origins"],
            json!([
                {"input":0,"pointer":"/files/1","file":b,"scope":"source"},
                {"input":0,"pointer":"/files/2","file":alias,"scope":"source"}
            ])
        );
    }
    assert!(!saved.exists());
    assert_eq!(fs::read(&a).unwrap(), b"x\n");
    assert_eq!(fs::read(&b).unwrap(), b"y\n");
    fs::write(&alias, "shared").unwrap();
    assert_eq!(fs::read(&b).unwrap(), b"shared");
}

#[cfg(any(unix, windows))]
#[test]
fn hard_linked_no_ops_and_binary_checks_survive_a_mixed_commit() {
    let dir = tempfile::tempdir().unwrap();
    let [same, check, target, saved] = ["a", "b", "c", "plan"].map(|p| dir.path().join(p));
    fs::write(&same, "x\nx\n").unwrap();
    fs::write(&check, [0xff]).unwrap();
    fs::write(&target, "old").unwrap();
    for path in [&same, &check] {
        fs::hard_link(path, path.with_extension("link")).unwrap();
    }
    let page = super::read(&["--base-only", same.to_str().unwrap()]);
    let request = json!({"version":1,"files":[
        {"file":same,"base":page["files"][0]["base"],"edits":[
            {"target":{"lines":[1,1]},"op":{"type":"move","destination":0,"gap":{"boundary":"end"}}}
        ]},
        {"file":check,"base":"current","edits":[]},
        {"file":target,"base":"current","edits":[
            {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
        ]}
    ]});
    let name = saved.to_str().unwrap();
    let request = request.to_string();
    let plain = dir.path().join("plain");
    receipt(run_identedit_with_stdin(
        &[
            "plan",
            "--json",
            "--request",
            "-",
            "-o",
            plain.to_str().unwrap(),
        ],
        &request,
    ));
    let plan = receipt(run_identedit_with_stdin(
        &["plan", "--preview", "--json", "--request", "-", "-o", name],
        &request,
    ));
    assert_eq!(plan["file_effects"][0]["effect"], "same_bytes");
    assert_eq!(plan["file_effects"][1]["effect"], "check_only");
    fs::write(&check, [0xfe]).unwrap();
    let apply = [
        "apply",
        "--json",
        name,
        "--expect",
        plan["plan_digest"].as_str().unwrap(),
    ];
    let stale = rejected(run_identedit(&apply));
    assert_eq!(stale["type"], "precondition_failed");
    assert!(stale.get("matches_proposed").is_none());
    let message = stale["message"].as_str().unwrap();
    assert!(
        message.contains("--expect") && !message.contains("matches_proposed"),
        "{message}"
    );
    assert_eq!(fs::read(&target).unwrap(), b"old");
    fs::write(&check, [0xff]).unwrap();
    let result = receipt(run_identedit(&apply));
    assert_eq!(result["change_count"], 1);
    assert_eq!(fs::read(&target).unwrap(), b"old!");
    assert_eq!(fs::read(&same).unwrap(), b"x\nx\n");
    assert_eq!(fs::read(&check).unwrap(), [0xff]);
    for path in [&same, &check] {
        fs::write(path.with_extension("link"), "shared").unwrap();
        assert_eq!(fs::read(path).unwrap(), b"shared");
    }
}

#[test]
fn write_undo_and_redo_keep_the_batch_and_pin_each_direction() {
    let dir = tempfile::tempdir().unwrap();
    let [file, alias, check, request, undo, redo] =
        ["a", "./a", "guard", "request", "undo", "redo"].map(|name| dir.path().join(name));
    fs::write(&file, "before\r\n").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let page = super::read(&["--base-only", file.to_str().unwrap()]);
    let first = json!({"version":1,"files":[
        {"file":file,"base":page["files"][0]["base"],"edits":[]},
        {"file":check,"base":"current","edits":[]}
    ]})
    .to_string();
    let edit = json!({"target":{"lines":[1,1]},"op":{"type":"replace","text":"β"}});
    let second = format!(
        "{}\n",
        json!({"version":1,"files":[
            {"file":alias,"base":page["files"][0]["base"],"edits":[edit]}
        ]})
    );
    fs::write(&request, &first).unwrap();
    let written = receipt(run_identedit_with_stdin(
        &[
            "write",
            "--json",
            "--request",
            request.to_str().unwrap(),
            "--request",
            "-",
            "--save-inverse",
            undo.to_str().unwrap(),
        ],
        &second,
    ));
    fs::remove_file(request).unwrap();
    assert_eq!(written["status"], "committed");
    assert_eq!(fs::read_to_string(&file).unwrap(), "β\r\n");
    let after = super::read(&["--base-only", file.to_str().unwrap()]);
    assert_eq!(
        written["file_effects"][0]["result_base"],
        after["files"][0]["base"]
    );
    let saved = fs::read(&undo).unwrap();
    let inverse: Value = serde_json::from_slice(&saved).unwrap();
    assert_eq!(
        inverse["inputs"],
        json!([
            {"ordinal":0, "digest":blake3::hash(first.as_bytes()), "edit_counts":[0,0]},
            {"ordinal":1, "digest":blake3::hash(second.as_bytes()), "edit_counts":[1]}
        ])
    );
    let source = &inverse["sources"][0];
    assert_eq!(source["base"].as_array().unwrap().len(), 32);
    assert_eq!(source["first"]["binding"]["file"], json!(file));
    assert_eq!(source["aliases"][0]["binding"]["file"], json!(alias));
    let digest = written["inverse"]["plan_digest"].as_str().unwrap();
    assert_eq!(
        written["inverse"],
        json!({"output":undo, "plan_digest":blake3::hash(&saved).to_string()})
    );
    let revert = || {
        run_identedit(&[
            "apply",
            "--json",
            undo.to_str().unwrap(),
            "--expect",
            digest,
            "--save-inverse",
            redo.to_str().unwrap(),
        ])
    };
    fs::write(&check, [0xfe]).unwrap();
    let error = rejected(revert());
    assert_eq!(error["type"], "precondition_failed");
    assert!(error.get("publication").is_none());
    assert!(!redo.exists());
    assert_eq!(fs::read_to_string(&file).unwrap(), "β\r\n");

    fs::write(&check, [0xff]).unwrap();
    let preview = |path: &Path| {
        receipt(run_identedit(&[
            "preview",
            "--json",
            "--plan",
            path.to_str().unwrap(),
        ]))
    };
    let proposed = preview(&undo);
    assert_eq!(proposed["plan_digest"], digest);
    assert_eq!(
        proposed["file_effects"][0]["input_base"],
        after["files"][0]["base"]
    );
    #[cfg(any(unix, windows))]
    {
        let other = dir.path().join("other");
        fs::hard_link(&file, &other).unwrap();
        for output in [
            run_identedit(&["preview", "--json", "--plan", undo.to_str().unwrap()]),
            revert(),
        ] {
            let error = rejected(output);
            assert_eq!(error["type"], "hard_linked");
            assert_eq!(
                error["origins"],
                json!([
                    {"input":0,"pointer":"/files/0","file":file,"scope":"source"}
                ])
            );
            assert!(error.get("publication").is_none());
        }
        assert!(!redo.exists());
        assert_eq!(fs::read_to_string(&file).unwrap(), "β\r\n");
        fs::remove_file(other).unwrap();
    }
    let restored = receipt(revert());
    assert_eq!(
        effects_without_base(&restored),
        effects_without_base(&proposed)
    );
    assert_eq!(
        restored["file_effects"][0]["result_base"],
        page["files"][0]["base"]
    );
    assert_eq!(fs::read(&file).unwrap(), b"before\r\n");
    let replay = preview(&redo);
    assert_eq!(
        restored["inverse"],
        json!({"output":redo,"plan_digest":replay["plan_digest"]})
    );
    let reapplied = receipt(run_identedit(&[
        "apply",
        "--json",
        redo.to_str().unwrap(),
        "--expect",
        restored["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(reapplied["file_effects"], written["file_effects"]);
    assert!(reapplied.get("inverse").is_none());
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 4);
    assert_eq!(fs::read_to_string(file).unwrap(), "β\r\n");
    assert_eq!(fs::read(check).unwrap(), [0xff]);
}

#[test]
fn a_fresh_preview_does_not_identify_a_lost_inverse() {
    let dir = tempfile::tempdir().unwrap();
    let [file, undo, redo] = ["file", "undo", "redo"].map(|p| dir.path().join(p));
    fs::write(&file, "a").unwrap();
    let path = undo.to_str().unwrap();
    let replace = |command: &str, text: &str, output_flag: &str| {
        let page = super::read(&["--base-only", file.to_str().unwrap()]);
        receipt(run_identedit(&[
            command,
            "--json",
            file.to_str().unwrap(),
            "--base",
            page["files"][0]["base"].as_str().unwrap(),
            "--lines",
            "1",
            "--replace",
            "--text",
            text,
            output_flag,
            path,
        ]))
    };
    let written = replace("write", "b", "--save-inverse");
    let original = fs::read(&undo).unwrap();
    fs::remove_file(&undo).unwrap();
    let other = replace("plan", "c", "-o");
    let alternate = receipt(run_identedit(&["preview", "--json", "--plan", path]));
    assert_eq!(alternate["plan_digest"], other["plan_digest"]);
    assert!(alternate["diff"]["text"].as_str().unwrap().contains("+c"));
    let refuse = |digest: &Value| {
        let error = rejected(run_identedit(&[
            "apply",
            "--json",
            path,
            "--expect",
            digest.as_str().unwrap(),
            "--save-inverse",
            redo.to_str().unwrap(),
        ]));
        assert_eq!(error["type"], "invalid_request");
        assert!(error.get("publication").is_none());
        assert!(!redo.exists());
        assert_eq!(fs::read(&file).unwrap(), b"b");
    };
    refuse(&written["inverse"]["plan_digest"]);
    fs::write(&undo, original).unwrap();
    refuse(&alternate["plan_digest"]);
}

#[test]
fn a_byte_preserving_move_still_requires_the_requested_inverse() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("calls.py");
    let undo = dir.path().join("undo");
    fs::write(&file, "f()()").unwrap();
    let page = super::read(&["--list", "--kind", "argument_list", file.to_str().unwrap()]);
    let first = &page["files"][0]["nodes"][0]["reference"];
    let request = json!({"version":1,"files":[{"file":file,"base":page["files"][0]["base"],"edits":[
        {"target":{"reference":first},"op":{"type":"move","destination":0,"gap":{"boundary":"end"}}}
    ]}]}).to_string();
    let save = || {
        run_identedit_with_stdin(
            &[
                "write",
                "--json",
                "--request",
                "-",
                "--no-diff",
                "--save-inverse",
                undo.to_str().unwrap(),
            ],
            &request,
        )
    };
    let committed = receipt(save());
    assert_eq!(committed["status"], "committed");
    assert_eq!(committed["changed"], false);
    assert!(committed.get("diff").is_none());
    let before = fs::read(&undo).unwrap();
    let conflict = rejected(save());
    assert!(
        conflict["message"]
            .as_str()
            .unwrap()
            .contains("--save-inverse")
    );
    assert_eq!(
        conflict["publication"],
        json!({"output":undo,"published":false})
    );
    assert_eq!(fs::read(&undo).unwrap(), before);
    let restored = receipt(run_identedit(&[
        "apply",
        "--json",
        undo.to_str().unwrap(),
        "--expect",
        committed["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(restored["changed"], false);
    assert_eq!(restored["file_effects"], committed["file_effects"]);
    assert_eq!(fs::read(&file).unwrap(), b"f()()");
}

#[test]
fn plan_outputs_cannot_be_confused_with_stdin() {
    use std::io::Seek;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let input = dir.path().join("input");
    fs::write(&file, "a").unwrap();
    fs::write(&input, b"unread").unwrap();
    let run = |args: &[&str], stdin: &fs::File| {
        std::process::Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(dir.path())
            .args(args)
            .stdin(stdin.try_clone().unwrap())
            .output()
            .unwrap()
    };
    for args in [
        &["plan", "--request", "-", "-o", "-"][..],
        &["plan", "--request", "-", "--output=-"],
        &["write", "--request", "-", "--save-inverse", "-"],
        &[
            "apply",
            "-",
            "--expect",
            &"0".repeat(64),
            "--save-inverse=-",
        ],
        &["preview", "--plan", "-", "--save-inverse", "undo"],
        &[
            "plan",
            "--request",
            "-",
            "-o",
            "out",
            "--save-inverse",
            "undo",
        ],
    ] {
        let mut stdin = fs::File::open(&input).unwrap();
        let output = run(args, &stdin);
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
        assert_eq!(stdin.stream_position().unwrap(), 0);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    let save = |text: &str, path: &str| {
        receipt(run(
            &[
                "plan",
                "--json",
                "file",
                "--current",
                "--boundary",
                "end",
                "--insert",
                "--text",
                text,
                "-o",
                path,
            ],
            &fs::File::open(&input).unwrap(),
        ))
    };
    let other = save("c", "other");
    for args in [
        &[
            "apply",
            "--json",
            "--expect",
            &"0".repeat(64),
            "--save-inverse",
            "undo",
            "--",
            "-/",
        ][..],
        &["preview", "--json", "--plan=-/."],
        &["write", "--json", "--request=-/", "--request", "-"],
    ] {
        let mut stdin = fs::File::open(dir.path().join("other")).unwrap();
        let error = rejected(run(args, &stdin));
        assert_eq!(error["type"], "io_error", "{args:?}");
        assert_eq!(stdin.stream_position().unwrap(), 0);
        assert_eq!(fs::read(&file).unwrap(), b"a");
        assert!(!dir.path().join("undo").try_exists().unwrap());
    }
    let literal = save("b", "./-");
    let with_other = |args: &[&str]| {
        receipt(run(
            args,
            &fs::File::open(dir.path().join("other")).unwrap(),
        ))
    };
    let name = literal["output"].as_str().unwrap();
    assert_eq!(
        with_other(&["preview", "--json", "--plan", name])["plan_digest"],
        literal["plan_digest"]
    );
    assert_eq!(
        with_other(&["preview", "--json", "--plan", "-"])["plan_digest"],
        other["plan_digest"]
    );
    with_other(&[
        "apply",
        "--json",
        name,
        "--expect",
        literal["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(fs::read(&file).unwrap(), b"ab");

    fs::write(&file, "a").unwrap();
    with_other(&[
        "apply",
        "--json",
        "-",
        "--expect",
        other["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(fs::read(&file).unwrap(), b"ac");
}

#[test]
fn flag_plans_normalize_reference_spelling_but_json_preserves_request_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sample.py");
    let path = file.to_str().unwrap();
    fs::write(path, "def f(): pass\n").unwrap();
    let page = super::read(&[path, "--list", "--kind", "function_definition"]);
    let hit = &page["files"][0];
    let base = hit["base"].as_str().unwrap();
    let reference = hit["nodes"][0]["reference"].as_str().unwrap();
    let legacy_base = crate::common::legacy_base(path);
    let legacy_ref = crate::common::legacy_python_function(&legacy_base);
    let plan = |name: &str, base: &str, reference: &str| {
        let out = dir.path().join(name);
        let saved = receipt(run_identedit(&[
            "plan",
            "--json",
            path,
            "--base",
            base,
            "--ref",
            reference,
            "--delete",
            "-o",
            out.to_str().unwrap(),
        ]));
        saved["plan_digest"].clone()
    };
    let compact = plan("compact", base, reference);
    assert_eq!(plan("old-base", &legacy_base, reference), compact);
    assert_eq!(plan("old-ref", base, &legacy_ref), compact);
    assert_eq!(plan("both", &legacy_base, &legacy_ref), compact);

    let stale_base = crate::common::changed_last_digit(&legacy_base);
    let stale_ref = crate::common::changed_last_digit(&legacy_ref);
    let refused = dir.path().join("refused");
    for (guard, target, cause) in [
        (&stale_base, &stale_ref, "precondition_failed"),
        (&legacy_base, &stale_ref, "invalid_request"),
    ] {
        let error = rejected(run_identedit(&[
            "plan",
            "--json",
            path,
            "--base",
            guard,
            "--ref",
            target,
            "--delete",
            "-o",
            refused.to_str().unwrap(),
        ]));
        assert_eq!(error["type"], cause, "{error}");
        assert!(!refused.exists());
    }

    let request = json!({"version":1,"files":[{"file":path,"base":legacy_base,"edits":[
        {"target":{"reference":legacy_ref},"op":{"type":"delete"}}
    ]}]})
    .to_string();
    let out = dir.path().join("raw");
    receipt(run_identedit_with_stdin(
        &[
            "plan",
            "--json",
            "--request",
            "-",
            "-o",
            out.to_str().unwrap(),
        ],
        &request,
    ));
    let raw: Value = serde_json::from_slice(&fs::read(out).unwrap()).unwrap();
    assert_eq!(
        raw["inputs"][0]["digest"],
        json!(blake3::hash(request.as_bytes()))
    );
    let flags: Value =
        serde_json::from_slice(&fs::read(dir.path().join("compact")).unwrap()).unwrap();
    assert_eq!(raw["sources"], flags["sources"]);
}

#[test]
fn applying_a_saved_plan_checks_the_full_version_beyond_the_public_base() {
    let dir = tempfile::tempdir().unwrap();
    let [file, saved] = ["file", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, "old").unwrap();
    receipt(plan_to(&file, &saved));
    let mut artifact: Value = serde_json::from_slice(&fs::read(&saved).unwrap()).unwrap();
    let version = &mut artifact["sources"][0]["base"];
    let prefix = version.as_array().unwrap()[..4]
        .iter()
        .map(|b| format!("{:02x}", b.as_u64().unwrap()))
        .collect::<String>();
    assert_eq!(
        super::read(&["--base-only", file.to_str().unwrap()])["files"][0]["base"],
        prefix
    );
    version[31] = json!(version[31].as_u64().unwrap() ^ 1);
    let bytes = artifact.to_string();
    let digest = blake3::hash(bytes.as_bytes()).to_string();
    let error = rejected(run_identedit_with_stdin(
        &["apply", "--json", "-", "--expect", &digest],
        &bytes,
    ));
    assert_eq!(error["type"], "precondition_failed", "{error}");
    assert_eq!(fs::read(&file).unwrap(), b"old");
}

#[test]
fn pinned_digest_is_compared_before_locking_targets() {
    let dir = tempfile::tempdir().unwrap();
    let [file, saved] = ["file", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, "old").unwrap();
    let planned = receipt(plan_to(&file, &saved));
    let digest = planned["plan_digest"].as_str().unwrap();
    assert_eq!(digest.len(), 64);
    let short = run_identedit(&["apply", saved.to_str().unwrap(), "--expect", &digest[..8]]);
    assert!(!short.status.success());
    assert_eq!(fs::read(&file).unwrap(), b"old");
    let apply = || {
        run_identedit(&[
            "apply",
            "--json",
            saved.to_str().unwrap(),
            "--expect",
            digest,
        ])
    };
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    let busy = rejected(apply());
    assert_eq!(busy["type"], "resource_busy");
    assert_eq!(
        busy["origins"],
        json!([{"input":0,"pointer":"/files/0","file":file,"scope":"source"}])
    );
    assert!(busy.get("suggestion").is_none());
    let bytes = fs::read_to_string(&saved).unwrap();
    fs::write(&saved, format!("{bytes} ")).unwrap();
    let mismatch = rejected(apply());
    assert_eq!(mismatch["type"], "invalid_request");
    assert!(mismatch.get("origins").is_none());
    assert!(mismatch.get("file").is_none());
    let message = mismatch["message"].as_str().unwrap();
    assert!(
        message.contains("--expect") && message.contains(&json!(saved).to_string()),
        "{message}"
    );
    let actual = blake3::hash(&fs::read(&saved).unwrap()).to_string();
    for token in [digest, &actual] {
        assert!(!mismatch.to_string().contains(&token[..12]));
    }
    let text = super::common::text_failure(run_identedit_with_stdin(
        &["preview", "--diff", "--plan", "-", "--expect", digest],
        "not a plan",
    ));
    assert!(
        text.contains("stdin") && text.contains("--expect") && text.contains("review"),
        "{text}"
    );
    assert!(!text.contains(digest));
    // A concurrently spawned process can still hold a copy of the handle.
    fs2::FileExt::unlock(&lock).unwrap();
    drop(lock);
    assert_eq!(fs::read(&file).unwrap(), b"old");
    // Review the changed bytes and explicitly authorize their new digest.
    let reviewed = receipt(run_identedit(&[
        "preview",
        "--json",
        "--plan",
        saved.to_str().unwrap(),
    ]));
    receipt(run_identedit(&[
        "apply",
        "--json",
        saved.to_str().unwrap(),
        "--expect",
        reviewed["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read(file).unwrap(), b"old!");
}

#[test]
fn saved_commands_reject_legacy_changesets_and_unbound_requests() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "original").unwrap();
    let legacy = json!({"files":[{
        "file":file, "expected_file_hash":super::common::hash_text("original"), "operations":[]
    }]});
    let request = json!({"version":1,"files":[{"file":file,"base":"current","edits":[]}]});
    for input in [legacy, request] {
        let digest = blake3::hash(input.to_string().as_bytes()).to_string();
        for args in [
            &["preview", "--json", "--plan", "-"][..],
            &["apply", "--json", "-", "--expect", &digest],
        ] {
            let error = rejected(run_identedit_with_stdin(args, &input.to_string()));
            assert_eq!(error["type"], "invalid_request");
        }
    }
    assert_eq!(fs::read(file).unwrap(), b"original");
}

#[test]
fn preview_views_describe_the_same_plan_bytes_without_writing() {
    let dir = tempfile::tempdir().unwrap();
    let [file, saved] = ["file", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, "first\n").unwrap();
    let published = receipt(plan_to(&file, &saved));
    let name = saved.to_str().unwrap();
    let preview =
        |flags: &[&str]| run_identedit(&[&["preview", "--plan", name][..], flags].concat());

    let mut json = receipt(preview(&["--json"]));
    assert_eq!(json["plan_digest"], published["plan_digest"]);
    let diff = json.as_object_mut().unwrap().remove("diff").unwrap();
    assert!(diff.get("file_moves").is_none());
    let text = diff["text"].as_str().unwrap();
    assert!(text.contains("\n+!\n"), "{text}");
    let plain = preview(&["--diff", "--color", "never"]);
    assert!(plain.status.success(), "{plain:?}");
    assert_eq!(plain.stdout, text.as_bytes());
    assert_eq!(receipt(preview(&["--json", "--no-diff"])), json);

    let input = format!("{}\n", fs::read_to_string(&saved).unwrap());
    json["plan_digest"] = json!(blake3::hash(input.as_bytes()).to_string());
    assert_eq!(
        receipt(run_identedit_with_stdin(
            &["preview", "--json", "--plan", "-", "--no-diff"],
            &input
        )),
        json
    );
    let target = file.to_str().unwrap();
    let edit = [
        target,
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
        "!",
    ];
    let other = dir.path().join("other.plan");
    let plan = [
        &["plan", "--no-diff", "-o", other.to_str().unwrap()][..],
        &edit,
    ]
    .concat();
    let written = [&["write"][..], &edit].concat();
    let usage = |output: Output| {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    };
    usage(preview(&["--diff", "--no-diff"]));
    usage(preview(&["--color", "always"]));
    usage(run_identedit(&plan));
    for flags in [&["--diff"][..], &["--color", "never"]] {
        usage(run_identedit(&[&written, flags].concat()));
        usage(run_identedit(
            &[
                &[
                    "apply",
                    name,
                    "--expect",
                    published["plan_digest"].as_str().unwrap(),
                ][..],
                flags,
            ]
            .concat(),
        ));
    }
    assert!(!other.exists());
    assert_eq!(fs::read(file).unwrap(), b"first\n");
}

#[test]
fn moving_identical_lines_or_crossing_files_reports_the_net_bytes_in_every_view() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, check, request] = ["a", "b", "check", "request"].map(|name| dir.path().join(name));
    let reset = || {
        fs::write(&a, "x\nx\nx\n").unwrap();
        fs::write(&b, "z\n").unwrap();
    };
    reset();
    fs::write(&check, [0xff]).unwrap();
    let base = &super::read(&["--base-only", a.to_str().unwrap()])["files"][0]["base"];
    let request = request.to_str().unwrap();
    let written = ["write", "--json", "--request", request];
    for cross in [false, true] {
        let saved = dir.path().join(if cross { "cross" } else { "same" });
        let name = saved.to_str().unwrap();
        fs::write(
            request,
            json!({"version":1,"files":[
                {"file":a,"base":base,"edits":[{"target":{"lines":[1,1]},"op":{
                    "type":"move","destination":usize::from(cross),"gap":{"boundary":"end"}
                }}]},
                {"file":b,"base":"current","edits":[]},
                {"file":check,"base":"current","edits":[]}
            ]})
            .to_string(),
        )
        .unwrap();
        receipt(run_identedit(&[
            "plan",
            "--json",
            "--request",
            request,
            "-o",
            name,
        ]));
        let preview = ["preview", "--json", "--plan", name];
        let checked = receipt(run_identedit(&preview));
        let plain = run_identedit(&["preview", "--plan", name, "--diff", "--color", "never"]);
        assert!(plain.status.success());
        assert_eq!(plain.stdout.is_empty(), !cross);
        assert_eq!(
            plain.stdout,
            checked["diff"]["text"].as_str().unwrap().as_bytes()
        );
        assert!(checked["diff"].get("file_moves").is_none());
        let (left, right) = if cross {
            ("different_bytes", "different_bytes")
        } else {
            ("same_bytes", "check_only")
        };
        assert_eq!(
            effects_without_base(&checked),
            json!([
                {"file":a,"effect":left,"scope":"out_of_scope"},
                {"file":b,"effect":right,"scope":"out_of_scope"},
                {"file":check,"effect":"check_only","scope":"out_of_scope"}
            ])
        );
        assert_eq!(checked["checked_files"], 3);
        assert_eq!(checked["would_change"], cross);
        assert_eq!(checked["change_count"], if cross { 2 } else { 0 });
        let apply = [
            "apply",
            "--json",
            name,
            "--expect",
            checked["plan_digest"].as_str().unwrap(),
        ];
        let commit = |args: &[&str]| {
            let result = receipt(run_identedit(args));
            assert_eq!(
                fs::read_to_string(&a).unwrap(),
                if cross { "x\nx\n" } else { "x\nx\nx\n" }
            );
            assert_eq!(
                fs::read_to_string(&b).unwrap(),
                if cross { "z\nx\n" } else { "z\n" }
            );
            assert_eq!(fs::read(&check).unwrap(), [0xff]);
            reset();
            result
        };
        for args in [&written[..], &apply[..]] {
            let mut committed = commit(args);
            assert_eq!(committed["status"], "committed");
            assert_eq!(committed["changed"], cross);
            assert_eq!(
                effects_without_base(&committed),
                effects_without_base(&checked)
            );
            for field in ["checked_files", "change_count", "diff"] {
                assert_eq!(committed[field], checked[field]);
            }
            committed.as_object_mut().unwrap().remove("diff").unwrap();
            assert_eq!(commit(&[args, &["--no-diff"]].concat()), committed);
        }
    }
}

#[test]
fn a_stale_entry_and_a_stale_group_have_different_representatives() {
    let dir = tempfile::tempdir().unwrap();
    let [file, alias, checks, plan] =
        ["a", "./a", "checks", "saved"].map(|name| dir.path().join(name));
    fs::write(&file, "old").unwrap();
    let base = &super::read(&["--base-only", file.to_str().unwrap()])["files"][0]["base"];
    fs::write(
        &checks,
        json!({"version":1,"files":[{"file":alias,"base":"current","edits":[]}]}).to_string(),
    )
    .unwrap();
    let edit = json!({"version":1,"files":[{"file":file,"base":base,"edits":[
        {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
    ]}]})
    .to_string();
    let run = |command, flags: &[&str]| {
        let args = [
            command,
            "--json",
            "--request",
            checks.to_str().unwrap(),
            "--request",
            "-",
        ];
        run_identedit_with_stdin(&[&args[..], flags].concat(), &edit)
    };
    let name = plan.to_str().unwrap();
    receipt(run("plan", &["-o", name]));
    let preview = receipt(run_identedit(&["preview", "--json", "--plan", name]));
    assert_eq!(
        preview["file_effects"],
        json!([{"file":alias,"effect":"different_bytes","scope":"out_of_scope","input_base":base}])
    );
    let diff = preview["diff"]["text"].as_str().unwrap();
    assert!(diff.contains(alias.to_str().unwrap()), "{diff}");
    fs::write(&file, "old!").unwrap();
    let entry = rejected(run("write", &[]));
    let source = rejected(run_identedit(&[
        "apply",
        "--json",
        name,
        "--expect",
        preview["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(entry["type"], "precondition_failed");
    assert_eq!(source["type"], entry["type"]);
    for failure in [&entry, &source] {
        assert!(failure.get("file").is_none());
        assert!(failure.get("base").is_none());
        assert!(!failure.to_string().contains(base.as_str().unwrap()));
        assert!(
            failure["message"]
                .as_str()
                .unwrap()
                .contains("confirm the target")
        );
    }
    assert_eq!(
        entry["origins"],
        json!([{"input":1,"pointer":"/files/0","file":file,"scope":"entry"}])
    );
    assert_eq!(
        source["origins"],
        json!([{"input":0,"pointer":"/files/0","file":alias,"scope":"source"}])
    );
    assert!(entry.get("matches_proposed").is_none());
    assert_eq!(source["matches_proposed"], true);
    assert_eq!(fs::read(file).unwrap(), b"old!");
}

#[test]
fn stale_text_is_rejected_even_if_the_proposal_is_already_present() {
    let dir = tempfile::tempdir().unwrap();
    let [file, saved] = ["file", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, []).unwrap();
    let planned = plan_to(&file, &saved);
    assert!(planned.status.success(), "{planned:?}");
    let preview = || run_identedit(&["preview", "--json", "--plan", saved.to_str().unwrap()]);

    for current in [b"!", b"\xff"] {
        fs::write(&file, current).unwrap();
        let error = rejected(preview());
        assert_eq!(error["type"], "precondition_failed");
        assert_eq!(error["matches_proposed"], current == b"!");
        let message = error["message"].as_str().unwrap();
        assert!(
            message.contains("matches_proposed") && message.contains("--expect"),
            "{message}"
        );
        assert_eq!(fs::read(&file).unwrap(), current);
    }
    fs::remove_file(&file).unwrap();
    assert!(rejected(preview()).get("matches_proposed").is_none());
    assert!(!file.try_exists().unwrap());
}

#[test]
fn saved_noop_checks_the_original_working_directory_only_for_relative_operands() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|p| dir.path().join(p));
    for folder in [&a, &b] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("file"), "same").unwrap();
    }
    let run = |cwd: &Path, args: &[&str]| {
        std::process::Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(cwd)
            .args(args)
            .output()
            .unwrap()
    };
    let absolute = a.join("file");
    let absolute = absolute.to_str().unwrap();
    let observed = super::read(&["--base-only", absolute]);
    let base = observed["files"][0]["base"].as_str().unwrap();
    for (operand, name) in [("file", "relative"), (absolute, "absolute")] {
        let saved = dir.path().join(name);
        let path = saved.to_str().unwrap();
        receipt(run(
            &a,
            &[
                "plan",
                "--json",
                operand,
                "--base",
                base,
                "--lines",
                "1",
                "--replace",
                "--text",
                "same",
                "-o",
                path,
            ],
        ));
        let args = ["preview", "--json", "--plan", path];
        let preview = receipt(run(&a, &args));
        assert_eq!(preview["would_change"], false);
        assert_eq!(preview["diff"]["text"], "");
        let committed = receipt(run(
            &a,
            &[
                "apply",
                "--json",
                path,
                "--expect",
                preview["plan_digest"].as_str().unwrap(),
            ],
        ));
        assert_eq!(committed["status"], "committed");
        assert_eq!(committed["changed"], false);
        assert_eq!(committed["change_count"], 0);
        assert_eq!(preview["file_effects"][0]["input_base"], base);
        assert_eq!(committed["file_effects"][0]["result_base"], base);
        let elsewhere = run(&b, &args);
        if operand == "file" {
            assert_eq!(
                rejected(run(
                    &b,
                    &[
                        "apply",
                        "--json",
                        path,
                        "--expect",
                        preview["plan_digest"].as_str().unwrap()
                    ]
                ))["type"],
                "path_changed"
            );
            let error = rejected(elsewhere);
            assert_eq!(error["type"], "path_changed");
            assert_eq!(
                error["origins"],
                json!([{"input":0,"pointer":"/files/0","file":operand,"scope":"entry"}])
            );
            assert!(error.get("matches_proposed").is_none());
        } else {
            assert_eq!(receipt(elsewhere), preview);
        }
    }
}

fn plan_to(file: &Path, output: &Path) -> Output {
    save_append(file, output, "plan", "-o")
}

fn write_with_inverse(file: &Path, output: &Path) -> Output {
    save_append(file, output, "write", "--save-inverse")
}

fn save_append(file: &Path, output: &Path, command: &str, option: &str) -> Output {
    run_identedit(&[
        command,
        "--json",
        file.to_str().unwrap(),
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
        "!",
        option,
        output.to_str().unwrap(),
    ])
}

#[test]
fn output_must_be_a_new_file_and_never_a_target() {
    let dir = tempfile::tempdir().unwrap();
    let [file, empty, saved] = ["file", "empty", ".saved"].map(|p| dir.path().join(p));
    fs::write(&file, "original").unwrap();
    fs::write(&empty, []).unwrap();
    let success = plan_to(&file, &saved);
    assert!(success.status.success(), "{success:?}");
    let original = fs::read(&saved).unwrap();
    fs::write(&file, "modified").unwrap();

    let invalid = dir.path().join("missing").join(".");
    for path in [&file, &empty, &saved, &invalid] {
        for (result, option) in [
            (plan_to(&file, path), "--output"),
            (write_with_inverse(&file, path), "--save-inverse"),
        ] {
            let error = rejected(result);
            assert!(
                error["message"].as_str().unwrap().contains(option),
                "{error}"
            );
            assert_eq!(
                error["publication"],
                json!({"output":path,"published":false})
            );
        }
    }
    assert_eq!(fs::read(&file).unwrap(), b"modified");
    assert_eq!(fs::read(&empty).unwrap(), b"");
    assert_eq!(fs::read(&saved).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);

    let usage = run_identedit(&["plan", "--request", "-"]);
    assert!(!usage.status.success());
    assert!(usage.stdout.is_empty());
    assert!(!usage.stderr.is_empty());
}

#[cfg(unix)]
#[test]
fn a_failed_directory_sync_reports_the_plan_already_published() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "original").unwrap();
    let parent = dir.path().join("plans");
    fs::create_dir(&parent).unwrap();
    let output = parent.join("plan");
    let permissions = fs::metadata(&parent).unwrap().permissions();
    // Allow creating and renaming entries, but not opening the directory to sync it.
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).unwrap();
    let can_open = fs::File::open(&parent).is_ok();
    let result = plan_to(&file, &output);
    let undo = parent.join("undo");
    let written = write_with_inverse(&file, &undo);
    fs::set_permissions(&parent, permissions).unwrap();

    for (path, result) in [(&output, result), (&undo, written)] {
        if can_open {
            // Privileged processes can still sync the directory.
            assert!(result.status.success(), "{result:?}");
        } else {
            let error = rejected(result);
            assert_eq!(error["type"], "io_error");
            assert_eq!(
                error["publication"],
                json!({"output":path,"published":true})
            );
        }
    }
    assert_eq!(fs::read_dir(parent).unwrap().count(), 2);
    for (path, text) in [(output, "!"), (undo, "")] {
        let saved: Value = serde_json::from_slice(&fs::read(path).unwrap()).unwrap();
        assert_eq!(
            saved["sources"][0]["action"]["text"]["splices"][0]["replacement"],
            text
        );
    }
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        if can_open { "original!" } else { "original" }
    );
}

#[cfg(unix)]
#[test]
fn dangling_output_is_neither_replaced_nor_followed() {
    let dir = tempfile::tempdir().unwrap();
    let [file, link, missing] = ["file", "link", "missing"].map(|p| dir.path().join(p));
    fs::write(&file, "original").unwrap();
    std::os::unix::fs::symlink(&missing, &link).unwrap();
    for result in [plan_to(&file, &link), write_with_inverse(&file, &link)] {
        assert_eq!(rejected(result)["publication"]["published"], false);
    }
    assert_eq!(fs::read_link(link).unwrap(), missing);
    assert!(!missing.try_exists().unwrap());
    assert_eq!(fs::read(file).unwrap(), b"original");
}

#[cfg(target_os = "macos")]
#[test]
fn an_inherited_acl_cannot_override_the_plan_mode() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let output = dir.path().join("plan");
    fs::write(&file, "original").unwrap();
    let status = std::process::Command::new("/bin/chmod")
        .args(["+a", "everyone deny read,file_inherit,only_inherit"])
        .arg(dir.path())
        .status()
        .unwrap();
    assert!(status.success());
    let result = plan_to(&file, &output);
    assert!(result.status.success(), "{result:?}");
    assert!(!fs::read(output).unwrap().is_empty());
}

#[cfg(any(unix, windows))]
mod native_names {
    use super::*;
    use std::ffi::OsString;
    use std::process::Command;

    fn name() -> (OsString, Value) {
        #[cfg(target_os = "linux")]
        {
            use std::os::unix::ffi::OsStringExt;
            (
                OsString::from_vec(b"\xff.py".to_vec()),
                json!({"Unix":[255,46,112,121]}),
            )
        }
        // APFS cannot store invalid UTF-8. A tab exercises the same diff refusal.
        #[cfg(all(unix, not(target_os = "linux")))]
        {
            ("a\tb.py".into(), json!("a\tb.py"))
        }
        #[cfg(windows)]
        {
            use std::os::windows::ffi::OsStringExt;
            (
                OsString::from_wide(&[0xd800, 46, 112, 121]),
                json!({"Windows":[55296,46,112,121]}),
            )
        }
    }

    fn cli(root: &Path, command: &str) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_identedit"));
        cmd.current_dir(root).arg(command);
        cmd
    }

    #[test]
    fn invalid_request_paths_precede_binding_and_publication() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let tag = if cfg!(windows) { "Windows" } else { "Unix" };
        for bad in [r#""f\u0000""#, r#"{"TAG":[97],"TAG":[98]}"#] {
            let request = r#"{"version":1,"files":[
                {"file":"missing","base":"current","edits":[]},
                {"file":BAD,"base":"current","edits":[]}
            ]}"#
            .replace("BAD", &bad.replace("TAG", tag));
            fs::write(root.join("request"), request).unwrap();
            let error = rejected(
                cli(root, "plan")
                    .arg("--json")
                    .args(["--request", "request", "-o", "plan"])
                    .output()
                    .unwrap(),
            );
            assert_eq!(error["type"], "invalid_request");
            assert_eq!(error["origins"], json!([{"input":0,"pointer":"/files/1"}]));
            assert!(!root.join("plan").try_exists().unwrap());
        }
    }

    #[test]
    fn a_v1_string_operand_can_have_a_native_parent_and_plan_name() {
        let dir = tempfile::tempdir().unwrap();
        let (name, wire) = name();
        let root = dir.path().join(&name);
        fs::create_dir(&root).unwrap();
        fs::write(root.join("f"), "original").unwrap();
        let planned = receipt(
            cli(&root, "plan")
                .arg("--json")
                .args([
                    "f",
                    "--current",
                    "--boundary",
                    "end",
                    "--insert",
                    "--text",
                    "!",
                    "-o",
                ])
                .arg(&name)
                .output()
                .unwrap(),
        );
        assert_eq!(planned["output"], wire);
        let path = root.join(&name);
        let mut bytes = fs::read(&path).unwrap();
        let plan: Value = serde_json::from_slice(&bytes).unwrap();
        let binding = &plan["sources"][0]["first"]["binding"];
        assert_eq!(binding["file"], "f");
        assert!(binding["resolved"].is_object() && binding["cwd"].is_object());
        bytes.push(b'\n');
        fs::write(&path, &bytes).unwrap();
        let checked = receipt(
            cli(&root, "preview")
                .arg("--json")
                .arg("--plan")
                .arg(&name)
                .output()
                .unwrap(),
        );
        assert_eq!(checked["plan_digest"], blake3::hash(&bytes).to_string());
        assert!(
            checked["diff"]["text"]
                .as_str()
                .unwrap()
                .contains("--- f\t\n")
        );
    }

    #[test]
    fn parent_traversal_is_valid_in_operands_but_a_directory_suffix_is_not() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::create_dir(root.join("sub")).unwrap();
        fs::write(root.join("f"), "original").unwrap();
        let save = |file: &str| {
            cli(root, "plan")
                .arg("--json")
                .args([
                    file,
                    "--current",
                    "--boundary",
                    "end",
                    "--insert",
                    "--text",
                    "!",
                    "-o",
                    "plan",
                ])
                .output()
                .unwrap()
        };
        for file in ["f/", "f/."] {
            assert_eq!(rejected(save(file))["type"], "invalid_request");
            assert!(!root.join("plan").try_exists().unwrap());
        }
        receipt(save("sub/../f"));
        let preview = receipt(
            cli(root, "preview")
                .arg("--json")
                .args(["--plan", "plan"])
                .output()
                .unwrap(),
        );
        assert_eq!(preview["file_effects"][0]["file"], "sub/../f");
        assert_eq!(fs::read(root.join("f")).unwrap(), b"original");
    }

    #[cfg(windows)]
    #[test]
    fn ordinary_and_verbatim_operands_cannot_switch_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let verbatim = root.canonicalize().unwrap();
        fs::write(root.join("report"), "plain").unwrap();
        let write = |path: &Path| {
            let mut cmd = cli(root, "write");
            cmd.arg("--json");
            cmd.arg(path).args([
                "--current",
                "--boundary",
                "end",
                "--insert",
                "--text",
                "!",
                "--no-diff",
            ]);
            cmd
        };
        for leaf in ["report.", "report "] {
            let literal = verbatim.join(leaf);
            fs::write(&literal, "literal").unwrap();
            let ordinary = Path::new(leaf);
            let read = cli(root, "read")
                .arg(ordinary)
                .arg("--json")
                .output()
                .unwrap();
            assert_eq!(
                crate::common::failure(read)["error"]["type"],
                "invalid_request"
            );
            let rejected_write = write(ordinary)
                .args(["--save-inverse", "undo"])
                .output()
                .unwrap();
            assert_eq!(rejected(rejected_write)["type"], "invalid_request");
            assert!(!root.join("undo").try_exists().unwrap());
            assert_eq!(fs::read(&literal).unwrap(), b"literal");
            let committed = receipt(write(&literal).output().unwrap());
            assert_eq!(committed["file_effects"][0]["file"], json!(literal));
            assert_eq!(fs::read(&literal).unwrap(), b"literal!");
            assert_eq!(fs::read(root.join("report")).unwrap(), b"plain");
        }
        let output = root.join("new.");
        let error = rejected(plan_to(&root.join("report"), &output));
        assert_eq!(error["publication"]["published"], false);
        assert!(!verbatim.join("new.").try_exists().unwrap());
        assert!(!root.join("new").try_exists().unwrap());
    }

    #[test]
    fn saved_bindings_are_validated_before_looking_up_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        fs::write(root.join("f"), "original").unwrap();
        let request = json!({"version":1,"files":[
            {"file":std::ffi::OsStr::new("./f"),"base":"current","edits":[]}
        ]});
        fs::write(root.join("request"), request.to_string()).unwrap();
        receipt(
            cli(root, "plan")
                .arg("--json")
                .args(["--request", "request", "-o", "plan"])
                .output()
                .unwrap(),
        );
        let saved: Value = serde_json::from_slice(&fs::read(root.join("plan")).unwrap()).unwrap();
        let binding = &saved["sources"][0]["first"]["binding"];
        assert_eq!(binding["file"], "./f");
        fs::remove_file(root.join("f")).unwrap();

        let tag = if cfg!(windows) { "Windows" } else { "Unix" };
        let foreign = if cfg!(windows) {
            json!({"Unix":[97]})
        } else {
            json!({"Windows":[97]})
        };
        let recorded = |tail: &str| {
            let mut path = root.as_os_str().to_owned();
            path.push(std::path::MAIN_SEPARATOR_STR);
            path.push(tail.replace('/', std::path::MAIN_SEPARATOR_STR));
            json!(path)
        };
        let mut invalid_paths = vec![
            ("file", json!("f/")),
            ("file", json!("f/.")),
            ("resolved", recorded("f/")),
            ("resolved", recorded("f/.")),
            ("resolved", recorded("sub/../f")),
            ("cwd", recorded("sub/.")),
        ];
        for field in ["file", "resolved", "cwd"] {
            let nul = if field == "file" {
                json!("a\0/f")
            } else {
                let mut path = binding[field].clone();
                let units = path[tag].as_array_mut().unwrap();
                units.insert(units.len() - 2, json!(0));
                path
            };
            invalid_paths.extend([(field, nul), (field, foreign.clone())]);
        }
        for (field, bad) in invalid_paths {
            let mut invalid = saved.clone();
            invalid["sources"][0]["first"]["binding"][field] = bad;
            let bytes = serde_json::to_vec(&invalid).unwrap();
            fs::write(root.join("plan"), &bytes).unwrap();
            let error = rejected(
                cli(root, "apply")
                    .arg("--json")
                    .args([
                        "plan",
                        "--expect",
                        &blake3::hash(&bytes).to_string(),
                        "--save-inverse",
                        "undo",
                    ])
                    .output()
                    .unwrap(),
            );
            assert_eq!(error["type"], "invalid_request", "{field}: {error}");
            assert!(!root.join("undo").try_exists().unwrap());
        }
    }

    #[test]
    fn flag_edits_and_notices_do_not_need_a_diff_header_for_the_name() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (file, wire) = name();
        let target = root.join(&file);
        fs::write(&target, "def bad():\n\ndef ok(): pass\n").unwrap();
        let preview = cli(root, "preview")
            .arg(&file)
            .args([
                "--current",
                "--kind",
                "function_definition",
                "--name",
                "ok",
                "--replace",
                "--text",
                "def ok(): pass",
                "--diff",
            ])
            .output()
            .unwrap();
        assert!(preview.status.success(), "{preview:?}");
        assert!(preview.stdout.is_empty());
        assert_eq!(
            String::from_utf8(preview.stderr).unwrap(),
            format!("diagnostic: {wire} total=1 first=empty_block\n")
        );

        let written = receipt(
            cli(root, "write")
                .arg("--json")
                .arg(&file)
                .args([
                    "--current",
                    "--boundary",
                    "end",
                    "--insert",
                    "--text",
                    "# done",
                    "--no-diff",
                ])
                .output()
                .unwrap(),
        );
        assert_eq!(written["file_effects"][0]["file"], wire);
        assert_eq!(
            fs::read(target).unwrap(),
            b"def bad():\n\ndef ok(): pass\n# done"
        );
    }

    #[test]
    fn mixed_read_hands_exact_paths_to_a_plan_and_its_inverse() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (file, wire) = name();
        let target = root.join(&file);
        let sibling = root.join("�.py");
        fs::write(&target, "old\n").unwrap();
        fs::write(&sibling, "untouched").unwrap();
        let mut files = receipt(
            cli(root, "read")
                .args(["--json", "--base-only", "�.py"])
                .arg(&file)
                .output()
                .unwrap(),
        )["files"]
            .take();
        assert_eq!(files[0]["file"], "�.py");
        assert_eq!(files[1]["file"], wire);
        files[0]["edits"] = json!([]);
        files[1]["edits"] =
            json!([{"target":{"lines":[1,1]},"op":{"type":"replace","text":"new"}}]);
        fs::write(
            root.join("request"),
            json!({"version":1,"files":files}).to_string(),
        )
        .unwrap();

        let planned = receipt(
            cli(root, "plan")
                .arg("--json")
                .args(["--request", "request", "-o", "forward"])
                .output()
                .unwrap(),
        );
        fs::remove_file(root.join("request")).unwrap();
        let text = crate::common::text_success(
            cli(root, "preview")
                .args(["--plan", "forward", "--no-diff"])
                .output()
                .unwrap(),
        );
        assert!(text.contains(&format!("would change {wire}")), "{text}");
        let preview = receipt(
            cli(root, "preview")
                .arg("--json")
                .args(["--plan", "forward", "--no-diff"])
                .output()
                .unwrap(),
        );
        assert_eq!(preview["plan_digest"], planned["plan_digest"]);
        assert!(
            preview["file_effects"]
                .as_array()
                .unwrap()
                .iter()
                .any(|row| row["file"] == wire && row["effect"] == "different_bytes")
        );

        let apply = || {
            let mut cmd = cli(root, "apply");
            cmd.arg("--json");
            cmd.args([
                "forward",
                "--expect",
                preview["plan_digest"].as_str().unwrap(),
                "--save-inverse",
                "undo",
            ]);
            cmd
        };
        let error = rejected(apply().output().unwrap());
        assert_eq!(error["type"], "invalid_request");
        assert_eq!(error["origins"][0]["file"], wire);
        assert!(!root.join("undo").try_exists().unwrap());
        assert_eq!(fs::read(&target).unwrap(), b"old\n");
        assert_eq!(fs::read(&sibling).unwrap(), b"untouched");

        let written = receipt(apply().arg("--no-diff").output().unwrap());
        assert_eq!(
            effects_without_base(&written),
            effects_without_base(&preview)
        );
        assert_eq!(fs::read(&target).unwrap(), b"new\n");
        let restored = receipt(
            cli(root, "apply")
                .arg("--json")
                .args([
                    "undo",
                    "--expect",
                    written["inverse"]["plan_digest"].as_str().unwrap(),
                    "--no-diff",
                ])
                .output()
                .unwrap(),
        );
        assert_eq!(
            effects_without_base(&restored),
            effects_without_base(&preview)
        );
        assert_eq!(fs::read(target).unwrap(), b"old\n");
        assert_eq!(fs::read(sibling).unwrap(), b"untouched");
    }

    #[test]
    fn read_candidates_and_bare_hunks_keep_the_operand_and_base() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let (file, wire) = name();
        fs::write(root.join(&file), "def f(): pass\ndef f(): pass\n").unwrap();
        let lookup = cli(root, "read")
            .arg(&file)
            .args(["--json", "--kind", "function_definition", "--name", "f"])
            .output()
            .unwrap();
        let error = &crate::common::failure(lookup)["error"];
        assert_eq!(error["type"], "ambiguous_target");
        assert_eq!(error["file"], wire);
        assert_eq!(error["candidates"].as_array().unwrap().len(), 2);
        assert!(error["base"].is_string());
        let message = crate::common::text_failure(
            cli(root, "read")
                .arg(&file)
                .args(["--kind", "function_definition", "--name", "f"])
                .output()
                .unwrap(),
        );
        assert!(message.contains(&wire.to_string()));
        assert!(message.contains(error["base"].as_str().unwrap()));

        fs::write(
            root.join("diff"),
            "@@ -1 +1 @@\n-def f(): pass\n+def g(): pass\n",
        )
        .unwrap();
        let found = receipt(
            cli(root, "read")
                .args(["--json", "--from-diff", "diff"])
                .arg(&file)
                .output()
                .unwrap(),
        );
        let hit = &found["files"][0];
        assert_eq!(hit["file"], wire);
        assert_eq!(hit["base"], error["base"]);
        assert_eq!(hit["changes"][0]["candidates"].as_array().unwrap().len(), 2);

        let text = cli(root, "read")
            .arg(&file)
            .arg("--base-only")
            .output()
            .unwrap();
        assert!(text.status.success(), "{text:?}");
        assert_eq!(
            String::from_utf8(text.stdout).unwrap(),
            format!("# {wire} base={}\n", error["base"].as_str().unwrap())
        );
    }
}

#[cfg(windows)]
#[test]
fn alternate_streams_are_neither_targets_nor_plan_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let stream = dir.path().join("file:plan");
    fs::write(&file, "original").unwrap();
    let read = run_identedit(&["read", "--json", stream.to_str().unwrap()]);
    assert_eq!(
        crate::common::failure(read)["error"]["type"],
        "invalid_request"
    );
    let error = rejected(plan_to(&file, &stream));
    assert_eq!(error["publication"]["published"], false);
    assert!(fs::read(stream).is_err());
    assert_eq!(fs::read(file).unwrap(), b"original");
}

#[test]
fn an_unsupported_node_rejects_every_target_and_artifact() {
    let dir = tempfile::tempdir().unwrap();
    let [src, dst, artifact] = ["z.py", "a.txt", "plan"].map(|name| dir.path().join(name));
    let source = "def f(): pass";
    let receiver = "// old\nfunction first() {}\n";
    fs::write(&src, source).unwrap();
    fs::write(&dst, receiver).unwrap();
    let saved = artifact.to_str().unwrap();
    let base = &super::read(&["--base-only", dst.to_str().unwrap()])["files"][0]["base"];
    let line = json!({"target":{"lines":[1,1]},"op":{"type":"replace","text":"// new"}});
    let deletion = json!({"target":{"selector":{"kind":"function_definition","name":"first"}},"op":{"type":"delete"}});
    let movement = |gap: Value| {
        json!({"target":{"selector":{"kind":"function_definition","name":"f"}},
        "op":{"type":"move","destination":1,"gap":gap}})
    };
    for (outgoing, local) in [
        (
            json!({"target":{"boundary":"start"},"op":{"type":"insert","text":"!"}}),
            vec![deletion.clone()],
        ),
        (
            movement(json!({"before":deletion["target"]})),
            vec![line.clone()],
        ),
        (movement(json!({"boundary":"end"})), vec![deletion]),
    ] {
        let request = json!({"version":1,"files":[
            {"file":src,"base":"current","edits":[outgoing]},
            {"file":dst,"base":base,"edits":local},
        ]})
        .to_string();
        for args in [
            &["plan", "--json", "--request", "-", "-o", saved][..],
            &["write", "--json", "--request", "-", "--save-inverse", saved],
            &["preview", "--json", "--request", "-"],
        ] {
            let error = rejected(run_identedit_with_stdin(args, &request));
            assert_eq!(error["type"], "no_provider", "{error}");
            assert_eq!(error["origins"][0]["file"], json!(dst));
            assert!(error.get("publication").is_none());
            assert!(!artifact.exists());
            assert_eq!(fs::read_to_string(&src).unwrap(), source);
            assert_eq!(fs::read_to_string(&dst).unwrap(), receiver);
        }
    }

    let request = json!({"version":1,"files":[
        {"file":src,"base":"current","edits":[movement(json!({"after":{"lines":[2,2]}}))]},
        {"file":dst,"base":base,"edits":[line]},
    ]});
    let committed = receipt(run_identedit_with_stdin(
        &["write", "--json", "--request", "-", "--save-inverse", saved],
        &request.to_string(),
    ));
    assert_eq!(committed["status"], "committed");
    let row = &committed["file_effects"][0];
    assert_eq!(row["file"], json!(dst));
    assert_eq!(row["diagnostics"]["reason"], "unsupported_provider");
    assert_eq!(fs::read(&src).unwrap(), b"");
    assert_eq!(
        fs::read_to_string(&dst).unwrap(),
        format!("// new\nfunction first() {{}}\n{source}")
    );

    let restored = receipt(run_identedit(&[
        "apply",
        "--json",
        saved,
        "--expect",
        committed["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(
        restored["file_effects"][0]["diagnostics"],
        row["diagnostics"]
    );
    assert_eq!(fs::read_to_string(src).unwrap(), source);
    assert_eq!(fs::read_to_string(dst).unwrap(), receiver);
}
