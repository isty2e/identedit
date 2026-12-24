use super::layout::confinement::one_value;
use super::layout::safety::{config_format_name, parse_with_errors};
use super::layout::toml::comment_hides_text;
use super::{
    Change, Changes, Contributions, Document, EditPosition, IdenteditError, PathToken, invalid,
};
use crate::structure::{Definition, Occurrences, Shape, Subject, from_tree};
use std::ops::Range;
use tree_sitter::Tree;

fn mismatch() -> IdenteditError {
    invalid("Configuration edit must supply one value and preserve every unrelated entry")
}

fn scalar_preserved(old: Definition<'_>, source: &str, new: Definition<'_>, output: &str) -> bool {
    matches!((old.value(), new.value()), (Some(a), Some(b))
        if a.kind() == b.kind() && source[a.byte_range()] == output[b.byte_range()])
}

fn at_edits(
    error: IdenteditError,
    changes: &Changes,
    mut positions: Vec<EditPosition>,
) -> IdenteditError {
    positions.sort_unstable();
    positions.dedup();
    match positions.as_slice() {
        [] => error,
        [position] => {
            let source = changes
                .entries
                .values()
                .map(|(source, _)| source)
                .chain(changes.new_entries().map(|(_, a)| &a.source))
                .find(|source| source.position == *position)
                .unwrap();
            source.error(error)
        }
        _ => error.with_origins(
            positions
                .into_iter()
                .map(EditPosition::origin)
                .collect::<Vec<_>>(),
        ),
    }
}

fn scalar_mismatch(
    changes: &Changes,
    parts: &Contributions<'_>,
    before: Option<Range<usize>>,
    after: Option<Range<usize>>,
) -> IdenteditError {
    // A splice touching only the boundary of a value does not establish responsibility.
    let positions = parts
        .changed
        .iter()
        .filter_map(|part| {
            let removed = before
                .as_ref()
                .is_some_and(|v| part.write.span.start < v.end && v.start < part.write.span.end);
            let inserted = after
                .as_ref()
                .is_some_and(|v| part.output.start < v.end && v.start < part.output.end);
            (removed || inserted).then_some(part.write.position)
        })
        .collect();
    at_edits(mismatch(), changes, positions)
}

pub(super) fn check(
    doc: &Document<'_>,
    changes: &Changes,
    output: &str,
    parts: &Contributions<'_>,
) -> Result<(), IdenteditError> {
    check_rendered(doc, changes, output, parts).map_err(|error| {
        if matches!(
            error,
            IdenteditError::InvalidRequest { .. }
                | IdenteditError::Common(identedit_common::Error::InvalidRequest { .. })
        ) && let Some(first) = parts.changed.first()
            && parts
                .changed
                .iter()
                .all(|part| part.write.position == first.write.position)
        {
            at_edits(error, changes, vec![first.write.position])
        } else {
            error
        }
    })
}

fn check_rendered(
    doc: &Document<'_>,
    changes: &Changes,
    output: &str,
    parts: &Contributions<'_>,
) -> Result<(), IdenteditError> {
    let tree = parse_with_errors(doc.format, output)?;
    let error = if tree.root_node().has_error() {
        let name = config_format_name(doc.format);
        invalid(format!("The edited document has invalid {name} syntax"))
    } else {
        let Err(error) = check_values(doc, changes, output, parts, &tree) else {
            return Ok(());
        };
        error
    };

    if doc.format == super::ConfigFormat::Toml {
        let positions: Vec<_> = parts
            .payloads
            .iter()
            .filter_map(|(&position, span)| comment_hides_text(output, span).then_some(position))
            .collect();
        if !positions.is_empty() {
            return Err(at_edits(
                invalid("A TOML comment would hide other text on the same line"),
                changes,
                positions,
            ));
        }
    }
    Err(error)
}

