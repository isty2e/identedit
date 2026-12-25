mod common;

use std::fs;
use std::path::Path;
use std::process::Command;

fn edit(root: &Path, args: &[&str], preview: bool) -> String {
    let mut command = Command::new(env!("CARGO_BIN_EXE_identedit"));
    command
        .current_dir(root)
        .arg(if preview { "preview" } else { "write" })
        .arg("--current")
        .args(args);
    if preview {
        command.args(["--diff", "--color", "never"]);
    }
    let output = command.output().unwrap();
    assert!(
        output.status.success(),
        "{}",
        String::from_utf8_lossy(&output.stderr)
    );
    String::from_utf8(output.stdout).unwrap()
}

#[test]
fn line_preview_is_compact_and_preserves_surrounding_context() {
    let root = tempfile::tempdir().unwrap();
    let source = (1..=100).map(|n| format!("line {n}\n")).collect::<String>();
    fs::write(root.path().join("sample.txt"), &source).unwrap();
    let anchor = format!("50:{}", common::compute_line_hash("line 50"));
    let diff = edit(
        root.path(),
        &[
            "sample.txt",
            "--anchors",
            &anchor,
            "--replace",
            "--text",
            "changed",
        ],
        true,
    );
    assert!(diff.contains("@@ -47,7 +47,7 @@"), "{diff}");
    assert!(
        diff.contains(" line 49\n-line 50\n+changed\n line 51\n"),
        "{diff}"
    );
    assert!(diff.lines().count() < 15, "{diff}");
    assert_eq!(
        fs::read_to_string(root.path().join("sample.txt")).unwrap(),
        source
    );
}

#[test]
fn node_preview_exposes_the_actual_indentation_not_just_the_node_span() {
    let root = tempfile::tempdir().unwrap();
    let source = "class Processor:\n    def run(self):\n        return 1\n";
    fs::write(root.path().join("sample.py"), source).unwrap();
    let args = [
        "sample.py",
        "--kind",
        "function_definition",
        "--name",
        "run",
        "--replace",
        "--text",
        "    def run(self):\n            return 2",
    ];
    let diff = edit(root.path(), &args, true);
    assert!(diff.contains("-    def run(self):\n"), "{diff}");
    assert!(diff.contains("+        def run(self):\n"), "{diff}");
    assert!(diff.contains("+            return 2\n"), "{diff}");
    assert_eq!(
        fs::read_to_string(root.path().join("sample.py")).unwrap(),
        source
    );
    edit(root.path(), &args, false);
    assert_eq!(
        fs::read_to_string(root.path().join("sample.py")).unwrap(),
        "class Processor:\n        def run(self):\n            return 2\n"
    );
}

#[test]
fn preview_marks_missing_final_newlines_and_keeps_cr_bytes() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("sample.txt"), "a\r\nb").unwrap();
    let anchor = format!("2:{}", common::compute_line_hash("b"));
    let diff = edit(
        root.path(),
        &[
            "sample.txt",
            "--anchors",
            &anchor,
            "--replace",
            "--text",
            "B",
        ],
        true,
    );
    assert!(diff.contains(" a\r\n"), "{diff:?}");
    assert!(
        diff.contains("-b\n\\ No newline at end of file\n+B\n\\ No newline at end of file\n"),
        "{diff:?}"
    );
}

#[test]
fn unchanged_line_preview_is_empty() {
    let root = tempfile::tempdir().unwrap();
    fs::write(root.path().join("sample.txt"), "same\n").unwrap();
    let anchor = format!("1:{}", common::compute_line_hash("same"));
    assert!(
        edit(
            root.path(),
            &[
                "sample.txt",
                "--anchors",
                &anchor,
                "--replace",
                "--text",
                "same"
            ],
            true
        )
        .is_empty()
    );
}

