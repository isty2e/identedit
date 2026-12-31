use std::fs;
use std::path::Path;

use serde_json::{Value, json};

use super::plan::{FixedPlan, InverseSources, LoadedPlan, Origin, Role};
use super::request::Input;
use super::source::SourceSnapshot;
use crate::error::IdenteditError;
use crate::execute::{Mode, Receipt};
use crate::provider::{GrammarPolicy, ReportScope};
use identedit_common::Span;

mod artifact;
mod config;

pub(crate) fn execute<'a>(
    plan: &'a FixedPlan,
    mode: Mode<'a>,
) -> Result<Receipt<'a>, IdenteditError> {
    crate::execute::execute(plan, mode, true)
}

fn reload(plan: FixedPlan) -> FixedPlan {
    LoadedPlan::decode(&plan.encode().unwrap(), None)
        .unwrap()
        .plan
}

fn plan(file: &Path, edits: Vec<Value>) -> Result<FixedPlan, IdenteditError> {
    batch(vec![entry(file, edits)])
}

fn replace(line: usize, text: &str) -> Value {
    json!({"target":{"lines":[line,line]}, "op":{"type":"replace","text":text}})
}

fn delete(line: usize) -> Value {
    json!({"target":{"lines":[line,line]}, "op":{"type":"delete"}})
}

fn batch(files: Vec<Value>) -> Result<FixedPlan, IdenteditError> {
    requests([Value::Array(files)])
}

fn requests(inputs: impl IntoIterator<Item = Value>) -> Result<FixedPlan, IdenteditError> {
    let inputs = inputs
        .into_iter()
        .enumerate()
        .map(|(i, files)| {
            let request = json!({"version":1,"files":files});
            Input::decode(i, request.to_string().as_bytes())
        })
        .collect::<Result<_, _>>()?;
    FixedPlan::bind(inputs)
}

fn entry(file: &Path, edits: Vec<Value>) -> Value {
    let base = SourceSnapshot::read(file).unwrap().base.token().to_string();
    json!({"file":file, "base":base, "edits":edits})
}

fn preview_restoration(inverse: &FixedPlan, files: &[(&SourceSnapshot, &str)]) -> Value {
    let preview = execute(inverse, Mode::Preview).unwrap();
    assert_eq!(preview.text.len(), files.len());
    for (original, expected) in files {
        let file = &original.binding.file;
        let text = preview
            .text
            .iter()
            .find(|t| t.file.as_os_str() == file.as_os_str())
            .unwrap();
        assert_eq!(text.before, *expected);
        assert_eq!(text.after.as_bytes(), original.bytes);
        assert_eq!(fs::read(file).unwrap(), expected.as_bytes());
    }
    serde_json::to_value(preview).unwrap()
}

fn error_body(error: IdenteditError) -> Value {
    let mut response = serde_json::to_value(crate::error_response::error_response(
        &error,
        Default::default(),
    ))
    .unwrap();
    response["error"].take()
}

fn effects_at(report: &Value, key: &str, versions: &[&SourceSnapshot]) -> Value {
    let mut effects = report["file_effects"].clone();
    let rows = effects.as_array_mut().unwrap();
    assert_eq!(rows.len(), versions.len());
    for (row, snapshot) in rows.iter_mut().zip(versions) {
        assert_eq!(row[key], snapshot.base.token().to_string(), "{row}");
        row.as_object_mut().unwrap().remove(key);
    }
    effects
}

fn reject_stale_input(plan: &FixedPlan, stale: &Path) {
    let original = fs::read(stale).unwrap();
    fs::write(stale, "intervening").unwrap();
    let inputs = plan
        .sources()
        .map(|s| {
            let file = &s.binding().file;
            (file, fs::read(file).unwrap())
        })
        .collect::<Vec<_>>();
    let error = error_body(execute(plan, Mode::Commit).unwrap_err());
    assert_eq!(error["type"], "precondition_failed");
    assert_eq!(error["origins"][0]["file"], json!(stale));
    assert_eq!(error["origins"][0]["scope"], "source");
    for (file, bytes) in inputs {
        assert_eq!(fs::read(file).unwrap(), bytes);
    }
    fs::write(stale, original).unwrap();
}

fn python_reporting() -> ReportScope {
    ReportScope::Structural {
        provider: "tree-sitter-python".to_owned(),
        grammar: GrammarPolicy::Bundled,
    }
}

fn inverse_for(
    plan: &FixedPlan,
    originals: &[SourceSnapshot],
) -> Result<FixedPlan, IdenteditError> {
    let mut reversed = InverseSources::default();
    for original in originals {
        let source = plan.source(&original.binding.resolved);
        let output = source.materialize(original, Some(&mut reversed))?;
        assert_eq!(source.materialize(original, None).unwrap(), output);
    }
    plan.assemble_inverse(reversed)
}

#[test]
fn inverse_requires_all_originals_and_checks_even_unchanged_sources() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["a", "b", "c.py", "d"].map(|name| dir.path().join(name));
    let [a, b, c, d] = &files;
    let unchanged = "def f(): return 1\n";
    for path in [a, b] {
        fs::write(path, "a\nb\n").unwrap();
    }
    fs::write(c, unchanged).unwrap();
    fs::write(d, [0xff]).unwrap();
    let plan = requests([
        json!([entry(c, vec![scoped("1", "1")]), entry(d, vec![])]),
        json!([entry(a, vec![delete(2)]), entry(b, vec![replace(2, "β")])]),
    ])
    .unwrap();
    let forward_bytes = plan.encode().unwrap();
    let plan = LoadedPlan::decode(&forward_bytes, None).unwrap().plan;

    let originals = [d, c, b, a].map(|file| SourceSnapshot::read(file).unwrap());
    let [check, same, rewritten, shortened] = &originals;
    assert!(inverse_for(&plan, &originals[1..]).is_err());
    let output = dir.path().join("undo.plan");
    let receipt =
        serde_json::to_value(execute(&plan, Mode::CommitWithInverse(&output)).unwrap()).unwrap();
    let bytes = fs::read(output).unwrap();
    let forward: Value = serde_json::from_slice(&forward_bytes).unwrap();
    let saved: Value = serde_json::from_slice(&bytes).unwrap();
    assert_eq!(saved["inputs"], forward["inputs"]);
    let inverse = LoadedPlan::decode(&bytes, None).unwrap().plan;

    assert_eq!(receipt["checked_files"], 4);
    let [after_a, after_b] = [a, b].map(|file| SourceSnapshot::read(file).unwrap());
    let versions = [&after_a, &after_b, same, check];
    let effects = effects_at(&receipt, "result_base", &versions);
    assert_eq!(
        effects,
        json!([
            {"file":a,"effect":"different_bytes","scope":"out_of_scope"},
            {"file":b,"effect":"different_bytes","scope":"out_of_scope"},
            {"file":c,"effect":"same_bytes","scope":"structural",
             "provider":"tree-sitter-python","grammar":"bundled",
             "diagnostics":{"status":"checked","total":0,"omitted":0,"entries":[]}},
            {"file":d,"effect":"check_only","scope":"out_of_scope"}
        ])
    );
    assert_eq!(receipt["change_count"], 2);
    assert_eq!(fs::read(a).unwrap(), b"a\n");
    assert_eq!(fs::read_to_string(b).unwrap(), "a\nβ\n");

    let report = preview_restoration(
        &inverse,
        &[(shortened, "a\n"), (rewritten, "a\nβ\n"), (same, unchanged)],
    );
    assert_eq!(report["checked_files"], 4);
    assert_eq!(effects_at(&report, "input_base", &versions), effects);
    assert_eq!(report["change_count"], 2);
    for (original, input, index) in [(shortened, 1, 0), (rewritten, 1, 1), (same, 0, 0)] {
        let splices = inverse.source(&original.binding.resolved).splices();
        assert_eq!(splices.len(), 1);
        assert_eq!(
            splices[0].origin(),
            Origin::new(input, format!("/files/{index}/edits/0"))
        );
        assert_eq!(splices[0].role, Role::Edit);
    }
    let noop = inverse.source(&same.binding.resolved);
    assert_eq!(noop.reporting(), python_reporting());
    let binary = inverse.source(&check.binding.resolved);
    assert!(binary.is_check_only());
    assert_eq!(binary.reporting(), ReportScope::Plain);
    assert_eq!(fs::read(d).unwrap(), [0xff]);
    for stale in [c, d] {
        reject_stale_input(&inverse, stale);
    }
    execute(&inverse, Mode::Commit).unwrap();
    let error = error_body(execute(&inverse, Mode::Preview).unwrap_err());
    assert_eq!(error["matches_proposed"], true);
    for original in originals {
        assert_eq!(fs::read(original.binding.file).unwrap(), original.bytes);
    }
}

