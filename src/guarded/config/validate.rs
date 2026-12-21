use super::{Change, Changes, Document, EditPosition, IdenteditError, PathToken, invalid};
use crate::patch::config_path::settings::{
    block_scalar_ending, one_value, parse_yaml_value_fragment,
};
use crate::provider::structure::{Definition, Occurrences, Shape, Subject, from_tree};
use std::collections::BTreeMap;
use std::ops::Range;

fn mismatch() -> IdenteditError {
    invalid("Configuration edit must supply one value and preserve every unrelated entry")
}

pub(super) fn check(
    doc: &Document<'_>,
    changes: &Changes,
    output: &str,
    ranges: &BTreeMap<EditPosition, Range<usize>>,
) -> Result<(), IdenteditError> {
    let tree = doc.parse_output(output)?;
    let after = from_tree(&tree, output.as_bytes())?;
    let check_value = |id: usize, text: &str| {
        let value = after.settings[id].definition.value().ok_or_else(mismatch)?;
        if matches!(
            value.kind(),
            "block_scalar" | "block_mapping" | "block_sequence"
        ) {
            // Keep the first line at the same column as the indented continuation
            // lines, including nested block scalars in a newly appended item.
            let end = output.len() - output[value.end_byte()..].trim_ascii_start().len();
            let indent = if value.kind() == "block_scalar" {
                0
            } else {
                value.start_position().column
            };
            let rendered = format!("{}{}", " ".repeat(indent), &output[value.start_byte()..end]);
            if parse_yaml_value_fragment(text)? != parse_yaml_value_fragment(&rendered)? {
                return Err(invalid(
                    "The surrounding YAML would change the supplied value",
                ));
            }
        }
        Ok(value)
    };
    let check_payload = |id: usize, payload, original, text: &str| {
        let value = check_value(id, text)?;
        let span = value.start_byte()..after.entry_end(id, output);
        if !one_value(tree.root_node(), output.as_bytes(), payload, span) {
            return Err(mismatch());
        }
        // Whole-document counts alone would allow moving an alias between edits.
        doc.check_references(original, value, output)
    };
    let before = doc.entries;
    let old_roots = before.roots(None)?;
    let new_roots = after.roots(None)?;
    if let Some((_, Change::Create { path, text, .. })) = changes.get(&None) {
        let [root] = new_roots else {
            return Err(mismatch());
        };
        let children = after.children(*root);
        if children.len() != 1 {
            return Err(mismatch());
        }
        let (_, leaf) = created(&after, children, path)?;
        return check_value(leaf, text).map(|_| ());
    }
    if old_roots.len() != new_roots.len() {
        return Err(mismatch());
    }

    let retained = first_declarations(before, changes);
    let mut pending: Vec<_> = old_roots
        .iter()
        .copied()
        .zip(new_roots.iter().copied())
        .collect();
    while let Some((old, new)) = pending.pop() {
        let original = &before.nodes[old];
        let actual = &after.nodes[new];
        if original.name != actual.name {
            return Err(mismatch());
        }
        let change = changes.get(&Some(old));
        let def = before.settings[old].definition;
        let updated = after.settings[new].definition;
        if let Some((pos, Change::Replace(text))) = change {
            let mut payload = ranges[pos].clone();
            if let Definition::Entry { node, value: None } = def
                && node.kind() == "flow_node"
            {
                payload.start += 1;
            }
            check_payload(new, payload, def.value(), text)?;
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
            match (def.value(), updated.value()) {
                (None, None) => (),
                (Some(a), Some(b)) if a.kind() == b.kind() => {
                    let left = &doc.text[a.byte_range()];
                    let right = &output[b.byte_range()];
                    let same = if a.kind() == "block_scalar" {
                        left.trim_ascii_end() == right.trim_ascii_end()
                            && block_scalar_ending(a, doc.text.as_bytes())
                                == block_scalar_ending(b, output.as_bytes())
                    } else {
                        left == right
                    };
                    if !same {
                        return Err(mismatch());
                    }
                }
                _ => return Err(mismatch()),
            }
            continue;
        }

        let mut children = after.children(new);
        let mut added = None;
        match change {
            Some((pos, Change::Append(text))) => {
                let (&last, rest) = children.split_last().ok_or_else(mismatch)?;
                children = rest;
                let span = &ranges[pos];
                if matches!(def, Definition::Tables) {
                    if !matches!(after.settings[last].definition, Definition::Table(_))
                        || after.nodes[last]
                            .spans
                            .iter()
                            .any(|s| s.start < span.start || s.end > span.end)
                    {
                        return Err(mismatch());
                    }
                } else {
                    check_payload(last, span.clone(), None, text)?;
                }
            }
            Some((_, Change::Create { path, first, text })) => {
                let (entry, leaf) = created(&after, children, &path[*first..])?;
                check_value(leaf, text)?;
                added = Some(entry);
                if let Some(mapping) = updated.value() {
                    doc.check_references(def.value(), mapping, output)?;
                }
            }
            _ => (),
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
        let actual = children.iter().copied().filter(|&id| Some(id) != added);
        if expected.len() + usize::from(added.is_some()) != children.len() {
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
) -> Result<(usize, usize), IdenteditError> {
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
    Ok((first, leaf))
}

fn first_declarations(before: &Occurrences<'_>, changes: &Changes) -> Vec<Option<usize>> {
    // Parents precede children. Only an implicit mapping or array of tables needs
    // a surviving child in order to exist.
    let mut first = vec![None; before.nodes.len()];
    for (id, entry) in before.settings.iter().enumerate().rev() {
        if matches!(changes.get(&Some(id)), Some((_, Change::Delete))) {
            continue;
        }
        let own = match entry.definition {
            Definition::Table(node) | Definition::Entry { node, .. } => Some(node.start_byte()),
            Definition::Implicit | Definition::Tables => None,
        };
        first[id] = own
            .into_iter()
            .chain(before.children(id).iter().filter_map(|&child| first[child]))
            .min();
    }
    first
}
