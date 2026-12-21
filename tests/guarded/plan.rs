use std::fs;
use std::path::Path;
use std::process::Output;

use serde_json::{Value, json};

use super::{run_identedit, run_identedit_with_stdin};

fn rejected(output: Output) -> Value {
    assert!(!output.status.success(), "{output:?}");
    assert!(output.stderr.is_empty(), "{output:?}");
    let mut response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["status"], "rejected");
    assert!(response.get("plan_digest").is_none());
    assert!(response.get("would_change").is_none());
    assert!(response.get("changed").is_none());
    for field in [
        "diff",
        "locations",
        "file_effects",
        "checked_files",
        "change_count",
    ] {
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
                "guarded",
                "plan",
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
    let preview = || run_identedit(&["guarded", "preview", output.to_str().unwrap()]);
    let checked = receipt(preview());
    assert_eq!(checked["status"], "preview");
    assert_eq!(checked["plan_digest"], planned["plan_digest"]);
    assert_eq!(checked["checked_files"], 2);
    assert_eq!(checked["change_count"], 1);
    assert_eq!(checked["would_change"], true);
    assert!(checked.get("changed").is_none());
    assert_eq!(checked["locations"]["entries"][0]["origin"]["input"], 0);
    assert_eq!(fs::read(&check).unwrap(), [0xff]);

    let digest = checked["plan_digest"].as_str().unwrap();
    let apply =
        |plan: &str| run_identedit_with_stdin(&["guarded", "apply", "-", "--expect", digest], plan);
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
    assert_eq!(committed["locations"], checked["locations"]);
    assert_eq!(fs::read(file).unwrap(), b"original private");
}

pub(super) fn receipt(result: Output) -> Value {
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty(), "{result:?}");
    serde_json::from_slice(&result.stdout).unwrap()
}

