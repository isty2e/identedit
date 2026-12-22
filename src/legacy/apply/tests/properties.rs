use std::ops::Range;
use std::path::Path;

use proptest::prelude::*;

use super::super::replacements::{ResolvedReplacement, apply_replacements_to_text};
use crate::legacy::error::IdenteditError;

fn replacement(
    index: usize,
    source: &str,
    span: Range<usize>,
    new_text: &str,
) -> ResolvedReplacement {
    ResolvedReplacement {
        index,
        old_text: source[span.clone()].to_owned(),
        start: span.start,
        end: span.end,
        new_text: new_text.to_owned(),
    }
}

#[test]
fn rewrites_may_touch_but_insertions_need_an_unshared_boundary() {
    let source = "abcd";
    let spans =
        || (0..=source.len()).flat_map(|start| (start..=source.len()).map(move |end| start..end));
    for a in spans() {
        for b in spans() {
            let conflict = if a.is_empty() {
                (b.start..=b.end).contains(&a.start)
            } else if b.is_empty() {
                (a.start..=a.end).contains(&b.start)
            } else {
                a.clone().any(|byte| b.contains(&byte))
            };
            let edits = vec![
                replacement(0, source, a.clone(), "A"),
                replacement(1, source, b.clone(), "B"),
            ];
            let result = apply_replacements_to_text(Path::new("file"), source.to_owned(), edits);
            if conflict {
                assert!(
                    matches!(result, Err(IdenteditError::InvalidRequest { .. })),
                    "{a:?} and {b:?}"
                );
            } else {
                assert!(result.is_ok(), "{a:?} and {b:?}: {result:?}");
            }
        }
    }
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    #[test]
    fn disjoint_rewrites_keep_original_offsets_in_either_order(
        prefix in "[a-z]{0,16}", first in "[a-z]{1,8}", gap in "[a-z]{0,16}",
        second in "[a-z]{1,8}", suffix in "[a-z]{0,16}",
    ) {
        let source = format!("{prefix}{first}{gap}{second}{suffix}");
        let a = prefix.len();
        let b = a + first.len() + gap.len();
        let first = replacement(0, &source, a..a+first.len(), "longer replacement");
        let second = replacement(1, &source, b..b+second.len(), "");
        let expected = format!("{prefix}longer replacement{gap}{suffix}");
        for edits in [vec![first.clone(), second.clone()], vec![second, first]] {
            let actual = apply_replacements_to_text(Path::new("file"), source.clone(), edits).unwrap();
            prop_assert_eq!(&actual, &expected);
        }
    }
}

#[test]
fn invalid_utf8_boundaries_are_rejected_at_either_end() {
    for (start, end) in [(2, 5), (1, 3)] {
        let edit = ResolvedReplacement {
            index: 0,
            old_text: String::new(),
            start,
            end,
            new_text: "X".into(),
        };
        let result = apply_replacements_to_text(Path::new("file"), "a😀b".into(), vec![edit]);
        assert!(matches!(result, Err(IdenteditError::InvalidRequest { .. })));
    }
}
