use super::*;

fn original(dir: &tempfile::TempDir, file: &str, source: &str) -> SourceSnapshot {
    let path = dir.path().join(file);
    fs::write(&path, source).unwrap();
    SourceSnapshot::read(&path).unwrap()
}

fn edit(path: Value, op: Value) -> Value {
    json!({"target":{"config_path":{"path":path}},"op":op})
}

fn remove(path: Value) -> Value {
    edit(path, json!({"type":"delete"}))
}

fn set(path: Value, value: &str) -> Value {
    edit(path, json!({"type":"replace","text":value}))
}

fn upsert(path: Value, value: &str) -> Value {
    edit(path, json!({"type":"replace_or_create","text":value}))
}

fn check(source: &SourceSnapshot, edits: &[Value], expected: &str) {
    let plan = plan_requests(source, edits).unwrap();
    round_trip(&plan, source, expected);
}

#[test]
fn saved_inverse_restores_only_the_selected_identical_member() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.json", r#"{"a":1,"a":1}"#);
    let members = crate::nodes::Selection::Inventory {
        exclude: vec![],
        kind: Some("member".into()),
        name: None,
    }
    .read(
        &input,
        &identedit_common::provider::ProviderRegistry::default(),
        None,
    )
    .unwrap();
    let second = members
        .nodes
        .iter()
        .max_by_key(|n| n.reference.spans[0].start)
        .unwrap();
    let edit = json!({"target":{"reference":second.reference},"op":{"type":"replace","text":"20"}});
    let plan = plan_requests(&input, &[edit]).unwrap();
    check_reversed_edits(&plan, &input, r#"{"a":1,"a":20}"#, &[(11..13, "1", 0)]);
}

#[test]
fn deletion_runs_own_their_commas_and_never_renumber_other_edits() {
    let dir = tempfile::tempdir().unwrap();
    let array = original(&dir, "a.json", "[1,2,3]");
    let [a, b, c] = [0, 1, 2].map(|index| remove(json!([index])));
    for prefix in both_orders(a.clone(), b.clone()) {
        check(&array, &prefix, "[3]");
    }
    for suffix in both_orders(b.clone(), c.clone()) {
        check(&array, &suffix, "[1]");
    }
    check(&array, &[c.clone(), a.clone(), b.clone()], "[]");
    check(&array, &[a.clone(), set(json!([2]), "4")], "[2,4]");
    let append = edit(json!([]), json!({"type":"append","text":"4"}));
    check(&array, &[append.clone(), a], "[2,3, 4]");
    assert_eq!(
        conflict_inputs(&array, &[append.clone(), c.clone()]),
        [0, 1]
    );
    assert_eq!(conflict_inputs(&array, &[append.clone(), append]), [0, 1]);

    let lines = original(&dir, "a.json", "[1,\n2,\n3]");
    for edits in [
        [b.clone(), c.clone(), replace(1, "[9,")],
        [replace(1, "[9,"), c, b],
    ] {
        assert_eq!(conflict_inputs(&lines, &edits), [0, 2]);
    }
}

