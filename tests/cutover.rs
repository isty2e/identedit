mod common;

use common::{
    failure, read_file, run_identedit as run, run_identedit_with_stdin as stdin, success,
};
use serde_json::{Value, json};
use std::fs::{self, File};
use std::io::Seek;
use std::process::{Command, Stdio};

#[cfg(unix)]
#[test]
fn missing_operands_survive_the_io_error_without_lossy_conversion() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    for (name, expected) in [
        (&b"\xfe"[..], r#"{"Unix":[254]}"#),
        (&b"\xff"[..], r#"{"Unix":[255]}"#),
        ("�".as_bytes(), r#""�""#),
    ] {
        for args in [
            &["read", "--json"][..],
            &[
                "preview",
                "--json",
                "--current",
                "--boundary",
                "end",
                "--insert",
                "--text",
                "!",
                "--no-diff",
            ],
        ] {
            let result = Command::new(env!("CARGO_BIN_EXE_identedit"))
                .current_dir(dir.path())
                .args(args)
                .arg(OsStr::from_bytes(name))
                .output()
                .unwrap();
            let report = failure(result);
            let error = &report["error"];
            assert_eq!(error["type"], "io_error");
            assert!(
                error["message"].as_str().unwrap().contains(expected),
                "{error}"
            );
            if args[0] == "preview" {
                assert_eq!(error["origins"][0]["file"].to_string(), expected);
                assert!(error.get("file").is_none());
            } else {
                assert_eq!(error["file"].to_string(), expected);
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn publication_error_preserves_the_requested_native_name() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("f");
    fs::write(&file, "old").unwrap();
    let name = OsStr::from_bytes(b"missing/\xff");
    let result = Command::new(env!("CARGO_BIN_EXE_identedit"))
        .current_dir(dir.path())
        .args([
            "write",
            "--json",
            "f",
            "--current",
            "--boundary",
            "end",
            "--insert",
            "--text",
            "!",
            "--save-inverse",
        ])
        .arg(name)
        .output()
        .unwrap();
    let report = failure(result);
    assert_eq!(
        report["error"]["publication"],
        json!({"output":{"Unix":name.as_bytes()},"published":false})
    );
    assert_eq!(fs::read(&file).unwrap(), b"old");
}

#[test]
fn usage_errors_do_not_consume_inputs_or_publish_outputs() {
    let dir = tempfile::tempdir().unwrap();
    let original = "replicas = 2\n";
    let file = dir.path().join("config.toml");
    fs::write(&file, original).unwrap();
    let f = file.to_str().unwrap();
    let observed = read_file(f, &["--base-only"]);
    let base = observed["base"].as_str().unwrap();
    let digest = "0".repeat(64);
    let reject = |args: &[&str]| {
        let mut input = File::open(&file).unwrap();
        let output = Command::new(env!("CARGO_BIN_EXE_identedit"))
            .args(args)
            .current_dir(dir.path())
            .stdin(input.try_clone().unwrap())
            .output()
            .unwrap();
        assert_eq!(output.status.code(), Some(2), "{args:?}: {output:?}");
        assert!(
            output.stdout.is_empty() && !output.stderr.is_empty(),
            "{args:?}"
        );
        assert_eq!(input.stream_position().unwrap(), 0, "{args:?}");
        output.stderr
    };
    for flags in [
        &["--config-path", "replicas", "--document-index", "0"][..],
        &[
            "--ref",
            "r",
            "--base",
            base,
            "--kind",
            "function_definition",
            "--name",
            "x",
        ],
        &["--ref", "r"],
        &["--list", "--config-path", "user", "--kind", "member"],
        &["--base-only", "--lines", "1-"],
        &["--base-only", "--from-diff", "-"],
        &["--context", "0"],
        &["--lines", "0"],
        &["--lines", "2-1"],
        &["--exclude-kind", "x"],
        &["--name", "*"],
        &["--mode", "line"],
    ] {
        reject(&[&["read", f][..], flags].concat());
    }
    let write = |flags: &[&str]| reject(&[&["write", f][..], flags].concat());
    for target in [
        &["--current", "--lines", "1"][..],
        &["--base", base, "--lines", "1-"],
        &["--current", "--kind", "member", "--name", "["],
        &[
            "--current",
            "--config-path",
            "replicas",
            "--document-index",
            "0",
        ],
        &["--current", "--config-path", "["],
        &["--current", "--ref", "r"],
    ] {
        write(&[target, &["--replace", "--text-file", "-"]].concat());
    }
    for flags in [
        &[
            "--base",
            base,
            "--lines",
            "1",
            "--kind",
            "function_definition",
            "--name",
            "x",
            "--delete",
        ][..],
        &["--base", base, "--ref", "r", "--replace", "--text", ""],
        &["--base", base, "--ref", "r", "--delete", "--empty-text"],
    ] {
        write(flags);
    }
    for flags in [
        &["--anchors", "1:01234567|abc", "--delete"][..],
        &["--anchors", "2:12345678-1:12345678", "--delete"],
        &["--anchors", "1:12345678", "--move-before", "2"],
        &[
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--move-before",
            "1",
        ],
        &[
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--scoped-regex",
            "(",
            "--text-file",
            "-",
        ],
        &[
            "--kind",
            "member",
            "--name",
            "x",
            "--replace-or-create",
            "--text-file",
            "-",
        ],
        &[
            "--boundary",
            "end",
            "--insert",
            "--text",
            "x",
            "--text",
            "y",
        ],
        &[
            "--boundary",
            "end",
            "--insert",
            "--text-file",
            "-",
            "--empty-text",
        ],
    ] {
        write(&[&["--current"][..], flags].concat());
    }
    let text = [
        "--json",
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
    ];
    let missing = String::from_utf8(write(&text)).unwrap();
    let empty = String::from_utf8(write(&[&text[..], &[""]].concat())).unwrap();
    assert!(
        missing.contains("--text") && !missing.contains("explicit empty"),
        "{missing}"
    );
    assert!(
        empty.contains("--text") && empty.contains("explicit empty"),
        "{empty}"
    );
    for (command, value) in [
        (&["preview"][..], "- [x] item"),
        (&["write", "--save-inverse", "undo"], "--no-diff"),
        (&["plan", "-o", "plan"], "- [x] item"),
    ] {
        let edit = [
            f,
            "--current",
            "--boundary",
            "end",
            "--insert",
            "--text",
            value,
        ];
        let message = String::from_utf8(reject(&[command, &edit].concat())).unwrap();
        assert!(message.contains("--text="), "{message}");
    }
    for args in [
        &["write", "--request", "-", "--request", "-"][..],
        &["write", "--request", "-", "--name", "*"],
        &["write", "--request", "-", "--dry-run"],
        &["plan", "--request", "-", "-o", "plan", "--text", "x"],
        &[
            "plan",
            "--preview",
            "--request",
            "-",
            "-o",
            "plan",
            "--diff",
        ],
        &[
            "plan",
            "--preview",
            "--request",
            "-",
            "-o",
            "plan",
            "--color",
            "never",
        ],
        &["preview", "--request", "-", "--plan", "saved"],
        &[
            "preview",
            "--plan",
            "-",
            "--kind",
            "function_definition",
            "--name",
            "f",
        ],
        &["preview", "--plan", "-", "--no-diff", "--color", "always"],
        &["preview", "--request", "-", "--json", "--color", "never"],
        &["preview", "--request", "-", "--json", "--diff"],
        &["preview", "--plan", "-", "--diff", "--no-diff"],
        &[
            "plan",
            "--request",
            "-",
            "-o",
            "plan",
            "--json",
            "--no-diff",
        ],
        &["write", "--request", "-", "--json", "--diff"],
        &["preview", "--request", "-", "--expect", &digest],
        &["preview", f],
        &["apply", "-"],
        &["apply", "-", "--expect", "bad"],
        &["apply", "-", "--expect", &digest, "--dry-run"],
        &[
            "apply",
            "-",
            "--expect",
            &digest,
            "--inject-failure-after-writes",
            "1",
        ],
        &["guarded", "patch", "--request", "-"],
        &["patch", f, "--at", "file-end", "--insert", "x", "--dry-run"],
        &["patch", "--json", "--dry-run", "--diff"],
        &["patch", "--from-diff", "-"],
        &["edit", "--json"],
        &["merge", "-"],
    ] {
        reject(args);
    }
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 1);
    assert_eq!(fs::read_to_string(&file).unwrap(), original);
    let path = ["--config-path", "replicas"];
    let selected = read_file(f, &path);
    assert_eq!(selected["windows"][0]["lines"], json!(["replicas = 2"]));
    success(stdin(
        &[
            &["write", "--json", f, "--base", base][..],
            &path,
            &["--replace", "--text-file", "-"],
        ]
        .concat(),
        "3",
    ));
    assert_eq!(fs::read_to_string(file).unwrap(), "replicas = 3\n");
}

#[cfg(unix)]
#[test]
fn line_breaks_in_a_file_name_stay_inside_one_header() {
    let dir = tempfile::tempdir().unwrap();
    let name = "a\nb\u{85}c\u{2028}d\u{2029}e";
    fs::write(dir.path().join(name), "text").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_identedit"))
        .current_dir(dir.path())
        .args(["read", "--base-only", name])
        .output()
        .unwrap();
    assert!(output.status.success(), "{output:?}");
    let header = String::from_utf8(output.stdout).unwrap();
    assert_eq!(header.lines().count(), 1);
    assert!(
        header.starts_with(r#"# "a\nb\u0085c\u2028d\u2029e" base="#),
        "{header}"
    );
}

#[test]
fn totals_distinguish_empty_pages_and_ambiguous_hits_are_reusable_without_paging() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("x\u{2028}--ref ref=example.py");
    let file = path.to_str().unwrap();
    for (bytes, total) in [("", 0), ("a\r\nb\n", 2)] {
        fs::write(file, bytes).unwrap();
        let page = read_file(file, &["--lines", "12-"]);
        assert_eq!(page["total"], total);
        assert_eq!(page["first"], Value::Null);
        assert_eq!(page["lines"], json!([]));
        let text = run(&["read", file, "--lines", "12-"]);
        assert!(text.status.success());
        let header = String::from_utf8(text.stdout).unwrap();
        let (prefix, details) = common::split_text_path(&header, file);
        assert_eq!(prefix, "# ");
        assert_eq!(
            details,
            format!(" base={} total={total}\n", page["base"].as_str().unwrap())
        );
    }
    let original = "def f(): pass\n".repeat(18) + "def g(): pass\n";
    fs::write(file, &original).unwrap();
    let query = ["--kind", "function_definition", "--name", "f"];
    let page = read_file(file, &[&["--list", "--lines", "19"][..], &query].concat());
    assert_eq!(page["total"], 19);
    assert_eq!(page["nodes"], json!([]));
    assert_eq!(page["match_count"], 18);
    let text = run(&[
        "read",
        file,
        "--list",
        "--kind",
        "function_definition",
        "--name",
        "f",
        "--lines",
        "19",
    ]);
    assert!(text.status.success());
    assert!(
        String::from_utf8(text.stdout)
            .unwrap()
            .ends_with("total=19 view=syntax match_count=18 displayed_count=0\n")
    );
    let all = read_file(file, &[&["--list"][..], &query].concat());
    let excluded = read_file(
        file,
        &[
            "--list",
            "--name",
            "f",
            "--exclude-kind",
            "class_definition",
            "--exclude-kind",
            "function_definition",
        ],
    );
    assert_eq!(excluded["match_count"], 0);
    let base = all["base"].as_str().unwrap();
    let mut expected = all["nodes"].as_array().unwrap()[..16].to_vec();
    for header in &mut expected {
        assert_eq!(header["span_count"], 1);
        assert!(header.get("spans").is_none());
        assert!(header.get("selection").is_none());
        header.as_object_mut().unwrap().remove("visibility");
    }
    for args in [
        &[
            "read",
            file,
            "--json",
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--lines",
            "2",
        ][..],
        &[
            "read",
            file,
            "--json",
            "--kind",
            "function_definition",
            "--name",
            "f",
        ],
        &[
            "write",
            "--json",
            file,
            "--current",
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--delete",
        ],
        &[
            "preview",
            "--json",
            file,
            "--current",
            "--kind",
            "function_definition",
            "--name",
            "f",
            "--delete",
        ],
    ] {
        let output = run(args);
        let raw = std::str::from_utf8(&output.stdout).unwrap();
        assert_eq!(raw.matches(r#""file":"#).count(), 1, "{raw}");
        let response = failure(output);
        let error = &response["error"];
        assert_eq!(error["type"], "ambiguous_target");
        assert_eq!(error["file"], file);
        assert_eq!(error["base"], base);
        assert_eq!(error["candidate_summary"], json!({"total":18,"omitted":2}));
        assert_eq!(error["candidates"], json!(expected));
        let text_args = args
            .iter()
            .copied()
            .filter(|arg| *arg != "--json")
            .collect::<Vec<_>>();
        let text = common::text_failure(run(&text_args));
        let (prefix, details) = common::split_text_path(&text, file);
        assert!(prefix.contains("ambiguous_target"), "{text}");
        assert_eq!(details.matches(base).count(), 1);
        let (candidates, hint) = details.trim_end().rsplit_once('\n').unwrap();
        let (reported_base, mut rows) = common::text_candidates(candidates);
        assert_eq!(reported_base, base);
        for (i, hit) in expected.iter().enumerate() {
            let (summary, reference) = rows.next().unwrap();
            let line = i + 1;
            assert_eq!(
                summary,
                format!("{line}:0..{line}:13 function_definition \"f\"")
            );
            assert_eq!(reference, hit["reference"]);
        }
        assert!(hint.starts_with("2 omitted"));
        assert!(hint.contains("read FILE --base B --list --kind K --name GLOB --json"));
        assert_eq!(rows.next(), None, "{text}");
    }
    let listed = read_file(file, &[&["--base", base, "--list"][..], &query].concat());
    assert_eq!(listed, all);
    let one = read_file(
        file,
        &[
            "--kind",
            "function_definition",
            "--name",
            "g",
            "--lines",
            "1",
        ],
    );
    assert_eq!(one["nodes"][0]["covering_lines"], json!([19, 19]));
    assert!(one["nodes"][0].get("selection").is_none());
    assert!(one["nodes"][0].get("span_count").is_none());
    let start = original.find("def g").unwrap();
    assert_eq!(
        one["nodes"][0]["spans"],
        json!([{"start":start,"end":original.len()-1}])
    );
    assert_eq!(one["windows"], json!([]));
    assert_eq!(one["match_count"], 1);
    assert_eq!(one["nodes"][0]["visibility"], "off_page");
    let version = read_file(file, &["--base", base, "--lines", "18-"]);
    assert_eq!(version["lines"].as_array().unwrap().len(), 2);
    let reference = &all["nodes"][17]["reference"];
    success(run(&[
        "write",
        "--json",
        file,
        "--base",
        base,
        "--ref",
        reference.as_str().unwrap(),
        "--replace",
        "--text",
        "def h(): pass",
    ]));
    assert_eq!(
        fs::read_to_string(file).unwrap(),
        "def f(): pass\n".repeat(17) + "def h(): pass\ndef g(): pass\n"
    );
    for (command, selection) in [
        ("read", &["--lines", "18-"][..]),
        ("read", &["--kind", "function_definition", "--name", "g"]),
        (
            "preview",
            &["--ref", reference.as_str().unwrap(), "--delete"],
        ),
    ] {
        let args = [&[command, file, "--json", "--base", base][..], selection].concat();
        let stale = failure(run(&args));
        assert_eq!(stale["error"]["type"], "precondition_failed");
        let message = stale["error"]["message"].as_str().unwrap();
        let (prefix, cause) = common::split_text_path(message, file);
        assert!(
            prefix.starts_with("--base:")
                && !prefix.contains(selection[0])
                && !cause.contains(selection[0]),
            "{message}"
        );
    }
    let other = dir.path().join("y.py");
    fs::write(&other, "def different(): pass").unwrap();
    let missing = run(&[
        "read",
        file,
        other.to_str().unwrap(),
        "--kind",
        "function_definition",
        "--name",
        "g",
    ]);
    let cause = common::text_failure(missing);
    assert!(cause.starts_with("failed: target_missing"), "{cause}");
    assert!(
        cause.contains("--kind") && cause.contains("--name"),
        "{cause}"
    );
    let injected = common::text_failure(run(&[
        "read",
        file,
        "--kind",
        "missing\nrolled_back:\t\u{1b}",
        "--name",
        "*",
    ]));
    assert_eq!(injected.lines().count(), 1);
    assert!(
        injected.contains("missing\\nrolled_back:\\t") && !injected.contains('\u{1b}'),
        "{injected}"
    );
    let missing = "missing\u{85}file\u{2028}name.py";
    let cause = common::text_failure(run(&["read", missing]));
    assert!(
        cause.contains(r#""missing\u0085file\u2028name.py""#),
        "{cause}"
    );
}

#[test]
fn edits_pin_exact_endpoints_even_when_the_read_page_was_clipped() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("lines");
    let file = path.to_str().unwrap();
    let original = "one\ntwo\nthree\nfour";
    fs::write(file, original).unwrap();
    let page = read_file(file, &["--lines", "1-5", "--show-anchors"]);
    assert_eq!(page["lines"], json!(["one", "two", "three", "four"]));
    let base = page["base"].as_str().unwrap();
    for (target, action, pointer) in [
        ("1-5", &["--delete"][..], "/target"),
        ("1", &["--move-before", "5"], "/op/gap/before"),
        ("1", &["--move-after", "5"], "/op/gap/after"),
    ] {
        let edit = [
            &["write", file, "--base", base, "--lines", target][..],
            action,
        ]
        .concat();
        let response = failure(run(&[&edit[..], &["--json"]].concat()));
        assert_eq!(response["status"], "rejected");
        let error = &response["error"];
        assert_eq!(error["file"], file);
        assert!(error.get("line").is_none());
        assert_eq!(
            error["origins"],
            json!([{"input":0,"pointer":format!("/files/0/edits/0{pointer}")}])
        );
        let text = common::text_failure(run(&edit));
        assert!(text.contains(error["message"].as_str().unwrap()), "{text}");
        for term in ["--lines", action[0], "Line 5", "4 lines"] {
            assert!(text.contains(term), "{text}");
        }
        assert!(
            !text.contains("/files/") && !text.contains("input="),
            "{text}"
        );
    }
    let a = &page["anchors"];
    let first = a[0].as_str().unwrap();
    let last = a[3].as_str().unwrap();
    let range = format!("{}-{}", a[0].as_str().unwrap(), a[1].as_str().unwrap());
    let movement = |base: &str, target: Value, gap: Value| {
        json!({"version":1,"files":[{"file":file,"base":base,"edits":[
            {"target":target,"op":{"type":"move","destination":0,"gap":gap}}
        ]}]})
        .to_string()
    };
    for (flags, request) in [
        (
            &["--base", base, "--lines", "3", "--move-before", "1"][..],
            movement(
                base,
                json!({"lines":[3,3]}),
                json!({"before":{"lines":[1,1]}}),
            ),
        ),
        (
            &["--current", "--anchors", &range, "--move-after", last],
            movement(
                "current",
                json!({"anchors":[first,a[1]]}),
                json!({"after":{"anchors":[last,last]}}),
            ),
        ),
    ] {
        let flag_preview = success(run(&[&["preview", "--json", file][..], flags].concat()));
        assert_eq!(
            flag_preview,
            success(stdin(&["preview", "--json", "--request", "-"], &request))
        );
    }
    let plan = dir.path().join("rejected.plan");
    for (source, destination) in [
        (format!("{first}|wrong"), last.to_owned()),
        (format!("+{first}"), last.to_owned()),
        (first.to_owned(), format!(" {last}")),
        (first.to_owned(), last.replace(':', ": ")),
    ] {
        let flags = run(&[
            "preview",
            "--json",
            file,
            "--current",
            "--anchors",
            &source,
            "--move-after",
            &destination,
        ]);
        assert_eq!(flags.status.code(), Some(2), "{flags:?}");
        let request = movement(
            "current",
            json!({"anchors":[source,source]}),
            json!({"after":{"anchors":[destination,destination]}}),
        );
        let rejected = failure(stdin(
            &[
                "plan",
                "--json",
                "--request",
                "-",
                "-o",
                plan.to_str().unwrap(),
            ],
            &request,
        ));
        assert_eq!(rejected["error"]["type"], "invalid_request");
        assert!(
            rejected["error"]["message"]
                .as_str()
                .unwrap()
                .contains("within this object")
        );
        assert_eq!(
            rejected["error"]["origins"],
            json!([{"input":0,"pointer":"/files/0/edits/0"}])
        );
        assert!(!plan.exists());
    }
    assert_eq!(fs::read_to_string(file).unwrap(), original);
}

#[test]
fn explicit_empty_text_uses_the_same_operation_rules_as_json() {
    let dir = tempfile::tempdir().unwrap();
    let code = dir.path().join("code.py");
    let config = dir.path().join("config.json");
    fs::write(&code, "def f(): pass").unwrap();
    fs::write(&config, r#"{"key":"v"}"#).unwrap();
    let base_read = read_file(code.to_str().unwrap(), &["--base-only"]);
    let base = base_read["base"].as_str().unwrap();
    let pinned = ["--base", base, "--lines", "1", "--replace"];
    for (file, flags, base, target, op, valid) in [
        (
            &code,
            &pinned[..],
            base,
            json!({"lines":[1,1]}),
            "replace",
            true,
        ),
        (
            &code,
            &[
                "--current",
                "--kind",
                "function_definition",
                "--name",
                "f",
                "--replace",
            ],
            "current",
            json!({"selector":{"kind":"function_definition","name":"f"}}),
            "replace",
            true,
        ),
        (
            &code,
            &[
                "--current",
                "--kind",
                "function_definition",
                "--name",
                "f",
                "--insert-after",
            ],
            "current",
            json!({"selector":{"kind":"function_definition","name":"f"}}),
            "insert_after",
            false,
        ),
        (
            &code,
            &["--current", "--boundary", "end", "--insert"],
            "current",
            json!({"boundary":"end"}),
            "insert",
            false,
        ),
        (
            &config,
            &["--current", "--config-path", "key", "--replace"],
            "current",
            json!({"config_path":{"path":["key"]}}),
            "replace",
            false,
        ),
    ] {
        let request = json!({"version":1,"files":[{"file":file,"base":base,"edits":[
          {"target":target,"op":{"type":op,"text":""}}
        ]}]});
        let direct = run(&[
            &["preview", "--json", file.to_str().unwrap()][..],
            flags,
            &["--empty-text"],
        ]
        .concat());
        let batch = stdin(
            &["preview", "--json", "--request", "-"],
            &request.to_string(),
        );
        if valid {
            assert_eq!(success(direct), success(batch));
        } else {
            let error = failure(batch);
            assert_eq!(error["error"]["type"], "invalid_request");
            assert_eq!(failure(direct)["error"]["type"], error["error"]["type"]);
        }
    }
}

#[test]
fn a_zero_byte_stream_is_not_an_instruction_to_erase_source() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.py");
    let body = dir.path().join("body");
    let output = dir.path().join("artifact");
    let path = output.to_str().unwrap();
    let original = "def f(): pass";
    fs::write(&file, original).unwrap();
    fs::write(&body, []).unwrap();
    let edit = [
        file.to_str().unwrap(),
        "--current",
        "--kind",
        "function_definition",
        "--name",
        "f",
        "--replace",
    ];
    for command in [
        &["write", "--json", "--save-inverse", path][..],
        &["plan", "--json", "-o", path],
        &["preview", "--json"],
    ] {
        let args = [command, &edit].concat();
        for source in ["-", body.to_str().unwrap()] {
            let error = failure(stdin(
                &[args.as_slice(), &["--text-file", source]].concat(),
                "",
            ));
            assert_eq!(error["status"], "rejected");
            assert!(error["error"].get("file").is_none());
            let message = error["error"]["message"].as_str().unwrap();
            let input = if source == "-" {
                "stdin".to_owned()
            } else {
                json!(source).to_string()
            };
            assert!(
                message.contains(&input)
                    && message.contains("--text-file")
                    && message.contains("producer"),
                "{message}"
            );
            assert!(!message.contains("--empty-text"), "{message}");
            assert!(
                !message.contains("--output") && !message.contains("--save-inverse"),
                "{message}"
            );
            assert!(!output.exists());
            assert_eq!(fs::read_to_string(&file).unwrap(), original);
        }
        let invalid = run(&[args.as_slice(), &["--text", ""]].concat());
        assert_eq!(invalid.status.code(), Some(2));
        assert!(invalid.stdout.is_empty());
    }
    let base = read_file(file.to_str().unwrap(), &["--base-only"]);
    let token = base["base"].as_str().unwrap();
    for (flags, hint, allows_empty) in [
        (
            &["--base", token, "--lines", "1", "--replace"][..],
            "--delete",
            true,
        ),
        (
            &["--base", token, "--lines", "1", "--insert-after"],
            "blank line",
            true,
        ),
        (
            &["--current", "--boundary", "end", "--insert"],
            "spaces",
            false,
        ),
        (
            &["--current", "--config-path", "setting", "--replace"],
            r#"--text '""'"#,
            false,
        ),
        (
            &[
                "--current",
                "--kind",
                "function_definition",
                "--name",
                "f",
                "--scoped-regex",
                "f",
            ],
            "regex",
            true,
        ),
    ] {
        let args = [
            &["preview", "--json", file.to_str().unwrap()][..],
            flags,
            &["--text-file", "-"],
        ]
        .concat();
        let result = failure(stdin(&args, ""));
        let message = result["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("stdin") && message.contains(hint),
            "{message}"
        );
        assert_eq!(message.contains("--empty-text"), allows_empty, "{message}");
    }
    for value in ["-", "- [x] item\n", "--no-diff", " \t\n"] {
        let via_file = success(stdin(
            &[&["preview", "--json"][..], &edit, &["--text-file", "-"]].concat(),
            value,
        ));
        let flag = format!("--text={value}");
        let body = if value == "-" {
            &["--text", "-"][..]
        } else {
            &[flag.as_str()]
        };
        let direct = success(run(&[&["preview", "--json"][..], &edit, body].concat()));
        assert_eq!(via_file, direct);
    }
    let explicit = success(run(
        &[&["write", "--json"][..], &edit, &["--empty-text"]].concat()
    ));
    assert_eq!(explicit["changed"], true);
    assert_eq!(fs::read(file).unwrap(), b"");
}

#[test]
fn validate_capture_declarations_before_any_sibling_effect_or_artifact() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("code.py");
    let path = file.to_str().unwrap();
    let output = dir.path().join("saved");
    let saved = output.to_str().unwrap();
    let original = "def f(): return 'abc'";
    fs::write(path, original).unwrap();
    let pattern = "(abc)|(x)";
    let request = |replacement: &str| {
        json!({"version":1,"files":[{"file":path,"base":"current","edits":[
        {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"scoped_regex","pattern":pattern,"replacement":replacement}}
    ]}]}).to_string()
    };
    let flags = [
        path,
        "--current",
        "--kind",
        "function_definition",
        "--name",
        "f",
        "--scoped-regex",
        pattern,
    ];
    let sibling = dir.path().join("other");
    let valid = dir.path().join("valid.json");
    fs::write(&sibling, "unchanged").unwrap();
    fs::write(
        &valid,
        json!({"version":1,"files":[{"file":sibling,"base":"current","edits":[
            {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
        ]}]})
        .to_string(),
    )
    .unwrap();
    for bad in ["$1_new", "$3", "$missing"] {
        let rejected = failure(run(&[
            &["plan", "--json", "-o", saved][..],
            &flags,
            &["--text", bad],
        ]
        .concat()));
        assert_eq!(rejected["error"]["type"], "invalid_request");
        let rejected = failure(stdin(
            &[
                "write",
                "--json",
                "--request",
                valid.to_str().unwrap(),
                "--request",
                "-",
                "--save-inverse",
                saved,
            ],
            &request(bad),
        ));
        assert_eq!(rejected["error"]["type"], "invalid_request");
        assert!(!output.exists());
        assert_eq!(fs::read_to_string(&sibling).unwrap(), "unchanged");
        assert_eq!(fs::read_to_string(path).unwrap(), original);
    }
    for (replacement, expected) in [("${1}_new", "abc_new"), ("$$1", "$1"), ("$2", ""), ("", "")] {
        let body = if replacement.is_empty() {
            &["--empty-text"][..]
        } else {
            &["--text", replacement]
        };
        let direct = success(run(&[&["preview", "--json"][..], &flags, body].concat()));
        assert_eq!(
            direct,
            success(stdin(
                &["preview", "--json", "--request", "-"],
                &request(replacement)
            ))
        );
        success(stdin(
            &["write", "--json", "--request", "-"],
            &request(replacement),
        ));
        assert_eq!(
            fs::read_to_string(path).unwrap(),
            original.replace("abc", expected)
        );
        fs::write(path, original).unwrap();
    }
}

#[test]
fn lost_output_preserves_the_outcome_without_repeating_effects() {
    for view in [&[][..], &["--json"]] {
        let dir = tempfile::tempdir().unwrap();
        let paths = ["source", "inverse", "forward"].map(|name| dir.path().join(name));
        let [path, inverse, plan] = paths.each_ref().map(|p| p.to_str().unwrap());
        fs::write(path, "abc").unwrap();

        let lose_output = |args: &[&str], status: &str, effectful: bool| {
            let (reader, writer) = std::io::pipe().unwrap();
            drop(reader);
            let output = Command::new(env!("CARGO_BIN_EXE_identedit"))
                .args(args)
                .args(view)
                .stdout(Stdio::from(writer))
                .output()
                .unwrap();
            assert_eq!(
                output.status.code(),
                Some(3),
                "{args:?} {view:?}: {output:?}"
            );
            let notice = String::from_utf8(output.stderr).unwrap();
            assert!(
                notice.contains(&format!("status={status}")),
                "{args:?} {view:?}: {notice}"
            );
            if effectful {
                assert!(notice.contains("inspect"), "{notice}");
            } else {
                assert!(!notice.contains("retry"), "{notice}");
            }
        };
        let append = [
            path,
            "--current",
            "--boundary",
            "end",
            "--insert",
            "--text",
            "!",
        ];
        lose_output(&["read", path], "read", false);
        lose_output(
            &[&["write"][..], &append, &["--save-inverse", inverse]].concat(),
            "committed",
            true,
        );
        assert_eq!(fs::read(path).unwrap(), b"abc!");
        let check = success(run(&["preview", "--json", "--plan", inverse]));
        assert_eq!(check["would_change"], true);
        success(run(&[
            "apply",
            "--json",
            inverse,
            "--expect",
            check["plan_digest"].as_str().unwrap(),
        ]));
        assert_eq!(fs::read(path).unwrap(), b"abc");

        lose_output(
            &[&["plan", "-o", plan][..], &append].concat(),
            "planned",
            true,
        );
        let reviewed = dir.path().join("reviewed");
        let reviewed = reviewed.to_str().unwrap();
        lose_output(
            &[&["plan", "--preview", "-o", reviewed][..], &append].concat(),
            "planned",
            true,
        );
        assert_eq!(
            success(run(&["preview", "--json", "--plan", reviewed]))["would_change"],
            true
        );
        assert_eq!(fs::read(path).unwrap(), b"abc");
        let digest = blake3::hash(&fs::read(plan).unwrap()).to_hex();
        lose_output(
            &["preview", "--plan", plan, "--expect", &digest],
            "preview",
            false,
        );
        assert_eq!(fs::read(path).unwrap(), b"abc");
        lose_output(&["apply", plan, "--expect", &digest], "committed", true);
        assert_eq!(fs::read(path).unwrap(), b"abc!");
    }
}

fn check_saved_review(saved: &Value, path: &str, flags: &[&str]) -> Value {
    let digest = blake3::hash(&fs::read(path).unwrap()).to_string();
    assert_eq!(saved["plan_digest"], digest);
    let preview = ["preview", "--json", "--plan", path, "--expect", &digest];
    let checked = success(run(&[&preview[..], flags].concat()));
    assert_eq!(checked["status"], "preview");
    assert_eq!(checked["source"], "plan");
    let mut expected = checked.clone();
    expected.as_object_mut().unwrap().remove("source");
    expected["status"] = json!("planned");
    expected["output"] = json!(path);
    assert_eq!(saved, &expected);
    checked
}

#[test]
fn fresh_saved_and_combined_reviews_report_the_same_checked_facts_and_plain_diff() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c, saved] = ["a.py", "b.unknown", "c.txt", "plan"].map(|p| dir.path().join(p));
    fs::write(&a, "class C:\n    def f(self): pass\n").unwrap();
    fs::write(&b, "function first() { return 1; }\n").unwrap();
    fs::write(&c, "plain").unwrap();
    let request = json!({"version":1,"files":[
        {"file":a,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},
            "op":{"type":"move","destination":1,"gap":{"boundary":"end"}}}]},
        {"file":b,"base":"current","edits":[]},
        {"file":c,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}]}
    ]}).to_string();
    let path = saved.to_str().unwrap();
    let planned = success(stdin(
        &["plan", "--preview", "--json", "--request", "-", "-o", path],
        &request,
    ));
    let digest = planned["plan_digest"].as_str().unwrap();
    let saved_args = ["preview", "--plan", path, "--expect", digest];
    let fresh = ["preview", "--request", "-"];
    let json = success(stdin(&[&fresh[..], &["--json"]].concat(), &request));
    let checked = check_saved_review(&planned, path, &[]);
    assert_eq!(json["file_effects"], checked["file_effects"]);

    let brief = dir.path().join("brief");
    let brief = brief.to_str().unwrap();
    let suppressed = success(stdin(
        &[
            "plan",
            "--preview",
            "--json",
            "--no-diff",
            "--request",
            "-",
            "-o",
            brief,
        ],
        &request,
    ));
    check_saved_review(&suppressed, brief, &["--no-diff"]);
    assert!(suppressed.get("diff").is_none());
    assert_eq!(suppressed["file_effects"], checked["file_effects"]);

    for (args, expected) in [(&fresh[..], &json), (&saved_args[..], &checked)] {
        let suppressed = success(stdin(&[args, &["--json", "--no-diff"]].concat(), &request));
        assert!(suppressed.get("diff").is_none());
        assert_eq!(suppressed["file_effects"], expected["file_effects"]);
        let summary = common::text_success(stdin(&[args, &["--no-diff"]].concat(), &request));
        assert!(
            summary.starts_with("preview: 3 of 3 files would change\n"),
            "{summary}"
        );
        assert!(summary.contains("empty_block at proposed bytes 0..8"));
        assert!(summary.contains("syntax unavailable: unsupported_provider"));
        assert_eq!(
            summary.contains(&format!("reviewed plan_digest={digest}")),
            expected.get("plan_digest").is_some()
        );
        let full = common::text_success(stdin(args, &request));
        assert_eq!(full, summary + expected["diff"]["text"].as_str().unwrap());
    }
    let plain = |args: &[&str]| stdin(&[args, &["--diff", "--color", "never"]].concat(), &request);
    let warnings = format!(
        "diagnostic: {} total=1 first=empty_block\ndiagnostic: {} unavailable=unsupported_provider\n",
        json!(a),
        json!(b)
    );
    for (args, expected) in [
        (&fresh[..], warnings.clone()),
        (&saved_args[..], format!("plan_digest={digest}\n{warnings}")),
    ] {
        let output = plain(args);
        assert!(output.status.success(), "{output:?}");
        assert_eq!(
            output.stdout,
            json["diff"]["text"].as_str().unwrap().as_bytes()
        );
        assert_eq!(String::from_utf8(output.stderr).unwrap(), expected);
    }
    fs::write(&c, "changed").unwrap();
    let stale = common::text_failure(plain(&saved_args));
    assert_eq!(stale, common::text_failure(run(&saved_args)));
    let rejected = failure(run(&[&saved_args[..], &["--json"]].concat()));
    assert!(stale.contains(rejected["error"]["message"].as_str().unwrap()));
    assert!(
        stale.contains("precondition_failed") && stale.contains("matches_proposed=false"),
        "{stale}"
    );
    assert!(!stale.contains("diagnostic:") && !stale.contains("plan_digest="));
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        "class C:\n    def f(self): pass\n"
    );
}

