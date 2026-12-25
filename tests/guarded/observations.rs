use std::fs;

use serde_json::{Value, json};

use super::common::effects_without_base;
use super::plan::receipt;
use super::{run_identedit, run_identedit_with_stdin, write_json};

#[test]
fn diagnostic_limits_are_per_file() {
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
        {"file":a,"base":"current","edits":[{"target":{"selector":{"kind":"class_definition","name":"Outer"}},
            "op":{"type":"scoped_regex","pattern":"pass","replacement":""}}]},
        {"file":b,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"delete"}}]}
    ]});
    let (plan, undo) = (plan.to_str().unwrap(), undo.to_str().unwrap());
    receipt(run_identedit_with_stdin(
        &["plan", "--json", "--request", "-", "-o", plan],
        &request.to_string(),
    ));
    let preview = receipt(run_identedit(&["preview", "--json", "--plan", plan]));
    assert_eq!(fs::read_to_string(&a).unwrap(), original);
    assert_eq!(fs::read_to_string(&b).unwrap(), second);
    let rows = &preview["file_effects"];
    assert_eq!(rows[0]["file"], json!(a));
    let findings = &rows[0]["diagnostics"];
    assert_eq!(findings["total"], 18);
    assert_eq!(findings["omitted"], 2);
    assert_eq!(findings["entries"].as_array().unwrap().len(), 16);
    let summary =
        crate::common::text_success(run_identedit(&["preview", "--plan", plan, "--no-diff"]));
    let (report_a, report_b) = summary.split_once(&json!(alias).to_string()).unwrap();
    assert!(report_a.contains("18 findings, 2 omitted"));
    let entries = findings["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|item| {
            let span = &item["span"];
            format!(
                "{} at proposed bytes {}..{}",
                item["kind"].as_str().unwrap(),
                span["start"],
                span["end"]
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(
        report_a
            .lines()
            .filter_map(|line| line.strip_prefix("    "))
            .collect::<Vec<_>>(),
        entries
    );
    assert!(
        report_b.contains("1 finding)")
            && report_b.ends_with("empty_block at proposed bytes 0..8\n"),
        "{report_b}"
    );
    assert_eq!(rows[1]["file"], json!(alias));
    assert_eq!(
        rows[1]["diagnostics"]["entries"],
        json!([{"kind":"empty_block","span":{"start":0,"end":8}}])
    );

    let commit = receipt(run_identedit(&[
        "apply",
        "--json",
        plan,
        "--expect",
        preview["plan_digest"].as_str().unwrap(),
        "--no-diff",
        "--save-inverse",
        undo,
    ]));
    assert!(commit.get("diff").is_none());
    assert_eq!(
        effects_without_base(&commit),
        effects_without_base(&preview)
    );
    assert_eq!(
        fs::read_to_string(&a).unwrap(),
        original.replace("pass", "")
    );
    assert_eq!(fs::read_to_string(&b).unwrap(), "class B:\n    \n");
    let restored = receipt(run_identedit(&[
        "apply",
        "--json",
        undo,
        "--expect",
        commit["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(fs::read_to_string(&a).unwrap(), original);
    assert_eq!(fs::read_to_string(&b).unwrap(), second);
    let immediate = write_json(&request);
    assert_eq!(immediate["file_effects"], commit["file_effects"]);
    for result in [&preview, &commit, &restored, &immediate] {
        assert!(result.get("structure_changes").is_none());
        for row in result["file_effects"].as_array().unwrap() {
            assert!(row.get("structure_changes").is_none());
        }
    }
}

#[test]
fn fixed_plans_keep_their_diagnostic_policy_even_for_matching_filenames_and_names() {
    let dir = tempfile::tempdir().unwrap();
    let [plan, undo] = ["change", "undo"].map(|name| dir.path().join(name));
    let files = ["a.py", "b.py", "c.py"].map(|name| dir.path().join(name));
    let original = "def f(): pass";
    let entries = files.each_ref().map(|file| {
        fs::write(file, original).unwrap();
        json!({"file":file,"base":"current","edits":[
            {"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"delete"}}
        ]})
    });
    let plan = plan.to_str().unwrap();
    let undo = undo.to_str().unwrap();
    receipt(run_identedit_with_stdin(
        &["plan", "--json", "--request", "-", "-o", plan],
        &json!({"version":1,"files":entries}).to_string(),
    ));
    // Simulate two v1 policies no longer produced for Python files.
    let mut saved: Value = serde_json::from_slice(&fs::read(plan).unwrap()).unwrap();
    saved["sources"][0]["action"]["text"]["reporting"]["structural"]["grammar"] =
        json!("installed");
    saved["sources"][2]["action"]["text"]["reporting"]["structural"] =
        json!({"provider":"fallback","grammar":"no_parser"});
    fs::write(plan, saved.to_string()).unwrap();
    let preview = receipt(run_identedit(&["preview", "--json", "--plan", plan]));
    let summary =
        crate::common::text_success(run_identedit(&["preview", "--plan", plan, "--no-diff"]));
    for (file, outcome) in files.iter().zip([
        "syntax unavailable: checker_unavailable",
        "syntax: 0 findings",
        "syntax unavailable: unsupported_provider",
    ]) {
        assert!(
            summary.contains(&format!("{} ({outcome})", json!(file))),
            "{summary}"
        );
    }
    let result = receipt(run_identedit(&[
        "apply",
        "--json",
        plan,
        "--expect",
        preview["plan_digest"].as_str().unwrap(),
        "--save-inverse",
        undo,
    ]));
    for file in &files {
        assert_eq!(fs::read(file).unwrap(), b"");
    }
    let restored = receipt(run_identedit(&[
        "apply",
        "--json",
        undo,
        "--expect",
        result["inverse"]["plan_digest"].as_str().unwrap(),
    ]));
    for file in &files {
        assert_eq!(fs::read_to_string(file).unwrap(), original);
    }

    let rows = &preview["file_effects"];
    let expected = effects_without_base(&preview);
    assert_eq!(effects_without_base(&result), expected);
    assert_eq!(effects_without_base(&restored), expected);
    assert_eq!(rows[0]["provider"], "tree-sitter-python");
    assert_eq!(rows[0]["grammar"], "installed");
    assert_eq!(
        rows[0]["diagnostics"],
        json!({"status":"unavailable","reason":"checker_unavailable"})
    );
    assert_eq!(rows[1]["provider"], "tree-sitter-python");
    assert_eq!(rows[1]["grammar"], "bundled");
    assert_eq!(rows[1]["diagnostics"]["status"], "checked");
    assert_eq!(rows[2]["provider"], "fallback");
    assert_eq!(rows[2]["grammar"], "no_parser");
    assert_eq!(
        rows[2]["diagnostics"],
        json!({"status":"unavailable","reason":"unsupported_provider"})
    );
}
