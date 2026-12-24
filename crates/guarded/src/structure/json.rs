use tree_sitter::Tree;

use super::{ConfigFormat, Definition, Occurrences, Role, Shape, children, span, unsupported};
use crate::error::IdenteditError;

pub(super) fn collect<'t>(
    tree: &'t Tree,
    source: &[u8],
) -> Result<Occurrences<'t>, IdenteditError> {
    let mut result = Occurrences::new(ConfigFormat::Json, tree);
    let mut pending: Vec<_> = children(tree.root_node())
        .into_iter()
        .rev()
        .map(|n| (None, Role::Root, n))
        .collect();
    while let Some((parent, role, entry)) = pending.pop() {
        // A member owns the pair's range, but only its value determines the shape.
        let (name, value) = if role == Role::Member {
            let key = entry
                .child_by_field_name("key")
                .ok_or_else(|| unsupported("Missing JSON key"))?;
            let name = serde_json::from_slice(&source[key.byte_range()])
                .map_err(|_| unsupported("Invalid JSON key"))?;
            let value = entry
                .child_by_field_name("value")
                .ok_or_else(|| unsupported("Missing JSON value"))?;
            (Some(name), value)
        } else {
            (None, entry)
        };
        let shape = match value.kind() {
            "object" => Shape::Mapping,
            "array" => Shape::Sequence,
            _ => Shape::Scalar,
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
        pending.extend(
            children(value)
                .into_iter()
                .rev()
                .map(|n| (Some(id), child_role, n)),
        );
    }
    Ok(result)
}
