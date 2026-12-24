use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

use serde_json::{Value, json};
use tempfile::tempdir;

fn identedit_command(kanna_home: &Path) -> Command {
    let mut command = Command::new(env!("CARGO_BIN_EXE_identedit"));
    command.env("IDENTEDIT_HOME", kanna_home);
    command
}

fn run_identedit(arguments: &[&str], kanna_home: &Path) -> Output {
    identedit_command(kanna_home)
        .args(arguments)
        .output()
        .expect("failed to run identedit binary")
}

#[cfg(unix)]
fn assert_install_workspaces_removed(temp_root: &Path) {
    for entry in fs::read_dir(temp_root).unwrap() {
        let entry = entry.unwrap();
        assert!(
            !entry
                .file_name()
                .to_string_lossy()
                .starts_with("identedit-grammar-install-"),
            "an install workspace leaked: {}",
            entry.path().display()
        );
    }
}

fn command_available(name: &str) -> bool {
    Command::new(name).arg("--version").output().is_ok()
}

fn locate_tree_sitter_json_source() -> PathBuf {
    let output = Command::new(env!("CARGO"))
        .args(["metadata", "--locked", "--format-version", "1"])
        .current_dir(env!("CARGO_MANIFEST_DIR"))
        .output()
        .expect("cargo metadata should start");
    assert!(
        output.status.success(),
        "cargo metadata failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    let metadata: Value = serde_json::from_slice(&output.stdout).expect("metadata should be JSON");
    let mut grammars = metadata["packages"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|package| package["name"] == "tree-sitter-json");
    let package = grammars.next().expect("JSON grammar should be resolved");
    assert!(grammars.next().is_none(), "ambiguous JSON grammar version");
    let manifest = Path::new(package["manifest_path"].as_str().unwrap());

    manifest
        .parent()
        .expect("JSON grammar manifest should have a directory")
        .to_path_buf()
}

fn prepare_local_grammar_repo(repo_dir: &Path) {
    let source_dir = locate_tree_sitter_json_source();
    let source_src_dir = source_dir.join("src");
    let destination_src_dir = repo_dir.join("src");
    let destination_tree_sitter_dir = destination_src_dir.join("tree_sitter");

    fs::create_dir_all(&destination_tree_sitter_dir)
        .expect("destination src directory should exist");
    fs::copy(
        source_src_dir.join("parser.c"),
        destination_src_dir.join("parser.c"),
    )
    .expect("parser.c should be copied");
    for header in ["parser.h", "array.h", "alloc.h"] {
        fs::copy(
            source_src_dir.join("tree_sitter").join(header),
            destination_tree_sitter_dir.join(header),
        )
        .expect("tree-sitter header should be copied");
    }
}

fn run_git(arguments: &[&str], cwd: &Path) {
    let output = Command::new("git")
        .args(arguments)
        .current_dir(cwd)
        .output()
        .expect("git command should start");
    assert!(
        output.status.success(),
        "git command failed: {}\n{}",
        arguments.join(" "),
        String::from_utf8_lossy(&output.stderr)
    );
}

fn initialize_git_repository(path: &Path) {
    run_git(&["init"], path);
    run_git(&["add", "."], path);
    let output = Command::new("git")
        .args([
            "-c",
            "user.name=identedit-tests",
            "-c",
            "user.email=identedit-tests@example.com",
            "commit",
            "-m",
            "fixture",
        ])
        .current_dir(path)
        .output()
        .expect("git commit should start");
    assert!(
        output.status.success(),
        "git commit failed: {}",
        String::from_utf8_lossy(&output.stderr)
    );
}

#[cfg(target_os = "macos")]
fn shared_library_extension() -> &'static str {
    "dylib"
}

#[cfg(not(target_os = "macos"))]
fn shared_library_extension() -> &'static str {
    "so"
}

#[test]
fn grammar_install_unknown_language_without_ext_returns_invalid_request() {
    let kanna_home = tempdir().expect("identedit home tempdir should be created");

    let output = run_identedit(&["grammar", "install", "unknownlang"], kanna_home.path());
    assert!(
        !output.status.success(),
        "install should fail without --ext for convention fallback language"
    );

    let response: Value =
        serde_json::from_slice(&output.stdout).expect("error output should be valid JSON");
    assert_eq!(response["error"]["type"], "invalid_request");

    let message = response["error"]["message"]
        .as_str()
        .expect("error message should be string");
    assert!(
        message.contains("--ext is required"),
        "message should explain missing --ext, got: {message}"
    );
    assert!(
        message.contains("unknownlang"),
        "message should mention rejected language, got: {message}"
    );
}

