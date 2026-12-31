use std::io;

use serde_json::{Value, json};

use super::*;
use crate::plan::LoadedPlan;
use crate::request::Input;
use crate::tests::execute;

fn execute_with_hook<'a>(
    plan: &'a FixedPlan,
    mode: Mode<'a>,
    hook: impl FnMut(Step, &Path) -> io::Result<()>,
) -> Result<Receipt<'a>, IdenteditError> {
    super::execute_with_hook(plan, mode, true, hook)
}

fn batch(files: Value) -> FixedPlan {
    let bytes = serde_json::to_vec(&json!({"version": 1, "files": files})).unwrap();
    FixedPlan::bind(vec![Input::decode(0, &bytes).unwrap()]).unwrap()
}

fn entry(file: &Path, edits: Value) -> Value {
    let base = SourceSnapshot::read(file).unwrap().base.token().to_string();
    json!({"file":file, "base":base, "edits":edits})
}

fn replace(file: &Path, text: &str) -> Value {
    entry(
        file,
        json!([{"target":{"lines":[1,1]}, "op":{"type":"replace","text":text}}]),
    )
}

fn file_cause(error: IdenteditError, file: &Path, index: usize, scope: &str) -> IdenteditError {
    let IdenteditError::GuardedInput {
        source,
        origins,
        file: None,
    } = error
    else {
        panic!("{error:?}");
    };
    assert_eq!(
        json!(origins),
        json!([{
            "input":0,"pointer":format!("/files/{index}"),"file":file,"scope":scope
        }])
    );
    *source
}

fn identity(path: &Path) -> LiveIdentity {
    ApplyTarget::direct(path)
        .fingerprint()
        .unwrap()
        .live_identity()
        .unwrap()
}

#[cfg(unix)]
#[test]
fn a_parent_that_cannot_be_opened_for_sync_blocks_the_whole_batch() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let parent = root.join("z");
    fs::create_dir(&parent).unwrap();
    let [a, b] = [root.join("a"), parent.join("b")];
    for file in [&a, &b] {
        fs::write(file, "old").unwrap();
    }
    let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
    let originals = [&a, &b].map(|path| identity(path));
    let permissions = fs::metadata(&parent).unwrap().permissions();
    // Staging and renaming are allowed; opening the directory for sync is not.
    fs::set_permissions(&parent, fs::Permissions::from_mode(0o300)).unwrap();
    let can_open = fs::File::open(&parent).is_ok();
    let undo = root.join("undo");
    let result = execute(&plan, Mode::CommitWithInverse(&undo));
    fs::set_permissions(&parent, permissions).unwrap();

    if can_open {
        // Privileged processes may retain read access.
        assert_eq!(result.unwrap().report.change_count, 2);
    } else {
        let cause = file_cause(result.unwrap_err(), &b, 1, "source");
        assert!(matches!(
            cause,
            IdenteditError::Common(identedit_common::Error::Io { .. })
        ));
        assert_eq!([&a, &b].map(|path| identity(path)), originals);
        assert_eq!(fs::read_dir(&parent).unwrap().count(), 1);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 2);
    }
}

#[test]
fn last_temp_sync_failure_never_replaces_a_target_or_leaves_staging_files() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b] = ["a", "b"].map(|name| root.join(name));
    for file in [&a, &b] {
        fs::write(file, "old").unwrap();
    }
    let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
    let originals = [&a, &b].map(|path| identity(path));
    let undo = root.join("undo");
    let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, file| {
        if step == Step::SyncTemp && file == b {
            assert_eq!(identity(&a), originals[0]);
            return Err(io::Error::other("last sync"));
        }
        Ok(())
    })
    .unwrap_err();
    let failure = edit_failure(error);
    assert_eq!(failure["status"], "rejected");
    assert_eq!(failure["error"]["type"], "io_error");
    assert_eq!(
        failure["error"]["origins"],
        json!([{"input":0,"file":b,"pointer":"/files/1","scope":"source"}])
    );
    assert!(failure["error"].get("publication").is_none());
    assert_eq!([&a, &b].map(|path| identity(path)), originals);
    assert_eq!(fs::read_dir(root).unwrap().count(), 2);
}