#[cfg(unix)]
#[test]
fn unrepresentable_header_rejects_the_batch_before_commit_or_plan_publication() {
    use common::{failure, success};
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let name = "base\tother";
    for file in ["a", "base", name] {
        fs::write(root.join(file), "old\n").unwrap();
    }
    let insert = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"new\n"}});
    let request = json!({"version":1,"files":[
        {"file":"a","base":"current","edits":[insert]},
        {"file":name,"base":"current","edits":[insert]}
    ]});
    fs::write(root.join("request"), request.to_string()).unwrap();
    let run = |args: &[&str]| {
        Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(root)
            .args(args)
            .output()
            .unwrap()
    };
    let plan = success(run(&[
        "plan",
        "--json",
        "--request",
        "request",
        "-o",
        "plan",
    ]));
    let digest = plan["plan_digest"].as_str().unwrap();
    let combined = [
        "plan",
        "--preview",
        "--json",
        "--request",
        "request",
        "-o",
        "checked",
    ];
    for args in [
        &["preview", "--json", "--request", "request"][..],
        &combined,
        &[
            "write",
            "--json",
            "--request",
            "request",
            "--save-inverse",
            "undo",
        ],
        &[
            "apply",
            "--json",
            "plan",
            "--expect",
            digest,
            "--save-inverse",
            "undo",
        ],
    ] {
        let error = failure(run(args));
        assert_eq!(error["status"], "rejected");
        assert_eq!(error["error"]["type"], "invalid_request");
        assert_eq!(error["error"]["origins"][0]["file"], name);
        assert!(error["error"].get("publication").is_none());
        assert!(error.get("diff").is_none());
    }
    assert!(!root.join("checked").exists());
    let planned = success(run(&[&combined[..], &["--no-diff"]].concat()));
    assert_eq!(planned["status"], "planned");
    assert_eq!(planned["change_count"], 2);
    assert_eq!(planned["file_effects"][1]["file"], name);
    assert!(planned.get("diff").is_none());
    let saved = success(run(&[
        "preview",
        "--json",
        "--no-diff",
        "--plan",
        "checked",
        "--expect",
        planned["plan_digest"].as_str().unwrap(),
    ]));
    assert_eq!(planned["file_effects"], saved["file_effects"]);
    for (source, path) in [("--request", "request"), ("--plan", "plan")] {
        let error = common::text_failure(run(&["preview", source, path, "--diff"]));
        assert_eq!(error, common::text_failure(run(&["preview", source, path])));
        assert!(
            error.contains("invalid_request") && error.contains("--no-diff"),
            "{error}"
        );
        assert!(error.contains(&json!(name).to_string()));
    }
    let error = common::text_failure(run(&[
        "write",
        "--request",
        "request",
        "--save-inverse",
        "undo",
    ]));
    assert!(error.contains("rejected") && error.contains("invalid_request"));
    let text = common::text_success(run(&["preview", "--plan", "plan", "--no-diff"]));
    assert!(text.contains(&json!(name).to_string()));
    assert!(!text.contains("--- "));
    assert!(!root.join("undo").exists());
    for file in ["a", "base", name] {
        assert_eq!(fs::read(root.join(file)).unwrap(), b"old\n");
    }

    let commit = success(run(&[
        "apply",
        "--json",
        "plan",
        "--expect",
        digest,
        "--no-diff",
        "--save-inverse",
        "undo",
    ]));
    assert!(commit.get("diff").is_none());
    assert_eq!(commit["file_effects"][1]["file"], name);
    for file in ["a", name] {
        assert_eq!(fs::read(root.join(file)).unwrap(), b"old\nnew\n");
    }
    assert_eq!(fs::read(root.join("base")).unwrap(), b"old\n");
    let undo = commit["inverse"]["plan_digest"].as_str().unwrap();
    success(run(&[
        "apply",
        "--json",
        "undo",
        "--expect",
        undo,
        "--no-diff",
    ]));
    assert_eq!(fs::read(root.join(name)).unwrap(), b"old\n");
}