#[test]
fn many_edits_and_their_inverse_restore_every_file() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["a", "b"].map(|name| dir.path().join(name));
    let rows = 12;
    let original = "α\r\n".repeat(rows);
    let mut entries = Vec::new();
    for file in &files {
        fs::write(file, &original).unwrap();
        entries.push(entry(file, (1..=rows).rev().map(delete).collect()));
    }
    let plan = batch(entries).unwrap();
    let inverse = inverse_for(
        &plan,
        &files.each_ref().map(|f| SourceSnapshot::read(f).unwrap()),
    )
    .unwrap();
    for (step, expected) in [(&plan, ""), (&inverse, original.as_str())] {
        execute(step, Mode::Commit).unwrap();
        for file in &files {
            assert_eq!(fs::read_to_string(file).unwrap(), expected);
        }
    }
}

#[cfg(unix)]
#[test]
fn repeated_entries_keep_the_first_spelling_and_cannot_follow_a_redirect() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let [a, b, link] = ["a", "b", "link"].map(|name| dir.path().join(name));
    fs::create_dir(&a).unwrap();
    fs::create_dir(&b).unwrap();
    symlink(&a, &link).unwrap();
    let real = a.join("file");
    let alias = link.join("file");
    for (first, second, redirected) in [(&real, &alias, 1), (&alias, &real, 0)] {
        fs::write(first, "old\n").unwrap();
        let plan = requests([
            json!([entry(first, vec![])]),
            json!([entry(second, vec![delete(1)])]),
        ])
        .unwrap();
        let original = SourceSnapshot::read(second).unwrap();
        let inverse = round_trip(&plan, &original, "");
        for (step, bytes) in [(plan, "old\n"), (inverse, "")] {
            fs::write(first, bytes).unwrap();
            fs::write(b.join("file"), bytes).unwrap();
            let step = reload(step);
            let preview = execute(&step, Mode::Preview).unwrap();
            assert_eq!(preview.text.len(), 1);
            assert_eq!(preview.text[0].file, first);
            let receipt = json!(preview);
            assert_eq!(
                receipt["file_effects"],
                json!([{"file":first,"effect":"different_bytes","scope":"out_of_scope",
                    "input_base":SourceSnapshot::read(first).unwrap().base.token().to_string()}])
            );
            assert_eq!(
                step.source(&original.binding.resolved).splices()[0].origin(),
                Origin::new(1, "/files/0/edits/0")
            );

            fs::remove_file(&link).unwrap();
            symlink(&b, &link).unwrap();
            let output = dir.path().join("plan");
            let save = error_body(step.publish(&output).unwrap_err());
            assert_eq!(
                save["publication"],
                json!({"output":output,"published":false})
            );
            assert!(!output.exists());
            for error in [
                save,
                error_body(execute(&step, Mode::Preview).unwrap_err()),
                error_body(execute(&step, Mode::Commit).unwrap_err()),
            ] {
                assert_eq!(error["type"], "path_changed");
                assert_eq!(
                    error["origins"],
                    json!([{"input":redirected,"pointer":"/files/0","file":alias,"scope":"entry"}])
                );
            }
            assert_eq!(fs::read(&real).unwrap(), bytes.as_bytes());
            assert_eq!(fs::read(&alias).unwrap(), bytes.as_bytes());
            fs::remove_file(&link).unwrap();
            symlink(&a, &link).unwrap();
        }
    }
}

#[test]
fn only_a_positive_single_link_count_allows_replacement() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("file");
    fs::write(&file, "content").unwrap();
    let binding = SourceSnapshot::read(&file).unwrap().binding;
    binding.require_single_link(Ok(1)).unwrap();
    for (count, kind, detail) in [
        (Ok(2), "hard_linked", "2"),
        (Ok(0), "link_count_unavailable", "0"),
        (
            Err(std::io::Error::other("query failed")),
            "link_count_unavailable",
            "query failed",
        ),
    ] {
        let error = error_body(binding.require_single_link(count).unwrap_err());
        assert_eq!(error["type"], kind);
        let message = error["message"].as_str().unwrap();
        let path = binding.file.to_string();
        assert!(message.contains(&path), "{message}");
        assert!(message.replace(&path, "").contains(detail), "{message}");
    }
}

#[cfg(any(unix, windows))]
#[test]
fn hard_links_are_request_conflicts_even_when_created_after_binding() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a", "b"].map(|name| dir.path().join(name));
    for path in [&a, &b] {
        fs::write(path, "same").unwrap();
    }
    // Put the operands in the opposite order to lock acquisition.
    let entries = |b_edits, a_edits| vec![entry(&b, b_edits), entry(&a, a_edits)];
    let checks = entries(vec![], vec![]);
    let both = reload(batch(entries(vec![delete(1)], vec![delete(1)])).unwrap());
    let plans = [
        batch(checks.clone()).unwrap(),
        batch(entries(vec![delete(1)], vec![])).unwrap(),
        batch(entries(vec![], vec![delete(1)])).unwrap(),
    ];
    fs::remove_file(&b).unwrap();
    fs::hard_link(&a, &b).unwrap();
    let assert_conflict = |error| {
        let error = error_body(error);
        assert_eq!(error["type"], "invalid_request");
        assert_eq!(
            error["origins"],
            json!([
                {"input":0,"pointer":"/files/0","file":b,"scope":"source"},
                {"input":0,"pointer":"/files/1","file":a,"scope":"source"}
            ])
        );
    };
    assert_conflict(batch(checks).unwrap_err());
    assert_conflict(execute(&both, Mode::Preview).unwrap_err());
    for plan in plans.iter().chain([&both]) {
        assert_conflict(execute(plan, Mode::Commit).unwrap_err());
    }
    assert_eq!(fs::read(a).unwrap(), b"same");
    assert_eq!(fs::read(b).unwrap(), b"same");
}

fn invert_checked_text(
    plan: &FixedPlan,
    original: &SourceSnapshot,
    expected: &str,
) -> (FixedPlan, SourceSnapshot) {
    let mut reversed = InverseSources::default();
    let source = plan.source(&original.binding.resolved);
    let output = source
        .materialize(original, Some(&mut reversed))
        .unwrap()
        .unwrap();
    assert_eq!(output, expected);
    assert_eq!(source.materialize(original, None).unwrap().unwrap(), output);
    let result = SourceSnapshot::from_bytes(original.binding.clone(), output.into_bytes());
    let inverse = plan.assemble_inverse(reversed).unwrap();
    (inverse, result)
}