#[test]
fn missing_check_identity_only_prevents_a_commit_with_replacements() {
    let dir = tempfile::tempdir().unwrap();
    let [a, check] = ["a", "check"].map(|name| dir.path().join(name));
    fs::write(&a, "old").unwrap();
    fs::write(&check, [0xff]).unwrap();
    for (mode, text) in [
        (Mode::Preview, "new"),
        (Mode::Commit, "old"),
        (Mode::Commit, "new"),
    ] {
        let plan = batch(json!([replace(&a, text), entry(&check, json!([]))]));
        for reserved in [[0; 16], [0xff; 16]] {
            let CheckedBatch {
                mut sources,
                action,
            } = preflight(&plan, mode, true).unwrap();
            sources
                .iter_mut()
                .find(|s| s.plan.is_check_only())
                .unwrap()
                .identity = LiveIdentity::windows((42, reserved));
            let result = apply_checked(&sources, action, &mut |_, _| panic!("unexpected write"));
            if matches!(mode, Mode::Commit) && text == "new" {
                let cause = file_cause(result.unwrap_err(), &check, 1, "source");
                assert!(
                    matches!(cause, IdenteditError::Common(identedit_common::Error::Io { path, source }) if
                    Path::new(&path) == check && source.kind() == io::ErrorKind::Unsupported)
                );
            } else {
                assert_eq!(result.unwrap().0, usize::from(text == "new"));
            }
        }
    }
}

#[test]
fn an_all_check_commit_can_save_an_inverse_without_file_ids() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("binary");
    let undo = dir.path().join("undo");
    fs::write(&file, [0xff]).unwrap();
    let plan = batch(json!([entry(&file, json!([]))]));
    let CheckedBatch {
        mut sources,
        action,
    } = preflight(&plan, Mode::CommitWithInverse(&undo), true).unwrap();
    sources[0].identity = None;
    let (count, outcome) = apply_checked(&sources, action, &mut |step, _| {
        assert!(matches!(step, Step::Inverse(_)));
        Ok(())
    })
    .unwrap();
    assert_eq!(count, 0);
    let bytes = fs::read(&undo).unwrap();
    assert_eq!(bytes, plan.encode().unwrap());
    assert_eq!(
        json!(outcome),
        json!({"status":"committed","changed":false,
        "inverse":{"output":undo,"plan_digest":blake3::hash(&bytes).to_string()}})
    );
}

#[test]
fn an_install_error_does_not_identify_the_file_at_the_plan_output() {
    for (inverse, competing) in [(false, true), (false, false), (true, true), (true, false)] {
        let dir = tempfile::tempdir().unwrap();
        let [file, output] = ["file", "plan"].map(|name| dir.path().join(name));
        fs::write(&file, "old").unwrap();
        let plan = batch(json!([replace(&file, "new")]));
        let before = identity(&file);
        let fault = |step| match step {
            PlanStep::Install if competing => fs::write(&output, "other"),
            PlanStep::ConfirmInstall => Err(io::ErrorKind::AlreadyExists.into()),
            _ => Ok(()),
        };
        let error = if inverse {
            execute_with_hook(
                &plan,
                Mode::CommitWithInverse(&output),
                |step, _| match step {
                    Step::SyncTemp => Ok(()),
                    Step::Inverse(step) => fault(step),
                    _ => panic!("unexpected target write"),
                },
            )
            .unwrap_err()
        } else {
            plan.publish_with_hook(&output, fault).unwrap_err()
        };
        assert!(
            matches!(&error, IdenteditError::PlanPublication { source, .. }
            if matches!(source.as_ref(), IdenteditError::Common(identedit_common::Error::Io { source, .. })
                if source.kind() == io::ErrorKind::AlreadyExists))
        );
        let option = if inverse {
            "--save-inverse"
        } else {
            "--output"
        };
        let failure = edit_failure_with_output(error, Some(option));
        assert_eq!(failure["status"], "rejected");
        assert_eq!(failure["error"]["type"], "io_error");
        let message = failure["error"]["message"].as_str().unwrap();
        assert!(message.contains(option), "{message}");
        assert_eq!(
            failure["error"]["publication"],
            json!({"output":output,"published":null})
        );
        let bytes = fs::read(&output).unwrap();
        if competing {
            assert_eq!(bytes, b"other");
        } else {
            LoadedPlan::decode(&bytes, None).unwrap();
        }
        assert_eq!(identity(&file), before);
        assert_eq!(fs::read(&file).unwrap(), b"old");
        assert_eq!(fs::read_dir(dir.path()).unwrap().count(), 2);
    }
}

