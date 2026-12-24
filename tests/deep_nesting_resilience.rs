mod common;

use common::{failure, run_identedit, success};
use std::fs;

#[test]
fn deep_configuration_and_code_traversal_never_panics() {
    let directory = tempfile::tempdir().unwrap();
    for depth in [16, 64, 128, 256, 384, 768, 1024, 1536, 2048, 3072, 4096] {
        for (name, kind, source, count) in [
            (
                "deep.json",
                "element",
                format!("{}0{}", "[".repeat(depth), "]".repeat(depth)),
                depth,
            ),
            (
                "deep.py",
                "module",
                format!("value = {}1{}\n", "(".repeat(depth), ")".repeat(depth)),
                1,
            ),
        ] {
            let file = directory.path().join(name);
            fs::write(&file, source).unwrap();
            let output = run_identedit(&[
                "read",
                "--json",
                "--list",
                "--kind",
                kind,
                file.to_str().unwrap(),
            ]);
            if output.status.success() {
                assert_eq!(
                    success(output)["files"][0]["match_count"],
                    count,
                    "{name} at depth {depth}"
                );
            } else {
                let result = failure(output);
                assert!(
                    matches!(
                        result["error"]["type"].as_str(),
                        Some("parse_failure" | "invalid_request")
                    ),
                    "{name} at depth {depth}: {result}"
                );
            }
        }
    }
}