fn round_trip(plan: &FixedPlan, original: &SourceSnapshot, expected: &str) -> FixedPlan {
    let (inverse, result) = invert_checked_text(plan, original, expected);
    let path = &original.binding.resolved;
    let undo = inverse.source(path);
    assert_eq!(undo.reporting(), plan.source(path).reporting());
    assert_eq!(
        undo.materialize(&result, None).unwrap().unwrap().as_bytes(),
        original.bytes
    );
    inverse
}

fn saved_round_trip(plan: &FixedPlan, original: &SourceSnapshot, expected: &str) -> FixedPlan {
    let (inverse, result) = invert_checked_text(plan, original, expected);
    let inverse = reload(inverse);
    let path = &original.binding.resolved;
    assert_eq!(
        inverse.source(path).reporting(),
        plan.source(path).reporting()
    );
    let replay = round_trip(&inverse, &result, original.text().unwrap());
    assert_eq!(replay.source(path).splices(), plan.source(path).splices());
    inverse
}

fn reference_at(source: &SourceSnapshot, kind: &str, start: usize) -> String {
    let parsed = super::nodes::ParsedSource::parse(source).unwrap();
    let catalog = parsed.catalog().unwrap();
    let index = catalog
        .occurrences
        .nodes
        .iter()
        .position(|node| node.subject.kind() == kind && node.spans[0].start == start)
        .unwrap();
    let lines = identedit_common::source_line_spans(source.text().unwrap()).collect::<Vec<_>>();
    catalog.describe(index, &lines, true).reference.to_string()
}

fn scoped(pattern: &str, replacement: &str) -> Value {
    scoped_in("function_definition", pattern, replacement)
}

fn scoped_in(kind: &str, pattern: &str, replacement: &str) -> Value {
    json!({"target":{"selector":{"kind":kind,"name":"f"}},"op":{"type":"scoped_regex","pattern":pattern,"replacement":replacement}})
}

fn plan_requests(original: &SourceSnapshot, edits: &[Value]) -> Result<FixedPlan, IdenteditError> {
    requests(edits.iter().map(|edit| {
        json!([{
            "file":original.binding.file, "base":original.base.token().to_string(), "edits":[edit]
        }])
    }))
}

fn conflict_inputs(original: &SourceSnapshot, edits: &[Value]) -> Vec<usize> {
    rejected_origins(plan_requests(original, edits))
        .into_iter()
        .map(|o| o.input)
        .collect()
}

fn rejected_origins(result: Result<FixedPlan, IdenteditError>) -> Vec<Origin> {
    let error = result.unwrap_err();
    let IdenteditError::GuardedInput { origins, .. } = error else {
        panic!("{error}")
    };
    origins
}

fn both_orders(a: Value, b: Value) -> [[Value; 2]; 2] {
    [[a.clone(), b.clone()], [b, a]]
}

fn contributions(plan: &FixedPlan) -> Vec<(std::ops::Range<usize>, usize)> {
    plan.sources()
        .next()
        .unwrap()
        .splices()
        .iter()
        .map(|s| (s.span.start..s.span.end, s.position.file.input))
        .collect()
}

#[test]
fn incoming_only_file_keeps_its_guard_and_policy_through_inverse() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to] = ["z.py", "a"].map(|name| dir.path().join(name));
    fs::write(&from, "def f(): pass\n").unwrap();
    fs::write(&to, "x").unwrap();
    let originals = [&from, &to].map(|p| SourceSnapshot::read(p).unwrap());
    let edit = json!({"target":{"selector":{"kind":"function_definition","name":"f"}}, "op":{"type":"move", "destination":0,
        "gap":{"after":{"lines":[1,1]}}, "prefix":"α", "suffix":"\r\n"}});
    let plan = reload(batch(vec![entry(&to, vec![]), entry(&from, vec![edit])]).unwrap());
    reject_stale_input(&plan, &to);
    execute(&plan, Mode::Commit).unwrap();
    let moved = "αdef f(): pass\r\n";
    let inserted = format!("x{moved}");
    assert_eq!(fs::read(&from).unwrap(), b"\n");
    assert_eq!(fs::read_to_string(&to).unwrap(), inserted);

    let inverse = reload(inverse_for(&plan, &originals).unwrap());
    let [source, destination] = originals.each_ref().map(|file| &file.binding.resolved);
    for (path, expected, provider, grammar) in [
        (
            source,
            (Role::Source, Role::Destination),
            "tree-sitter-python",
            GrammarPolicy::Bundled,
        ),
        (
            destination,
            (Role::Destination, Role::Source),
            "fallback",
            GrammarPolicy::NoParser,
        ),
    ] {
        let forward = plan.source(path);
        let undo = inverse.source(path);
        assert_eq!(
            forward.reporting(),
            ReportScope::Structural {
                provider: provider.to_owned(),
                grammar
            }
        );
        assert_eq!(undo.reporting(), forward.reporting());
        let ([write], [reverse]) = (forward.splices(), undo.splices()) else {
            panic!("expected one leg per file")
        };
        assert_eq!(write.origin(), Origin::new(0, "/files/1/edits/0"));
        assert_eq!(reverse.position, write.position);
        assert_eq!((write.role, reverse.role), expected);
    }
    let cut = &inverse.source(source).splices()[0];
    assert_eq!(cut.span, Span { start: 0, end: 0 });
    assert_eq!(cut.replacement, "def f(): pass");
    let pasted = &inverse.source(destination).splices()[0];
    assert_eq!(
        pasted.span,
        Span {
            start: 1,
            end: 1 + moved.len()
        }
    );
    assert!(pasted.replacement.is_empty());
    preview_restoration(
        &inverse,
        &[(&originals[0], "\n"), (&originals[1], &inserted)],
    );
    for stale in [&from, &to] {
        reject_stale_input(&inverse, stale);
    }
    execute(&inverse, Mode::Commit).unwrap();
    for original in originals {
        assert_eq!(fs::read(original.binding.file).unwrap(), original.bytes);
    }
}

#[test]
fn a_line_move_keeps_blank_rows_without_copying_either_outer_separator() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to] = ["a", "b"].map(|name| dir.path().join(name));
    for (source, rows, edge, dest, remaining, received) in [
        ("a\n\nz", [2, 2], "start", "", "a\nz", "\n"),
        ("a\n\nz", [2, 2], "end", "x", "a\nz", "x\n\n"),
        (
            "a\n  b\nc",
            [2, 3],
            "end",
            "x\r\n",
            "a",
            "x\r\n  b\r\nc\r\n",
        ),
        ("a\r\n\rb\n", [1, 3], "end", "", "", "a\n\nb"),
        ("a\n\n", [1, 2], "start", "z\r", "", "a\r\rz\r"),
    ] {
        fs::write(&from, source).unwrap();
        fs::write(&to, dest).unwrap();
        let edit = json!({"target":{"lines":rows},"op":{"type":"move","destination":1,"gap":{"boundary":edge}}});
        let plan = batch(vec![entry(&from, vec![edit]), entry(&to, vec![])]).unwrap();
        for (path, expected) in [(&from, remaining), (&to, received)] {
            let original = SourceSnapshot::read(path).unwrap();
            let file = plan.source(&original.binding.resolved);
            assert_eq!(
                file.materialize(&original, None).unwrap().unwrap(),
                expected
            );
        }
    }
}

