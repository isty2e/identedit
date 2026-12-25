mod common;

use common::{failure, run_identedit, run_identedit_with_stdin, success};
use serde_json::{Value, json};
use std::fs;
use std::path::Path;

fn save(plan: &Path, request: Value) -> String {
    let receipt = success(run_identedit_with_stdin(
        &[
            "plan",
            "--json",
            "--request",
            "-",
            "-o",
            plan.to_str().unwrap(),
        ],
        &request.to_string(),
    ));
    receipt["plan_digest"].as_str().unwrap().to_owned()
}

fn rejected(output: std::process::Output, kind: &str) -> Value {
    let mut result = failure(output);
    assert_eq!(result["status"], "rejected", "{result}");
    assert_eq!(result["error"]["type"], kind, "{result}");
    for field in ["diff", "file_effects", "changed", "inverse"] {
        assert!(result.get(field).is_none(), "{result}");
    }
    result["error"].take()
}

#[test]
fn apply_returns_resource_busy_when_lock_is_already_held() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, check, plan, undo] = ["a", "b", "z", "plan", "undo"].map(|n| dir.path().join(n));
    fs::write(&a, "one").unwrap();
    fs::write(&b, "two").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let add = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}});
    let digest = save(
        &plan,
        json!({"version":1,"files":[
            {"file":a,"base":"current","edits":[add]},
            {"file":b,"base":"current","edits":[add]},
            {"file":check,"base":"current","edits":[]}
        ]}),
    );
    let plan = plan.to_str().unwrap();
    let preview = || run_identedit(&["preview", "--json", "--plan", plan]);
    let apply = || {
        run_identedit(&[
            "apply",
            "--json",
            plan,
            "--expect",
            &digest,
            "--save-inverse",
            undo.to_str().unwrap(),
        ])
    };
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(&check)
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    for output in [preview(), apply()] {
        let error = rejected(output, "resource_busy");
        assert_eq!(error["origins"][0]["file"], json!(check));
    }
    fs2::FileExt::unlock(&lock).unwrap();
    fs2::FileExt::try_lock_shared(&lock).unwrap();
    let reader = fs::File::open(&b).unwrap();
    fs2::FileExt::try_lock_shared(&reader).unwrap();
    let checked = success(preview());
    assert_eq!(checked["checked_files"], 3);
    let error = rejected(apply(), "resource_busy");
    assert_eq!(error["origins"][0]["file"], json!(b));
    assert!(!undo.try_exists().unwrap());
    assert_eq!(fs::read(&a).unwrap(), b"one");
    assert_eq!(fs::read(&b).unwrap(), b"two");
    fs2::FileExt::unlock(&reader).unwrap();
    drop(reader);
    let committed = success(apply());
    fs2::FileExt::unlock(&lock).unwrap();
    assert_eq!(
        common::effects_without_base(&committed),
        common::effects_without_base(&checked)
    );
    assert_eq!(fs::read(&a).unwrap(), b"one!");
    assert_eq!(fs::read(&b).unwrap(), b"two!");
    success(run_identedit(&[
        "apply",
        "--json",
        undo.to_str().unwrap(),
        "--expect",
        committed["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read(&a).unwrap(), b"one");
    assert_eq!(fs::read(&b).unwrap(), b"two");
    assert_eq!(fs::read(&check).unwrap(), [0xff]);
}

#[test]
fn apply_is_atomic_when_any_operation_fails_precondition() {
    let dir = tempfile::tempdir().unwrap();
    let [a, config, plan] = ["a", "z.toml", "plan"].map(|n| dir.path().join(n));
    fs::write(&a, "keep").unwrap();
    let original = "other = 'café'\n[defaults]\ntimeout = 1\n";
    fs::write(&config, original).unwrap();
    let digest = save(
        &plan,
        json!({"version":1,"files":[
            {"file":a,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}]},
            {"file":config,"base":"current","edits":[{"target":{"config_path":{"path":["defaults","timeout"]}},"op":{"type":"replace","text":"2"}}]}
        ]}),
    );
    let plan = plan.to_str().unwrap();
    let preview = || run_identedit(&["preview", "--json", "--plan", plan]);
    success(preview());
    for changed in [
        format!("{original}consumer = true\n").into_bytes(),
        original.replace('é', "e\u{301}").into_bytes(),
        original.replace('\n', "\r\n").into_bytes(),
        vec![0xff],
    ] {
        fs::write(&config, &changed).unwrap();
        for output in [
            preview(),
            run_identedit(&["apply", "--json", plan, "--expect", &digest]),
        ] {
            let error = rejected(output, "precondition_failed");
            assert_eq!(error["origins"][0]["file"], json!(config));
            assert_eq!(fs::read(&config).unwrap(), changed);
            assert_eq!(fs::read(&a).unwrap(), b"keep");
        }
    }
}

#[cfg(unix)]
#[test]
fn check_only_preserves_hard_links_and_nonadjacent_alias_conflicts_keep_input_order() {
    use std::os::unix::fs::{MetadataExt, PermissionsExt};
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c] = ["z", "b", "a"].map(|n| dir.path().join(n));
    fs::write(&a, [0xff]).unwrap();
    fs::hard_link(&a, &c).unwrap();
    fs::write(&b, "script").unwrap();
    fs::set_permissions(&b, fs::Permissions::from_mode(0o750)).unwrap();
    let mut request = json!({"version":1,"files":[
        {"file":a,"base":"current","edits":[]},
        {"file":b,"base":"current","edits":[{"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}]},
        {"file":c,"base":"current","edits":[]}
    ]});
    let write = |request: &Value| {
        run_identedit_with_stdin(&["write", "--json", "--request", "-"], &request.to_string())
    };
    let error = rejected(write(&request), "invalid_request");
    assert_eq!(
        error["origins"],
        json!([
            {"input":0,"pointer":"/files/0","file":a,"scope":"source"},
            {"input":0,"pointer":"/files/2","file":c,"scope":"source"}
        ])
    );
    assert_eq!(fs::read(&b).unwrap(), b"script");
    request["files"].as_array_mut().unwrap().pop();
    success(write(&request));
    assert_eq!(
        fs::metadata(&a).unwrap().ino(),
        fs::metadata(&c).unwrap().ino()
    );
    assert_eq!(fs::read(&a).unwrap(), [0xff]);
    assert_eq!(fs::metadata(&b).unwrap().mode() & 0o777, 0o750);
    assert_eq!(fs::read(&b).unwrap(), b"script!");
}

#[cfg(unix)]
#[test]
fn an_ancestor_link_cannot_redirect_a_saved_edit_to_an_identical_copy() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let [a, b, alias, leaf, plan] = ["a", "b", "alias", "leaf", "plan"].map(|n| dir.path().join(n));
    for folder in [&a, &b] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("file"), "same").unwrap();
    }
    symlink(&a, &alias).unwrap();
    symlink(a.join("file"), &leaf).unwrap();
    for unsupported in [&leaf, &a] {
        rejected(
            run_identedit(&[
                "write",
                "--json",
                unsupported.to_str().unwrap(),
                "--current",
                "--boundary",
                "end",
                "--insert",
                "--text",
                "!",
            ]),
            "invalid_request",
        );
    }
    let digest = save(
        &plan,
        json!({"version":1,"files":[{"file":alias.join("file"),"base":"current","edits":[
            {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
        ]}]}),
    );
    fs::remove_file(&alias).unwrap();
    symlink(&b, &alias).unwrap();
    rejected(
        run_identedit(&[
            "apply",
            "--json",
            plan.to_str().unwrap(),
            "--expect",
            &digest,
        ]),
        "path_changed",
    );
    for folder in [&a, &b] {
        assert_eq!(fs::read(folder.join("file")).unwrap(), b"same");
    }
}