#[test]
fn json_creation_claims_the_original_gap_even_against_no_ops() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.json", "{\n  \"a\": 1,\n  \"b\": 2\n}");
    let hit = upsert(json!(["a"]), "10");
    let create = upsert(json!(["c"]), "3");
    for edits in both_orders(hit.clone(), replace(3, r#"  "b": 20"#)) {
        check(&input, &edits, "{\n  \"a\": 10,\n  \"b\": 20\n}");
    }
    for other in [hit, replace(2, r#"  "a": 10,"#)] {
        for edits in both_orders(create.clone(), other) {
            check(
                &input,
                &edits,
                "{\n  \"a\": 10,\n  \"b\": 2,\n  \"c\": 3\n}",
            );
        }
    }
    let unchanged = set(json!(["b"]), "2");
    for other in [
        unchanged.clone(),
        replace(3, r#"  "b": 20"#),
        upsert(json!(["d"]), "4"),
    ] {
        for edits in both_orders(create.clone(), other) {
            assert_eq!(conflict_inputs(&input, &edits), [0, 1]);
        }
    }
    assert_eq!(
        conflict_inputs(&input, &[unchanged, replace(3, "broken")]),
        [0, 1]
    );
    for edits in both_orders(create, set(json!(["c"]), "4")) {
        assert!(
            matches!(plan_requests(&input,&edits),Err(IdenteditError::GuardedInput {source,..}) if matches!(*source,IdenteditError::TargetMissingSelector{..}))
        );
    }
}

#[test]
fn the_same_key_in_different_array_elements_has_independent_sites() {
    let dir = tempfile::tempdir().unwrap();
    for source in [
        r#"[{"n":1},{"n":2}]"#,
        r#"[{"n":1,"aliases":[]},{"n":2,"aliases":[]}]"#,
    ] {
        let input = original(&dir, "a.json", source);
        let a = upsert(json!([0, "aliases"]), r#"["x"]"#);
        let b = upsert(json!([1, "aliases"]), r#"["y"]"#);
        for edits in both_orders(a, b) {
            let plan = reload(plan_requests(&input, &edits).unwrap());
            saved_round_trip(
                &plan,
                &input,
                r#"[{"n":1,"aliases":["x"]},{"n":2,"aliases":["y"]}]"#,
            );
        }
    }
}

#[test]
fn a_package_version_edit_can_accompany_a_new_dependency() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(
        &dir,
        "Cargo.toml",
        "[package]\nversion = '1'\n\n[dependencies]\n",
    );
    let add = upsert(json!(["dependencies", "serde"]), "'1'");
    for version in [
        set(json!(["package", "version"]), "'2'"),
        replace(2, "version = '2'"),
    ] {
        for edits in both_orders(add.clone(), version) {
            check(
                &input,
                &edits,
                "[package]\nversion = '2'\n\n[dependencies]\nserde = '1'\n",
            );
        }
    }
}

#[test]
fn toml_creation_touches_a_whole_line_but_not_a_value_before_its_terminator() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "[a]\nx = 1\n");
    let create = upsert(json!(["a", "y"]), "9");
    let value = set(json!(["a", "x"]), "2");
    for edits in both_orders(create.clone(), value.clone()) {
        check(&input, &edits, "[a]\nx = 2\ny = 9\n");
    }
    for edits in both_orders(create.clone(), replace(2, "x = 2")) {
        assert_eq!(conflict_inputs(&input, &edits), [0, 1]);
    }

    let unterminated = original(&dir, "a.toml", "[a]\nx = 1");
    for edits in both_orders(create, value) {
        assert_eq!(conflict_inputs(&unterminated, &edits), [0, 1]);
    }
}

#[test]
fn toml_creations_need_distinct_gaps_and_distinct_missing_keys() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "[a]\nx = 1\n[b]\ny = 2\n");
    let nested = upsert(json!(["a", "sub", "p"]), "3");
    for edits in both_orders(nested.clone(), upsert(json!(["a", "q"]), "4")) {
        check(
            &input,
            &edits,
            "[a]\nx = 1\nq = 4\n[b]\ny = 2\n\n[a.sub]\np = 3\n",
        );
    }
    for other in [
        upsert(json!(["b", "q"]), "4"),
        upsert(json!(["a", "sub"]), "{}"),
        remove(json!(["a"])),
    ] {
        for [first, last] in both_orders(nested.clone(), other) {
            assert_eq!(
                conflict_inputs(&input, &[first, set(json!(["b", "y"]), "5"), last]),
                [0, 2]
            );
        }
    }
}

#[test]
fn new_declarations_count_when_the_last_original_child_is_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "[a.b]\nx = 1\n[other]\ny = 2\n");
    for edits in both_orders(remove(json!(["a", "b"])), upsert(json!(["a", "z"]), "3")) {
        let plan = reload(plan_requests(&input, &edits).unwrap());
        saved_round_trip(&plan, &input, "[other]\ny = 2\n\n[a]\nz = 3\n");
    }
}