#[test]
fn grammar_install_unpinned_name_requires_an_explicit_source_without_creating_install_files() {
    let home = tempdir().unwrap();
    let output = run_identedit(
        &["grammar", "install", "unknownlang", "--ext", "unknown"],
        home.path(),
    );

    assert!(!output.status.success());
    let response: Value = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(response["error"]["type"], "invalid_request");
    assert!(
        response["error"]["message"]
            .as_str()
            .unwrap()
            .contains("--repo")
    );
    assert!(!home.path().join("grammars").exists());
}

#[test]
fn grammar_install_invalid_repo_returns_grammar_install_failed_with_guidance() {
    let kanna_home = tempdir().expect("identedit home tempdir should be created");
    let missing_repo = kanna_home.path().join("missing-repo");

    let output = run_identedit(
        &[
            "grammar",
            "install",
            "jsonlocal",
            "--repo",
            missing_repo.to_str().expect("path should be utf-8"),
            "--ext",
            "jlocal",
        ],
        kanna_home.path(),
    );
    assert!(
        !output.status.success(),
        "install should fail for missing repository path"
    );

    let response: Value =
        serde_json::from_slice(&output.stdout).expect("error output should be valid JSON");
    assert_eq!(response["error"]["type"], "grammar_install_failed");

    let message = response["error"]["message"]
        .as_str()
        .expect("error message should be string");
    assert!(
        message.contains("failed to install grammar 'jsonlocal'"),
        "message should mention failing language, got: {message}"
    );
    assert!(
        message.contains("--repo"),
        "message should identify the repository option, got: {message}"
    );
}

#[cfg(unix)]
#[test]
fn grammar_install_with_local_repo_enables_selection_and_nonblocking_diagnostics() {
    if !command_available("git") || !command_available("cc") {
        return;
    }

    let fixtures = tempdir().expect("fixture directory should be created");
    let repo_name = "local grammar";
    let grammar_repo = fixtures.path().join(repo_name);
    prepare_local_grammar_repo(&grammar_repo);
    initialize_git_repository(&grammar_repo);
    let kanna_home = tempdir().expect("identedit home tempdir should be created");
    let install_temp_root = tempdir().expect("install temp root should be created");

    let install_output = identedit_command(kanna_home.path())
        .current_dir(fixtures.path())
        .env("TMPDIR", install_temp_root.path())
        .args([
            "grammar",
            "install",
            "jsonlocal",
            "--repo",
            repo_name,
            "--symbol",
            "tree_sitter_json",
            "--ext",
            "jlocal",
        ])
        .output()
        .expect("failed to run identedit binary");
    assert!(
        install_output.status.success(),
        "grammar install failed: {}",
        String::from_utf8_lossy(&install_output.stderr)
    );

    let install_response: Value = serde_json::from_slice(&install_output.stdout)
        .expect("install output should be valid JSON");
    assert_eq!(install_response["installed"]["lang"], "jsonlocal");
    assert_eq!(install_response["installed"]["symbol"], "tree_sitter_json");
    assert_eq!(install_response["installed"]["extensions"][0], "jlocal");
    assert_install_workspaces_removed(install_temp_root.path());

    let target_file = fixtures.path().join("fixture.jlocal");
    fs::write(
        &target_file,
        "{\n  \"config\": {\n    \"enabled\": true\n  },\n  \"threshold\": 1e+09\n}\n",
    )
    .expect("fixture file should be written");

    let select_output = run_identedit(
        &[
            "read",
            "--json",
            "--list",
            "--kind",
            "object",
            target_file.to_str().expect("path should be utf-8"),
        ],
        kanna_home.path(),
    );
    assert!(
        select_output.status.success(),
        "select after install failed: {}",
        String::from_utf8_lossy(&select_output.stderr)
    );

    let select_response: Value =
        serde_json::from_slice(&select_output.stdout).expect("select output should be valid JSON");
    let file = &select_response["files"][0];
    assert_eq!(file["match_count"], 2);
    let reference = &file["nodes"][0]["reference"];
    assert_eq!(
        reference["subject"],
        json!({"type":"syntax", "kind":"object"})
    );
    let address = fixtures.path().join("object.json");
    fs::write(&address, reference.to_string()).unwrap();
    let before = fs::read(&target_file).unwrap();
    for command in ["preview", "write"] {
        let output = run_identedit(
            &[
                command,
                target_file.to_str().unwrap(),
                "--base",
                file["base"].as_str().unwrap(),
                "--reference",
                address.to_str().unwrap(),
                "--replace",
                "--text",
                "{",
            ],
            kanna_home.path(),
        );
        assert!(output.status.success(), "{output:?}");
        let response: Value = serde_json::from_slice(&output.stdout).unwrap();
        let row = &response["file_effects"][0];
        assert_eq!(row["provider"], "tree-sitter-jsonlocal");
        assert_eq!(row["grammar"], "installed");
        assert_eq!(row["diagnostics"]["entries"][0]["kind"], "syntax_error");
        if command == "preview" {
            assert_eq!(fs::read(&target_file).unwrap(), before);
        } else {
            assert_eq!(response["status"], "committed");
            assert_eq!(fs::read(&target_file).unwrap(), b"{\n");
        }
    }
}