#[cfg(unix)]
#[test]
fn inverse_publication_rechecks_entries_before_the_writer_rechecks_bytes() {
    use std::os::unix::fs::symlink;
    for redirect in [true, false] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let [a, b, check, alias, undo] =
            ["a", "b", "check", "link", "undo"].map(|name| root.join(name));
        fs::write(&a, "old").unwrap();
        fs::write(&b, "old").unwrap();
        fs::write(&check, [0xff]).unwrap();
        symlink(&root, &alias).unwrap();
        let operand = alias.join("check");
        let plan = batch(json!([
            replace(&a, "A"),
            replace(&b, "B"),
            entry(&check, json!([])),
            entry(&operand, json!([]))
        ]));
        let ids = [&a, &b].map(|file| identity(file));
        let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, file| {
            if step == Step::SyncTemp && file == b {
                if redirect {
                    fs::remove_file(&alias)?;
                    let other = root.join("other");
                    fs::create_dir(&other)?;
                    fs::write(other.join("check"), [0xff])?;
                    symlink(other, &alias)?;
                } else {
                    fs::write(&check, [0xfe])?;
                }
            }
            Ok(())
        })
        .unwrap_err();
        let failure = edit_failure_with_output(error, Some("--save-inverse"));
        assert_eq!(failure["status"], "rejected");
        let error = &failure["error"];
        let (kind, file, pointer, scope) = if redirect {
            ("path_changed", &operand, "/files/3", "entry")
        } else {
            ("precondition_failed", &check, "/files/2", "source")
        };
        assert_eq!(error["type"], kind);
        let message = error["message"].as_str().unwrap();
        assert!(
            !message.contains("--save-inverse") && !message.contains("output path"),
            "{message}"
        );
        assert_eq!(
            error["origins"],
            json!([{"input":0,"file":file,"pointer":pointer,"scope":scope}])
        );
        assert_eq!(
            error["publication"],
            json!({"output":undo,"published":!redirect})
        );
        assert_eq!(undo.is_file(), !redirect);
        assert_eq!([&a, &b].map(|file| identity(file)), ids);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 5);
    }
}

#[cfg(unix)]
#[test]
fn last_preparation_can_invalidate_any_source_before_the_first_install() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, check, same] = ["a", "b", "0", "z"].map(|name| root.join(name));
    for (stale, index) in [(&check, 3), (&same, 2), (&b, 1)] {
        for file in [&a, &b, &same] {
            fs::write(file, "old").unwrap();
        }
        fs::write(&check, [0xff]).unwrap();
        let plan = batch(json!([
            replace(&a, "A"),
            replace(&b, "B"),
            replace(&same, "old"),
            entry(&check, json!([]))
        ]));
        let original = identity(&a);
        let error = execute_with_hook(&plan, Mode::Commit, |step, file| {
            if step == Step::SyncTemp && file == b {
                fs::write(stale, [0xfe])?;
            }
            Ok(())
        })
        .unwrap_err();
        let error = file_cause(error, stale, index, "source");
        if stale == &check {
            assert!(matches!(
                error,
                IdenteditError::FilePreconditionFailed { .. }
            ));
        } else {
            assert!(
                matches!(error, IdenteditError::StaleText { path, .. } if path.as_os_str() == stale.as_os_str())
            );
        }
        assert_eq!(identity(&a), original);
        assert_eq!(fs::read(stale).unwrap(), [0xfe]);
        assert_eq!(fs::read_dir(&root).unwrap().count(), 4);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn a_hard_link_created_while_staging_rejects_the_batch_after_inverse_publication() {
    for index in 0..2 {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let [a, b, undo, other] = ["a", "b", "undo", "other"].map(|name| root.join(name));
        fs::write(&a, "old").unwrap();
        fs::write(&b, "old").unwrap();
        let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
        let linked = [&a, &b][index];
        let originals = [&a, &b].map(|path| identity(path));
        let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, file| {
            if step == Step::SyncTemp && file == b {
                fs::hard_link(linked, &other)?;
            }
            assert_ne!(step, Step::Install);
            Ok(())
        })
        .unwrap_err();
        let failure = edit_failure(error);
        assert_eq!(failure["status"], "rejected");
        assert_eq!(failure["error"]["type"], "hard_linked");
        assert_eq!(failure["error"]["origins"][0]["file"], json!(linked));
        assert_eq!(
            failure["error"]["publication"],
            json!({"output":undo,"published":true})
        );
        LoadedPlan::decode(&fs::read(&undo).unwrap(), None).unwrap();
        assert_eq!([&a, &b].map(|path| identity(path)), originals);
        assert_eq!(identity(&other), originals[index]);
    }
}

#[cfg(any(unix, windows))]
#[test]
fn a_late_hard_link_blocks_the_next_write_but_not_recovery_of_the_installed_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, installed, original] =
        ["a", "b", "installed", "original"].map(|name| root.join(name));
    fs::write(&a, "old").unwrap();
    fs::write(&b, "old").unwrap();
    let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
    let failure = failed_commit(&plan, |step, file| {
        if step == Step::SyncInstall && file == a {
            fs::hard_link(&a, &installed)?;
            fs::hard_link(&b, &original)?;
        }
        Ok(())
    });
    assert_eq!(failure["error"]["type"], "hard_linked");
    assert_eq!(
        failure["error"]["origins"],
        json!([
            {"input":0,"pointer":"/files/1","file":b,"scope":"source"}
        ])
    );
    assert_eq!(failure["status"], "rolled_back");
    assert_eq!(failure["restored"], json!([a]));
    assert_eq!(fs::read(a).unwrap(), b"old");
    assert_eq!(fs::read(installed).unwrap(), b"A");
    assert_eq!(fs::read(&b).unwrap(), b"old");
    assert_eq!(identity(&b), identity(&original));
}