#[test]
fn undo_a_line_move_includes_the_break_adjustment_at_the_cut() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to] = ["z.py", "a.py"].map(|name| dir.path().join(name));
    fs::write(&from, "A\rM\n\nZ").unwrap();
    fs::write(&to, "X\r\n").unwrap();
    let originals = [&from, &to].map(|p| SourceSnapshot::read(p).unwrap());
    let edit = json!({"target":{"lines":[2,2]}, "op":{"type":"move","destination":0,"gap":{"boundary":"end"}}});
    let plan = reload(batch(vec![entry(&to, vec![]), entry(&from, vec![edit])]).unwrap());
    let results = [(&originals[0], "A\r\r\nZ"), (&originals[1], "X\r\nM\r\n")];
    for (original, expected) in results {
        let file = plan.source(&original.binding.resolved);
        assert_eq!(file.reporting(), ReportScope::Plain);
        assert_eq!(file.materialize(original, None).unwrap().unwrap(), expected);
        fs::write(&original.binding.file, expected).unwrap();
    }
    let inverse = reload(inverse_for(&plan, &originals).unwrap());
    for (original, role, span, text) in [
        (&originals[0], Role::Destination, 2..3, "M\n"),
        (&originals[1], Role::Source, 3..6, ""),
    ] {
        let undo = inverse.source(&original.binding.resolved);
        assert_eq!(undo.reporting(), ReportScope::Plain);
        let [splice] = undo.splices() else {
            panic!("expected a single undo splice")
        };
        assert_eq!(splice.role, role);
        assert_eq!(splice.origin(), Origin::new(0, "/files/1/edits/0"));
        assert_eq!(splice.span.start..splice.span.end, span);
        assert_eq!(splice.replacement, text);
    }
    preview_restoration(&inverse, &results);
}

#[test]
fn opposite_moves_use_request_local_files_and_original_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let [a, b] = ["a.py", "b.py"].map(|name| dir.path().join(name));
    fs::write(&a, "def f(): pass\n").unwrap();
    fs::write(&b, "def g(): pass\r\n").unwrap();
    let transfer = |from: &Path, name: &str, to: &Path, gap: Value| {
        let edit = json!({"target":{"selector":{"kind":"function_definition","name":name}}, "op":{"type":"move", "destination":1, "gap":gap}});
        json!([entry(from, vec![edit]), entry(to, vec![])])
    };
    let ab = transfer(&a, "f", &b, json!({"boundary":"end"}));
    let ba = transfer(&b, "g", &a, json!({"boundary":"end"}));
    for (i, files) in both_orders(ab.clone(), ba.clone()).into_iter().enumerate() {
        let plan = requests(files).unwrap();
        for (path, source, expected) in
            [(&a, i, "\ndef g(): pass"), (&b, 1 - i, "\r\ndef f(): pass")]
        {
            let original = SourceSnapshot::read(path).unwrap();
            let file = plan.source(&original.binding.resolved);
            assert_eq!(
                file.materialize(&original, None).unwrap().unwrap(),
                expected
            );
            assert_eq!(file.splices()[0].position.file.input, source);
            assert_eq!(file.splices()[1].position.file.input, 1 - source);
        }
    }
    for (i, files) in both_orders(json!([ab[0]]), ba).into_iter().enumerate() {
        assert_eq!(
            rejected_origins(requests(files)),
            [Origin::new(i, "/files/0/edits/0/op/destination")]
        );
    }
    let ab = transfer(
        &a,
        "f",
        &b,
        json!({"before":{"selector":{"kind":"function_definition","name":"g"}}}),
    );
    let ba = transfer(
        &b,
        "g",
        &a,
        json!({"before":{"selector":{"kind":"function_definition","name":"f"}}}),
    );
    for files in both_orders(ab, ba) {
        assert_eq!(
            rejected_origins(requests(files)),
            [0, 1].map(|i| Origin::new(i, "/files/0/edits/0"))
        );
    }
}

#[test]
fn a_destination_claims_only_its_gap_even_through_an_alias() {
    let dir = tempfile::tempdir().unwrap();
    let [from, to, alias] = ["a.py", "b.py", "./b.py"].map(|name| dir.path().join(name));
    fs::write(&from, "def send(): pass\n").unwrap();
    fs::write(&to, "def f(): return 1\r\n").unwrap();
    let original = SourceSnapshot::read(&to).unwrap();
    let transfer = |gap: Value| {
        let edit = json!({"target":{"selector":{"kind":"function_definition","name":"send"}}, "op":{"type":"move", "destination":1, "gap":gap, "suffix":"\n"}});
        json!([entry(&from,vec![edit]), {"file":alias,"base":"current","edits":[]}])
    };
    let change = json!([entry(&to, vec![scoped("1", "2")])]);
    let before = transfer(json!({"before":{"selector":{"kind":"function_definition","name":"f"}}}));
    let after = transfer(json!({"after":{"selector":{"kind":"function_definition","name":"f"}}}));
    let end = transfer(json!({"boundary":"end"}));
    for (incoming, inside, expected) in [
        (
            before.clone(),
            change.clone(),
            "def send(): pass\ndef f(): return 2\r\n",
        ),
        (
            after.clone(),
            json!([entry(&to, vec![scoped("return", "yield")])]),
            "def f(): yield 1def send(): pass\n\r\n",
        ),
        (
            end.clone(),
            change.clone(),
            "def f(): return 2\r\ndef send(): pass\n",
        ),
    ] {
        for files in both_orders(incoming, inside) {
            let plan = requests(files).unwrap();
            let file = plan.source(&original.binding.resolved);
            assert_eq!(
                file.materialize(&original, None).unwrap().unwrap(),
                expected
            );
        }
    }
    let numbered = transfer(json!({"after":{"lines":[1,1]}}));
    for (i, files) in both_orders(numbered, change).into_iter().enumerate() {
        assert_eq!(
            rejected_origins(requests(files)),
            [Origin::new(i, "/files/0/edits/0/op/gap/after")]
        );
    }
    let whole = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"delete"}});
    let boundary = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}});
    for (incoming, other) in [
        (before, whole),
        (after, scoped("1", "2")), // The last byte touches the node gap, but not EOF.
        (end.clone(), boundary),
        (end, replace(1, "same gap")),
    ] {
        for files in both_orders(incoming, json!([entry(&to, vec![other])])) {
            assert_eq!(
                rejected_origins(requests(files)),
                [0, 1].map(|i| Origin::new(i, "/files/0/edits/0"))
            );
        }
    }
}

#[test]
fn identical_bytes_retain_both_claims_and_roles_on_undo() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("calls.py");
    fs::write(&file, "f()()").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let first = reference_at(&original, "argument_list", 1);
    let edit = json!({"target":{"reference":first},"op":{"type":"move","destination":0,"gap":{"boundary":"end"}}});
    let plan = reload(plan(&file, vec![edit.clone()]).unwrap());
    let undo = saved_round_trip(&plan, &original, "f()()");
    let source = plan.source(&original.binding.resolved);
    assert!(matches!(source.reporting(), ReportScope::Structural { .. }));
    assert_eq!(contributions(&plan), [(1..3, 0), (5..5, 0)]);
    assert_eq!(contributions(&undo), [(1..1, 0), (3..5, 0)]);
    let receipt = serde_json::to_value(execute(&undo, Mode::Commit).unwrap()).unwrap();
    assert_eq!(receipt["changed"], false);
    let splices = undo.source(&original.binding.resolved).splices();
    assert_eq!(splices[0].role, Role::Destination);
    assert_eq!(splices[1].role, Role::Source);
    let tail = json!({"target":{"boundary":"end"},"op":{"type":"insert","text":"!"}});
    for edits in both_orders(edit, tail) {
        assert_eq!(conflict_inputs(&original, &edits), [0, 1]);
    }
}

