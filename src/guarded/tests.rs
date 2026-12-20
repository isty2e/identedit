use std::fs;
use std::path::Path;

use clap::Parser;
use serde_json::{Value, json};

use super::plan::FixedPlan;
use super::request::Input;
use super::source::SourceSnapshot;
use crate::apply::guarded::{Mode, execute};
use crate::cli::{Cli, run_cli};
use crate::error::IdenteditError;
use crate::handle::Span;

fn plan(file: &Path, edits: Vec<Value>) -> Result<FixedPlan, IdenteditError> {
    let cli = Cli::try_parse_from([
        "identedit",
        "guarded",
        "read",
        "--mode",
        "line",
        "--json",
        "--limit",
        "2",
        file.to_str().unwrap(),
    ])
    .unwrap();
    let page: Value = serde_json::from_str(&run_cli(cli)?).unwrap();
    let window = &page["files"][0];
    assert!(window["lines"].as_array().unwrap().len() <= 2);
    let request = json!({"version":1, "files":[{
        "file":window["file"], "base":window["base"], "edits":edits
    }]});
    FixedPlan::bind(vec![Input::decode(0, request.to_string().as_bytes())?])
}

fn replace(line: usize, text: &str) -> Value {
    json!({"target":{"lines":[line,line]}, "op":{"type":"replace","text":text}})
}

fn delete(line: usize) -> Value {
    json!({"target":{"lines":[line,line]}, "op":{"type":"delete"}})
}

fn batch(files: Vec<Value>) -> Result<FixedPlan, IdenteditError> {
    let request = json!({"version":1, "files":files});
    FixedPlan::bind(vec![Input::decode(0, request.to_string().as_bytes())?])
}

fn entry(file: &Path, edits: Vec<Value>) -> Value {
    let base = SourceSnapshot::read(file).unwrap().base.to_string();
    json!({"file":file, "base":base, "edits":edits})
}

#[test]
fn inverse_requires_all_originals_and_checks_even_unchanged_sources() {
    let dir = tempfile::tempdir().unwrap();
    let files = ["a", "b", "c", "d"].map(|name| dir.path().join(name));
    let [a, b, c, d] = &files;
    for path in [a, b, c] {
        fs::write(path, "a\nb\n").unwrap();
    }
    fs::write(d, [0xff]).unwrap();
    let plan = batch(vec![
        entry(c, vec![replace(1, "a")]),
        entry(d, vec![]),
        entry(a, vec![delete(2)]),
        entry(b, vec![replace(2, "β")]),
    ])
    .unwrap();
    let originals = files
        .iter()
        .rev()
        .map(|file| SourceSnapshot::read(file).unwrap())
        .collect::<Vec<_>>();
    assert!(plan.inverse(&originals[1..]).is_err());
    let inverse = plan.inverse(&originals).unwrap();
    let receipt = serde_json::to_value(execute(&plan, Mode::Commit).unwrap()).unwrap();
    assert_eq!(receipt["checked_files"], 4);
    assert_eq!(receipt["change_count"], 2);
    assert_eq!(receipt["locations"]["total"], 3);
    assert_eq!(fs::read(a).unwrap(), b"a\n");
    assert_eq!(fs::read_to_string(b).unwrap(), "a\nβ\n");
    let results = files
        .each_ref()
        .map(|file| SourceSnapshot::read(file).unwrap());
    assert_eq!(inverse.inverse(&results).unwrap(), plan);
    for stale in [c, d] {
        let original = fs::read(stale).unwrap();
        fs::write(stale, "intervening").unwrap();
        assert!(execute(&inverse, Mode::Commit).is_err());
        assert_eq!(fs::read(a).unwrap(), b"a\n");
        assert_eq!(fs::read_to_string(b).unwrap(), "a\nβ\n");
        assert_eq!(fs::read(stale).unwrap(), b"intervening");
        fs::write(stale, original).unwrap();
    }
    execute(&inverse, Mode::Commit).unwrap();
    for original in originals {
        assert_eq!(fs::read(original.binding.file).unwrap(), original.bytes);
    }
}

