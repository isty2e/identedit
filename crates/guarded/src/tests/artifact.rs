use super::*;

#[cfg(unix)]
#[test]
fn version_0_10_0_tokens_and_plan_still_select_and_replace_the_original_node() {
    use crate::nodes::{Address, ParsedSource};

    // Captured together from 0.10.0 read and plan. Use the recorded path in memory only.
    let base = "v1:83cb06b533bd41f202e9b2984e5a9c51597edcec7cf1c148999af55ac3b7893c";
    let reference = "1.966d6397e263e70e0779f0465e0e75cb164eab7b32b222061eb0713423b4bb3d";
    let digest = "74fea73c9b23c1817b246bf92041d9c8a1b45e464209dbe8db6486dd464d0110";
    let saved = LoadedPlan::decode(
        include_bytes!("plan-0.10.0.json"),
        Some(blake3::Hash::from_hex(digest).unwrap()),
    )
    .unwrap();
    let source = saved.plan.sources().next().unwrap();
    let original =
        SourceSnapshot::from_bytes(source.binding().clone(), b"def f(): return 1\n".to_vec());
    original.check(base.parse().unwrap()).unwrap();
    let parsed = ParsedSource::parse(&original).unwrap();
    let catalog = parsed.catalog().unwrap();
    let index = catalog
        .index(&Address::Reference(reference.to_owned().into()))
        .unwrap();
    assert_eq!(
        catalog.occurrences.nodes[index].spans,
        [source.splices()[0].span]
    );
    assert_eq!(
        source.materialize(&original, None).unwrap().as_deref(),
        Some("def f(): return 2\n")
    );
}

#[test]
fn saved_plan_retains_origins_and_utf8_byte_spans() {
    let dir = tempfile::tempdir().unwrap();
    let [file, binary, artifact] = ["text", "binary", "plan"].map(|s| dir.path().join(s));
    fs::write(&file, "α\n\n").unwrap();
    fs::write(&binary, [0xff]).unwrap();
    let first = json!([entry(&file, vec![replace(2, "")]), entry(&binary, vec![])]);
    let second = json!([entry(&file, vec![replace(1, "changed")])]);
    let plan = requests([first, second]).unwrap();
    plan.publish(&artifact).unwrap();
    let bytes = fs::read(&artifact).unwrap();
    assert!(Input::decode(0, &bytes).is_err());

    let loaded = LoadedPlan::decode(&bytes, None).unwrap();
    let before = execute(&plan, Mode::Preview).unwrap();
    let after = execute(&loaded.plan, Mode::Preview).unwrap();
    assert_eq!(before.text, after.text);
    assert_eq!(
        serde_json::to_value(before).unwrap(),
        serde_json::to_value(after).unwrap()
    );

    let receipt = serde_json::to_value(execute(&loaded.plan, Mode::Commit).unwrap()).unwrap();
    assert_eq!(receipt["checked_files"], 2);
    let splices = loaded.plan.source(&file.canonicalize().unwrap()).splices();
    assert_eq!(splices[0].origin(), Origin::new(1, "/files/0/edits/0"));
    assert_eq!(splices[1].origin(), Origin::new(0, "/files/0/edits/0"));
    assert_eq!(splices[1].span, Span { start: 3, end: 3 });
    assert_eq!(fs::read_to_string(file).unwrap(), "changed\n\n");
    assert_eq!(fs::read(binary).unwrap(), [0xff]);
}

#[test]
fn expected_digest_pins_the_exact_plan_not_just_its_inputs_or_effects() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "old").unwrap();
    let encode = |text| {
        plan(&file, vec![replace(1, text)])
            .unwrap()
            .encode()
            .unwrap()
    };
    let reviewed = encode("reviewed");
    let digest = blake3::hash(&reviewed);
    let mut reformatted = reviewed.clone();
    reformatted.push(b'\n');

    let preview = |bytes: &[u8], expected| {
        let loaded = LoadedPlan::decode(bytes, expected).unwrap();
        assert_eq!(loaded.digest, blake3::hash(bytes));
        execute(&loaded.plan, Mode::Preview)
            .unwrap()
            .text
            .remove(0)
            .after
    };
    assert_eq!(preview(&reviewed, Some(digest)), "reviewed");
    for (bytes, result) in [(encode("other"), "other"), (reformatted, "reviewed")] {
        assert_eq!(preview(&bytes, None), result);
        assert!(matches!(
            LoadedPlan::decode(&bytes, Some(digest)),
            Err(IdenteditError::InvalidRequest { .. })
        ));
    }
}