fn check_reversed_edits(
    plan: &FixedPlan,
    original: &SourceSnapshot,
    result: &str,
    edits: &[(std::ops::Range<usize>, &str, usize)],
) {
    let inverse = saved_round_trip(plan, original, result);
    let source = inverse.source(&original.binding.resolved);
    assert_eq!(source.splices().len(), edits.len());
    for (splice, (span, text, input)) in source.splices().iter().zip(edits) {
        assert_eq!(splice.span.start..splice.span.end, *span);
        assert_eq!(splice.replacement, *text);
        assert_eq!(splice.origin(), Origin::new(*input, "/files/0/edits/0"));
        assert_eq!(splice.role, Role::Edit);
    }

    fs::write(&original.binding.file, result).unwrap();
    let edited = SourceSnapshot::read(&original.binding.file).unwrap();
    let receipt = preview_restoration(&inverse, &[(original, result)]);
    let commit = serde_json::to_value(execute(&inverse, Mode::Commit).unwrap()).unwrap();
    assert_eq!(
        effects_at(&receipt, "input_base", &[&edited]),
        effects_at(&commit, "result_base", &[original])
    );
    assert_eq!(fs::read(&original.binding.file).unwrap(), original.bytes);
}

#[test]
fn interleaved_matches_restore_in_byte_order_not_request_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.go");
    let example = |s: &str| format!("package p\n\nfunc f() string {{ return \"{s}\" }}\n");
    fs::write(&file, example("abcde")).unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let whole = json!({"target":{"selector":{"kind":"function_declaration","name":"f"}},"op":{"type":"replace","text":"func f() string { return \"ae\" }"}});
    round_trip(
        &plan(&file, vec![whole]).unwrap(),
        &original,
        &example("ae"),
    );

    for (before, after, outer, inner, removed) in [
        ("abcde", "ae", "[bd]", r"\Bc\B", ["b", "c", "d"]),
        ("bbb", "", r"\bb|b\b", r"\Bb\B", ["b", "b", "b"]),
    ] {
        let before = example(before);
        let after = example(after);
        let gap = before.find(removed[0]).unwrap();
        let orders = both_orders(
            scoped_in("function_declaration", outer, ""),
            scoped_in("function_declaration", inner, ""),
        );
        for (x, edits) in orders.iter().enumerate() {
            fs::write(&file, &before).unwrap();
            let original = SourceSnapshot::read(&file).unwrap();
            let plan = plan_requests(&original, edits).unwrap();
            assert_eq!(
                contributions(&plan),
                [
                    (gap..gap + 1, x),
                    (gap + 1..gap + 2, 1 - x),
                    (gap + 2..gap + 3, x)
                ]
            );
            check_reversed_edits(
                &plan,
                &original,
                &after,
                &[
                    (gap..gap, removed[0], x),
                    (gap..gap, removed[1], 1 - x),
                    (gap..gap, removed[2], x),
                ],
            );
        }
    }
}

#[test]
fn inverse_gap_can_touch_a_rewrite_even_when_the_rewrite_keeps_its_value() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let before = "def f(): return \"abc\"\n";
    let gap = before.find('b').unwrap();
    for replacement in ["XY", "c"] {
        let after = format!("def f(): return \"a{replacement}\"\n");
        let orders = both_orders(scoped("b", ""), scoped("c", replacement));
        for (cut, edits) in orders.iter().enumerate() {
            fs::write(&file, before).unwrap();
            let original = SourceSnapshot::read(&file).unwrap();
            let plan = plan_requests(&original, edits).unwrap();
            check_reversed_edits(
                &plan,
                &original,
                &after,
                &[
                    (gap..gap, "b", cut),
                    (gap..gap + replacement.len(), "c", 1 - cut),
                ],
            );
        }
    }
}

#[test]
fn node_edges_and_empty_matches_are_literal_gaps() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "# old\r\ndef f(): return 1\r\n").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let before = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"insert_before","text":"# note\n"}});
    let after = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"insert_after","text":"!"}});
    for edits in [
        vec![before, after],
        vec![scoped("^", "# note\n"), scoped("$", "!")],
    ] {
        round_trip(
            &plan(&file, edits).unwrap(),
            &original,
            "# old\r\n# note\ndef f(): return 1!\r\n",
        );
    }
    let edits = vec![
        replace(1, "# new\n# another"),
        scoped("def", "DEF"),
        scoped(" f", " g"),
    ];
    round_trip(
        &plan(&file, edits).unwrap(),
        &original,
        "# new\r\n# another\r\nDEF g(): return 1\r\n",
    );
}

#[test]
fn mixed_claims_reject_touching_gaps_and_overlaps_before_writes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let source = "# old\r\ndef f(): return 1\r\n";
    fs::write(&file, source).unwrap();
    let whole = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"replace","text":"def f(): return 1"}});
    let after = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"insert_after","text":"!"}});
    let before = json!({"target":{"lines":[2,2]},"op":{"type":"insert_before","text":"# note"}});
    for (a, b) in [
        (before, scoped("def", "DEF")),
        (whole.clone(), scoped("1", "2")),
        (whole.clone(), scoped("^", "x")),
        (whole, after.clone()),
        (after, scoped("$", "x")),
        (scoped("return", "return"), scoped("turn", "")),
        (replace(1, "# new"), scoped("^", "x")),
        (replace(2, "new"), scoped("1", "2")),
        (delete(2), scoped("$", "x")),
    ] {
        for edits in both_orders(a, b) {
            let origins = rejected_origins(plan(&file, edits.into()));
            assert_eq!(
                origins.into_iter().map(|o| o.pointer).collect::<Vec<_>>(),
                ["/files/0/edits/0", "/files/0/edits/1"]
            );
        }
    }
    assert_eq!(fs::read_to_string(&file).unwrap(), source);
}

#[test]
fn empty_line_replacement_stays_between_adjacent_matches_in_both_directions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "def f():\r\n\r\n    return 1").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    for (text, expected) in [
        ("    pass", "def f():\n    pass\n    return 1"),
        ("", "def f():\n\n    return 1"),
    ] {
        let orders = both_orders(scoped(r"\r\n", "\n"), replace(2, text));
        for (regex, edits) in orders.iter().enumerate() {
            let plan = plan_requests(&original, edits).unwrap();
            let inverse = saved_round_trip(&plan, &original, expected);
            assert_eq!(
                contributions(&plan),
                [(8..10, regex), (10..10, 1 - regex), (10..12, regex)]
            );
            let end = 9 + text.len();
            assert_eq!(
                contributions(&inverse),
                [(8..9, regex), (9..end, 1 - regex), (end..end + 1, regex)]
            );
        }
    }
}

#[test]
fn empty_line_claim_rejects_crossing_matches_and_insertions_even_on_a_noop() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "def f():\r\n\r\n    return 1").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    for edit in [
        scoped(r"\r\n\r\n", "\n\n"),
        scoped("(?mR:$)", "!"), // Before the CR.
        scoped("(?m:$)", "!"),  // Between the CR and LF.
        replace(2, "another"),
    ] {
        for edits in both_orders(replace(2, ""), edit) {
            assert_eq!(conflict_inputs(&original, &edits), [0, 1]);
        }
    }
}

#[test]
fn only_line_edits_determine_the_separator_for_a_suffix_deletion() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let function = "def f(): pass\nf()";
    let blank = "def f():\r\n\r\n    return 1";
    let delete_function = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"delete"}});

    for (source, edit, last, expected) in [
        (function, replace(1, ""), 2, "\n"),
        (function, delete_function, 2, ""),
        (function, scoped(".+", ""), 2, ""),
        (blank, replace(2, "    pass"), 3, "def f():\r\n    pass"),
        (
            blank,
            scoped("(?mR:^$)", "    pass"),
            3,
            "def f():\r\n    pass\r\n",
        ),
    ] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        for edits in both_orders(edit, delete(last)) {
            let plan = plan_requests(&original, &edits).unwrap();
            round_trip(&plan, &original, expected);
        }
    }
}

