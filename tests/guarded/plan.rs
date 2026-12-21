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
    fs::write(&request, first.to_string()).unwrap();
    let plan = |second: Value| {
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
            &second.to_string(),
        )
    };

    let error = rejected(plan(json!({"version":1,"files":[]})));
    assert_eq!(error["origins"], json!([{"input":1,"pointer":"/files"}]));
    assert!(!output.try_exists().unwrap());

    let result = plan(json!({"version":1,"files":[{"file":check,"base":"current","edits":[]}]}));
    assert!(result.status.success(), "{result:?}");
    assert!(result.stderr.is_empty());
    let receipt: Value = serde_json::from_slice(&result.stdout).unwrap();
    let bytes = fs::read(&output).unwrap();
    assert_eq!(
        receipt,
        json!({"status":"planned","output":output,"plan_digest":blake3::hash(&bytes).to_string()})
    );
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["sources"].as_array().unwrap().len(), 2);
    assert_eq!(saved["inputs"].as_array().unwrap().len(), 2);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(
            fs::metadata(output).unwrap().permissions().mode() & 0o777,
            0o600
        );
    }
    assert_eq!(fs::read(file).unwrap(), b"original");
    assert_eq!(fs::read(check).unwrap(), [0xff]);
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