fn substitute(path: &Path, bytes: &[u8]) -> io::Result<()> {
    let modified = fs::metadata(path)?.modified()?;
    let copy = path.with_extension("copy");
    fs::write(&copy, bytes)?;
    fs::File::options()
        .write(true)
        .open(&copy)?
        .set_modified(modified)?;
    fs::rename(copy, path)
}

#[test]
fn identical_copy_is_allowed_before_locking_but_not_after() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, check] = ["a", "z"].map(|name| root.join(name));
    fs::write(&a, "old").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let plan = batch(json!([replace(&a, "new"), entry(&check, json!([]))]));
    let error = execute_with_hook(&plan, Mode::Commit, |step, _| {
        if step == Step::SyncTemp {
            substitute(&check, &[0xff])?;
        }
        Ok(())
    })
    .unwrap_err();
    let cause = file_cause(error, &check, 1, "source");
    assert!(matches!(
        cause,
        IdenteditError::Common(identedit_common::Error::PathChanged { .. })
    ));
    assert_eq!(fs::read(&a).unwrap(), b"old");

    let undo = root.join("undo");
    let other = root.join("other");
    let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, _| {
        if step == Step::SyncTemp {
            substitute(&a, b"old")?;
            fs::hard_link(&a, &other)?;
        }
        Ok(())
    })
    .unwrap_err();
    let failure = edit_failure(error);
    assert_eq!(failure["status"], "rejected");
    assert_eq!(failure["error"]["type"], "path_changed");
    assert_eq!(
        failure["error"]["publication"],
        json!({"output":undo,"published":true})
    );
    assert_eq!(identity(&a), identity(&other));
    fs::remove_file(other).unwrap();

    execute(&plan, Mode::Commit).unwrap();
    assert_eq!(fs::read(a).unwrap(), b"new");
}

#[test]
fn a_reused_temporary_name_is_neither_installed_nor_cleaned_up() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let file = root.join("a");
    fs::write(&file, "old").unwrap();
    let plan = batch(json!([replace(&file, "new")]));
    let mut substitute = None;
    let error = execute_with_hook(&plan, Mode::Commit, |step, _| {
        if step == Step::Install {
            let path = fs::read_dir(&root)?
                .map(|e| e.unwrap().path())
                .find(|p| p != &file)
                .unwrap();
            let other = root.join("other");
            fs::write(&other, "other")?;
            fs::rename(other, &path)?;
            substitute = Some(path);
        }
        Ok(())
    })
    .unwrap_err();
    let cause = file_cause(error, &file, 0, "source");
    assert!(matches!(
        cause,
        IdenteditError::Common(identedit_common::Error::PathChanged { .. })
    ));
    assert_eq!(fs::read(file).unwrap(), b"old");
    assert_eq!(fs::read(substitute.unwrap()).unwrap(), b"other");
}

fn failed_commit(plan: &FixedPlan, hook: impl FnMut(Step, &Path) -> io::Result<()>) -> Value {
    let error = execute_with_hook(plan, Mode::Commit, hook).unwrap_err();
    edit_failure(error)
}

fn edit_failure(error: IdenteditError) -> Value {
    edit_failure_with_output(error, None)
}

fn edit_failure_with_output(error: IdenteditError, save_option: Option<&'static str>) -> Value {
    let error = error.into_edit_failure();
    let context = crate::error_response::ErrorContext {
        save_option,
        ..Default::default()
    };
    let response = crate::error_response::error_response(&error, context);
    let text = response.text().unwrap();
    let failure = serde_json::to_value(response).unwrap();
    assert!(
        text.starts_with(failure["status"].as_str().unwrap()),
        "{text}"
    );
    for key in ["unresolved", "restored"] {
        if let Some(paths) = failure[key].as_array() {
            for path in paths {
                assert!(text.contains(&format!("\n{key}: {path}\n")), "{text}");
            }
        }
    }
    if let Some(publication) = failure["error"].get("publication") {
        let state = match publication["published"].as_bool() {
            None => "installation uncertain",
            Some(true) => "installed",
            Some(false) => "installation not attempted",
        };
        let label = format!("\nplan {state}: {}\n", publication["output"]);
        assert!(
            text.find(&label).unwrap()
                < text
                    .find(failure["error"]["type"].as_str().unwrap())
                    .unwrap(),
            "{text}"
        );
    }
    for field in [
        "inverse",
        "changed",
        "would_change",
        "diff",
        "change_count",
        "checked_files",
        "file_effects",
    ] {
        assert!(failure.get(field).is_none(), "{failure}");
    }
    failure
}