#[test]
fn invalid_rendering_needs_a_unique_contributor_when_no_value_explains_it() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "a = {x = 1, y = 2}\nb = 1\n");
    let reject = |b| {
        error_body(
            plan_requests(
                &input,
                &[set(json!(["b"]), b), set(json!(["a", "x"]), "9 # ended\n ")],
            )
            .unwrap_err(),
        )
    };
    assert_eq!(
        reject("1")["origins"],
        json!([{"input":1,"pointer":"/files/0/edits/0"}])
    );
    assert_eq!(
        reject("2")["origins"],
        json!([{"input":0,"pointer":"/files/0","file":input.binding.file,"scope":"source"}])
    );
}

#[test]
fn toml_comment_origins_follow_the_combined_edits_not_isolated_replays() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "ports = [1, 2\n]\nother = [1, 2]\n");
    let change = set(json!(["ports", 0]), "9 # old");
    let delete = remove(json!(["ports", 1]));
    let bad = set(json!(["other", 0]), "7 # bad");
    for [first, last] in both_orders(change.clone(), bad) {
        let error = error_body(plan_requests(&input, &[first.clone(), last.clone()]).unwrap_err());
        assert_eq!(
            error["origins"],
            json!([
                {"input":0,"pointer":"/files/0/edits/0"},
                {"input":1,"pointer":"/files/0/edits/0"}
            ])
        );
        let responsible = if first == change { 2 } else { 0 };
        let error = error_body(plan_requests(&input, &[first, delete.clone(), last]).unwrap_err());
        assert_eq!(
            error["origins"],
            json!([{"input":responsible,"pointer":"/files/0/edits/0"}])
        );
        assert!(error["message"].as_str().unwrap().contains("other[0]"));
    }
    check(
        &input,
        &[change, delete],
        "ports = [9 # old\n]\nother = [1, 2]\n",
    );
}

#[test]
fn toml_comments_may_cover_padding_but_not_an_existing_comment() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "good = 1 \t\r\nbad = 2 # existing\r\n");
    let good = set(json!(["good"]), "9 # note");
    let bad = set(json!(["bad"]), "8 # other");
    let error = error_body(plan_requests(&input, &[good.clone(), bad]).unwrap_err());
    assert_eq!(
        error["origins"],
        json!([{"input":1,"pointer":"/files/0/edits/0"}])
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Config path bad:")
    );
    check(
        &input,
        &[good],
        "good = 9 # note \t\r\nbad = 2 # existing\r\n",
    );
}

#[test]
fn toml_comment_origins_distinguish_hidden_comments_from_literal_hashes() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "a = [1, 2, 3\n]\nb = []\n");
    let origins = |text| {
        let first = set(json!(["a", 0]), "9 # old");
        let hidden = set(json!(["a", 1]), text);
        let error = error_body(plan_requests(&input, &[hidden, first]).unwrap_err());
        error["origins"].clone()
    };
    assert_eq!(
        origins("\"#1\" # hidden"),
        json!([
            {"input":0,"pointer":"/files/0/edits/0"},
            {"input":1,"pointer":"/files/0/edits/0"}
        ])
    );
    for text in ["\"\"\"line\n# in the string\"\"\"", "8 # ended\n  "] {
        assert_eq!(
            origins(text),
            json!([{"input":1,"pointer":"/files/0/edits/0"}]),
            "{text:?}"
        );
    }

    let append = edit(json!(["b"]), json!({"type":"append","text":"3 # new"}));
    let nested = set(json!(["a", 0]), "[1, # inside\n 2]");
    let quoted = set(json!(["a", 1]), "\"# literal\"");
    let error = error_body(plan_requests(&input, &[nested, append, quoted]).unwrap_err());
    assert_eq!(
        error["origins"],
        json!([{"input":1,"pointer":"/files/0/edits/0"}])
    );
    assert!(
        error["message"]
            .as_str()
            .unwrap()
            .contains("Config path b:")
    );
}

