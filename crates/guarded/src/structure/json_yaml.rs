use tree_sitter::{Node, Tree};

use super::{ConfigFormat, Definition, Occurrences, Role, Shape, children, span, unsupported};
use crate::error::IdenteditError;

pub(super) fn json<'t>(tree: &'t Tree, source: &[u8]) -> Result<Occurrences<'t>, IdenteditError> {
    collect(
        Occurrences::new(ConfigFormat::Json, tree),
        children(tree.root_node()),
        source,
    )
}

pub(super) fn yaml<'t>(tree: &'t Tree, source: &[u8]) -> Result<Occurrences<'t>, IdenteditError> {
    let documents = children(tree.root_node())
        .into_iter()
        .filter(|n| n.kind() == "document")
        .filter_map(|doc| {
            // The grammar wraps a standalone end marker in a document too.
            // Only an explicit start can supply a root without a value node.
            children(doc)
                .into_iter()
                .find(|n| matches!(n.kind(), "block_node" | "flow_node"))
                .or_else(|| {
                    doc.children(&mut doc.walk())
                        .any(|n| n.kind() == "---")
                        .then_some(doc)
                })
        })
        .collect();
    collect(
        Occurrences::new(ConfigFormat::Yaml, tree),
        documents,
        source,
    )
}

// The entry owns the range; its value determines the shape and direct children.
fn collect<'t>(
    mut result: Occurrences<'t>,
    roots: Vec<Node<'t>>,
    source: &[u8],
) -> Result<Occurrences<'t>, IdenteditError> {
    let mut pending: Vec<_> = roots
        .into_iter()
        .rev()
        .map(|n| (None, Role::Root, n))
        .collect();
    while let Some((parent, role, entry)) = pending.pop() {
        let (name, value) = match role {
            Role::Member => (
                member_name(entry, source)?,
                entry.child_by_field_name("value"),
            ),
            Role::Element if entry.kind() == "block_sequence_item" => {
                (None, children(entry).into_iter().next())
            }
            _ => (None, Some(entry)),
        };
        let value = value.and_then(unwrap_yaml);
        let (shape, entries) = match value {
            Some(n) if matches!(n.kind(), "object" | "block_mapping" | "flow_mapping") => {
                (Shape::Mapping, children(n))
            }
            // In a flow sequence, "k: v" is a one-member mapping element.
            Some(n) if n.kind() == "flow_pair" => (Shape::Mapping, vec![n]),
            Some(n) if matches!(n.kind(), "array" | "block_sequence" | "flow_sequence") => {
                (Shape::Sequence, children(n))
            }
            _ => (Shape::Scalar, Vec::new()),
        };
        let id = result.add(
            parent,
            role,
            shape,
            name,
            vec![span(entry)],
            Definition::Entry { node: entry, value },
        );
        let child_role = match shape {
            Shape::Mapping => Role::Member,
            Shape::Sequence => Role::Element,
            Shape::Scalar => continue,
        };
        pending.extend(entries.into_iter().rev().map(|n| (Some(id), child_role, n)));
    }
    Ok(result)
}

fn unwrap_yaml(node: Node<'_>) -> Option<Node<'_>> {
    if matches!(node.kind(), "block_node" | "flow_node") {
        children(node)
            .into_iter()
            .find(|n| !matches!(n.kind(), "anchor" | "tag"))
    } else {
        Some(node)
    }
}

fn member_name(entry: Node<'_>, source: &[u8]) -> Result<Option<String>, IdenteditError> {
    let key = if entry.kind() == "flow_node" {
        // YAML permits a flow key without a colon or value.
        Some(entry)
    } else {
        entry.child_by_field_name("key")
    };
    let Some(key) = key.and_then(unwrap_yaml) else {
        return Ok(None);
    };
    let raw = key
        .utf8_text(source)
        .map_err(|_| unsupported("Invalid configuration key range"))?;
    match key.kind() {
        "string" => {
            return serde_json::from_str(raw)
                .map(Some)
                .map_err(|_| unsupported("Invalid JSON key"));
        }
        "plain_scalar" if !raw.contains(['\r', '\n']) => return Ok(Some(raw.into())),
        // Keep a leading --- or ... in a multiline key from becoming a document marker.
        "plain_scalar" => serde_yaml::from_str(&format!("!!str {raw}")),
        "single_quote_scalar" | "double_quote_scalar" => serde_yaml::from_str(raw),
        "block_scalar" => block_key(entry, key, source),
        _ => return Ok(None), // A collection or alias has no scalar text of its own.
    }
    .map(Some)
    .map_err(|_| unsupported("Invalid YAML key"))
}

fn block_key(entry: Node<'_>, key: Node<'_>, source: &[u8]) -> Result<String, serde_yaml::Error> {
    // Explicit indentation is relative to the mapping entry. Decode just
    // this scalar as a single sequence item at the same indentation.
    let start = entry.start_byte();
    let prefix = &source[start - entry.start_position().column..start];
    let indent = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(prefix).len();
    let mut item = vec![b' '; indent];
    item.extend_from_slice(b"- ");

    // Tree-sitter stops before trailing spaces and line breaks. The YAML
    // decoder needs them to distinguish strip, clip and keep (|-, |, |+).
    let trailing = source[key.end_byte()..]
        .iter()
        .take_while(|b| b.is_ascii_whitespace())
        .count();
    item.extend_from_slice(&source[key.start_byte()..key.end_byte() + trailing]);
    serde_yaml::from_slice::<[String; 1]>(&item).map(|[name]| name)
}