#[test]
fn review_identifies_the_supplied_bytes_even_if_a_different_plan_would_also_apply() {
    let dir = tempfile::tempdir().unwrap();
    let [target, body, first, other, inverse] =
        ["target.py", "body", "first", "other", "inverse"].map(|n| dir.path().join(n));
    let file = target.to_str().unwrap();
    let saved = first.to_str().unwrap();
    let undo = inverse.to_str().unwrap();
    let initial = "def f(): return 'v'";
    fs::write(file, initial).unwrap();
    let observed = read_file(file, &["--base-only"]);
    let base = observed["base"].as_str().unwrap();
    let edit = [
        file,
        "--base",
        base,
        "--kind",
        "function_definition",
        "--name",
        "f",
        "--scoped-regex",
        "(v)",
        "--text-file",
        body.to_str().unwrap(),
    ];
    let preview = || success(run(&[&["preview", "--json"][..], &edit].concat()));
    let save = |path: &str| {
        success(run(&[
            &["plan", "--preview", "--json", "-o", path][..],
            &edit,
        ]
        .concat()))
    };
    fs::write(&body, "${1}1").unwrap();
    let original = preview();
    let published = save(saved);
    fs::write(&body, "${1}2").unwrap();
    assert_ne!(preview()["diff"], original["diff"]);
    let digest = published["plan_digest"].as_str().unwrap();
    check_saved_review(&published, saved, &[]);
    assert_eq!(published["diff"], original["diff"]);
    let second = save(other.to_str().unwrap());
    let reviewed = run(&["preview", "--plan", saved, "--diff", "--color", "never"]);
    assert!(reviewed.status.success());
    assert_eq!(
        reviewed.stdout,
        original["diff"]["text"].as_str().unwrap().as_bytes()
    );
    let stderr = String::from_utf8(reviewed.stderr).unwrap();
    assert_eq!(stderr.trim(), format!("plan_digest={digest}"));

    success(run(&["apply", "--json", saved, "--expect", digest]));
    assert_eq!(fs::read_to_string(file).unwrap(), "def f(): return 'v1'");
    fs::write(file, initial).unwrap();

    let expected = "def f(): return 'v2'";
    success(run(&[&["write", "--json"][..], &edit].concat()));
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
    fs::write(file, initial).unwrap();
    fs::remove_file(&body).unwrap();
    fs::copy(&other, &first).unwrap();
    for args in [
        &["preview", "--json", "--plan", saved, "--expect", digest][..],
        &[
            "apply",
            "--json",
            saved,
            "--expect",
            digest,
            "--save-inverse",
            undo,
        ],
    ] {
        assert_eq!(failure(run(args))["status"], "rejected");
        assert!(!inverse.exists());
        assert_eq!(fs::read_to_string(file).unwrap(), initial);
    }
    let accepted = second["plan_digest"].as_str().unwrap();
    let commit = success(run(&[
        "apply",
        "--json",
        saved,
        "--expect",
        accepted,
        "--save-inverse",
        undo,
    ]));
    assert_eq!(commit["plan_digest"], accepted);
    assert_eq!(
        commit["inverse"]["plan_digest"],
        blake3::hash(&fs::read(inverse).unwrap()).to_string()
    );
    assert_ne!(commit["plan_digest"], commit["inverse"]["plan_digest"]);
    assert_eq!(fs::read_to_string(file).unwrap(), expected);
}