#[cfg(unix)]
#[test]
fn grammar_install_symbol_mismatch_does_not_create_manifest_or_library() {
    if !command_available("git") || !command_available("cc") {
        return;
    }

    let grammar_repo_dir = tempdir().expect("grammar repo tempdir should be created");
    prepare_local_grammar_repo(grammar_repo_dir.path());
    initialize_git_repository(grammar_repo_dir.path());

    let kanna_home = tempdir().expect("identedit home tempdir should be created");
    let install_temp_root = tempdir().expect("install temp root should be created");

    let install_output = identedit_command(kanna_home.path())
        .env("TMPDIR", install_temp_root.path())
        .args([
            "grammar",
            "install",
            "jsonbad",
            "--repo",
            grammar_repo_dir
                .path()
                .to_str()
                .expect("path should be utf-8"),
            "--symbol",
            "tree_sitter_json_typo",
            "--ext",
            "jbad",
        ])
        .output()
        .expect("failed to run identedit binary");
    assert!(
        !install_output.status.success(),
        "install should fail when symbol does not exist"
    );

    let response: Value =
        serde_json::from_slice(&install_output.stdout).expect("error output should be valid JSON");
    assert_eq!(response["error"]["type"], "grammar_install_failed");

    let message = response["error"]["message"]
        .as_str()
        .expect("error message should be string");
    assert!(
        message.contains("tree_sitter_json_typo"),
        "message should mention missing symbol candidate, got: {message}"
    );

    let manifest_path = kanna_home.path().join("grammars").join("manifest.json");
    assert!(
        !manifest_path.exists(),
        "manifest must not be created after failed install"
    );

    let library_path = kanna_home
        .path()
        .join("grammars")
        .join(format!("jsonbad.{}", shared_library_extension()));
    assert!(
        !library_path.exists(),
        "library file must not remain after failed install"
    );
    assert_install_workspaces_removed(install_temp_root.path());
}

#[test]
fn corrupted_manifest_is_ignored_and_bundled_provider_still_works() {
    let kanna_home = tempdir().expect("identedit home tempdir should be created");
    let grammars_dir = kanna_home.path().join("grammars");
    fs::create_dir_all(&grammars_dir).expect("grammars directory should be created");
    fs::write(grammars_dir.join("manifest.json"), "{not valid json")
        .expect("manifest fixture should be written");

    let workspace = tempdir().expect("workspace tempdir should be created");
    let target_file = workspace.path().join("fixture.py");
    fs::write(
        &target_file,
        "def process_data(value):\n    return value + 1\n",
    )
    .expect("python fixture should be written");

    let select_output = run_identedit(
        &[
            "read",
            "--json",
            "--list",
            "--kind",
            "function_definition",
            target_file.to_str().expect("path should be utf-8"),
        ],
        kanna_home.path(),
    );
    assert!(
        select_output.status.success(),
        "bundled provider should still work with malformed manifest: {}",
        String::from_utf8_lossy(&select_output.stderr)
    );

    let response: Value =
        serde_json::from_slice(&select_output.stdout).expect("select output should be valid JSON");
    assert_eq!(response["files"][0]["match_count"], 1);
}