#[test]
fn an_inverse_survives_rejection_and_both_recovery_outcomes() {
    for (index, block_restore, status) in [
        (0, false, "rejected"),
        (1, false, "rolled_back"),
        (1, true, "rollback_failed"),
    ] {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path().canonicalize().unwrap();
        let [a, b, undo] = ["a", "b", "undo"].map(|name| root.join(name));
        fs::write(&a, "old").unwrap();
        fs::write(&b, "old").unwrap();
        let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
        let fail_at = [&a, &b][index];
        let mut saved = Vec::new();
        let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, path| {
            if step == Step::Install {
                if path == a {
                    saved = fs::read(&undo)?;
                    LoadedPlan::decode(&saved, None).unwrap();
                }
                if path == fail_at {
                    return Err(io::Error::other("install failure"));
                }
            }
            if block_restore && step == Step::Restore {
                return Err(io::Error::other("recovery failure"));
            }
            Ok(())
        })
        .unwrap_err();
        let failure = edit_failure_with_output(error, Some("--save-inverse"));
        assert_eq!(failure["status"], status);
        assert_eq!(
            failure["error"]["publication"],
            json!({"output":undo,"published":true})
        );
        assert_eq!(failure["error"]["type"], "io_error");
        let message = failure["error"]["message"].as_str().unwrap();
        assert!(
            message.contains("install failure") && !message.contains("--save-inverse"),
            "{message}"
        );
        assert_eq!(
            failure["error"]["origins"],
            json!([{
                "input":0,"file":fail_at,"pointer":format!("/files/{index}"),"scope":"source"
            }])
        );
        if index == 0 {
            assert!(failure.get("restored").is_none());
        } else if block_restore {
            assert_eq!(failure["restored"], json!([]));
            assert_eq!(failure["unresolved"], json!([a]));
        } else {
            assert_eq!(failure["restored"], json!([a]));
            assert!(failure.get("unresolved").is_none());
        }
        assert_eq!(fs::read(&undo).unwrap(), saved);
        assert_eq!(
            fs::read_to_string(&a).unwrap(),
            if block_restore { "A" } else { "old" }
        );
        assert_eq!(fs::read(&b).unwrap(), b"old");
        assert_eq!(fs::read_dir(&root).unwrap().count(), 3);
    }
}

#[test]
fn the_same_inverse_can_pass_after_failed_recovery_or_commit() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [file, undo, other] = ["a", "undo", "other"].map(|name| root.join(name));
    fs::write(&file, "old").unwrap();
    let plan = batch(json!([replace(&file, "new")]));
    let mut reader = None;
    let error = execute_with_hook(&plan, Mode::CommitWithInverse(&undo), |step, _| {
        if step == Step::SyncInstall {
            reader = Some(ApplyTarget::direct(&file).lock(LockMode::Shared).unwrap());
            return Err(io::Error::other("sync failure"));
        }
        Ok(())
    })
    .unwrap_err();
    drop(reader);
    let failure = edit_failure(error);
    assert_eq!(failure["status"], "rollback_failed");
    assert_eq!(failure["unresolved"], json!([file]));
    assert!(
        failure["error"]["message"]
            .as_str()
            .unwrap()
            .contains("sync failure")
    );
    assert_eq!(
        failure["error"]["publication"],
        json!({"output":undo,"published":true})
    );
    let saved = fs::read(&undo).unwrap();
    let loaded = LoadedPlan::decode(&saved, None).unwrap();
    let preview = execute(&loaded.plan, Mode::Preview).unwrap();
    assert_eq!(preview.text[0].before, "new");
    assert_eq!(preview.text[0].after, "old");

    fs::write(&file, "old").unwrap();
    let receipt = json!(execute(&plan, Mode::CommitWithInverse(&other)).unwrap());
    assert_eq!(receipt["status"], "committed");
    let after_commit = execute(&loaded.plan, Mode::Preview).unwrap();
    assert_eq!(after_commit.text[0].before, preview.text[0].before);
    assert_eq!(after_commit.text[0].after, preview.text[0].after);
    assert_eq!(fs::read(&file).unwrap(), b"new");
}

