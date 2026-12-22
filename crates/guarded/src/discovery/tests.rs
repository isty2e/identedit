use super::Diff;
use serde_json::{Value, json};

fn locate(input: &str, lines: &[&str]) -> Value {
    serde_json::to_value(Diff::parse(input).unwrap().locate(lines)).unwrap()
}

#[test]
fn overlapping_hits_compare_more_than_the_displayed_context() {
    let changes = locate(
        "@@ -8,5 +8,4 @@ other\n a\n b\n c\n-x\n-x\n+Z\n",
        &["other", "b", "c", "x", "x", "x", "a", "b", "c", "x", "x"],
    );
    let block = &changes[0];
    assert_eq!(block["removed"], json!(["x", "x"]));
    assert_eq!(block["op"], json!({"type":"replace","text":"Z"}));
    assert_eq!(
        block["candidates"],
        json!([
            {"target":{"lines":[4,5]},"context":"differs","before":["b","c"],"after":["x","a"]},
            {"target":{"lines":[5,6]},"context":"differs","before":["c","x"],"after":["a","b"]},
            {"target":{"lines":[10,11]},"context":"matches","before":["b","c"],"after":[]}
        ])
    );
}

#[test]
fn a_shared_row_constrains_both_gaps_but_does_not_link_their_searches() {
    let changes = locate(
        "@@\n left\n+first\n tag\n+last\n right\n",
        &["left", "other", "tag", "right", "left", "tag", "right"],
    );
    let targets = |block: usize| {
        changes[block]["candidates"]
            .as_array()
            .unwrap()
            .iter()
            .map(|c| c["target"]["lines"].clone())
            .collect::<Vec<_>>()
    };
    assert_eq!(targets(0), [json!([5, 5])]);
    assert_eq!(targets(1), [json!([3, 3]), json!([6, 6])]);
}

#[test]
fn blocks_keep_input_order_and_only_match_the_original() {
    let changes = locate(
        "@@ f():\n-x\n+X\n one\n-y\n+z\n two\n-z\n@@ another label\n-y\n+z\n",
        &["y", "x", "x"],
    );
    let blocks = changes.as_array().unwrap();
    let counts: Vec<_> = blocks
        .iter()
        .map(|b| b["candidates"].as_array().unwrap().len())
        .collect();
    assert_eq!(counts, [2, 1, 0, 1]);
    assert_eq!(blocks[2]["reason"], "not_found");
    assert_eq!(blocks[1]["candidates"][0]["context"], "differs");
    assert_eq!(blocks[3]["candidates"][0]["context"], "none");
    assert_eq!(blocks[1]["op"], blocks[3]["op"]);
}

#[test]
fn counts_use_diff_records_and_search_uses_exact_logical_rows() {
    let changes = locate(
        "@@ -42 +6 @@\r\n-é\r 끝\t\r\n+first\r\rlast \r\n",
        &["e\u{301}", " 끝\t", "é", " 끝", "é", " 끝\t"],
    );
    assert_eq!(changes[0]["removed"], json!(["é", " 끝\t"]));
    assert_eq!(
        changes[0]["op"],
        json!({"type":"replace","text":"first\n\nlast "})
    );
    let candidates = changes[0]["candidates"].as_array().unwrap();
    assert_eq!(candidates.len(), 1);
    assert_eq!(candidates[0]["target"]["lines"], json!([5, 6]));
}

#[test]
fn the_last_record_loses_its_terminator_but_keeps_embedded_breaks() {
    for (last, expected) in [
        ("+b", "b"),
        ("+b\r", "b"),
        ("+b\r\n", "b"),
        ("+b\r\r\n", "b\n"),
        ("+b\r\r", "b\n"),
    ] {
        let changes = locate(&format!("@@ -1 +1 @@\r\n-x\r\n{last}"), &["x"]);
        assert_eq!(changes[0]["op"]["text"], expected, "{last:?}");
    }
    let changes = locate("@@\r\n+a\r\n x\r", &["x"]);
    assert_eq!(
        changes[0]["candidates"][0]["target"]["lines"],
        json!([1, 1])
    );
}

#[test]
fn labels_and_coordinates_do_not_change_the_search() {
    let search = |header: &str| locate(&format!("{header}\n-x\n+y\n"), &["x", "x"]);
    let bare = search("@@");
    for header in [
        "@@ ... @@",
        "@@ - name: build",
        "@@ - name: build @@",
        "@@ + (void)run",
        "@@ -- migration",
        "@@ fn() { /* @@ */ }",
        "@@ label -2, +1 @@",
        "@@ -42 +6 @@ name @@",
    ] {
        assert_eq!(search(header), bare, "{header}");
    }
}