fn check_values(
    doc: &Document<'_>,
    changes: &Changes,
    output: &str,
    parts: &Contributions<'_>,
    tree: &Tree,
) -> Result<(), IdenteditError> {
    let after = from_tree(tree, output.as_bytes())?;
    let check_payload = |id: usize, payload| {
        let value = after.settings[id].definition.value().ok_or_else(mismatch)?;
        if !one_value(
            tree.root_node(),
            output.as_bytes(),
            payload,
            value.byte_range(),
        ) {
            return Err(mismatch());
        }
        Ok(())
    };
    let before = doc.entries;
    let old_root = before.root()?;
    let new_root = after.root()?;
    if let Some(addition) = changes.additions_at(None).next() {
        let locate = |e| addition.source.error(e);
        let Some(root) = new_root else {
            return Err(locate(mismatch()));
        };
        let children = after.children(root);
        if children.len() != 1 {
            return Err(locate(mismatch()));
        }
        return created(&after, children, addition.suffix)
            .map(|_| ())
            .map_err(locate);
    }
    let (Some(old), Some(new)) = (old_root, new_root) else {
        return Err(mismatch());
    };

    let retained = first_declarations(before, changes);
    let mut pending = vec![(old, new)];
    while let Some((old, new)) = pending.pop() {
        let original = &before.nodes[old];
        let actual = &after.nodes[new];
        if original.name != actual.name {
            return Err(mismatch());
        }
        let change = changes.entries.get(&old);
        let def = before.settings[old].definition;
        let updated = after.settings[new].definition;
        if let Some((source, Change::Replace(_))) = change {
            check_payload(new, parts.payloads[&source.position].clone())
                .map_err(|e| source.error(e))?;
            continue;
        }
        if original.subject != actual.subject {
            return Err(mismatch());
        }
        if matches!(
            original.subject,
            Subject::Config {
                shape: Shape::Scalar,
                ..
            }
        ) {
            if !scalar_preserved(def, doc.text, updated, output) {
                return Err(scalar_mismatch(
                    changes,
                    parts,
                    def.value().map(|v| v.byte_range()),
                    updated.value().map(|v| v.byte_range()),
                ));
            }
            continue;
        }

        let mut children = after.children(new);
        if let Some((source, Change::Append(_))) = change {
            let locate = |e| source.error(e);
            let (&last, rest) = children.split_last().ok_or_else(|| locate(mismatch()))?;
            children = rest;
            let span = &parts.payloads[&source.position];
            if matches!(def, Definition::Tables) {
                if !matches!(after.settings[last].definition, Definition::Table(_))
                    || after.nodes[last]
                        .spans
                        .iter()
                        .any(|s| s.start < span.start || s.end > span.end)
                {
                    return Err(locate(mismatch()));
                }
            } else {
                check_payload(last, span.clone()).map_err(locate)?;
            }
        }
        let mut added = Vec::new();
        for addition in changes.additions_at(Some(old)) {
            let id =
                created(&after, children, addition.suffix).map_err(|e| addition.source.error(e))?;
            added.push(id);
        }
        let mut expected: Vec<_> = before
            .children(old)
            .iter()
            .copied()
            .filter(|&id| retained[id].is_some())
            .collect();
        // Removing the earliest declaration of a scattered table can change its traversal position.
        if doc.format == super::ConfigFormat::Toml {
            expected.sort_unstable_by_key(|&id| retained[id]);
        }
        let actual = children.iter().copied().filter(|id| !added.contains(id));
        if expected.len() + added.len() != children.len() {
            return Err(mismatch());
        }
        pending.extend(expected.into_iter().zip(actual));
    }
    Ok(())
}

fn created(
    after: &Occurrences<'_>,
    children: &[usize],
    path: &[PathToken],
) -> Result<usize, IdenteditError> {
    let Some(PathToken::Key(name)) = path.first() else {
        return Err(mismatch());
    };
    let first = children
        .iter()
        .copied()
        .find(|&i| after.nodes[i].name.as_ref() == Some(name))
        .ok_or_else(mismatch)?;
    let mut leaf = first;
    for token in &path[1..] {
        let (PathToken::Key(key), &[child]) = (token, after.children(leaf)) else {
            return Err(mismatch());
        };
        if after.nodes[child].name.as_ref() != Some(key) {
            return Err(mismatch());
        }
        leaf = child;
    }
    if after.settings[leaf].definition.value().is_none() {
        return Err(mismatch());
    }
    Ok(first)
}

fn first_declarations(before: &Occurrences<'_>, changes: &Changes) -> Vec<Option<usize>> {
    // Visit children first. A new declaration can keep an implicit parent alive
    // at a different position after all its original children disappear.
    let mut first = vec![None; before.nodes.len()];
    for (id, entry) in before.settings.iter().enumerate().rev() {
        if matches!(changes.entries.get(&id), Some((_, Change::Delete))) {
            continue;
        }
        let own = match entry.definition {
            Definition::Table(node) | Definition::Entry { node, .. } => Some(node.start_byte()),
            Definition::Implicit | Definition::Tables => None,
        };
        first[id] = own
            .into_iter()
            .chain(changes.additions_at(Some(id)).map(|a| a.at))
            .chain(before.children(id).iter().filter_map(|&child| first[child]))
            .min();
    }
    first
}
