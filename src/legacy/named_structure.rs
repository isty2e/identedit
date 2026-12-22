use std::collections::BTreeMap;

use crate::legacy::handle::SelectionHandle;
use crate::legacy::provider::NamedNode;
pub(crate) use identedit_guarded::symbols::symbol_matches;
use identedit_guarded::symbols::{self, Entry};

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub struct NamedKey {
    pub kind: String,
    pub qualified_name: String,
}

pub(crate) struct QualifiedNames<'a>(symbols::QualifiedNames<'a>);

impl<'a> QualifiedNames<'a> {
    fn new(entries: Vec<Entry<'a>>) -> Self {
        Self(symbols::QualifiedNames::new(entries))
    }

    pub(crate) fn from_nodes(nodes: &'a [NamedNode]) -> Self {
        Self::new(
            nodes
                .iter()
                .map(|node| Entry {
                    span: node.span,
                    kind: &node.kind,
                    name: &node.name,
                })
                .collect(),
        )
    }

    pub(crate) fn counts(&self) -> BTreeMap<NamedKey, usize> {
        let mut counts = BTreeMap::new();
        for &entry in self.0.entries() {
            let key = NamedKey {
                kind: entry.kind.to_string(),
                qualified_name: self.0.qualify(entry),
            };
            *counts.entry(key).or_default() += 1;
        }
        counts
    }

    pub(crate) fn from_handles(handles: &'a [SelectionHandle]) -> Self {
        Self::new(
            handles
                .iter()
                .filter_map(|handle| {
                    Some(Entry {
                        span: handle.span,
                        kind: &handle.kind,
                        name: handle.name.as_deref()?,
                    })
                })
                .collect(),
        )
    }

    pub(crate) fn for_handle(&self, handle: &SelectionHandle) -> Option<String> {
        Some(self.0.qualify(Entry {
            span: handle.span,
            kind: &handle.kind,
            name: handle.name.as_deref()?,
        }))
    }
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use proptest::prelude::*;

    use super::QualifiedNames;
    use crate::legacy::handle::{SelectionHandle, Span};
    use crate::legacy::provider::NamedNode;

    fn legacy_name(handle: &SelectionHandle, handles: &[SelectionHandle]) -> Option<String> {
        let name = handle.name.as_ref()?;
        let mut ancestors = handles
            .iter()
            .filter(|candidate| {
                candidate.name.is_some()
                    && candidate.span.start <= handle.span.start
                    && handle.span.end <= candidate.span.end
                    && !(candidate.span == handle.span
                        && candidate.kind == handle.kind
                        && candidate.name == handle.name)
            })
            .collect::<Vec<_>>();
        ancestors
            .sort_by_key(|candidate| (candidate.span.start, std::cmp::Reverse(candidate.span.end)));
        let mut parts = ancestors
            .iter()
            .filter_map(|candidate| candidate.name.as_deref())
            .collect::<Vec<_>>();
        parts.push(name);
        Some(parts.join("."))
    }

    proptest! {
        #[test]
        fn indexed_names_match_legacy_containment_and_stable_ties(
            nodes in prop::collection::vec(
                (0usize..24, 0usize..24, any::<bool>(), prop::option::of(
                    prop_oneof![Just("target"), Just("a.b"), Just(""), Just("이름")]
                )), 0..35
            )
        ) {
            let handles = nodes.into_iter().map(|(start, length, class, name)| {
                SelectionHandle::from_parts(
                    PathBuf::from("fixture.py"),
                    Span { start, end: start + length },
                    if class { "class" } else { "function" }.to_string(),
                    name.map(str::to_string),
                    "body".to_string(),
                )
            }).collect::<Vec<_>>();
            let names = QualifiedNames::from_handles(&handles);
            for handle in &handles {
                prop_assert_eq!(names.for_handle(handle), legacy_name(handle, &handles));
            }
        }
    }

    #[test]
    fn occurrence_counts_preserve_duplicates_and_opaque_names() {
        let nodes = vec![
            NamedNode {
                span: Span { start: 0, end: 5 },
                kind: "function".into(),
                name: "a.b".into(),
            },
            NamedNode {
                span: Span { start: 6, end: 10 },
                kind: "function".into(),
                name: "a.b".into(),
            },
        ];
        let counts = QualifiedNames::from_nodes(&nodes).counts();
        assert_eq!(counts.len(), 1);
        let (key, count) = counts.first_key_value().unwrap();
        assert_eq!(key.qualified_name, "a.b");
        assert_eq!(*count, 2);
    }

    #[test]
    fn large_flat_projection_does_not_create_ancestor_prefixes() {
        let nodes = (0..10_000)
            .map(|index| NamedNode {
                span: Span {
                    start: index * 4,
                    end: index * 4 + 3,
                },
                kind: "function".into(),
                name: format!("f{index}"),
            })
            .collect::<Vec<_>>();
        let counts = QualifiedNames::from_nodes(&nodes).counts();
        assert_eq!(counts.len(), nodes.len());
        assert!(counts.keys().all(|key| !key.qualified_name.contains('.')));
    }
}
