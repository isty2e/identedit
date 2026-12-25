mod common;

use common::{effects_without_base, failure, run_identedit, run_identedit_with_stdin, success};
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
        &["preview", "--request", "-"],
        &request,
    ));
    let committed = success(run_identedit_with_stdin(
        &["write", "--request", "-", "--no-diff"],
        &request,
    ));
    let after = bases();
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
    let plan = run(&[&["plan", "-o", saved.to_str().unwrap()][..], &edit].concat());
    let checked = run(&[&["preview"][..], &edit].concat());
    let applied = run(&[
        "apply",
        saved.to_str().unwrap(),
        "--expect",
        plan["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(checked["diff"], applied["diff"]);
    assert!(
        applied["diff"]["text"]
            .as_str()
            .unwrap()
            .contains("+  b\n+c  \n")
    );
    let stale = run_identedit(&["preview", "--plan", saved.to_str().unwrap()]);
    assert_json_line(&stale.stdout);
    assert_eq!(failure(stale)["status"], "rejected");

    for output in [
        run_identedit(&["preview", "--plan", saved.to_str().unwrap(), "--diff"]),
        run_identedit(&["read", dir.path().join("missing").to_str().unwrap()]),
    ] {
        assert_eq!(output.status.code(), Some(1));
        assert!(output.stdout.is_empty());
        assert_json_line(&output.stderr);
    }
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
        let submit =
            |cmd: &str| success(run_identedit_with_stdin(&[cmd, "--request", "-"], &request));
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