#[test]
fn a_crlf_match_conflicts_with_the_deletion_that_consumes_it() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "def f():\r\n    return 1").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let cut = json!({"target":{"lines":[2,2]},"op":{"type":"move","destination":0,"gap":{"boundary":"start"}}});
    for edits in both_orders(cut, scoped(r"\r\n", "\n")) {
        assert_eq!(conflict_inputs(&original, &edits), [0, 1]);
    }

    for (source, edit) in [
        ("def f():\r\n\r\n    return 1", replace(2, "    pass")),
        ("def f():\r\n    x\r\n    return 1", scoped(" +x", "")),
    ] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        let mut consumed = [edit, delete(3), scoped(r"\r\n", "\n")];
        let mut retained = [replace(2, ""), delete(3), scoped(r"\r\n", "\n")];
        for conflict in [[1, 2], [0, 1]] {
            assert_eq!(conflict_inputs(&original, &consumed), conflict);
            let plan = plan_requests(&original, &retained).unwrap();
            round_trip(&plan, &original, "def f():\n\n");
            consumed.reverse();
            retained.reverse();
        }
    }
}

#[test]
fn identical_bytes_from_insertion_and_replacement_have_different_claims() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "\ndef f(): pass").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let insert = json!({"target":{"lines":[1,1]},"op":{"type":"insert_before","text":"# x"}});
    let rewrite = replace(1, "# x\n");
    for edit in [&insert, &rewrite] {
        let plan = plan_requests(&original, std::slice::from_ref(edit)).unwrap();
        round_trip(&plan, &original, "# x\n\ndef f(): pass");
    }
    let gap = scoped("^", "# y\n");
    for edits in both_orders(rewrite, gap.clone()) {
        assert_eq!(conflict_inputs(&original, &edits), [0, 1]);
    }
    for edits in both_orders(insert, gap) {
        round_trip(
            &plan_requests(&original, &edits).unwrap(),
            &original,
            "# x\n\n# y\ndef f(): pass",
        );
    }
}

#[test]
fn only_the_final_crlf_of_an_empty_line_range_is_independent() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.go");
    fs::write(&file, "package p\nfunc f() {\n\r\n\r\nreturn\n}\n").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let range = json!({"target":{"lines":[3,4]},"op":{"type":"replace","text":"// x"}});
    // Only the second CRLF is followed by a word boundary.
    for conflict in [
        scoped_in("function_declaration", r"\r\n\B", "\n"),
        scoped_in("function_declaration", r"\b", "!"),
    ] {
        for edits in both_orders(range.clone(), conflict) {
            assert_eq!(conflict_inputs(&original, &edits), [0, 1]);
        }
    }
    for edits in both_orders(range, scoped_in("function_declaration", r"\r\n\b", "\n")) {
        round_trip(
            &plan_requests(&original, &edits).unwrap(),
            &original,
            "package p\nfunc f() {\n// x\nreturn\n}\n",
        );
    }
}

#[test]
fn retained_and_consumed_crlf_have_different_byte_claims() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    fs::write(&file, "def f():\r\n    return 1").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let rename = replace(1, "def g():");
    let newline = scoped(r"\r\n", "\n");
    round_trip(
        &plan(&file, vec![rename.clone(), newline.clone()]).unwrap(),
        &original,
        "def g():\n    return 1",
    );
    // Multiline '$' matches between CR and LF, inside the replaced logical row.
    for edits in [
        vec![rename, scoped("(?m:$)", "!")],
        vec![delete(2), newline],
    ] {
        let IdenteditError::GuardedInput { origins, .. } = plan(&file, edits).unwrap_err() else {
            panic!("expected a conflict");
        };
        assert_eq!(origins.len(), 2);
    }
}

#[test]
fn structural_noops_retain_the_provider() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let source = "class A:\r    \rdef f(): pass\r";
    fs::write(&file, source).unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    let plain = plan(&file, vec![replace(3, "def f(): pass")]).unwrap();
    let noop = plan(&file, vec![scoped("pass", "pass")]).unwrap();
    round_trip(&plain, &original, source);
    round_trip(&noop, &original, source);
    let result = json!(execute(&noop, Mode::Preview).unwrap());
    let row = &result["file_effects"][0];
    assert_eq!(row["effect"], "same_bytes");
    assert_eq!(
        row["diagnostics"]["entries"],
        json!([{"kind":"empty_block","span":{"start":0,"end":8}}])
    );
    assert_eq!(
        plain.sources().next().unwrap().reporting(),
        ReportScope::Plain
    );
    assert_eq!(
        noop.sources().next().unwrap().reporting(),
        python_reporting()
    );
}

#[test]
fn saved_plans_can_repair_and_restore_invalid_python() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("example.py");
    let deletion = json!({"target":{"selector":{"kind":"function_definition","name":"f"}},"op":{"type":"delete"}});
    for (valid, edit, invalid, finding) in [
        (
            "class A:\n    def f(self): pass\n",
            deletion,
            "class A:\n    \n",
            json!({"kind":"empty_block","span":{"start":0,"end":8}}),
        ),
        (
            "def f(): return 1\n",
            scoped(r"\)", ""),
            "def f(: return 1\n",
            json!({"kind":"syntax_error","span":{"start":6,"end":6}}),
        ),
    ] {
        fs::write(&file, valid).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        let damage = plan(&file, vec![edit]).unwrap();
        let repair = reload(round_trip(&damage, &original, invalid));
        let preview = json!(execute(&damage, Mode::Preview).unwrap());
        let forward = json!(execute(&damage, Mode::Commit).unwrap());
        assert_eq!(forward["status"], "committed");
        assert_eq!(
            forward["file_effects"][0]["diagnostics"]["entries"],
            json!([finding])
        );
        let broken = SourceSnapshot::read(&file).unwrap();
        assert_eq!(broken.bytes, invalid.as_bytes());
        assert_eq!(
            effects_at(&preview, "input_base", &[&original]),
            effects_at(&forward, "result_base", &[&broken])
        );

        let undo = reload(inverse_for(&repair, std::slice::from_ref(&broken)).unwrap());
        let path = &original.binding.resolved;
        assert_eq!(undo.source(path).reporting(), python_reporting());
        assert_eq!(undo.source(path).splices(), damage.source(path).splices());
        let restored = json!(execute(&repair, Mode::Commit).unwrap());
        let back = &restored["file_effects"][0];
        assert_eq!(back["result_base"], original.base.token().to_string());
        assert_eq!(
            back["diagnostics"],
            json!({"status":"checked","total":0,"omitted":0,"entries":[]})
        );
        assert_eq!(fs::read_to_string(&file).unwrap(), valid);
        preview_restoration(&undo, &[(&broken, valid)]);
    }
}

#[test]
fn both_orders_bind_the_original_and_retain_attribution_through_inversion() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a\nb\nc\n").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    for (text, expected) in [("a\nb", "a\nb\nc\n"), ("a\nz", "a\nz\nc\n")] {
        for swapped in [false, true] {
            let mut edits = vec![replace(1, text), delete(2)];
            if swapped {
                edits.reverse();
            }
            let plan = plan(&file, edits).unwrap();
            let splices = plan.sources().next().unwrap().splices();
            assert_eq!(splices.len(), 2);
            for (i, splice) in splices.iter().enumerate() {
                let index = if swapped { 1 - i } else { i };
                assert_eq!(
                    splice.origin(),
                    Origin::new(0, format!("/files/0/edits/{index}"))
                );
            }
            assert_eq!(splices[0].span, Span { start: 0, end: 1 });
            assert_eq!(splices[1].span, Span { start: 2, end: 4 });
            round_trip(&plan, &original, expected);
            let wrong = SourceSnapshot::from_bytes(original.binding.clone(), b"a\nb\nc".to_vec());
            let plain = plan
                .source(&wrong.binding.resolved)
                .materialize(&wrong, None)
                .unwrap_err();
            let collecting = inverse_for(&plan, &[wrong]).unwrap_err();
            assert_eq!(error_body(plain), error_body(collecting));
        }
    }
}

