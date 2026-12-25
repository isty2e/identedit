use super::layout::confinement::one_value;
use super::layout::safety::{config_format_name, parse_with_errors};
use super::layout::toml::comment_hides_text;
use super::{Change, Changes, Contributions, Document, EditPosition, IdenteditError, Key, invalid};
use crate::structure::{Definition, Occurrences, Shape, Subject, from_tree};
use std::collections::BTreeMap;
use std::ops::Range;
use tree_sitter::Tree;

type Rank = (usize, usize);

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
                .chain(changes.keys.iter().map(|key| &key.source))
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
    let retained = (doc.format == super::ConfigFormat::Toml)
        .then(|| first_declarations(before, changes, &parts.placements));
    let mut pending = vec![(
        Key::Original(before.root()?),
        after.root()?.ok_or_else(mismatch)?,
    )];
    while let Some((expected, new)) = pending.pop() {
        let actual = &after.nodes[new];
        let mut children = after.children(new);
        let mut wanted = Vec::new();
        if let Key::Original(Some(old)) = expected {
            let original = &before.nodes[old];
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
            wanted.extend(
                before
                    .children(old)
                    .iter()
                    .copied()
                    .filter(|&id| !changes.deleted(id))
                    .map(|id| Key::Original(Some(id))),
            );
        } else {
            if let Key::New(id) = expected {
                let key = &changes.keys[id];
                if actual.name.as_deref() != Some(key.name) {
                    return Err(mismatch());
                }
                if key.value.is_some() {
                    check_payload(new, parts.payloads[&key.source.position].clone())
                        .map_err(|e| key.source.error(e))?;
                    continue;
                }
            }
            if !matches!(
                actual.subject,
                Subject::Config {
                    shape: Shape::Mapping,
                    ..
                }
            ) {
                return Err(mismatch());
            }
        }
        wanted.extend(changes.added(expected).iter().copied().map(Key::New));
        if let Some(first) = &retained {
            wanted.retain(|&k| first(k).is_some());
            wanted.sort_unstable_by_key(|&k| first(k));
        }
        if wanted.len() != children.len() {
            return Err(mismatch());
        }
        pending.extend(wanted.into_iter().zip(children.iter().copied()));
    }
    Ok(())
}

// A scattered table is encountered at its first surviving declaration. At a
// shared offset, the ordered insertions precede the original declaration there.
fn first_declarations(
    before: &Occurrences<'_>,
    changes: &Changes<'_>,
    ranks: &BTreeMap<EditPosition, Rank>,
) -> impl Fn(Key) -> Option<Rank> {
    let mut added = vec![None; changes.keys.len()];
    for (id, key) in changes.keys.iter().enumerate().rev() {
        added[id] = if key.value.is_some() {
            Some(ranks[&key.source.position])
        } else {
            changes
                .added(Key::New(id))
                .iter()
                .filter_map(|&i| added[i])
                .min()
        };
    }
    let mut original = vec![None; before.settings.len()];
    for (id, entry) in before.settings.iter().enumerate().rev() {
        if changes.deleted(id) {
            continue;
        }
        let own = match entry.definition {
            Definition::Table(node) | Definition::Entry { node, .. } => {
                Some((node.start_byte(), usize::MAX))
            }
            Definition::Implicit | Definition::Tables => None,
        };
        original[id] = own
            .into_iter()
            .chain(
                changes
                    .added(Key::Original(Some(id)))
                    .iter()
                    .filter_map(|&i| added[i]),
            )
            .chain(
                before
                    .children(id)
                    .iter()
                    .filter_map(|&child| original[child]),
            )
            .min();
    }
    move |key| match key {
        Key::Original(id) => id.and_then(|i| original[i]),
        Key::New(i) => added[i],
    }
}
