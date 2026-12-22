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

fn check(source: &SourceSnapshot, edits: &[Value], expected: &str) {
    let plan = plan_requests(source, edits).unwrap();
    round_trip(&plan, source, expected);
}

#[test]
fn saved_inverse_restores_only_the_selected_identical_member() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.json", r#"{"a":1,"a":1}"#);
    let members = crate::nodes::Selection::Inventory {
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
fn opaque_creation_not_rendering_context_reserves_a_root() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.json", "{\n  \"a\": 1,\n  \"b\": 2\n}");
    let hit = edit(
        json!(["a"]),
        json!({"type":"replace_or_create","text":"10"}),
    );
    let create = edit(json!(["c"]), json!({"type":"replace_or_create","text":"3"}));
    check(
        &input,
        std::slice::from_ref(&hit),
        "{\n  \"a\": 10,\n  \"b\": 2\n}",
    );
    for edits in both_orders(hit, replace(3, r#"  "b": 20"#)) {
        check(&input, &edits, "{\n  \"a\": 10,\n  \"b\": 20\n}");
    }
    let unchanged = set(json!(["b"]), "2");
    for edits in both_orders(create.clone(), unchanged.clone()) {
        assert_eq!(conflict_inputs(&input, &edits), [0, 1]);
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
fn block_deletions_retain_the_parent_and_standalone_comments() {
    let dir = tempfile::tempdir().unwrap();
    let stream = original(&dir, "a.yml", "a: 1 # drop\n# keep\nb: 2\n---\nc: 3\n");
    for edits in both_orders(remove(json!(["a"])), remove(json!(["b"]))) {
        check(&stream, &edits, "{}\n# keep\n---\nc: 3\n");
    }
    for (source, path, expected) in [
        ("[a: 1]", json!([0, "a"]), "[{}]"),
        ("[a: 1]", json!([0]), "[]"),
        ("- a: 1\n", json!([0, "a"]), "- {}\n"),
        (
            "- a: 1\n  b: 2\n  c: 3\n",
            json!([0, "a"]),
            "- \n  b: 2\n  c: 3\n",
        ),
        ("items:\n- a\n", json!(["items", 0]), "items:\n  []\n"),
        (
            "\u{feff}items:\n- a\n",
            json!(["items", 0]),
            "\u{feff}items:\n  []\n",
        ),
    ] {
        check(&original(&dir, "a.yml", source), &[remove(path)], expected);
    }
    let nested = original(&dir, "a.yml", "items:\n- a\n# keep\n");
    check(
        &nested,
        &[edit(
            json!(["items"]),
            json!({"type":"append","text":"k: 1"}),
        )],
        "items:\n- a\n- k: 1\n# keep\n",
    );
    check(
        &nested,
        &[set(json!(["items"]), "[]")],
        "items:\n  []\n# keep\n",
    );
}

#[test]
fn a_second_edit_cannot_mask_a_yaml_reference_change() {
    let dir = tempfile::tempdir().unwrap();
    let input = original(&dir, "a.yml", "source: &x 1\nold: *x\nnew: 2\n");
    let edits = [remove(json!(["old"])), set(json!(["new"]), "*x")];
    let error = error_body(plan_requests(&input, &edits).unwrap_err());
    assert_eq!(error["type"], "invalid_request");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0","file":input.binding.file,"scope":"source"}])
    );
    let single = error_body(plan_requests(&input, &edits[1..]).unwrap_err());
    assert_eq!(
        single["origins"],
        json!([{"input":0,"pointer":"/files/0/edits/0"}])
    );
    check(
        &input,
        &[set(json!(["new"]), "3")],
        "source: &x 1\nold: *x\nnew: 3\n",
    );
}

#[test]
fn appending_after_a_block_scalar_preserves_its_final_break() {
    let dir = tempfile::tempdir().unwrap();
    let append = [edit(json!([]), json!({"type":"append","text":"b"}))];
    let input = original(&dir, "a.yml", "- |\n  a");
    assert!(plan_requests(&input, &append).is_err());
    let input = original(&dir, "a.yml", "- |\n  a\n");
    check(&input, &append, "- |\n  a\n- b\n");
}

#[test]
fn yaml_block_values_survive_their_new_indentation_and_line_endings() {
    let dir = tempfile::tempdir().unwrap();
    let render = |source: &str, path, op: &str, fragment: &str| {
        let input = original(&dir, "a.yml", source);
        let plan =
            plan_requests(&input, &[edit(path, json!({"type":op,"text":fragment}))]).unwrap();
        let bytes = plan
            .source(&input.binding.resolved)
            .materialize(&input, None)
            .unwrap()
            .unwrap();
        serde_yaml::from_str::<Value>(&bytes).unwrap()
    };
    for (source, fragment, value) in [
        ("x: 1", "|+\n  abc\n", "abc\n"),
        ("x: 1\n\ny: 2\n", "|+\n  abc\n", "abc\n"),
        ("x: 1\n\ny: 2\n", "|+\n  abc\n\n", "abc\n\n"),
        ("x: 1\n", "|+\n", ""),
        ("x: 1\n\ny: 2\n", "|+\n\n", "\n"),
        ("x: 1\n", "|+\n  abc\n   \n", "abc\n \n"),
    ] {
        assert_eq!(
            render(source, json!(["x"]), "replace", fragment)["x"],
            value
        );
    }
    assert_eq!(
        render(
            "- x: 1\n  y: 2\n",
            json!([0, "x"]),
            "replace",
            ">\n  a\n  b"
        ),
        json!([{"x":"a b", "y":2}]),
    );
    assert_eq!(
        render(
            "x:\n  a: b\n\ny: 2\n",
            json!(["x", "z"]),
            "replace_or_create",
            "|+\n  abc\n\n"
        ),
        json!({"x":{"a":"b","z":"abc\n\n"}, "y":2}),
    );
    let items = "items:\n  - a\n\nnext: 2\n";
    assert_eq!(
        render(items, json!(["items"]), "append", "k: 1\nm: |+\n  b\n\n"),
        json!({"items":["a",{"k":1,"m":"b\n\n"}],"next":2}),
    );
    assert_eq!(
        render(items, json!(["items"]), "append", "k: |\n  b"),
        json!({"items":["a",{"k":"b"}],"next":2}),
    );
    let append = |text: &str| edit(json!(["items"]), json!({"type":"append","text":text}));
    check(
        &original(&dir, "a.yml", "items:\r\n- a\r\n"),
        &[append("|+\n  abc\n\n")],
        "items:\r\n- a\r\n- |+\r\n  abc\r\n\r\n",
    );
    let nested = original(&dir, "a.yml", "items:\n  - a\n\n\nnext: 2\n");
    assert!(plan_requests(&nested, &[append("k: |+\n  b\n\n")]).is_err());
}

#[test]
fn flow_separators_leave_line_comments_in_place() {
    let dir = tempfile::tempdir().unwrap();
    let append = edit(json!(["x"]), json!({"type":"append","text":"2"}));
    for (file, source, expected) in [
        ("a.yml", "x: [1,\n  ]\n", "x: [1,\n  2\n  ]\n"),
        ("a.yml", "x: [ # keep\n]\n", "x: [ # keep\n  2\n]\n"),
        (
            "a.yml",
            "x: [\n  1 # keep\n]\n",
            "x: [\n  1, # keep\n  2\n]\n",
        ),
        (
            "a.toml",
            "x = [\n  1, # keep\n]\n",
            "x = [\n  1, # keep\n  2\n]\n",
        ),
    ] {
        check(
            &original(&dir, file, source),
            std::slice::from_ref(&append),
            expected,
        );
    }
    let input = original(&dir, "a.yml", "x: [1, # one\n  2 # two\n]");
    for edits in both_orders(remove(json!(["x", 0])), append.clone()) {
        check(&input, &edits, "x: [ # one\n  2, # two\n  2\n]");
    }
    check(
        &input,
        &[remove(json!(["x", 1]))],
        "x: [1 # one\n   # two\n]",
    );
}

#[test]
fn create_only_the_missing_key_suffix_and_undo_the_exact_insertion() {
    let dir = tempfile::tempdir().unwrap();
    let create = edit(
        json!(["a", "b"]),
        json!({"type":"replace_or_create","text":"2"}),
    );
    for (file, source, expected) in [
        ("a.yml", "# keep", "# keep\na:\n  b: 2\n"),
        ("a.yml", "\u{feff}x: 1\n", "\u{feff}x: 1\na:\n  b: 2\n"),
        ("a.json", "\u{feff} \r\n", "\u{feff} \r\n{\"a\":{\"b\":2}}"),
        (
            "a.json",
            r#"{"x":1e2,"x":0,"a":{}}"#,
            r#"{"x":1e2,"x":0,"a":{"b":2}}"#,
        ),
        ("a.toml", "# keep\n\n", "# keep\n\n[a]\nb = 2\n"),
    ] {
        check(
            &original(&dir, file, source),
            std::slice::from_ref(&create),
            expected,
        );
    }
    for (file, source) in [
        ("a.yml", "---\n"),
        ("a.yml", "a: null"),
        ("a.yml", "a: &x {}\nuse: *x"),
        ("a.yml", "a: {<<: {z: 1}}"),
        ("a.yml", "a: !tag {}"),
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
    let create = edit(json!(["x"]), json!({"type":"replace_or_create","text":"1"}));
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