#[test]
fn adjacent_deletes_keep_distinct_inverse_insertions_at_one_gap() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    for (source, expected) in [("α\r\nb\rc\n", "α\r\n"), ("α\r\nb\rc", "α")] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        let plan = plan(&file, vec![delete(3), delete(2)]).unwrap();
        let inverse = round_trip(&plan, &original, expected);
        let splices = inverse.sources().next().unwrap().splices();
        assert_eq!(splices.len(), 2);
        for (i, splice) in splices.iter().enumerate() {
            assert_eq!(
                splice.span,
                Span {
                    start: expected.len(),
                    end: expected.len()
                }
            );
            assert_eq!(
                splice.position,
                plan.sources().next().unwrap().splices()[i].position
            );
        }
    }
}

#[test]
fn logical_insertions_share_gaps_and_invert_their_exact_bytes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    for (source, op, line, payload, gap, expected) in [
        ("a\r\nb", "insert_before", 1, "x\ny", 0, "x\r\ny\r\na\r\nb"),
        ("a\rb\nc", "insert_before", 2, "x\n", 2, "a\rx\r\rb\nc"),
        ("a\rb\nc", "insert_after", 1, "x\n", 2, "a\rx\r\rb\nc"),
        ("a\rb\nc", "insert_after", 3, "x\r", 5, "a\rb\nc\nx\n\n"),
        ("a\r\nb", "insert_after", 2, "x", 4, "a\r\nb\r\nx"),
        ("a\r", "insert_after", 1, "x", 2, "a\rx\r"),
        ("x", "insert_after", 1, "", 1, "x\n\n"),
        ("α", "insert_after", 1, "\n", 2, "α\n\n\n"),
        ("α", "insert_before", 1, "x", 0, "x\nα"),
    ] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        let edit = json!({"target":{"lines":[line,line]}, "op":{"type":op,"text":payload}});
        let plan = plan(&file, vec![edit]).unwrap();
        let splice = &plan.source(&original.binding.resolved).splices()[0];
        assert_eq!(
            splice.span,
            Span {
                start: gap,
                end: gap
            }
        );
        round_trip(&plan, &original, expected);
    }
}

#[test]
fn literal_boundaries_do_not_participate_in_newline_normalization() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let insert = |boundary: &str, text: &str| json!({"target":{"boundary":boundary},"op":{"type":"insert","text":text}});
    for (source, edits, expected) in [
        ("", vec![insert("end", "a\r\n")], "a\r\n"),
        (
            "\nb\rc\r",
            vec![
                insert("start", "x\r"),
                replace(2, "y"),
                insert("end", "\nz"),
            ],
            "x\r\ny\rc\r\nz",
        ),
        ("a\nb", vec![delete(2), insert("start", "x")], "xa"),
    ] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        round_trip(&plan(&file, edits).unwrap(), &original, expected);
    }
}

#[test]
fn a_gap_conflicts_with_both_logical_edges_and_the_interior_in_either_order() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let insert =
        |line, op: &str| json!({"target":{"lines":[line,line]},"op":{"type":op,"text":"x"}});
    let before = |n| insert(n, "insert_before");
    let after = |n| insert(n, "insert_after");
    let edge = |at: &str| json!({"target":{"boundary":at},"op":{"type":"insert","text":"x"}});
    let range = json!({"target":{"lines":[1,2]},"op":{"type":"delete"}});
    for (source, left, right, same_gap) in [
        ("", edge("start"), edge("end"), true),
        ("a\nb", before(1), edge("start"), true),
        ("a\nb", after(2), edge("end"), true),
        ("a\nb", after(1), before(2), true),
        ("a\nb", edge("start"), replace(1, "a"), false),
        ("a\nb", after(1), replace(1, "a"), false),
        ("a\nb", after(1), delete(2), false),
        ("a\nb\n", edge("end"), replace(2, "B"), false),
        ("a\nb", before(2), range, false),
        ("\nb", before(1), replace(1, ""), false),
    ] {
        fs::write(&file, source).unwrap();
        for pair in [[left.clone(), right.clone()], [right, left]] {
            let error = plan(&file, pair.into()).unwrap_err();
            assert_eq!(
                error.to_string().contains("intended order"),
                same_gap,
                "{error}"
            );
            let IdenteditError::GuardedInput { origins, .. } = error else {
                panic!("{error}")
            };
            assert_eq!(
                origins
                    .iter()
                    .map(|o| o.pointer.as_str())
                    .collect::<Vec<_>>(),
                ["/files/0/edits/0", "/files/0/edits/1"]
            );
        }
    }
}

#[test]
fn blank_rows_survive_replacement_and_deletion_at_eof() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    for (source, edits, expected) in [
        ("a", vec![delete(1)], ""),
        ("a", vec![replace(1, "")], "\n"),
        ("a", vec![replace(1, "x\r\n")], "x\n\n"),
        ("a\n\nb", vec![delete(3)], "a\n\n"),
        ("a\n\nb", vec![replace(2, "x"), delete(3)], "a\nx"),
        ("a\nb\nc", vec![replace(1, ""), delete(2), delete(3)], "\n"),
        ("a\rb\nc", vec![delete(2), replace(3, "")], "a\r\r"),
        ("a\r\nb", vec![replace(2, "x\ny\r")], "a\r\nx\r\ny\r\n\r\n"),
        (
            "a\rb\nc",
            vec![json!({"target":{"lines":[1,2]},"op":{"type":"replace","text":"x\n"}})],
            "x\r\r\nc",
        ),
    ] {
        fs::write(&file, source).unwrap();
        let original = SourceSnapshot::read(&file).unwrap();
        round_trip(&plan(&file, edits).unwrap(), &original, expected);
    }
}

#[test]
fn composed_terminators_preserve_blank_lines_and_charge_the_touching_edit() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a\rb\nz\nc").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    for (payload, expected) in [("", "a\r\r\nc"), ("x", "a\rx\nc"), ("\nx", "a\r\r\nx\nc")] {
        for edits in [
            [delete(2), replace(3, payload)],
            [replace(3, payload), delete(2)],
        ] {
            let plan = plan(&file, edits.into()).unwrap();
            round_trip(&plan, &original, expected);
            assert!(
                plan.sources().next().unwrap().splices()[0]
                    .replacement
                    .is_empty()
            );
            assert_eq!(
                plan.sources().next().unwrap().splices()[1].span,
                Span { start: 4, end: 5 }
            );
        }
    }
    fs::write(&file, "a\rb\n\nc").unwrap();
    let original = SourceSnapshot::read(&file).unwrap();
    round_trip(
        &plan(&file, vec![delete(2)]).unwrap(),
        &original,
        "a\r\r\nc",
    );
    round_trip(
        &plan(&file, vec![delete(2), replace(3, "x")]).unwrap(),
        &original,
        "a\rx\nc",
    );
}

#[test]
fn equal_value_writes_still_conflict_at_original_positions() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a\n\n").unwrap();
    let both = json!({"target":{"lines":[1,2]}, "op":{"type":"delete"}});
    for edits in [vec![replace(1, "a"), delete(1)], vec![replace(2, ""), both]] {
        let err = plan(&file, edits).unwrap_err();
        let IdenteditError::GuardedInput { origins, .. } = err else {
            panic!("{err}")
        };
        assert_eq!(
            origins.into_iter().map(|o| o.pointer).collect::<Vec<_>>(),
            ["/files/0/edits/0", "/files/0/edits/1"]
        );
    }
    assert_eq!(fs::read(&file).unwrap(), b"a\n\n");
}

