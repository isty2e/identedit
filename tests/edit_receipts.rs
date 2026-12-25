mod common;

use common::{
    effects_without_base, failure, run_identedit, run_identedit_with_stdin, success, text_failure,
    text_success,
};
use serde_json::json;
use std::fs;

fn assert_json_line(bytes: &[u8]) {
    let line = bytes.strip_suffix(b"\n").expect("missing final LF");
    let value: serde_json::Value = serde_json::from_slice(line).unwrap();
    assert!(value.is_object());
    assert_eq!(line.len(), serde_json::to_vec(&value).unwrap().len());
}

#[test]
fn a_batch_reports_the_version_of_each_file_at_the_observed_phase() {
    let dir = tempfile::tempdir().unwrap();
    let [changed, same] = ["a", "b"].map(|name| {
        let root = dir.path().join(name);
        fs::create_dir(&root).unwrap();
        root.join("Cargo.toml")
    });
    let check = dir.path().join("guard");
    fs::write(&changed, "edition = \"2021\"\r\n").unwrap();
    fs::write(&same, "edition = \"2024\"\r\n").unwrap();
    fs::write(&check, [0xff]).unwrap();
    let bases = || {
        let paths = [&changed, &same, &check].map(|p| p.to_str().unwrap());
        let page = success(run_identedit(
            &[&["read", "--base-only", "--json"][..], &paths].concat(),
        ));
        page["files"].clone()
    };
    let before = bases();
    let edit = json!({"target":{"config_path":{"path":["edition"]}},"op":{"type":"replace","text":"\"2024\""}});
    let request = json!({"version":1,"files":[
        {"file":check,"base":"current","edits":[]},
        {"file":same,"base":"current","edits":[edit]},
        {"file":changed,"base":"current","edits":[edit]}
    ]})
    .to_string();
    let preview = success(run_identedit_with_stdin(
        &["preview", "--json", "--request", "-"],
        &request,
    ));
    let text = text_success(run_identedit_with_stdin(
        &["preview", "--request", "-"],
        &request,
    ));
    let summary = text
        .strip_suffix(preview["diff"]["text"].as_str().unwrap())
        .unwrap();
    assert_eq!(
        summary,
        format!(
            "preview: 1 of 3 files would change\n  would change {} (syntax: 0 findings)\n  unchanged {} (syntax: 0 findings)\n  check only {}\n",
            json!(changed),
            json!(same),
            json!(check)
        )
    );
    for (name, flags, expected) in [
        ("full", &[][..], text.as_str()),
        ("brief", &["--no-diff"][..], summary),
    ] {
        let path = dir.path().join(name);
        let args = [
            "plan",
            "--preview",
            "--request",
            "-",
            "-o",
            path.to_str().unwrap(),
        ];
        let planned = text_success(run_identedit_with_stdin(
            &[&args[..], flags].concat(),
            &request,
        ));
        let digest = blake3::hash(&fs::read(&path).unwrap());
        assert_eq!(
            planned,
            format!("planned: {} plan_digest={digest}\n{expected}", json!(path))
        );
    }
    let committed = success(run_identedit_with_stdin(
        &["write", "--json", "--request", "-", "--no-diff"],
        &request,
    ));
    let after = bases();
    let unchanged = text_success(run_identedit_with_stdin(
        &["write", "--request", "-"],
        &request,
    ));
    assert!(unchanged.starts_with("committed: no changes (3 files checked)\n"));
    assert_eq!(unchanged.matches("unchanged ").count(), 2);
    assert!(unchanged.ends_with(&format!("check only {}\n", json!(check))));
    assert_eq!(fs::read(&changed).unwrap(), b"edition = \"2024\"\r\n");
    assert_ne!(after[0]["base"], after[1]["base"]);
    assert_ne!(before[0]["base"], after[0]["base"]);
    assert!(committed.get("diff").is_none());
    assert_eq!(
        effects_without_base(&preview),
        effects_without_base(&committed)
    );
    for (i, effect) in ["different_bytes", "same_bytes", "check_only"]
        .iter()
        .enumerate()
    {
        let proposed = &preview["file_effects"][i];
        assert_eq!(proposed["file"], before[i]["file"]);
        assert_eq!(proposed["effect"], *effect);
        assert_eq!(proposed["input_base"], before[i]["base"]);
        assert_eq!(
            committed["file_effects"][i]["result_base"],
            after[i]["base"]
        );
    }
}