#[cfg(unix)]
#[test]
fn only_changed_bytes_need_a_header_and_it_uses_the_first_spelling() {
    use serde_json::json;

    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    fs::write(root.join("check\tbinary"), [0xff]).unwrap();
    fs::write(root.join(" name"), "old\n").unwrap();
    let anchor = format!("1:{}", common::compute_line_hash("old"));
    let preview = |first: &str, edit: &str, text: &str| {
        let request = json!({"version":1,"files":[
            {"file":"check\tbinary","base":"current","edits":[]},
            {"file":first,"base":"current","edits":[]},
            {"file":edit,"base":"current","edits":[{
                "target":{"anchors":[anchor,anchor]},"op":{"type":"replace","text":text}
            }]}
        ]});
        fs::write(root.join("request"), request.to_string()).unwrap();
        Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(root)
            .args(["preview", "--json", "--request", "request"])
            .output()
            .unwrap()
    };
    let unchanged = common::success(preview(" name", "./ name", "old"));
    assert_eq!(unchanged["diff"]["text"], "");
    let error = common::failure(preview(" name", "./ name", "new"));
    assert_eq!(error["error"]["origins"][0]["file"], " name");
    let safe = common::success(preview("./ name", " name", "new"));
    let diff = safe["diff"]["text"].as_str().unwrap();
    assert!(diff.starts_with("--- ./ name\t\n+++ ./ name\t\n"));
}

#[test]
fn colored_cli_diff_has_identical_line_endings_to_plain_output() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("sample.txt");
    let anchor = format!("1:{}", common::compute_line_hash("old"));
    for source in ["old\n", "old\r\n", "old"] {
        fs::write(&file, source).unwrap();
        let render = |color: &str| {
            let output = Command::new(env!("CARGO_BIN_EXE_identedit"))
                .current_dir(root.path())
                .args([
                    "preview",
                    "--current",
                    "sample.txt",
                    "--anchors",
                    &anchor,
                    "--replace",
                    "--text",
                    "new",
                    "--diff",
                    "--color",
                    color,
                ])
                .output()
                .unwrap();
            assert!(
                output.status.success(),
                "{}",
                String::from_utf8_lossy(&output.stderr)
            );
            String::from_utf8(output.stdout).unwrap()
        };
        let plain = render("never");
        let colored = render("always");
        assert!(colored.contains("\x1b["));
        let stripped = ["\x1b[31m", "\x1b[32m", "\x1b[36m", "\x1b[0m"]
            .into_iter()
            .fold(colored.clone(), |text, sequence| text.replace(sequence, ""));
        assert_eq!(stripped, plain, "{source:?}");
        assert!(!colored.contains("\n\x1b[0m"));
        assert_eq!(fs::read_to_string(&file).unwrap(), source);
    }
}

#[test]
fn config_preview_shows_only_the_local_json_member_insertion() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("sample.json");
    let source = "{\"zeta\": 1, \"alpha\": {}}\n";
    fs::write(&file, source).unwrap();
    let args = [
        "sample.json",
        "--config-path",
        "alpha.enabled",
        "--replace-or-create",
        "--text",
        "true",
    ];
    let diff = edit(root.path(), &args, true);
    assert!(diff.contains("-{\"zeta\": 1, \"alpha\": {}}\n"), "{diff}");
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
    edit(root.path(), &args, false);
    let updated = fs::read_to_string(&file).unwrap();
    assert_eq!(updated, "{\"zeta\": 1, \"alpha\": {\"enabled\":true}}\n");
    for line in updated.split_inclusive('\n') {
        assert!(diff.contains(&format!("+{line}")), "{diff}");
    }
    assert_eq!(diff.lines().count(), 5, "{diff}");
}