#[test]
fn recovery_covers_every_visible_rename_even_if_confirmation_or_sync_fails() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, check] = ["a.py", "b", "guard"].map(|name| root.join(name));
    fs::write(&a, "def f(): pass\n").unwrap();
    fs::write(&b, "x").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let edits = json!([{"target":{"selector":{"kind":"function_definition","name":"f"}}, "op":{"type":"move", "destination":1,
        "gap":{"boundary":"end"}, "prefix":"α", "suffix":"!"}}]);
    let plan = batch(json!([
        entry(&a, edits),
        entry(&b, json!([])),
        entry(&check, json!([]))
    ]));
    for fail_at in [Step::Install, Step::ConfirmInstall, Step::SyncInstall] {
        let mut recovery_locked = false;
        let failure = failed_commit(&plan, |step, file| {
            if step == Step::Restore || step == Step::SyncInstall {
                assert!(matches!(
                    ApplyTarget::direct(&check).lock(LockMode::Exclusive),
                    Err(identedit_common::Error::ResourceBusy { .. })
                ));
                recovery_locked |= step == Step::Restore;
            }
            if step == fail_at && file == b {
                assert_eq!(fs::read(&a)?, b"\n");
                if step != Step::Install {
                    assert_eq!(fs::read_to_string(&b)?, "xαdef f(): pass!");
                }
                return Err(io::Error::other("forward failure"));
            }
            Ok(())
        });
        assert!(recovery_locked);
        ApplyTarget::direct(&check)
            .lock(LockMode::Exclusive)
            .unwrap();
        assert_eq!(failure["error"]["type"], "io_error");
        assert_eq!(
            failure["error"]["origins"],
            json!([{"input":0,"pointer":"/files/1","file":b,"scope":"source"}])
        );
        assert!(
            failure["error"]["message"]
                .as_str()
                .unwrap()
                .contains("forward failure")
        );
        assert_eq!(failure["status"], "rolled_back");
        assert_eq!(
            failure["restored"],
            if fail_at == Step::Install {
                json!([a])
            } else {
                json!([b, a])
            }
        );
        assert!(failure.get("unresolved").is_none());
        assert_eq!(fs::read(&a).unwrap(), b"def f(): pass\n");
        assert_eq!(fs::read(&b).unwrap(), b"x");
    }
    for mode in [Mode::Preview, Mode::Commit] {
        let report = json!(execute(&plan, mode).unwrap());
        assert_eq!(report["checked_files"], 3);
        assert_eq!(report["change_count"], 2);
        let rows = &report["file_effects"];
        assert_eq!(rows[0]["file"], json!(a));
        assert_eq!(rows[0]["effect"], "different_bytes");
        assert_eq!(rows[0]["diagnostics"]["total"], 0);
        assert_eq!(rows[1]["file"], json!(b));
        assert_eq!(rows[1]["effect"], "different_bytes");
        assert_eq!(rows[1]["scope"], "structural");
        assert_eq!(rows[1]["grammar"], "no_parser");
        assert_eq!(
            rows[1]["diagnostics"],
            json!({"status":"unavailable","reason":"unsupported_provider"})
        );
        let key = if matches!(mode, Mode::Preview) {
            "input_base"
        } else {
            "result_base"
        };
        assert_eq!(
            rows[2],
            json!({"file":check,"effect":"check_only","scope":"out_of_scope",
                   (key): SourceSnapshot::read(&check).unwrap().base.token().to_string()})
        );
    }
}

#[test]
fn a_later_target_replaced_by_an_identical_copy_is_not_overwritten() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b] = ["a", "b"].map(|name| root.join(name));
    for block_restore in [false, true] {
        for file in [&a, &b] {
            fs::write(file, "old").unwrap();
        }
        let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
        let mut copy = None;
        let failure = failed_commit(&plan, |step, file| {
            if step == Step::SyncInstall && file == a {
                substitute(&b, b"old")?;
                copy = Some(identity(&b));
            }
            if block_restore && step == Step::Restore && file == a {
                return Err(io::Error::other("cannot restore A"));
            }
            Ok(())
        });
        assert_eq!(failure["error"]["type"], "path_changed");
        assert_eq!(
            failure["error"]["origins"],
            json!([{"input":0,"pointer":"/files/1","file":b,"scope":"source"}])
        );
        assert!(failure["error"].get("suggestion").is_none());
        if block_restore {
            assert_eq!(failure["status"], "rollback_failed");
            assert_eq!(failure["unresolved"], json!([a]));
            assert_eq!(fs::read(&a).unwrap(), b"A");
        } else {
            assert_eq!(failure["status"], "rolled_back");
            assert_eq!(failure["restored"], json!([a]));
            assert_eq!(fs::read(&a).unwrap(), b"old");
        }
        assert_eq!(identity(&b), copy.unwrap());
        assert_eq!(fs::read(&b).unwrap(), b"old");
    }
}

#[test]
fn a_rename_onto_a_directory_fails_without_installing_the_second_file() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, original] = ["a", "b", "original"].map(|name| root.join(name));
    for file in [&a, &b] {
        fs::write(file, "old").unwrap();
    }
    let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
    let failure = failed_commit(&plan, |step, file| {
        if step == Step::Install && file == b {
            fs::rename(&b, &original)?;
            fs::create_dir(&b)?;
        }
        Ok(())
    });
    assert_eq!(failure["error"]["type"], "io_error");
    assert_eq!(failure["status"], "rolled_back");
    assert_eq!(failure["restored"], json!([a]));
    assert_eq!(fs::read(a).unwrap(), b"old");
    assert!(b.is_dir());
    assert_eq!(fs::read(original).unwrap(), b"old");
    assert_eq!(fs::read_dir(root).unwrap().count(), 3);
}