#[test]
fn toml_array_separators_leave_line_comments_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let append = edit(json!(["x"]), json!({"type":"append","text":"2"}));
    for (source, expected) in [
        ("x = [1,\n  ]\n", "x = [1,\n  2\n  ]\n"),
        ("x = [ # keep\n]\n", "x = [ # keep\n  2\n]\n"),
        ("x = [\n  1 # keep\n]\n", "x = [\n  1, # keep\n  2\n]\n"),
        ("x = [\n  1, # keep\n]\n", "x = [\n  1, # keep\n  2\n]\n"),
        (
            "prefix = true\nx = [\r    1\r]\r\n",
            "prefix = true\nx = [\r    1,\n    2\r]\r\n",
        ),
    ] {
        check(
            &original(&dir, "a.toml", source),
            std::slice::from_ref(&append),
            expected,
        );
    }
    let input = original(&dir, "a.toml", "x = [1, # one\n  2 # two\n]");
    for edits in both_orders(remove(json!(["x", 0])), append.clone()) {
        check(&input, &edits, "x = [ # one\n  2, # two\n  2\n]");
    }
    check(
        &input,
        &[remove(json!(["x", 1]))],
        "x = [1 # one\n   # two\n]",
    );
}

#[test]
fn toml_deletion_leaves_the_next_line_to_the_line_edit() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.toml", "a = 1\rb = 2\n\n[c]\n");
    for (line_edit, expected) in [
        (delete(3), "a = 1\r[c]\n"),
        (replace(3, "d = 3"), "a = 1\rd = 3\n[c]\n"),
    ] {
        for edits in both_orders(remove(json!(["b"])), line_edit) {
            let plan = plan_requests(&input, &edits).unwrap();
            saved_round_trip(&plan, &input, expected);
        }
    }
    check(&input, &[remove(json!(["b"]))], "a = 1\r\n[c]\n");
}