#[test]
fn structured_output_is_one_line_even_for_multiline_diffs_and_errors() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("a");
    let saved = dir.path().join("plan");
    fs::write(&file, "a\n").unwrap();
    let edit = [
        file.to_str().unwrap(),
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
        "  b\nc  \n",
    ];
    let run = |args: &[&str]| {
        let output = run_identedit(args);
        assert_json_line(&output.stdout);
        success(output)
    };
    let plan = run(&[
        &["plan", "--preview", "--json", "-o", saved.to_str().unwrap()][..],
        &edit,
    ]
    .concat());
    let checked = run(&[&["preview", "--json"][..], &edit].concat());
    let applied = run(&[
        "apply",
        "--json",
        saved.to_str().unwrap(),
        "--expect",
        plan["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(plan["diff"], checked["diff"]);
    assert_eq!(checked["diff"], applied["diff"]);
    assert!(
        applied["diff"]["text"]
            .as_str()
            .unwrap()
            .contains("+  b\n+c  \n")
    );
    let stale = run_identedit(&["preview", "--json", "--plan", saved.to_str().unwrap()]);
    assert_json_line(&stale.stdout);
    assert_eq!(failure(stale)["status"], "rejected");

    let stale = text_failure(run_identedit(&[
        "preview",
        "--plan",
        saved.to_str().unwrap(),
        "--diff",
    ]));
    assert!(stale.starts_with("rejected: precondition_failed"));
    assert!(stale.contains("matches_proposed=true"));
    let missing = text_failure(run_identedit(&[
        "read",
        dir.path().join("missing").to_str().unwrap(),
    ]));
    assert!(missing.starts_with("failed: io_error"));
}

#[test]
fn text_distinguishes_the_saved_reviewed_applied_and_inverse_plans() {
    let dir = tempfile::tempdir().unwrap();
    let [file, plan, undo] = ["demo", "forward", "inverse"].map(|s| dir.path().join(s));
    let [f, p, u] = [&file, &plan, &undo].map(|path| path.to_str().unwrap());
    fs::write(f, "old").unwrap();
    let run = |args: &[&str]| text_success(run_identedit(args));
    let saved = run(&[
        "plan",
        f,
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text=--json",
        "-o",
        p,
    ]);
    let bytes = fs::read_to_string(p).unwrap();
    let digest = blake3::hash(bytes.as_bytes()).to_string();
    assert_eq!(
        saved,
        format!("planned: {} plan_digest={digest}\n", json!(p))
    );
    let reviewed = run(&["preview", "--plan", p, "--expect", &digest]);
    let diff = reviewed
        .strip_prefix(&format!(
            "preview: would change {}\nreviewed plan_digest={digest}\n",
            json!(f)
        ))
        .unwrap();
    assert!(diff.contains("+old--json"));
    assert_eq!(fs::read(f).unwrap(), b"old");

    let applied = text_success(run_identedit_with_stdin(
        &["apply", "-", "--expect", &digest, "--save-inverse", u],
        &bytes,
    ));
    let inverse = blake3::hash(&fs::read(u).unwrap()).to_string();
    assert_ne!(digest, inverse);
    assert_eq!(
        applied,
        format!(
            "committed: changed {}\napplied plan_digest={digest}\ninverse: {} plan_digest={inverse}\n{diff}",
            json!(f),
            json!(u)
        )
    );
    assert_eq!(fs::read(f).unwrap(), b"old--json");
    let restored = run(&["apply", u, "--expect", &inverse, "--no-diff"]);
    assert_eq!(
        restored,
        format!(
            "committed: changed {}\napplied plan_digest={inverse}\n",
            json!(f)
        )
    );
    assert_eq!(fs::read(f).unwrap(), b"old");
}

#[test]
fn a_no_op_reports_the_syntax_check_and_publishes_only_to_a_new_path() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("config.json");
    let undo = dir.path().join("undo");
    let f = file.to_str().unwrap();
    let u = undo.to_str().unwrap();
    fs::write(f, r#"{"port":80}"#).unwrap();
    let edit = [
        f,
        "--current",
        "--config-path",
        "port",
        "--replace",
        "--text",
        "80",
    ];
    let run = |cmd: &str, flags: &[&str]| run_identedit(&[&[cmd][..], &edit, flags].concat());
    let patch = run("preview", &["--diff"]);
    assert!(patch.status.success() && patch.stdout.is_empty() && patch.stderr.is_empty());
    let path = dir.path().join("forward");
    let flags = ["--preview", "--json", "-o", path.to_str().unwrap()];
    let no_op = success(run("plan", &flags));
    assert_eq!(no_op["would_change"], false);
    assert_eq!(no_op["diff"], json!({"text":""}));
    assert_eq!(no_op["file_effects"][0]["effect"], "same_bytes");
    let saved = fs::read(&path).unwrap();
    let conflict = failure(run("plan", &flags));
    assert_eq!(
        conflict["error"]["publication"],
        json!({"output":path,"published":false})
    );
    for key in ["diff", "would_change", "file_effects", "plan_digest"] {
        assert!(conflict.get(key).is_none());
    }
    assert_eq!(fs::read(path).unwrap(), saved);
    let flags = ["--no-diff", "--save-inverse", u];
    let result = text_success(run("write", &flags));
    let saved = fs::read(u).unwrap();
    let digest = blake3::hash(&saved);
    assert_eq!(
        result,
        format!(
            "committed: unchanged {} (syntax: 0 findings)\ninverse: {} plan_digest={digest}\n",
            json!(f),
            json!(u)
        )
    );
    let duplicate = text_failure(run("write", &flags));
    assert!(
        duplicate.starts_with(&format!(
            "rejected\nplan installation not attempted: {}\n",
            json!(u)
        )),
        "{duplicate}"
    );
    assert_eq!(fs::read(u).unwrap(), saved);
    assert_eq!(fs::read_to_string(f).unwrap(), r#"{"port":80}"#);
}

#[test]
fn large_batches_keep_the_entire_diff_and_write_every_edit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("batch.py");
    let functions = 150;
    let mut source = String::from("\u{feff}# 한글\r\n");
    let mut expected = source.clone();
    let mut edits = Vec::new();
    for i in 0..functions {
        let name = format!("func_{i}");
        let old = format!("def {name}(): return {i}");
        let new = format!("def {name}(): return 'value {i}'");
        let ending = if i % 2 == 0 { "\r\n" } else { "\n" };
        source.push_str(&old);
        source.push_str(ending);
        expected.push_str(&new);
        expected.push_str(ending);
        edits.push(json!({"target":{"selector":{"kind":"function_definition","name":name}},"op":{"type":"replace","text":new}}));
    }
    for reverse in [false, true] {
        if reverse {
            edits.reverse();
        }
        fs::write(&file, &source).unwrap();
        let request =
            json!({"version":1,"files":[{"file":file,"base":"current","edits":edits}]}).to_string();
        let submit = |cmd: &str| {
            success(run_identedit_with_stdin(
                &[cmd, "--json", "--request", "-"],
                &request,
            ))
        };
        let preview = submit("preview");
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
        let receipt = submit("write");
        assert!(preview.get("locations").is_none());
        assert!(receipt.get("locations").is_none());
        assert_eq!(receipt["diff"], preview["diff"]);
        let diff = receipt["diff"]["text"].as_str().unwrap();
        assert_eq!(diff.matches("+def func_").count(), functions);
        assert!(diff.contains("+def func_149(): return 'value 149'"));
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    }
}
