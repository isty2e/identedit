use std::borrow::Cow;
use std::path::Path;

use tree_sitter::{Node, Parser};

use crate::error::IdenteditError;
use crate::handle::{SelectionHandle, Span};
use crate::named_structure::NamedNode;
use crate::provider::{NameProjectionError, node_text, normalize_bare_cr_for_parser};

use super::catalog::{LanguageSource, LanguageSpec, load_python_language};

pub(super) fn parse_with_spec(
    spec: &'static LanguageSpec,
    source: &[u8],
) -> Result<tree_sitter::Tree, IdenteditError> {
    let parse_source = if spec.normalize_bare_cr {
        normalize_bare_cr_for_parser(source)
    } else {
        Cow::Borrowed(source)
    };
    debug_assert_eq!(parse_source.len(), source.len());
    let tree = parse_tree_from_source(parse_source.as_ref(), &spec.source, spec.name)?;

    if tree.root_node().has_error() {
        return Err(IdenteditError::ParseFailure {
            provider: spec.name,
            message: spec.syntax_error_message.to_string(),
        });
    }

    Ok(tree)
}

pub(super) fn parse_proposed_with_spec(
    spec: &'static LanguageSpec,
    source: &[u8],
) -> Result<tree_sitter::Tree, IdenteditError> {
    let tree = parse_with_spec(spec, source)?;
    if matches!(&spec.source, LanguageSource::Bundled(_))
        && tree.language().eq(&load_python_language())
        && let Some(block) = empty_python_block(&tree)
    {
        let owner = block.parent().unwrap_or(block);
        return Err(IdenteditError::ParseFailure {
            provider: spec.name,
            message: format!(
                "Empty Python block in the proposed result for {} starting at line {}",
                owner.kind(),
                owner.start_position().row + 1
            ),
        });
    }

    Ok(tree)
}

fn empty_python_block(tree: &tree_sitter::Tree) -> Option<Node<'_>> {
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

pub(super) fn parse_tree_from_source(
    source: &[u8],
    language_source: &LanguageSource,
    provider_name: &'static str,
) -> Result<tree_sitter::Tree, IdenteditError> {
    let mut parser = Parser::new();
    let language = language_source.load()?;

    parser
        .set_language(&language)
        .map_err(|error| IdenteditError::LanguageSetup {
            message: error.to_string(),
        })?;

    parser
        .parse(source, None)
        .ok_or_else(|| IdenteditError::ParseFailure {
            provider: provider_name,
            message: "Tree-sitter returned no syntax tree".to_string(),
        })
}

pub(super) fn collect_nodes(
    node: Node<'_>,
    path: &Path,
    source: &[u8],
    handles: &mut Vec<SelectionHandle>,
) {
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

pub(super) fn collect_named_nodes(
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

pub(in crate::provider) fn visit_nodes<'tree>(
    root: Node<'tree>,
    source: &[u8],
    visit: &mut impl FnMut(Node<'tree>, Option<String>),
) -> bool {
    let mut cursor = root.walk();
    let mut valid = true;

    loop {
        let node = cursor.node();
        if node.is_named() {
            if node.start_byte() <= node.end_byte() && node.end_byte() <= source.len() {
                visit(node, extract_node_name(node, source));
            } else {
                valid = false;
            }
        }

        if cursor.goto_first_child() {
            continue;
        }
        while !cursor.goto_next_sibling() {
            if !cursor.goto_parent() {
                return valid;
            }
        }
    }
}

fn extract_node_name(node: Node<'_>, source: &[u8]) -> Option<String> {
    node.child_by_field_name("name")
        .and_then(|name_node| node_text(name_node, source))
        .filter(|name| !name.is_empty())
}

#[cfg(test)]
mod tests {
    use super::{NameProjectionError, Parser, Path, collect_named_nodes, collect_nodes};

    #[test]
    fn subtree_projection_keeps_nested_names_without_visiting_outside_siblings() {
        let source =
            b"function outer() { if (ready) { function inner() {} } }\nfunction outside() {}";
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_javascript::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(source, None).unwrap();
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
        let mut parser = Parser::new();
        parser
            .set_language(&tree_sitter_python::LANGUAGE.into())
            .unwrap();
        let tree = parser.parse(source, None).unwrap();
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