#[test]
fn file_moves_never_partially_commit_or_publish_a_mixed_request() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c, new] = ["a", "b", "c", "artifact"].map(|p| dir.path().join(p));
    fs::write(&a, "A").unwrap();
    fs::write(&b, "B").unwrap();
    let output = new.to_str().unwrap();
    let request = json!({"version":1,"files":[
        {"file":a,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}]},
        {"file":b,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"move","to":c}}]}
    ]}).to_string();
    // A 0.9.0 changeset: insert at the end of a and rename b in one transaction.
    let legacy = json!({"files":[
        {"file":a,"operations":[{
            "target":{"type":"file_end","expected_file_hash":common::hash_text("A")},
            "op":{"type":"insert","new_text":"!"},
            "preview":{"old_hash":common::hash_text(""),"old_len":0,"new_text":"!","matched_span":{"start":1,"end":1}}
        }]},
        {"file":b,"operations":[{
            "target":{"type":"file","expected_file_hash":common::hash_text("B")},
            "op":{"type":"move","to":c},
            "preview":{"move":{"from":b,"to":c}}
        }]}
    ],"transaction":{"mode":"all_or_nothing"}}).to_string();
    for args in [
        &["preview", "--json", "--request", "-"][..],
        &["plan", "--json", "--request", "-", "-o", output],
        &[
            "write",
            "--json",
            "--request",
            "-",
            "--save-inverse",
            output,
        ],
    ] {
        assert_eq!(failure(stdin(args, &request))["status"], "rejected");
    }
    let digest = blake3::hash(legacy.as_bytes()).to_string();
    for args in [
        &["preview", "--json", "--plan", "-"][..],
        &[
            "apply",
            "--json",
            "-",
            "--expect",
            &digest,
            "--save-inverse",
            output,
        ],
    ] {
        assert_eq!(failure(stdin(args, &legacy))["status"], "rejected");
    }
    assert_eq!(fs::read(&a).unwrap(), b"A");
    assert_eq!(fs::read(&b).unwrap(), b"B");
    assert!(!c.exists() && !new.exists());
}

