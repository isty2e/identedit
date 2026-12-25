mod common;

use common::{failure, run_identedit, run_identedit_with_stdin, success};
use serde_json::json;
use std::fs;

// Use real requests and artifacts, so accepting a partial or last-key-wins
// decode has an observable consequence on disk.
fn malformed(valid: &str) -> Vec<Vec<u8>> {
    let mut cases = vec![vec![0xff, 0x00]];
    for input in [
        String::new(),
        " \t\r\n".into(),
        "null".into(),
        "[]".into(),
        "1".into(),
        "\"x\"".into(),
        format!("[{valid}]"),
        format!("\u{feff}{valid}"),
        format!("{valid}\0"),
        format!("{valid}{{}}"),
        valid[..valid.len() - 1].into(),
        valid.replacen('{', r#"{"unknown":null,"#, 1),
        valid.replacen('{', r#"{"version":1,"#, 1),
        valid.replacen(r#""version":1"#, r#""version":"1""#, 1),
    ] {
        assert_ne!(input, valid);
        cases.push(input.into_bytes());
    }
    cases
}

#[test]
fn requests_reject_malformed_framing_and_nested_members_before_sibling_writes_or_publication() {
    let dir = tempfile::tempdir().unwrap();
    let [target, input, plan] = ["target", "request", "plan"].map(|p| dir.path().join(p));
    fs::write(&target, "original").unwrap();
    let request = json!({"version":1,"files":[{"file":target,"base":"current","edits":[
        {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
    ]}]})
    .to_string();
    let sibling = dir.path().join("sibling");
    fs::write(&sibling, "untouched").unwrap();
    let first = json!({"version":1,"files":[{"file":sibling,"base":"current","edits":[
        {"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}}
    ]}]})
    .to_string();
    let mut cases = malformed(&request);
    for (before, after) in [
        (r#""file":"#, r#""base":"current","file":"#),
        (r#""boundary":"#, r#""boundary":"start","boundary":"#),
        (r#""text":"#, r#""text":"?","text":"#),
        (r#""type":"#, r#""extra":false,"type":"#),
        (r#""text":"!""#, r#""text":null"#),
        (r#""current""#, "null"),
    ] {
        let bad = request.replacen(before, after, 1);
        assert_ne!(bad, request);
        cases.push(bad.into_bytes());
    }
    for bytes in cases {
        fs::write(&input, &bytes).unwrap();
        for command in ["plan", "write"] {
            let mut args = vec![
                command,
                "--json",
                "--request",
                "-",
                "--request",
                input.to_str().unwrap(),
            ];
            if command == "plan" {
                args.extend(["-o", plan.to_str().unwrap()]);
            }
            let result = failure(run_identedit_with_stdin(&args, &first));
            assert_eq!(result["error"]["type"], "invalid_request", "{result}");
            assert_eq!(result["status"], "rejected");
            assert!(result.get("plan_digest").is_none());
            assert!(!plan.try_exists().unwrap());
            assert_eq!(fs::read(&sibling).unwrap(), b"untouched");
            assert_eq!(fs::read(&target).unwrap(), b"original");
        }
    }
}

#[test]
fn a_matching_digest_is_not_a_substitute_for_decoding_the_entire_plan() {
    let dir = tempfile::tempdir().unwrap();
    let [target, plan] = ["target", "plan"].map(|p| dir.path().join(p));
    fs::write(&target, "original").unwrap();
    let plan = plan.to_str().unwrap();
    success(run_identedit(&[
        "plan",
        "--json",
        target.to_str().unwrap(),
        "--current",
        "--boundary",
        "end",
        "--insert",
        "--text",
        "!",
        "-o",
        plan,
    ]));
    let valid = fs::read_to_string(plan).unwrap();
    let mut cases = malformed(&valid);
    for member in [r#""start":0,"start":"#, r#""junk":0,"start":"#] {
        let bad = valid.replacen(r#""start":"#, member, 1);
        assert_ne!(bad, valid);
        cases.push(bad.into_bytes());
    }
    for bytes in cases {
        fs::write(plan, &bytes).unwrap();
        let digest = blake3::hash(&bytes).to_string();
        let result = failure(run_identedit(&[
            "apply", "--json", plan, "--expect", &digest,
        ]));
        assert_eq!(result["error"]["type"], "invalid_request", "{result}");
        assert_eq!(result["status"], "rejected");
        assert!(result.get("changed").is_none());
        assert_eq!(fs::read(&target).unwrap(), b"original");
    }
}