#[cfg(unix)]
#[test]
fn json_configuration_wins_over_an_installed_extension_collision() {
    if !command_available("git") || !command_available("cc") {
        return;
    }

    let grammar_repo_dir = tempdir().expect("grammar repo tempdir should be created");
    prepare_local_grammar_repo(grammar_repo_dir.path());
    initialize_git_repository(grammar_repo_dir.path());

    let kanna_home = tempdir().expect("identedit home tempdir should be created");

    let install_output = run_identedit(
        &[
            "grammar",
            "install",
            "jsonshadow",
            "--repo",
            grammar_repo_dir
                .path()
                .to_str()
                .expect("path should be utf-8"),
            "--symbol",
            "tree_sitter_json",
            "--ext",
            "json",
        ],
        kanna_home.path(),
    );
    assert!(
        install_output.status.success(),
        "grammar install failed: {}",
        String::from_utf8_lossy(&install_output.stderr)
    );

    let workspace = tempdir().expect("workspace tempdir should be created");
    let target_file = workspace.path().join("fixture.json");
    fs::write(&target_file, "{ \"k\": {\"enabled\": true} }\n")
        .expect("json fixture should be written");

    let select_output = run_identedit(
        &[
            "read",
            "--json",
            "--list",
            "--kind",
            "member",
            target_file.to_str().expect("path should be utf-8"),
        ],
        kanna_home.path(),
    );
    assert!(
        select_output.status.success(),
        "select should succeed with extension collision: {}",
        String::from_utf8_lossy(&select_output.stderr)
    );

    let response: Value =
        serde_json::from_slice(&select_output.stdout).expect("select output should be valid JSON");
    assert_eq!(response["files"][0]["match_count"], 2);
    let write = run_identedit(
        &[
            "write",
            target_file.to_str().unwrap(),
            "--current",
            "--config-path",
            "k.enabled",
            "--replace",
            "--text",
            "false",
        ],
        kanna_home.path(),
    );
    assert!(write.status.success(), "{write:?}");
    let receipt: Value = serde_json::from_slice(&write.stdout).unwrap();
    assert_eq!(receipt["file_effects"][0]["provider"], "json");
    assert_eq!(
        fs::read_to_string(&target_file).unwrap(),
        r#"{ "k": {"enabled": false} }"#.to_owned() + "\n"
    );
}

#[test]
fn missing_dynamic_library_entry_in_manifest_is_ignored_at_runtime() {
    let kanna_home = tempdir().expect("identedit home tempdir should be created");
    let grammars_dir = kanna_home.path().join("grammars");
    fs::create_dir_all(&grammars_dir).expect("grammars directory should be created");

    let missing_library_path = grammars_dir.join(format!("ghost.{}", shared_library_extension()));
    let manifest = json!({
        "grammars": [
            {
                "lang": "ghost",
                "repo": "https://example.invalid/tree-sitter-ghost.git",
                "symbol": "tree_sitter_ghost",
                "extensions": ["ghost"],
                "library_path": missing_library_path
            }
        ]
    });
    fs::write(
        grammars_dir.join("manifest.json"),
        serde_json::to_string_pretty(&manifest).expect("manifest serialization should succeed"),
    )
    .expect("manifest should be written");

    let workspace = tempdir().expect("workspace tempdir should be created");
    let target_file = workspace.path().join("fixture.ghost");
    fs::write(
        &target_file,
        "function process_data(value) {\n  return value + 1;\n}\n",
    )
    .expect("fallback fixture should be written");

    let select_output = run_identedit(
        &[
            "read",
            "--json",
            "--list",
            "--kind",
            "function_definition",
            target_file.to_str().expect("path should be utf-8"),
        ],
        kanna_home.path(),
    );
    assert!(
        select_output.status.success(),
        "select should succeed even with missing dynamic library entry: {}",
        String::from_utf8_lossy(&select_output.stderr)
    );

    let response: Value =
        serde_json::from_slice(&select_output.stdout).expect("select output should be valid JSON");
    assert_eq!(response["files"][0]["match_count"], 1);
}