#[cfg(unix)]
#[test]
fn later_target_is_rechecked_after_the_first_visible_write() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b] = ["a", "b"].map(|name| root.join(name));
    fs::write(&a, "old").unwrap();
    fs::write(&b, "old").unwrap();
    use std::os::unix::fs::PermissionsExt;
    let mode = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
    fs::set_permissions(&a, fs::Permissions::from_mode(0o750)).unwrap();
    let plan = batch(json!([replace(&a, "A"), replace(&b, "B")]));
    let failure = failed_commit(&plan, |step, file| {
        if step == Step::SyncInstall && file == a {
            assert_eq!(mode(&a), 0o750);
            fs::write(&b, "other")?;
            fs::hard_link(&b, root.join("other"))?;
        }
        Ok(())
    });
    assert_eq!(failure["error"]["type"], "precondition_failed");
    assert_eq!(failure["error"]["matches_proposed"], false);
    assert_eq!(
        failure["error"]["origins"],
        json!([{"input":0,"pointer":"/files/1","file":b,"scope":"source"}])
    );
    assert_eq!(failure["status"], "rolled_back");
    assert_eq!(failure["restored"], json!([a]));
    assert_eq!(mode(&a), 0o750);
    assert_eq!(fs::read(a).unwrap(), b"old");
    assert_eq!(fs::read(b).unwrap(), b"other");
}

#[test]
fn result_base_identifies_installed_bytes_even_if_the_path_changes_before_delivery() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    let undo = dir.path().join("undo");
    fs::write(&file, "installed").unwrap();
    let expected = SourceSnapshot::read(&file).unwrap().base;
    for mode in [Mode::Commit, Mode::CommitWithInverse(&undo)] {
        fs::write(&file, "old").unwrap();
        let plan = batch(json!([replace(&file, "installed")]));
        let receipt = execute_with_hook(&plan, mode, |step, path| {
            if step == Step::SyncInstall {
                assert_eq!(fs::read(path)?, b"installed");
                fs::write(path, "later")?;
            }
            Ok(())
        })
        .unwrap();
        assert_eq!(fs::read(&file).unwrap(), b"later");
        assert_eq!(
            json!(receipt)["file_effects"][0]["result_base"],
            expected.token().to_string()
        );
    }
}

#[test]
fn unresolved_replacement_does_not_prevent_independent_recovery() {
    #[derive(Clone, Copy, PartialEq, Debug)]
    enum Fault {
        ChangedBytes,
        IdenticalCopy,
        Removed,
        Reader,
        Restore,
        ConfirmRestore,
        SyncRestore,
        LostRestore,
    }
    use Fault::*;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().canonicalize().unwrap();
    let [a, b, c] = ["a", "b", "c"].map(|name| root.join(name));
    for fault in [
        ChangedBytes,
        IdenticalCopy,
        Removed,
        Reader,
        Restore,
        ConfirmRestore,
        SyncRestore,
        LostRestore,
    ] {
        for file in [&a, &b, &c] {
            fs::write(file, "old").unwrap();
        }
        let plan = batch(json!([
            replace(&a, "new"),
            replace(&b, "new"),
            replace(&c, "new")
        ]));
        let mut reader = None;
        let failure = failed_commit(&plan, |step, file| {
            if file != b {
                return Ok(());
            }
            if step == Step::SyncInstall {
                match fault {
                    ChangedBytes => {
                        let modified = fs::metadata(&b)?.modified()?;
                        fs::write(&b, "own")?;
                        fs::File::options()
                            .write(true)
                            .open(&b)?
                            .set_modified(modified)?;
                    }
                    IdenticalCopy => substitute(&b, b"new")?,
                    Removed => fs::remove_file(&b)?,
                    Reader => {
                        reader = Some(ApplyTarget::direct(&b).lock(LockMode::Shared).unwrap())
                    }
                    Restore | ConfirmRestore | SyncRestore | LostRestore => {}
                }
                return Err(io::Error::other("forward failure"));
            }
            if step == Step::SyncRestore && fault == LostRestore {
                fs::write(&b, "own")?;
            }
            if (step == Step::Restore && fault == Restore)
                || (step == Step::ConfirmRestore && fault == ConfirmRestore)
                || (step == Step::SyncRestore && fault == SyncRestore)
            {
                return Err(io::Error::other("restore failure"));
            }
            Ok(())
        });
        drop(reader);
        assert_eq!(failure["status"], "rollback_failed", "{fault:?}: {failure}");
        assert_eq!(
            failure["error"]["origins"],
            json!([{"input":0,"pointer":"/files/1","file":b,"scope":"source"}])
        );
        assert_eq!(failure["restored"], json!([a]));
        assert_eq!(failure["unresolved"], json!([b]));
        assert!(
            failure["error"]["message"]
                .as_str()
                .unwrap()
                .contains("forward failure")
        );
        assert_eq!(fs::read(&a).unwrap(), b"old");
        assert_eq!(fs::read(&c).unwrap(), b"old");
        match fault {
            ChangedBytes | LostRestore => assert_eq!(fs::read(&b).unwrap(), b"own"),
            Removed => assert!(!b.try_exists().unwrap()),
            ConfirmRestore | SyncRestore => assert_eq!(fs::read(&b).unwrap(), b"old"),
            _ => assert_eq!(fs::read(&b).unwrap(), b"new"),
        }
    }
}