#[test]
fn large_node_preview_keeps_distant_changes_separate() {
    let root = tempfile::tempdir().unwrap();
    let file = root.path().join("sample.py");
    let source = large_function();
    fs::write(&file, &source).unwrap();
    let replacement = source
        .replace("first = 1", "first = 10")
        .replace("last = 2", "last = 20");
    let diff = edit(
        root.path(),
        &[
            "sample.py",
            "--kind",
            "function_definition",
            "--name",
            "sample",
            "--replace",
            "--text",
            replacement.trim_end_matches('\n'),
        ],
        true,
    );
    assert_eq!(diff.matches("--- ").count(), 1);
    assert_eq!(diff.matches("@@ -").count(), 2);
    assert!(diff.lines().count() < 25, "{diff}");
    assert!(diff.contains("-    first = 1\n+    first = 10\n"));
    assert!(diff.contains("-    last = 2\n+    last = 20\n"));
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

fn large_function() -> String {
    let middle: String = (0..1_000).map(|n| format!("    # context {n}\n")).collect();
    format!("def sample():\n    first = 1\n{middle}    last = 2\n    return first + last\n")
}

// Explicitly run in macOS/Linux CI. Ordinary unit/CLI tests need no patch tool.
#[test]
#[ignore = "requires an external patch executable; CI runs this explicitly"]
fn external_patch_replays_cli_previews_to_the_actual_apply_bytes() {
    let tool = std::env::var_os("IDENTEDIT_TEST_PATCH").unwrap_or_else(|| "patch".into());
    let version = Command::new(&tool)
        .arg("--version")
        .output()
        .expect("patch must be installed");
    assert!(version.status.success());
    let is_gnu = String::from_utf8_lossy(&version.stdout).contains("GNU patch");
    for before in [
        "",
        "a",
        "a\n",
        "a\r",
        "a\r\n",
        "a\rb\nc\r\n",
        "\u{feff}é\n終",
    ] {
        for insert in ["x", "x\n", "\r\n", "x\ry\n終"] {
            for target in ["start", "end"] {
                assert_external_round_trip(
                    &tool,
                    is_gnu,
                    "sample file.txt",
                    before,
                    &["--boundary", target, "--insert", "--text", insert],
                );
            }
        }
    }
    assert_external_round_trip(
        &tool,
        is_gnu,
        "sample.py",
        "class Processor:\n    def run(self):\n        return 1\n",
        &[
            "--kind",
            "function_definition",
            "--name",
            "run",
            "--replace",
            "--text",
            "    def run(self):\n            return 2",
        ],
    );
    assert_external_round_trip(
        &tool,
        is_gnu,
        "sample.json",
        "{\"zeta\": 1, \"alpha\": {}}\n",
        &[
            "--config-path",
            "alpha.enabled",
            "--replace-or-create",
            "--text",
            "true",
        ],
    );
    for before in ["old\n", "old\r\n", "a\rold\nc", "old"] {
        let anchor = format!(
            "1:{}",
            common::compute_line_hash(before.split(['\n', '\r']).next().unwrap())
        );
        assert_external_round_trip(
            &tool,
            is_gnu,
            "sample.txt",
            before,
            &["--anchors", &anchor, "--replace", "--text", "new"],
        );
        assert_external_round_trip(
            &tool,
            is_gnu,
            "sample.txt",
            before,
            &["--anchors", &anchor, "--delete"],
        );
    }
    assert_external_round_trip(
        &tool,
        is_gnu,
        "sample.toml",
        "# config\n[service]\nretries = 1 # keep\n",
        &[
            "--config-path",
            "service.retries",
            "--replace",
            "--text",
            "3",
        ],
    );
    let source = large_function();
    let replacement = source
        .replace("first = 1", "first = 10")
        .replace("last = 2", "last = 20");
    assert_external_round_trip(
        &tool,
        is_gnu,
        "sample.py",
        &source,
        &[
            "--kind",
            "function_definition",
            "--name",
            "sample",
            "--replace",
            "--text",
            replacement.trim_end_matches('\n'),
        ],
    );
    assert_external_round_trip(
        &tool,
        is_gnu,
        "nested/sample.txt",
        "old\r\n",
        &[
            "--anchors",
            &format!("1:{}", common::compute_line_hash("old")),
            "--replace",
            "--text",
            "new",
        ],
    );
}

fn assert_external_round_trip(
    tool: &std::ffi::OsStr,
    is_gnu: bool,
    name: &str,
    before: &str,
    options: &[&str],
) {
    use std::io::Write;
    use std::process::Stdio;

    let root = tempfile::tempdir().unwrap();
    let file = root.path().join(name);
    fs::create_dir_all(file.parent().unwrap()).unwrap();
    fs::write(&file, before).unwrap();
    let args: Vec<_> = std::iter::once(name)
        .chain(options.iter().copied())
        .collect();
    let diff = edit(root.path(), &args, true);
    assert_eq!(fs::read_to_string(&file).unwrap(), before);
    edit(root.path(), &args, false);
    let expected = fs::read(&file).unwrap();
    for binary in [false, true].into_iter().filter(|binary| !binary || is_gnu) {
        fs::write(&file, before).unwrap();
        let mut command = Command::new(tool);
        command.current_dir(root.path()).args(["-p0", "--batch"]);
        if binary {
            command.arg("--binary");
        }
        let mut child = command
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        child
            .stdin
            .take()
            .unwrap()
            .write_all(diff.as_bytes())
            .unwrap();
        let output = child.wait_with_output().unwrap();
        assert!(
            output.status.success(),
            "{before:?}, {options:?}, binary={binary}\n{diff:?}\n{}\n{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        assert_eq!(
            fs::read(&file).unwrap(),
            expected,
            "{before:?}, {options:?}, binary={binary}, {diff:?}"
        );
    }
}

#[test]
#[ignore = "requires an external patch executable; CI runs this explicitly"]
fn external_patch_replays_apply_preview_and_committed_diff() {
    use serde_json::{Value, json};
    use std::io::Write;
    use std::process::Stdio;

    let root = tempfile::tempdir().unwrap();
    let originals = [
        ("a file.py", "def first():\r\n    return 1\r\n"),
        ("z.py", "def first():\n    return 1"),
    ];
    for (name, source) in originals {
        fs::write(root.path().join(name), source).unwrap();
    }
    let request = json!({"version":1,"files": originals.iter().map(|(name,_)| json!({
        "file":name,"base":"current","edits":[{"target":{"selector":{"kind":"function_definition","name":"first"}},
        "op":{"type":"replace","text":"def first():\n    return 9"}}]
    })).collect::<Vec<_>>()});
    fs::write(root.path().join("request.json"), request.to_string()).unwrap();
    let execute = |args: &[&str]| {
        let output = Command::new(env!("CARGO_BIN_EXE_identedit"))
            .current_dir(root.path())
            .args(args)
            .output()
            .unwrap();
        assert!(output.status.success(), "{output:?}");
        String::from_utf8(output.stdout).unwrap()
    };
    let saved: Value = serde_json::from_str(&execute(&[
        "plan",
        "--json",
        "--request",
        "request.json",
        "-o",
        "change.plan",
    ]))
    .unwrap();
    let digest = saved["plan_digest"].as_str().unwrap();
    let preview = execute(&[
        "preview",
        "--plan",
        "change.plan",
        "--expect",
        digest,
        "--diff",
        "--color",
        "never",
    ]);
    for (name, source) in originals {
        assert_eq!(fs::read_to_string(root.path().join(name)).unwrap(), source);
    }
    let committed: Value = serde_json::from_str(&execute(&[
        "apply",
        "--json",
        "change.plan",
        "--expect",
        digest,
    ]))
    .unwrap();
    assert_eq!(committed["plan_digest"], digest);
    assert_eq!(committed["diff"]["text"], preview);
    let expected: Vec<_> = originals
        .iter()
        .map(|(name, _)| fs::read(root.path().join(name)).unwrap())
        .collect();
    for (name, source) in originals {
        fs::write(root.path().join(name), source).unwrap();
    }
    let tool = std::env::var_os("IDENTEDIT_TEST_PATCH").unwrap_or_else(|| "patch".into());
    let mut child = Command::new(tool)
        .current_dir(root.path())
        .args(["-p0", "--batch"])
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .unwrap();
    child
        .stdin
        .take()
        .unwrap()
        .write_all(preview.as_bytes())
        .unwrap();
    let output = child.wait_with_output().unwrap();
    assert!(
        output.status.success(),
        "{}\n{}",
        String::from_utf8_lossy(&output.stdout),
        String::from_utf8_lossy(&output.stderr)
    );
    for ((name, _), expected) in originals.iter().zip(expected) {
        assert_eq!(fs::read(root.path().join(name)).unwrap(), expected);
    }
}