#[test]
fn old_grammar_commands_and_installations_are_inert() {
    let dir = tempfile::tempdir().unwrap();
    let home = dir.path();
    let grammars = home.join("grammars");
    fs::create_dir(&grammars).unwrap();
    let library = grammars.join("custom");
    fs::write(&library, b"not a library").unwrap();
    let manifest = grammars.join("manifest.json");
    let contents = json!({"grammars":[{
        "lang":"custom", "repo":"local", "symbol":"tree_sitter_custom",
        "extensions":["custom"], "library_path":library
    }]})
    .to_string();
    fs::write(&manifest, &contents).unwrap();
    fs::write(home.join("a.custom"), "function first() {}").unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_identedit"))
            .env("IDENTEDIT_HOME", home)
            .current_dir(home)
            .args(args)
            .output()
            .unwrap()
    };

    for args in [
        &["grammar", "--help"][..],
        &["grammar", "install", "elixir", "--help"],
        &["grammar", "install", "custom", "--repo", "./local"],
    ] {
        let result = run(args);
        assert_eq!(result.status.code(), Some(2), "{result:?}");
        assert!(result.stdout.is_empty());
        assert!(
            String::from_utf8(result.stderr)
                .unwrap()
                .contains("grammar")
        );
    }
    let error = failure(run(&["read", "--json", "--list", "a.custom"]));
    assert_eq!(error["error"]["type"], "no_provider");
    assert_eq!(fs::read_to_string(&manifest).unwrap(), contents);
    assert_eq!(fs::read(&library).unwrap(), b"not a library");
    assert_eq!(fs::read_dir(&grammars).unwrap().count(), 2);
}