#[test]
fn create_only_the_missing_key_suffix_and_undo_the_exact_insertion() {
    let dir = tempfile::tempdir().unwrap();
    let create = upsert(json!(["a", "b"]), "2");
    for (file, prefix, insertion, suffix) in [
        ("a.json", "\u{feff} \r\n", r#"{"a":{"b":2}}"#, ""),
        ("a.json", r#"{"x":1e2,"x":0,"a":{"#, r#""b":2"#, "}}"),
        ("a.toml", "# keep\n\n", "[a]\nb = 2\n", ""),
        ("a.toml", "x = 1\r\n\r", "[a]\r\nb = 2\r\n", ""),
        ("a.toml", "x = 1\ny = 2\r", "\n[a]\nb = 2\n", ""),
        (
            "a.toml",
            "[a]\nx = 1 # keep\n",
            "b = 2\n",
            "[other]\ny = 3\n",
        ),
    ] {
        let input = original(&dir, file, &format!("{prefix}{suffix}"));
        let plan = reload(plan_requests(&input, std::slice::from_ref(&create)).unwrap());
        let at = prefix.len();
        assert_eq!(contributions(&plan), [(at..at, 0)]);
        saved_round_trip(&plan, &input, &format!("{prefix}{insertion}{suffix}"));
    }
    for (file, source) in [
        ("a.json", r#"{"a":null}"#),
        ("a.json", "{} // comment"),
        ("a.json", r#"{"a":{},"a":1}"#),
        ("a.toml", "a = {}"),
        ("a.toml", "[[a]]\n"),
    ] {
        assert!(
            plan_requests(&original(&dir, file, source), std::slice::from_ref(&create)).is_err(),
            "{source}"
        );
    }
}

#[test]
fn diagnosis_includes_raw_edits_outside_the_checked_configuration_value() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.json", "{\r\"n\":1\r}\r");
    let plan = plan_requests(&input, &[set(json!(["n"]), "2"), delete(3)]).unwrap();
    let result = json!(execute(&plan, Mode::Commit).unwrap());
    assert_eq!(result["status"], "committed");
    assert_eq!(
        fs::read_to_string(&input.binding.file).unwrap(),
        "{\r\"n\":2\r"
    );
    let row = &result["file_effects"][0];
    assert_eq!(row["diagnostics"]["entries"][0]["kind"], "syntax_error");
}

#[test]
fn creating_the_first_key_checks_the_result_even_in_an_empty_file() {
    let dir = tempfile::tempdir().unwrap();
    let create = upsert(json!(["x"]), "1");
    for source in ["", "{}"] {
        let input = original(&dir, "a.json", source);
        let plan = plan_requests(&input, std::slice::from_ref(&create)).unwrap();
        let receipt = json!(execute(&plan, Mode::Preview).unwrap());
        let row = &receipt["file_effects"][0];
        assert_eq!(row["diagnostics"]["total"], 0);
    }
}

#[test]
fn scattered_toml_owners_survive_exactly_while_declared() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "s.toml", "a.x = 1\nother = 3\na.y = 2\n");
    let delete_a = remove(json!(["a"]));
    for edits in both_orders(delete_a.clone(), set(json!(["other"]), "4")) {
        let saved = reload(plan_requests(&input, &edits).unwrap());
        round_trip(&saved, &input, "other = 4\n");
    }
    for edits in both_orders(delete_a, set(json!(["a", "y"]), "5")) {
        assert_eq!(conflict_inputs(&input, &edits), [0, 1]);
    }
    let nested = original(&dir, "s.toml", "a.b.x = 1\n# keep\na.b.y = 2\n");
    let x = remove(json!(["a", "b", "x"]));
    check(&nested, std::slice::from_ref(&x), "# keep\na.b.y = 2\n");
    for edits in both_orders(x, remove(json!(["a", "b", "y"]))) {
        check(&nested, &edits, "# keep\n");
    }
    for (source, path, expected) in [
        ("[a]\nx = 1\n", json!(["a", "x"]), "[a]\n"),
        (
            "[[items]]\nname = 'a'\n",
            json!(["items", 0, "name"]),
            "[[items]]\n",
        ),
        ("[[items]]\nname = 'a'\n", json!(["items", 0]), ""),
        ("items = [1]\n", json!(["items", 0]), "items = []\n"),
        (
            "items = [\n # keep\n 1, 2\n]\nb = 3\n",
            json!(["items"]),
            " # keep\nb = 3\n",
        ),
        (
            "a = {x.y = 1, b = 2, x.z = 3}\n",
            json!(["a", "x"]),
            "a = {b = 2}\n",
        ),
        ("a.x=1\nb=2\na.y=3\n", json!(["a", "x"]), "b=2\na.y=3\n"),
    ] {
        check(&original(&dir, "s.toml", source), &[remove(path)], expected);
    }
    let array = original(&dir, "s.toml", "items = [1,\n  # keep\n  2,]");
    check(
        &array,
        &[remove(json!(["items", 1])), remove(json!(["items", 0]))],
        "items = [\n  # keep\n  ]",
    );
}

#[test]
fn a_new_table_follows_all_declarations_of_its_predecessor() {
    let dir = tempfile::tempdir().unwrap();
    let before = "[[items]]\nname = 'a'\n[other]\ny = 2\n[items.meta]\nx = 1\n";
    let source = original(&dir, "s.toml", before);
    let commented = edit(
        json!(["items"]),
        json!({"type":"append","text":"{ name = 'b' } # note"}),
    );
    assert!(plan_requests(&source, &[commented]).is_err());
    let append = edit(
        json!(["items"]),
        json!({"type":"append","text":"{ name = 'b' }\n"}),
    );
    check(
        &source,
        &[append],
        &format!("{before}[[items]]\nname = 'b'\n"),
    );
    let change = set(json!(["items", 0, "meta", "x"]), "10");
    for edits in both_orders(change, replace(3, "[different]")) {
        check(
            &source,
            &edits,
            &before
                .replace("[other]", "[different]")
                .replace("x = 1", "x = 10"),
        );
    }
}
