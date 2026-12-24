use std::fs;
use std::process::Command;

use serde_json::{Value, json};

use super::plan::receipt;
use super::{run_identedit, run_identedit_with_stdin, write_json};

#[test]
fn diagnostics_are_per_file_even_when_locations_run_out() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, alias, plan, undo] =
        ["a.py", "b.py", "./b.py", "plan", "undo"].map(|name| dir.path().join(name));
    let mut original = String::from("class Outer:\n");
    for i in 0..18 {
        original.push_str(&format!("    class C{i}:\n        pass\n"));
    }
    let second = "class B:\n    def f(self): pass\n";
    fs::write(&a, &original).unwrap();
    fs::write(&b, second).unwrap();
    let request = json!({"version":1,"files":[
        {"file":alias,"base":"current","edits":[]},
        {"file":a,"base":"current","edits":[{"target":{"symbol":"Outer"},
            "op":{"type":"scoped_regex","pattern":"pass","replacement":""}}]},
        {"file":b,"base":"current","edits":[{"target":{"symbol":"B.f"},"op":{"type":"delete"}}]}
    ]});
    let (plan, undo) = (plan.to_str().unwrap(), undo.to_str().unwrap());
    receipt(run_identedit_with_stdin(
        &["plan", "--request", "-", "-o", plan],
        &request.to_string(),
    ));
    let preview = receipt(run_identedit(&["preview", "--plan", plan]));
    assert_eq!(fs::read_to_string(&a).unwrap(), original);
    assert_eq!(fs::read_to_string(&b).unwrap(), second);
    let rows = &preview["file_effects"];
    assert_eq!(preview["locations"]["omitted"], 3);
    assert_eq!(rows[0]["file"], json!(a));
    let findings = &rows[0]["diagnostics"];
    assert_eq!(findings["total"], 18);
    assert_eq!(findings["omitted"], 2);
    assert_eq!(findings["entries"].as_array().unwrap().len(), 16);
    assert_eq!(rows[1]["file"], json!(alias));
    assert_eq!(
        rows[1]["diagnostics"]["entries"],
        json!([{"kind":"empty_block","span":{"start":0,"end":8}}])
    );

    let commit = receipt(run_identedit(&[
        "apply",
        plan,
        "--expect",
        preview["plan_digest"].as_str().unwrap(),
        "--no-diff",
        "--save-inverse",
        undo,
    ]));
    assert!(commit.get("diff").is_none());
    assert_eq!(commit["file_effects"], *rows);
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        original.replace("pass", "")
    );
    assert_eq!(fs::read_to_string(&b).unwrap(), "class B:\n    \n");
    let restored = receipt(run_identedit(&[
        "apply",
        undo,
        "--expect",
        commit["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read_to_string(&a).unwrap(), original);
    assert_eq!(fs::read_to_string(&b).unwrap(), second);
    let immediate = write_json(&request);
    assert_eq!(immediate["file_effects"], *rows);
    for result in [&preview, &commit, &restored, &immediate] {
        assert!(result.get("structure_changes").is_none());
        for row in result["file_effects"].as_array().unwrap() {
            assert!(row.get("structure_changes").is_none());
        }
    }
}

#[test]
fn a_missing_installed_checker_cannot_borrow_its_bundled_namesake() {
    let dir = tempfile::tempdir().unwrap();
    let [source, plan, undo] = ["a.py", "change", "undo"].map(|name| dir.path().join(name));
    let run = |args: &[&str]| {
        receipt(
            Command::new(env!("CARGO_BIN_EXE_identedit"))
                .env("IDENTEDIT_HOME", dir.path())
                .current_dir(dir.path())
                .args(args)
                .output()
                .unwrap(),
        )
    };
    fs::write(&source, "def f(): pass").unwrap();
    run(&[
        "plan",
        "a.py",
        "--current",
        "--symbol",
        "f",
        "--delete",
        "-o",
        "change",
    ]);
    // Simulate the policy recorded when a dynamic Python provider was available.
    let mut saved: Value = serde_json::from_slice(&fs::read(&plan).unwrap()).unwrap();
    saved["sources"][0]["action"]["text"]["reporting"]["structural"]["grammar"] =
        json!("installed");
    fs::write(&plan, saved.to_string()).unwrap();
    let preview = run(&["preview", "--plan", "change"]);
    let result = run(&[
        "apply",
        "change",
        "--expect",
        preview["plan_digest"].as_str().unwrap(),
        "--save-inverse",
        undo.to_str().unwrap(),
    ]);
    assert_eq!(fs::read(&source).unwrap(), b"");
    assert_eq!(result["file_effects"], preview["file_effects"]);
    let restored = run(&[
        "apply",
        "undo",
        "--expect",
        result["inverse"]["plan_digest"].as_str().unwrap(),
    ]);
    assert_eq!(fs::read(&source).unwrap(), b"def f(): pass");
    assert_eq!(restored["file_effects"], preview["file_effects"]);
    let row = &preview["file_effects"][0];
    assert_eq!(row["provider"], "tree-sitter-python");
    assert_eq!(row["grammar"], "installed");
    assert_eq!(
        row["diagnostics"],
        json!({"status":"unavailable","reason":"checker_unavailable"})
    );
}