#[test]
fn locked_preview_and_commit_count_net_byte_changes() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    let original = "a\nb\nc\n";
    for (text, expected, changed) in [("a\nb", original, false), ("a\nz", "a\nz\nc\n", true)] {
        fs::write(&file, original).unwrap();
        let open = fs::File::options()
            .read(true)
            .write(true)
            .open(&file)
            .unwrap();
        open.set_modified(std::time::UNIX_EPOCH).unwrap();
        let before = open.metadata().unwrap().modified().unwrap();
        let plan = plan(&file, vec![replace(1, text), delete(2)]).unwrap();
        let initial = SourceSnapshot::read(&file).unwrap();
        let inverse = inverse_for(&plan, std::slice::from_ref(&initial)).unwrap();
        let preview = execute(&plan, Mode::Preview).unwrap();
        assert_eq!(preview.text[0].after, expected);
        assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
        assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
        let preview = serde_json::to_value(preview).unwrap();
        assert_eq!(preview["status"], "preview");
        assert_eq!(preview["would_change"], changed);
        assert!(preview.get("changed").is_none());
        let result = serde_json::to_value(execute(&plan, Mode::Commit).unwrap()).unwrap();
        assert_eq!(result["status"], "committed");
        assert_eq!(result["changed"], changed);
        assert!(result.get("would_change").is_none());
        let final_state = SourceSnapshot::read(&file).unwrap();
        for (report, key, snapshot) in [
            (&preview, "input_base", &initial),
            (&result, "result_base", &final_state),
        ] {
            assert_eq!(report["checked_files"], 1);
            assert_eq!(report["change_count"], usize::from(changed));
            let effect = if changed {
                "different_bytes"
            } else {
                "same_bytes"
            };
            assert_eq!(
                effects_at(report, key, &[snapshot]),
                json!([{"file":file,"effect":effect,"scope":"out_of_scope"}])
            );
        }
        assert_eq!(final_state.bytes, expected.as_bytes());
        if !changed {
            assert_eq!(fs::metadata(&file).unwrap().modified().unwrap(), before);
        }
        execute(&inverse, Mode::Commit).unwrap();
        assert_eq!(fs::read(&file).unwrap(), original.as_bytes());
    }
}

#[test]
fn shared_readers_allow_preview_and_checks_but_exclude_text_commits() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a").unwrap();
    let check = plan(&file, vec![]).unwrap();
    let change = plan(&file, vec![replace(1, "b")]).unwrap();
    let unchanged = plan(&file, vec![replace(1, "a")]).unwrap();
    let reader = fs::File::open(&file).unwrap();
    fs2::FileExt::try_lock_shared(&reader).unwrap();
    execute(&change, Mode::Preview).unwrap();
    execute(&check, Mode::Commit).unwrap();
    for text in [&change, &unchanged] {
        let error = error_body(execute(text, Mode::Commit).unwrap_err());
        assert_eq!(error["type"], "resource_busy");
    }
    assert_eq!(fs::read(&file).unwrap(), b"a");
    fs2::FileExt::unlock(&reader).unwrap();
    execute(&change, Mode::Commit).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"b");
}

#[cfg(unix)]
#[test]
fn only_text_commits_require_write_access() {
    use std::os::unix::fs::PermissionsExt;

    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    let change = plan(&file, vec![delete(1)]).unwrap();
    execute(&change, Mode::Preview).unwrap();
    execute(&plan(&file, vec![]).unwrap(), Mode::Commit).unwrap();

    // Privileged processes may still have write access despite mode 0444.
    if let Err(denied) = fs::File::options().write(true).open(&file) {
        assert_eq!(denied.kind(), std::io::ErrorKind::PermissionDenied);
        let unchanged = plan(&file, vec![replace(1, "a")]).unwrap();
        let undo = dir.path().join("undo.plan");
        for edit in [&change, &unchanged] {
            let error = error_body(execute(edit, Mode::CommitWithInverse(&undo)).unwrap_err());
            assert_eq!(error["type"], "io_error");
            assert_eq!(error["origins"][0]["file"], json!(file));
            assert!(!undo.try_exists().unwrap());
        }
    }
    assert_eq!(fs::read(&file).unwrap(), b"a");
    assert_eq!(
        fs::metadata(&file).unwrap().permissions().mode() & 0o777,
        0o444
    );
}

#[test]
fn both_phases_require_the_lock_and_recheck_the_undisplayed_suffix() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a\nb\nc\n").unwrap();
    let plan = plan(&file, vec![replace(1, "a\nz"), delete(2)]).unwrap();
    let lock = fs::File::options()
        .read(true)
        .write(true)
        .open(&file)
        .unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    for mode in [Mode::Preview, Mode::Commit] {
        let error = error_body(execute(&plan, mode).unwrap_err());
        assert_eq!(error["type"], "resource_busy");
    }
    fs2::FileExt::unlock(&lock).unwrap();
    execute(&plan, Mode::Preview).unwrap();
    fs::write(&file, "a\nb\nc\r\n").unwrap();
    for mode in [Mode::Commit, Mode::Preview] {
        let error = error_body(execute(&plan, mode).unwrap_err());
        assert_eq!(error["type"], "precondition_failed");
        assert_eq!(error["matches_proposed"], false);
    }
    assert_eq!(fs::read(&file).unwrap(), b"a\nb\nc\r\n");
}

#[test]
fn current_check_freezes_binary_bytes_and_is_its_own_inverse() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("data");
    fs::write(&file, [0xff, 0]).unwrap();
    let request = json!({"version":1,"files":[{"file":file,"base":"current","edits":[]}]});
    let plan = FixedPlan::bind(vec![
        Input::decode(0, request.to_string().as_bytes()).unwrap(),
    ])
    .unwrap();
    let inverse = inverse_for(&plan, &[SourceSnapshot::read(&file).unwrap()]).unwrap();
    assert!(execute(&inverse, Mode::Preview).unwrap().text.is_empty());
    fs::write(&file, [0xff, 1]).unwrap();
    let error = error_body(execute(&inverse, Mode::Commit).unwrap_err());
    assert_eq!(error["type"], "precondition_failed");
    assert!(error.get("matches_proposed").is_none());
    assert_eq!(fs::read(&file).unwrap(), [0xff, 1]);
}

#[cfg(unix)]
#[test]
fn redirecting_the_operand_after_preview_cannot_edit_either_file() {
    use std::os::unix::fs::symlink;
    let dir = tempfile::tempdir().unwrap();
    let alias = dir.path().join("parent");
    let paths = ["a", "b"].map(|name| dir.path().join(name).join("source"));
    for file in &paths {
        fs::create_dir(file.parent().unwrap()).unwrap();
        fs::write(file, "same").unwrap();
    }
    symlink("a", &alias).unwrap();
    let operand = alias.join("source");
    let plan = plan(&operand, vec![delete(1)]).unwrap();
    let lock = fs::File::open(&paths[0]).unwrap();
    fs2::FileExt::try_lock_exclusive(&lock).unwrap();
    for mode in [Mode::Commit, Mode::Preview] {
        let error = error_body(execute(&plan, mode).unwrap_err());
        assert_eq!(error["type"], "resource_busy");
        assert_eq!(
            error["origins"],
            json!([{"input":0,"pointer":"/files/0","file":operand,"scope":"source"}])
        );
    }
    fs2::FileExt::unlock(&lock).unwrap();
    execute(&plan, Mode::Preview).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink("b", &alias).unwrap();
    let error = error_body(execute(&plan, Mode::Commit).unwrap_err());
    assert_eq!(error["type"], "path_changed");
    assert_eq!(
        error["origins"],
        json!([{"input":0,"pointer":"/files/0","file":operand,"scope":"entry"}])
    );
    for file in paths {
        assert_eq!(fs::read(file).unwrap(), b"same");
    }
}