#[test]
fn bounding_reported_locations_does_not_truncate_a_batch_or_its_inverse() {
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
    let inverse = plan
        .inverse(&files.each_ref().map(|f| SourceSnapshot::read(f).unwrap()))
        .unwrap();
    for (step, expected) in [(&plan, ""), (&inverse, original.as_str())] {
        let receipt = serde_json::to_value(execute(step, Mode::Commit).unwrap()).unwrap();
        let locations = &receipt["locations"];
        let shown = locations["entries"].as_array().unwrap().len();
        assert!(shown < 2 * rows);
        assert_eq!(locations["total"], 2 * rows);
        assert_eq!(locations["omitted"], 2 * rows - shown);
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
    for folder in [&a, &b] {
        fs::create_dir(folder).unwrap();
        fs::write(folder.join("file"), "old\n").unwrap();
    }
    symlink(&a, &link).unwrap();
    let first = a.join("file");
    let alias = link.join("file");
    let plan = batch(vec![entry(&first, vec![]), entry(&alias, vec![delete(1)])]).unwrap();
    let preview = execute(&plan, Mode::Preview).unwrap();
    assert_eq!(preview.text.len(), 1);
    assert_eq!(preview.text[0].file, first);
    let receipt = serde_json::to_value(preview).unwrap();
    assert_eq!(receipt["locations"]["entries"][0]["file"], json!(first));
    fs::remove_file(&link).unwrap();
    symlink(&b, &link).unwrap();
    let error = execute(&plan, Mode::Commit).unwrap_err();
    let IdenteditError::GuardedInput { source, origins } = error else {
        panic!("{error}")
    };
    assert_eq!(origins[0].pointer, "/files/1");
    assert!(matches!(*source,IdenteditError::PathChanged {path} if Path::new(&path) == alias));
    assert_eq!(fs::read(first).unwrap(), b"old\n");
    assert_eq!(fs::read(alias).unwrap(), b"old\n");
}

#[cfg(unix)]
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
    let both = batch(entries(vec![delete(1)], vec![delete(1)])).unwrap();
    let plans = [
        batch(checks.clone()).unwrap(),
        batch(entries(vec![delete(1)], vec![])).unwrap(),
        batch(entries(vec![], vec![delete(1)])).unwrap(),
    ];
    fs::remove_file(&b).unwrap();
    fs::hard_link(&a, &b).unwrap();
    let assert_conflict = |error| {
        let response: Value =
            serde_json::from_str(&crate::cli::render_error_response(&error)).unwrap();
        assert_eq!(response["error"]["type"], "invalid_request");
        assert_eq!(
            response["error"]["origins"],
            json!([
                {"input":0,"pointer":"/files/0"},
                {"input":0,"pointer":"/files/1"}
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

fn round_trip(plan: &FixedPlan, original: &SourceSnapshot, expected: &str) {
    let output = plan
        .source(&original.binding.resolved)
        .materialize(original)
        .unwrap()
        .unwrap();
    assert_eq!(output, expected);
    let result = SourceSnapshot::from_bytes(original.binding.clone(), output.into_bytes());
    let inverse = plan.inverse(std::slice::from_ref(original)).unwrap();
    assert_eq!(
        inverse
            .source(&result.binding.resolved)
            .materialize(&result)
            .unwrap()
            .unwrap()
            .as_bytes(),
        original.bytes
    );
    assert_eq!(inverse.inverse(&[result]).unwrap(), *plan);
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
                assert_eq!(splice.origin.input, 0);
                assert_eq!(splice.origin.pointer, format!("/files/0/edits/{index}"));
            }
            assert_eq!(splices[0].span, Span { start: 0, end: 1 });
            assert_eq!(splices[1].span, Span { start: 2, end: 4 });
            round_trip(&plan, &original, expected);
            let wrong = SourceSnapshot::from_bytes(original.binding.clone(), b"a\nb\nc".to_vec());
            assert!(plan.inverse(&[wrong]).is_err());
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
        round_trip(&plan, &original, expected);
        let inverse = plan.inverse(&[original]).unwrap();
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
                splice.origin,
                plan.sources().next().unwrap().splices()[i].origin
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
    for (source, left, right) in [
        ("", edge("start"), edge("end")),
        ("a\nb", before(1), edge("start")),
        ("a\nb", after(2), edge("end")),
        ("a\nb", after(1), before(2)),
        ("a\nb", edge("start"), replace(1, "a")),
        ("a\nb", after(1), replace(1, "a")),
        ("a\nb", after(1), delete(2)),
        ("a\nb\n", edge("end"), replace(2, "B")),
        ("a\nb", before(2), range),
        ("\nb", before(1), replace(1, "")),
    ] {
        fs::write(&file, source).unwrap();
        for pair in [[left.clone(), right.clone()], [right, left]] {
            let error = plan(&file, pair.into()).unwrap_err();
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
fn locked_preview_and_commit_distinguish_net_effect_from_locations() {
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
        let inverse = plan
            .inverse(&[SourceSnapshot::read(&file).unwrap()])
            .unwrap();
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
        for report in [&preview, &result] {
            assert_eq!(report["checked_files"], 1);
            assert_eq!(report["change_count"], usize::from(changed));
            assert_eq!(report["locations"]["total"], 2);
            assert_eq!(report["locations"]["entries"].as_array().unwrap().len(), 2);
        }
        assert_eq!(result["locations"], preview["locations"]);
        assert_eq!(fs::read(&file).unwrap(), expected.as_bytes());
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
        assert!(matches!(
            execute(text, Mode::Commit),
            Err(IdenteditError::ResourceBusy { .. })
        ));
    }
    assert_eq!(fs::read(&file).unwrap(), b"a");
    fs2::FileExt::unlock(&reader).unwrap();
    execute(&change, Mode::Commit).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"b");
}

#[cfg(unix)]
#[test]
fn preview_and_check_only_need_read_permission() {
    use std::os::unix::fs::PermissionsExt;
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("source");
    fs::write(&file, "a").unwrap();
    fs::set_permissions(&file, fs::Permissions::from_mode(0o444)).unwrap();
    let change = plan(&file, vec![delete(1)]).unwrap();
    execute(&change, Mode::Preview).unwrap();
    execute(&plan(&file, vec![]).unwrap(), Mode::Commit).unwrap();
    assert_eq!(fs::read(&file).unwrap(), b"a");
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
        assert!(matches!(
            execute(&plan, mode),
            Err(IdenteditError::ResourceBusy { .. })
        ));
    }
    fs2::FileExt::unlock(&lock).unwrap();
    execute(&plan, Mode::Preview).unwrap();
    fs::write(&file, "a\nb\nc\r\n").unwrap();
    for mode in [Mode::Commit, Mode::Preview] {
        assert!(matches!(
            execute(&plan, mode),
            Err(IdenteditError::FilePreconditionFailed { .. })
        ));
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
    let inverse = plan
        .inverse(&[SourceSnapshot::read(&file).unwrap()])
        .unwrap();
    assert_eq!(plan, inverse);
    assert!(execute(&inverse, Mode::Preview).unwrap().text.is_empty());
    fs::write(&file, [0xff, 1]).unwrap();
    assert!(matches!(
        execute(&inverse, Mode::Commit),
        Err(IdenteditError::FilePreconditionFailed { .. })
    ));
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
        assert!(matches!(
            execute(&plan, mode),
            Err(IdenteditError::ResourceBusy { path }) if Path::new(&path) == operand
        ));
    }
    fs2::FileExt::unlock(&lock).unwrap();
    execute(&plan, Mode::Preview).unwrap();
    fs::remove_file(&alias).unwrap();
    symlink("b", &alias).unwrap();
    assert!(matches!(
        execute(&plan, Mode::Commit),
        Err(IdenteditError::PathChanged { path }) if Path::new(&path) == operand
    ));
    for file in paths {
        assert_eq!(fs::read(file).unwrap(), b"same");
    }
}