#[test]
fn malformed_ranges_do_not_fall_back_to_labels() {
    for prefix in ["-2, +1", "1 +1", "-x +1", "-x +y", "1,2 3", "+1", "-0 +1"] {
        for suffix in ["", " @@"] {
            let input = format!("@@ {prefix}{suffix}\n-a\n+b\n");
            assert!(Diff::parse(&input).is_err(), "{input:?}");
        }
    }
}

#[test]
fn the_counts_before_a_header_pair_determine_its_role() {
    let pair = "--- a/f\n+++ b/f\n";
    let next = "@@\n-more\n";
    for tail in ["", " context\n", next] {
        let input = format!("@@\n-x\n+y\n{pair}{tail}");
        assert!(Diff::parse(&input).is_err(), "{input:?}");
    }

    let data = locate(&format!("@@ -1 +1 @@ label @@\n{pair}{next}"), &["-- a/f"]);
    assert_eq!(data[0]["op"], json!({"type":"replace","text":"++ b/f"}));

    let first = "@@ -1 +1 @@\n-x\n+y\n";
    assert!(Diff::parse(&format!("{first}{pair}")).is_err());
    let sections = locate(&format!("{first}{pair}{next}"), &["x", "more"]);
    assert_eq!(sections[0]["added"], json!(["y"]));
    assert_eq!(sections[1]["removed"], json!(["more"]));
}

#[test]
fn unpaired_header_rows_and_prefixed_directives_remain_data() {
    let changes = locate(
        "@@\n--- comment\n+*** Delete File: g\n context\n+++ value\n",
        &["-- comment", "context"],
    );
    assert_eq!(changes[0]["removed"], json!(["-- comment"]));
    assert_eq!(changes[0]["added"], json!(["*** Delete File: g"]));
    assert_eq!(changes[1]["added"], json!(["++ value"]));
}

#[test]
fn end_markers_must_describe_both_sides_at_the_end_of_their_rows() {
    let end = "\\ No newline at end of file\n";
    let translated = "\\ 파일 끝에 줄바꿈 없음\n";
    for body in [
        format!("-a\n{end}+b\n{end}"),
        format!("-a\n{translated}+b\n{translated}"),
        format!("-a\n+b\n c\n{translated}"),
    ] {
        let changes = locate(&format!("@@\n{body}"), &["a", "c"]);
        assert_eq!(changes[0]["op"], json!({"type":"replace","text":"b"}));
    }
    for body in [
        format!("{end}-a\n+b\n"),
        format!("-a\n{end}+b\n"),
        format!("-a\n+b\n{translated}"),
        "-a\n+b\n c\n\\  \n".to_owned(),
        format!("-a\n{end}-b\n+c\n{end}"),
        format!("-a\n+b\n c\n{end} more\n"),
    ] {
        assert!(Diff::parse(&format!("@@\n{body}")).is_err(), "{body:?}");
    }
}

#[test]
fn reject_incomplete_or_unsupported_diff_syntax_instead_of_skipping_it() {
    for input in [
        "\u{feff}\u{feff}@@\n-x\n+y\n",
        "@@\n context only\n",
        "@@ -1 +1 @@\n context\n@@\n-old\n+new\n",
        "@@\n-old\n+new\n@@ -2 +2 @@\n\n@@\n-last\n",
        "*** Update File: f\n*** Update File: f\n@@\n-old\n",
        "@@\n\n+x\n",
        "@@ -1 +1 @@\n-a\n+b\n+c\n",
        "@@ -1 +1\n-a\n+b\n",
        "@@ -1,18446744073709551616 +1 @@\n-a\n+b\n",
        "--- \"f\"\n+++ \"f\"\n@@\n-a\n+b\n",
        "--- /dev/null\n+++ b/f\n@@\n+b\n",
        "--- a/f\n+++ /dev/null\n@@\n-a\n",
        "--- a/f\n+++ b/g\n@@\n-a\n+b\n",
        "diff --git a/g b/g\n--- a/f\n+++ b/f\n@@\n-a\n+b\n",
        "*** Update File: f\n*** Move to: g\n@@\n-a\n+b\n",
        "*** Begin Patch\n*** Update File: f\n@@\n-a\n+b\n",
        "*** Begin Patch\n*** Add File: f\n@@\n+b\n*** End Patch\n",
        "*** Begin Patch\n*** Update File: f\n@@\n+b\n*** End Patch\nextra\n",
    ] {
        assert!(Diff::parse(input).is_err(), "{input:?}");
    }
}
