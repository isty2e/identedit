mod common;

use common::{failure, run_identedit, run_identedit_with_stdin, success};
use serde_json::{Value, json};
use std::fs;

fn submit(command: &str, request: &Value) -> Value {
    success(run_identedit_with_stdin(
        &[command, "--request", "-"],
        &request.to_string(),
    ))
}

#[test]
fn code_moves_use_literal_affixes_once_and_allow_interior_destination_edits() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a.js", "b.js"].map(|n| dir.path().join(n));
    let first = "function first() { return 1; }";
    let second = "function second() { return 2; }";
    let prefix = "\n// 💡 $0\n";
    let suffix = "\r\n// suffix\r\n";
    let moved = format!("{prefix}{first}{suffix}");
    for cross_file in [false, true] {
        for before in [false, true] {
            let source = if cross_file {
                format!("{first}\r\n")
            } else {
                format!("{first}\r\n\r\n{second}\r\n")
            };
            let receiver = format!("{second}\r\n");
            fs::write(&a, &source).unwrap();
            fs::write(&b, &receiver).unwrap();
            let gap = if before {
                json!({"before":{"selector":{"kind":"function_declaration","name":"second"}}})
            } else {
                json!({"after":{"selector":{"kind":"function_declaration","name":"second"}}})
            };
            let destination = usize::from(cross_file);
            let mut request = json!({"version":1,"files":[{"file":a,"base":"current","edits":[
                {"target":{"selector":{"kind":"function_declaration","name":"first"}},"op":{"type":"move","destination":destination,"gap":gap,"prefix":prefix,"suffix":suffix}}
            ]}]});
            if cross_file {
                request["files"]
                    .as_array_mut()
                    .unwrap()
                    .push(json!({"file":b,"base":"current","edits":[]}));
            }
            request["files"][destination]["edits"].as_array_mut().unwrap().push(json!({
                "target":{"selector":{"kind":"function_declaration","name":"second"}},"op":{"type":"scoped_regex","pattern":"2","replacement":"20"}
            }));
            let preview = submit("preview", &request);
            assert_eq!(fs::read_to_string(&a).unwrap(), source);
            assert_eq!(fs::read_to_string(&b).unwrap(), receiver);
            let receipt = submit("write", &request);
            assert_eq!(receipt["locations"], preview["locations"]);
            assert_eq!(receipt["locations"]["total"], 3);
            assert_eq!(receipt["file_effects"], preview["file_effects"]);
            for row in receipt["file_effects"].as_array().unwrap() {
                assert_eq!(row["diagnostics"]["total"], 0, "{row}");
            }
            let updated = second.replace('2', "20");
            let joined = if before {
                format!("{moved}{updated}\r\n")
            } else {
                format!("{updated}{moved}\r\n")
            };
            if cross_file {
                assert_eq!(fs::read_to_string(&a).unwrap(), "\r\n");
                assert_eq!(fs::read_to_string(&b).unwrap(), joined);
            } else {
                assert_eq!(fs::read_to_string(&a).unwrap(), format!("\r\n\r\n{joined}"));
                assert_eq!(fs::read_to_string(&b).unwrap(), receiver);
            }
        }
    }
}

#[test]
fn python_moves_neither_infer_indentation_nor_block_on_invalid_composed_syntax() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("methods.py");
    let first = "def first(self):\r\n        return 1";
    let second = "def second(self):\r\n        return 2";
    for prefix in [None, Some(""), Some("\r\n    ")] {
        let source = format!("class Box:\r\n    {first}\r\n    {second}\r\n");
        fs::write(&path, &source).unwrap();
        let mut op = json!({"type":"move","destination":0,"gap":{"after":{"selector":{"kind":"function_definition","name":"second"}}}});
        if let Some(prefix) = prefix {
            op["prefix"] = json!(prefix);
        }
        let request = json!({"version":1,"files":[{"file":path,"base":"current","edits":[
            {"target":{"selector":{"kind":"function_definition","name":"first"}},"op":op}
        ]}]});
        let receipt = submit("write", &request);
        let prefix = prefix.unwrap_or_default();
        assert_eq!(
            fs::read_to_string(&path).unwrap(),
            format!("class Box:\r\n    \r\n    {second}{prefix}{first}\r\n")
        );
        let diagnostics = &receipt["file_effects"][0]["diagnostics"];
        if prefix.is_empty() {
            assert_eq!(
                diagnostics["entries"][0]["kind"], "syntax_error",
                "{receipt}"
            );
        } else {
            assert_eq!(diagnostics["total"], 0, "{receipt}");
        }
    }
}

#[test]
fn both_halves_of_a_saved_move_are_guarded_even_outside_the_selected_nodes() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, plan] = ["a.js", "b.js", "plan"].map(|n| dir.path().join(n));
    let original = "function f() {}\n";
    for file in [&a, &b] {
        fs::write(file, original).unwrap();
    }
    let request = json!({"version":1,"files":[
        {"file":a,"base":"current","edits":[{"target":{"selector":{"kind":"function_declaration","name":"f"}},"op":{
            "type":"move","destination":1,"gap":{"before":{"selector":{"kind":"function_declaration","name":"f"}}},"suffix":"\n"
        }}]},
        {"file":b,"base":"current","edits":[]}
    ]});
    let plan = plan.to_str().unwrap();
    let saved = success(run_identedit_with_stdin(
        &["plan", "--request", "-", "-o", plan],
        &request.to_string(),
    ));
    let apply = || {
        run_identedit(&[
            "apply",
            plan,
            "--expect",
            saved["plan_digest"].as_str().unwrap(),
        ])
    };
    for (changed, other) in [(&a, &b), (&b, &a)] {
        let different = format!("{original}// new\n");
        fs::write(changed, &different).unwrap();
        let result = failure(apply());
        assert_eq!(result["error"]["type"], "precondition_failed");
        assert_eq!(fs::read_to_string(changed).unwrap(), different);
        assert_eq!(fs::read_to_string(other).unwrap(), original);
        fs::write(changed, original).unwrap();
    }
    success(apply());
    assert_eq!(fs::read_to_string(a).unwrap(), "\n");
    assert_eq!(fs::read_to_string(b).unwrap(), original.repeat(2));
}
