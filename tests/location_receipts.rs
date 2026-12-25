mod common;

use common::{run_identedit_with_stdin, success};
use serde_json::json;
use std::fs;

#[test]
fn location_limits_do_not_truncate_edits_or_diffs_and_origins_follow_input_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("batch.py");
    let functions = 150;
    let mut source = String::from("\u{feff}# 한글\r\n");
    let mut expected = source.clone();
    let mut spans = Vec::new();
    let mut edits = Vec::new();
    for i in 0..functions {
        let name = format!("func_{i}");
        let old = format!("def {name}(): return {i}");
        let new = format!("def {name}(): return 'value {i}'");
        let ending = if i % 2 == 0 { "\r\n" } else { "\n" };
        spans.push(json!({"start":source.len(),"end":source.len()+old.len()}));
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
        assert_eq!(receipt["locations"], preview["locations"]);
        assert_eq!(receipt["diff"], preview["diff"]);
        let locations = &receipt["locations"];
        assert_eq!(locations["total"], functions);
        assert_eq!(locations["omitted"], functions - 16);
        let entries = locations["entries"].as_array().unwrap();
        assert_eq!(entries.len(), 16);
        for (i, entry) in entries.iter().enumerate() {
            let index = if reverse { functions - 1 - i } else { i };
            assert_eq!(
                entry["origin"]["pointer"],
                format!("/files/0/edits/{index}")
            );
            assert_eq!(entry["span"], spans[i]);
        }
        let diff = receipt["diff"]["text"].as_str().unwrap();
        assert_eq!(diff.matches("+def func_").count(), functions);
        assert!(diff.contains("+def func_149(): return 'value 149'"));
        assert_eq!(fs::read_to_string(&file).unwrap(), expected);
    }
}