fn assert_unpublished(error: IdenteditError) {
    assert!(
        matches!(
            error,
            IdenteditError::PlanPublication {
                installation: crate::error::PlanInstallation::NotInstalled,
                ..
            }
        ),
        "{error:?}"
    );
}

#[test]
fn publication_cannot_recreate_a_missing_check_only_target() {
    let dir = tempfile::tempdir().unwrap();
    let [edit, file, other] = ["a", "check", "CHECK"].map(|name| dir.path().join(name));
    fs::write(&edit, "old\n").unwrap();
    fs::write(&file, []).unwrap();
    let plan = batch(vec![entry(&edit, vec![delete(1)]), entry(&file, vec![])]).unwrap();
    fs::remove_file(&file).unwrap();

    for output in [&file, &other] {
        assert_unpublished(plan.publish(output).unwrap_err());
        assert!(!output.try_exists().unwrap());
    }
    assert_eq!(fs::read(edit).unwrap(), b"old\n");
}

#[test]
fn publication_uses_filesystem_name_matching() {
    let dir = tempfile::tempdir().unwrap();
    let [file, output] = ["target", "TARGET"].map(|name| dir.path().join(name));
    fs::write(&file, "old\n").unwrap();
    let plan = plan(&file, vec![replace(1, "new")]).unwrap();

    if output.try_exists().unwrap() {
        let result = plan.publish_with_hook(&output, |_| panic!("already occupied"));
        assert_unpublished(result.unwrap_err());
    } else {
        plan.publish(&output).unwrap();
        LoadedPlan::decode(&fs::read(&output).unwrap(), None).unwrap();
    }
    assert_eq!(fs::read(file).unwrap(), b"old\n");
}

fn encoded(plan: FixedPlan) -> Value {
    serde_json::from_slice(&plan.encode().unwrap()).unwrap()
}

fn decode(value: &Value) -> Result<FixedPlan, IdenteditError> {
    LoadedPlan::decode(&serde_json::to_vec(value).unwrap(), None).map(|loaded| loaded.plan)
}

#[test]
fn reject_incomplete_or_inconsistent_artifacts() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|name| {
        let parent = dir.path().join(name);
        fs::create_dir(&parent).unwrap();
        let file = parent.join("target");
        fs::write(&file, "abc\ndef").unwrap();
        file
    });
    let valid = encoded(
        batch(vec![
            entry(&a, vec![replace(1, "x"), delete(2)]),
            entry(&a, vec![]),
            entry(&b, vec![]),
        ])
        .unwrap(),
    );
    decode(&valid).unwrap();
    let mut duplicate = serde_json::to_vec(&valid).unwrap();
    duplicate.splice(1..1, br#""version":1,"#.iter().copied());
    assert!(LoadedPlan::decode(&duplicate, None).is_err());

    let first = &valid["sources"][0];
    let last = &valid["sources"][1];
    let splices = &first["action"]["text"]["splices"];
    for (pointer, replacement) in [
        ("/version", json!(2)),
        ("/sources", json!([first])),
        (
            "/sources/1/first/binding",
            first["first"]["binding"].clone(),
        ),
        (
            "/sources/0/aliases/0/binding",
            last["first"]["binding"].clone(),
        ),
        ("/sources/0/aliases/0/position/index", json!(0)),
        ("/sources/0/first/binding/file", json!("target")),
        ("/sources/0/base", json!([])),
        (
            "/sources/1/action",
            json!({"text": {
                "splices":[], "reporting":"plain", "result":blake3::hash(b"abc\ndef")
            }}),
        ),
        (
            "/sources/0/action/text/splices",
            json!([splices[1], splices[0]]),
        ),
        ("/sources/0/action/text/splices/0/span/start", json!(4)),
        ("/sources/0/action/text/splices/1/span/start", json!(2)),
        ("/sources/0/action/text/splices/0/position/index", json!(3)),
        ("/sources/0/action/text/splices/0/role", json!("source")),
        (
            "/sources/0/action/text/reporting",
            json!({"structural":{"provider":"fallback","grammar":"bundled"}}),
        ),
    ] {
        let mut bad = valid.clone();
        *bad.pointer_mut(pointer).unwrap() = replacement;
        assert!(decode(&bad).is_err(), "{pointer}");
    }
}