#[cfg(unix)]
fn delete_first_line(original: &SourceSnapshot) -> FixedPlan {
    batch(json!([{
        "file":original.binding.file, "base":original.base.token().to_string(),
        "edits":[{"target":{"lines":[1,1]}, "op":{"type":"delete"}}]
    }]))
}

#[cfg(unix)]
#[test]
fn recovery_uses_the_bound_location_after_an_alias_is_redirected() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let [parent, alias, other] = ["work", "alias", "other"].map(|name| dir.path().join(name));
    fs::create_dir(&parent).unwrap();
    fs::create_dir(&other).unwrap();
    fs::write(other.join("source"), "").unwrap();
    symlink(&parent, &alias).unwrap();
    let operand = alias.join("source");
    fs::write(&operand, "old").unwrap();
    let original = SourceSnapshot::read(&operand).unwrap();
    let plan = delete_first_line(&original);
    let failure = failed_commit(&plan, |step, _| {
        if step == Step::SyncInstall {
            fs::remove_file(&alias)?;
            symlink(&other, &alias)?;
            return Err(io::Error::other("redirected alias after write"));
        }
        Ok(())
    });
    assert_eq!(failure["status"], "rolled_back");
    assert_eq!(
        failure["error"]["origins"],
        json!([{"input":0,"pointer":"/files/0","file":operand,"scope":"source"}])
    );
    assert_eq!(failure["restored"], json!([original.binding.resolved]));
    assert_eq!(fs::read(original.binding.resolved).unwrap(), b"old");
    assert_eq!(fs::read(operand).unwrap(), b"");
}

#[cfg(unix)]
#[test]
fn final_byte_check_reports_the_supplied_operand_and_both_read_versions() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("alias");
    symlink(".", &link).unwrap();
    let file = link.join("source");
    for changed in ["two", "another value", ""] {
        fs::write(&file, "one").unwrap();
        let modified = fs::metadata(&file).unwrap().modified().unwrap();
        let before = SourceSnapshot::read(&file).unwrap();
        let plan = delete_first_line(&before);
        let error = execute_with_hook(&plan, Mode::Commit, |phase, _| {
            if phase == Step::SyncTemp {
                fs::write(&file, changed)?;
                fs::File::options()
                    .write(true)
                    .open(&file)?
                    .set_modified(modified)?;
            }
            Ok(())
        })
        .unwrap_err();
        let error = file_cause(error, &file, 0, "source");
        let IdenteditError::StaleText {
            path,
            expected,
            actual,
            matches_proposed,
        } = error
        else {
            panic!("{error}");
        };
        let after = SourceSnapshot::read(&file).unwrap();
        assert_eq!(after.bytes, changed.as_bytes());
        assert_eq!(path.as_os_str(), file.as_os_str());
        assert_eq!(expected, before.base);
        assert_eq!(actual, after.base);
        assert_eq!(matches_proposed, changed.is_empty());
    }
}

#[cfg(unix)]
#[test]
fn final_byte_check_does_not_attribute_stale_bytes_to_a_redirected_operand() {
    use std::os::unix::fs::symlink;

    let dir = tempfile::tempdir().unwrap();
    let link = dir.path().join("alias");
    let other = dir.path().join("other");
    fs::create_dir(&other).unwrap();
    symlink(".", &link).unwrap();
    let file = link.join("source");
    fs::write(&file, "one").unwrap();
    fs::write(other.join("source"), "unrelated").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let plan = delete_first_line(&original);
    let error = execute_with_hook(&plan, Mode::Commit, |phase, _| {
        if phase == Step::SyncTemp {
            fs::write(&file, "changed")?;
            fs::remove_file(&link)?;
            symlink(&other, &link)?;
        }
        Ok(())
    })
    .unwrap_err();
    let error = file_cause(error, &file, 0, "entry");
    assert!(
        matches!(error, IdenteditError::Common(identedit_common::Error::PathChanged { path }) if Path::new(&path) == file)
    );
    assert_eq!(fs::read(original.binding.resolved).unwrap(), b"changed");
    assert_eq!(fs::read(file).unwrap(), b"unrelated");
}
