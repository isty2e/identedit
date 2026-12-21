use std::path::Path;

use identedit_common::provider::{
    ParsedSource, ParserKind, StructureProvider, Syntax, fallback_nodes, node_text, visit_nodes,
};
use tree_sitter::Node;

use crate::legacy::error::IdenteditError;
use crate::legacy::handle::{SelectionHandle, Span};

mod json;

#[derive(Debug)]
pub(super) struct NamedNode {
    pub span: Span,
    pub kind: String,
    pub name: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum NameProjectionError {
    Unsupported,
    InvalidSpan,
}

pub(super) fn handles(parsed: ParsedSource<'_>) -> Vec<SelectionHandle> {
    let path = parsed.path();
    match parsed.syntax() {
        Syntax::Tree(tree, source) => {
            let mut handles = Vec::new();
            collect_nodes(tree.root_node(), path, source, &mut handles);
            handles
        }
        Syntax::Json(tree, source) => json::collect_handles(tree, path, source),
        Syntax::Fallback(source) => fallback_nodes(source, |span, kind, name, text| {
            SelectionHandle::from_parts(path.to_owned(), span, kind.into(), Some(name), text.into())
        }),
    }
}

pub(super) fn named_nodes(
    parsed: &ParsedSource<'_>,
) -> Result<Vec<NamedNode>, NameProjectionError> {
    match parsed.syntax() {
        Syntax::Tree(tree, source) => collect_named_nodes(tree.root_node(), source),
        Syntax::Json(tree, source) => json::collect_named_nodes(tree, source),
        Syntax::Fallback(_) => Err(NameProjectionError::Unsupported),
    }
}

fn collect_nodes(node: Node<'_>, path: &Path, source: &[u8], handles: &mut Vec<SelectionHandle>) {
    visit_nodes(node, source, &mut |node, name| {
        if let Some(text) = node_text(node, source) {
            handles.push(SelectionHandle::from_parts(
                path.to_path_buf(),
                Span {
                    start: node.start_byte(),
                    end: node.end_byte(),
                },
                node.kind().to_string(),
                name,
                text,
            ));
        }
    });
}

fn collect_named_nodes(
    node: Node<'_>,
    source: &[u8],
) -> Result<Vec<NamedNode>, NameProjectionError> {
    let mut names = Vec::new();
    let valid = visit_nodes(node, source, &mut |node, name| {
        if let Some(name) = name {
            names.push(NamedNode {
                span: Span {
                    start: node.start_byte(),
                    end: node.end_byte(),
                },
                kind: node.kind().to_string(),
                name,
            });
        }
    });
    if valid {
        Ok(names)
    } else {
        Err(NameProjectionError::InvalidSpan)
    }
}

pub(super) fn parse_proposed_source<'s>(
    provider: &dyn StructureProvider,
    path: &'s Path,
    source: &'s [u8],
) -> Result<ParsedSource<'s>, IdenteditError> {
    let parsed = provider.parse_source(path, source)?;
    if provider.parser_kind() == ParserKind::Bundled
        && let Syntax::Tree(tree, _) = parsed.syntax()
        && tree.language().eq(&tree_sitter_python::LANGUAGE.into())
        && let Some(block) = empty_python_block(tree)
    {
        let owner = block.parent().unwrap_or(block);
        return Err(IdenteditError::ParseFailure {
            provider: provider.name(),
            message: format!(
                "Empty Python block in the proposed result for {} starting at line {}",
                owner.kind(),
                owner.start_position().row + 1
            ),
        });
    }

    Ok(parsed)
}

fn empty_python_block(tree: &tree_sitter::Tree) -> Option<tree_sitter::Node<'_>> {
    let mut cursor = tree.walk();
    loop {
        let node = cursor.node();
        if node.is_named() && node.kind() == "block" && node.start_byte() == node.end_byte() {
            return Some(node);
        }

        if cursor.goto_first_child() {
            continue;
        }

        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return None;
            }
        }
    }
}

#[cfg(test)]
mod projections;
#[cfg(test)]
mod result_validation_tests;

#[cfg(test)]
fn bundled(path: &str) -> identedit_common::provider::TreeSitterProvider {
    identedit_common::provider::TreeSitterProvider::bundled()
        .into_iter()
        .find(|parser| parser.can_handle(Path::new(path)))
        .unwrap()
}

#[cfg(test)]
pub(super) fn python() -> identedit_common::provider::TreeSitterProvider {
    bundled("file.py")
}

#[cfg(test)]
mod tests {
    use super::{
        NameProjectionError, Path, StructureProvider, Syntax, bundled, collect_named_nodes,
        collect_nodes,
    };

    #[test]
    fn subtree_projection_keeps_nested_names_without_visiting_outside_siblings() {
        let source =
            b"function outer() { if (ready) { function inner() {} } }\nfunction outside() {}";
        let parsed = bundled("fixture.js")
            .parse_source(Path::new("fixture.js"), source)
            .unwrap();
        let Syntax::Tree(tree, _) = parsed.syntax() else {
            panic!("expected code syntax")
        };
        let outer = tree.root_node().named_child(0).unwrap();

        let names = collect_named_nodes(outer, source).unwrap();
        let declarations = names
            .iter()
            .filter(|node| node.kind == "function_declaration")
            .map(|node| node.name.as_str())
            .collect::<Vec<_>>();
        assert_eq!(declarations, ["outer", "inner"]);
    }

    #[test]
    fn out_of_range_ancestor_keeps_valid_handles_but_invalidates_named_projection() {
        let prefix = b"def kept():\n    pass\n";
        let source = b"def kept():\n    pass\ndef outside():\n    pass\n";
        let parsed = bundled("fixture.py")
            .parse_source(Path::new("fixture.py"), source)
            .unwrap();
        let Syntax::Tree(tree, _) = parsed.syntax() else {
            panic!("expected code syntax")
        };
        let root = tree.root_node();

        assert!(matches!(
            collect_named_nodes(root, prefix),
            Err(NameProjectionError::InvalidSpan)
        ));
        let mut handles = Vec::new();
        collect_nodes(root, Path::new("fixture.py"), prefix, &mut handles);
        let declarations = handles
            .iter()
            .filter(|handle| handle.kind == "function_definition")
            .map(|handle| handle.name.as_deref())
            .collect::<Vec<_>>();
        assert_eq!(declarations, [Some("kept")]);
    }
}