#[test]
fn move_origin_must_belong_to_one_of_its_two_ends() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b, c] = ["a", "b", "c"].map(|name| {
        let file = dir.path().join(name);
        fs::write(&file, "line\n").unwrap();
        file
    });
    let edit = json!({"target":{"lines":[1,1]}, "op":{"type":"move","destination":1,"gap":{"boundary":"end"}}});
    let mut saved = encoded(
        batch(vec![
            entry(&a, vec![edit]),
            entry(&b, vec![]),
            entry(&c, vec![]),
        ])
        .unwrap(),
    );
    decode(&saved).unwrap();

    // Keep every file position and both legs, but put the edit on the check-only operand.
    saved["sources"][0]["first"]["position"]["index"] = json!(2);
    saved["sources"][2]["first"]["position"]["index"] = json!(0);
    assert!(decode(&saved).is_err());
}

#[test]
fn preflight_rejects_invalid_byte_boundaries_and_result_before_any_write() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|name| dir.path().join(name));
    for path in [&a, &b] {
        fs::write(path, "β").unwrap();
    }
    let valid =
        encoded(batch(vec![entry(&a, vec![delete(1)]), entry(&b, vec![delete(1)])]).unwrap());
    for end in [1, 3, 0] {
        let mut changed = valid.clone();
        changed["sources"][1]["action"]["text"]["splices"][0]["span"]["end"] = json!(end);
        let plan = decode(&changed).unwrap();
        let undo = dir.path().join("undo");
        let plain = error_body(execute(&plan, Mode::Commit).unwrap_err());
        let saving = error_body(execute(&plan, Mode::CommitWithInverse(&undo)).unwrap_err());
        assert_eq!(saving, plain);
        assert!(saving.get("publication").is_none());
        assert!(!undo.exists());
        for path in [&a, &b] {
            assert_eq!(fs::read_to_string(path).unwrap(), "β");
        }
    }
}

#[test]
fn reporting_policy_validates_provider_names_without_a_manifest() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source.custom");
    fs::write(&file, "original").unwrap();
    let mut saved = encoded(plan(&file, vec![delete(1)]).unwrap());
    for provider in ["tree-sitter-custom", "tree-sitter-python"] {
        saved["sources"][0]["action"]["text"]["reporting"] =
            json!({"structural":{"provider":provider,"grammar":"installed"}});
        let plan = decode(&saved).unwrap();
        assert_eq!(
            plan.sources().next().unwrap().reporting(),
            ReportScope::Structural {
                provider: provider.to_owned(),
                grammar: GrammarPolicy::Installed,
            }
        );
        assert_eq!(execute(&plan, Mode::Preview).unwrap().text[0].after, "");
    }

    for name in [
        "other",
        "tree-sitter-",
        "tree-sitter- ",
        "tree-sitter-two words",
        "tree-sitter-\u{2003}custom",
        "tree-sitter-c\tustom",
    ] {
        saved["sources"][0]["action"]["text"]["reporting"]["structural"]["provider"] = json!(name);
        assert!(decode(&saved).is_err(), "{name}");
    }
    for (provider, grammar) in [
        ("tree-sitter-python", "no_parser"),
        ("tree-sitter-c-cpp-header", "bundled"),
        ("json", "c_or_cpp"),
        ("tree-sitter-custom", "bundled"),
    ] {
        saved["sources"][0]["action"]["text"]["reporting"]["structural"] =
            json!({"provider":provider,"grammar":grammar});
        assert!(decode(&saved).is_err(), "{provider}: {grammar}");
    }
}

#[cfg(unix)]
#[test]
fn native_paths_round_trip_without_filesystem_access() {
    use std::ffi::OsStr;
    use std::os::unix::ffi::OsStrExt;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "original").unwrap();
    let mut saved = encoded(plan(&file, vec![]).unwrap());

    // Not every Unix filesystem can create a directory with this name.
    let cwd = Path::new(OsStr::from_bytes(b"/work/\xff"));
    let resolved = cwd.join("file");
    saved["sources"][0]["first"]["binding"] = json!({
        "file":"file", "cwd":cwd.as_os_str(), "resolved":resolved.as_os_str()
    });
    let loaded = decode(&saved).unwrap();
    assert_eq!(
        loaded.sources().next().unwrap().binding().resolved,
        resolved
    );
    assert_eq!(
        encoded(loaded)["sources"][0]["first"]["binding"]["cwd"],
        json!(cwd.as_os_str())
    );
}