#[test]
fn pinned_digest_is_compared_before_locking_targets() {
    let dir = tempfile::tempdir().unwrap();
    let [file, saved] = ["file", "plan"].map(|p| dir.path().join(p));
    fs::write(&file, "old").unwrap();
    let planned = receipt(plan_to(&file, &saved));
    let digest = planned["plan_digest"].as_str().unwrap();
    let apply = || {
        run_identedit(&[
            "guarded",
            "apply",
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
    assert!(mismatch.get("request_pointers").is_none());
    // A concurrently spawned process can still hold a copy of the handle.
    fs2::FileExt::unlock(&lock).unwrap();
    drop(lock);
    assert_eq!(fs::read(&file).unwrap(), b"old");
    // The extra space is valid JSON. An unpinned apply accepts the supplied plan.
    receipt(run_identedit(&[
        "guarded",
        "apply",
        saved.to_str().unwrap(),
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
        for command in ["preview", "apply"] {
            let error = rejected(run_identedit_with_stdin(
                &["guarded", command, "-"],
                &input.to_string(),
            ));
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
        |flags: &[&str]| run_identedit(&[&["guarded", "preview", name][..], flags].concat());

    let mut json = receipt(preview(&[]));
    assert_eq!(json["plan_digest"], published["plan_digest"]);
    let diff = json.as_object_mut().unwrap().remove("diff").unwrap();
    assert!(diff.get("file_moves").is_none());
    let text = diff["text"].as_str().unwrap();
    assert!(text.contains("\n+!\n"), "{text}");
    let plain = preview(&["--diff", "--color", "never"]);
    assert!(plain.status.success(), "{plain:?}");
    assert_eq!(plain.stdout, text.as_bytes());
    assert_eq!(receipt(preview(&["--no-diff"])), json);

    let input = format!("{}\n", fs::read_to_string(&saved).unwrap());
    json["plan_digest"] = json!(blake3::hash(input.as_bytes()).to_string());
    assert_eq!(
        receipt(run_identedit_with_stdin(
            &["guarded", "preview", "-", "--no-diff"],
            &input
        )),
        json
    );
    let target = file.to_str().unwrap();
    let edit = [target, "--current", "--boundary", "end", "--insert", "!"];
    let other = dir.path().join("other.plan");
    let plan = [
        &[
            "guarded",
            "plan",
            "--no-diff",
            "-o",
            other.to_str().unwrap(),
        ][..],
        &edit,
    ]
    .concat();
    let patch = [&["guarded", "patch"][..], &edit].concat();
    let usage = |output: Output| {
        assert!(!output.status.success());
        assert!(output.stdout.is_empty());
        assert!(!output.stderr.is_empty());
    };
    usage(preview(&["--diff", "--no-diff"]));
    usage(preview(&["--color", "always"]));
    usage(run_identedit(&plan));
    for flags in [&["--diff"][..], &["--color", "never"]] {
        usage(run_identedit(&[&patch, flags].concat()));
        usage(run_identedit(
            &[&["guarded", "apply", name][..], flags].concat(),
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
    let base = &super::read(&["--mode", "base", a.to_str().unwrap()])["files"][0]["base"];
    let request = request.to_str().unwrap();
    let patch = ["guarded", "patch", "--request", request];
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
            "guarded",
            "plan",
            "--request",
            request,
            "-o",
            name,
        ]));
        let preview = ["guarded", "preview", name];
        let checked = receipt(run_identedit(&preview));
        let plain = run_identedit(&["guarded", "preview", name, "--diff", "--color", "never"]);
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
            checked["file_effects"],
            json!([
                {"file":a,"effect":left},{"file":b,"effect":right},{"file":check,"effect":"check_only"}
            ])
        );
        assert_eq!(checked["checked_files"], 3);
        assert_eq!(checked["would_change"], cross);
        assert_eq!(checked["change_count"], if cross { 2 } else { 0 });
        let origin = json!({"input":0,"pointer":"/files/0/edits/0"});
        let (dest, end) = if cross { (&b, 2) } else { (&a, 6) };
        assert_eq!(
            checked["locations"]["entries"],
            json!([
                {"file":a,"origin":origin,"span":{"start":0,"end":2},"role":"source"},
                {"file":dest,"origin":origin,"span":{"start":end,"end":end},"role":"destination"}
            ])
        );

        let apply = ["guarded", "apply", name];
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
        for args in [&patch[..], &apply[..]] {
            let mut committed = commit(args);
            assert_eq!(committed["status"], "committed");
            assert_eq!(committed["changed"], cross);
            for field in [
                "file_effects",
                "checked_files",
                "change_count",
                "locations",
                "diff",
            ] {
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
    let base = &super::read(&["--mode", "base", file.to_str().unwrap()])["files"][0]["base"];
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
            "guarded",
            command,
            "--request",
            checks.to_str().unwrap(),
            "--request",
            "-",
        ];
        run_identedit_with_stdin(&[&args[..], flags].concat(), &edit)
    };
    let name = plan.to_str().unwrap();
    receipt(run("plan", &["-o", name]));
    let preview = receipt(run_identedit(&["guarded", "preview", name]));
    assert_eq!(
        preview["file_effects"],
        json!([{"file":alias,"effect":"different_bytes"}])
    );
    let diff = preview["diff"]["text"].as_str().unwrap();
    assert!(diff.contains(alias.to_str().unwrap()), "{diff}");
    fs::write(&file, "old!").unwrap();
    let entry = rejected(run("patch", &[]));
    let source = rejected(run_identedit(&["guarded", "apply", name]));
    assert_eq!(entry["type"], "precondition_failed");
    assert_eq!(source["type"], entry["type"]);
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
    let preview = || run_identedit(&["guarded", "preview", saved.to_str().unwrap(), "--diff"]);

    for current in [b"!", b"\xff"] {
        fs::write(&file, current).unwrap();
        let error = rejected(preview());
        assert_eq!(error["type"], "precondition_failed");
        assert_eq!(error["matches_proposed"], current == b"!");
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
            .arg("guarded")
            .args(args)
            .output()
            .unwrap()
    };
    let absolute = a.join("file");
    let absolute = absolute.to_str().unwrap();
    let observed = super::read(&["--mode", "base", absolute]);
    let base = observed["files"][0]["base"].as_str().unwrap();
    for (operand, name) in [("file", "relative"), (absolute, "absolute")] {
        let saved = dir.path().join(name);
        let path = saved.to_str().unwrap();
        receipt(run(
            &a,
            &[
                "plan",
                operand,
                "--base",
                base,
                "--lines",
                "1",
                "1",
                "--replace",
                "same",
                "-o",
                path,
            ],
        ));
        let args = ["preview", path];
        let preview = receipt(run(&a, &args));
        assert_eq!(preview["would_change"], false);
        assert_eq!(preview["diff"]["text"], "");
        let committed = receipt(run(&a, &["apply", path]));
        assert_eq!(committed["status"], "committed");
        assert_eq!(committed["changed"], false);
        assert_eq!(committed["change_count"], 0);
        assert_eq!(committed["locations"], preview["locations"]);
        let elsewhere = run(&b, &args);
        if operand == "file" {
            assert_eq!(rejected(run(&b, &["apply", path]))["type"], "path_changed");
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
    run_identedit(&[
        "guarded",
        "plan",
        file.to_str().unwrap(),
        "--current",
        "--boundary",
        "end",
        "--insert",
        "!",
        "-o",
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
        let error = rejected(plan_to(&file, path));
        assert_eq!(
            error["publication"],
            json!({"output":path,"published":false})
        );
    }
    assert_eq!(fs::read(&file).unwrap(), b"modified");
    assert_eq!(fs::read(&empty).unwrap(), b"");
    assert_eq!(fs::read(&saved).unwrap(), original);
    assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 3);

    let usage = run_identedit(&["guarded", "plan", "--request", "-"]);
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
    fs::set_permissions(&parent, permissions).unwrap();

    if can_open {
        // Privileged processes can still sync the directory.
        assert!(result.status.success(), "{result:?}");
    } else {
        let error = rejected(result);
        assert_eq!(
            error["publication"],
            json!({"output":output,"published":true})
        );
    }
    let saved: Value = serde_json::from_slice(&fs::read(output).unwrap()).unwrap();
    assert_eq!(
        saved["sources"][0]["action"]["text"]["splices"][0]["replacement"],
        "!"
    );
    assert_eq!(fs::read(file).unwrap(), b"original");
}

#[cfg(unix)]
#[test]
fn dangling_output_is_neither_replaced_nor_followed() {
    let dir = tempfile::tempdir().unwrap();
    let [file, link, missing] = ["file", "link", "missing"].map(|p| dir.path().join(p));
    fs::write(&file, "original").unwrap();
    std::os::unix::fs::symlink(&missing, &link).unwrap();
    let error = rejected(plan_to(&file, &link));
    assert_eq!(error["publication"]["published"], false);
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

#[cfg(windows)]
#[test]
fn a_plan_cannot_be_an_alternate_stream_of_the_target() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    let stream = dir.path().join("file:plan");
    fs::write(&file, "original").unwrap();
    let error = rejected(plan_to(&file, &stream));
    assert_eq!(error["publication"]["published"], false);
    assert!(fs::read(stream).is_err());
    assert_eq!(fs::read(file).unwrap(), b"original");
}
