use std::borrow::Cow;

use tree_sitter::{Language, Node, Parser, Tree};

use crate::error::IdenteditError;
use crate::provider::{ConfigFormat, node_text, normalize_bare_cr_for_parser};

use super::Provider;
use super::catalog::LanguageSpec;

pub struct Grammar {
    language: Language,
    name: &'static str,
    normalize_bare_cr: bool,
}

impl Grammar {
    pub(super) fn load(spec: &LanguageSpec) -> Result<Self, IdenteditError> {
        Ok(Self {
            language: spec.language()?,
            name: spec.name,
            normalize_bare_cr: true,
        })
    }

    pub(super) fn json() -> Self {
        Self {
            language: ConfigFormat::Json.language(),
            name: Provider::Json.name(),
            normalize_bare_cr: false,
        }
    }

    pub fn bundled(name: &str) -> Option<Self> {
        match Provider::named(name)? {
            Provider::Language(spec) => Self::load(spec).ok(),
            Provider::Json => Some(Self::json()),
            Provider::COrCpp => None,
        }
    }

    /// Retain error trees so callers can distinguish syntax errors from missing results.
    pub fn parse_tree(&self, source: &[u8]) -> Result<Tree, IdenteditError> {
        let bytes = if self.normalize_bare_cr {
            normalize_bare_cr_for_parser(source)
        } else {
            Cow::Borrowed(source)
        };
        self.parse_normalized(&bytes)
    }

    pub(super) fn parse_normalized(&self, source: &[u8]) -> Result<Tree, IdenteditError> {
        let mut parser = Parser::new();
        parser
            .set_language(&self.language)
            .map_err(|error| IdenteditError::ParserUnavailable {
                provider: self.name,
                message: error.to_string(),
            })?;
        parser
            .parse(source, None)
            .ok_or_else(|| IdenteditError::ParserUnavailable {
                provider: self.name,
                message: "Tree-sitter returned no syntax tree".to_string(),
            })
    }
}

impl ConfigFormat {
    /// Keep syntax errors in the tree for checks on supplied values and rendered edits.
    pub fn parse_tree(self, text: &str) -> Result<Tree, IdenteditError> {
        Grammar {
            language: self.language(),
            name: self.name(),
            normalize_bare_cr: self == Self::Toml,
        }
        .parse_tree(text.as_bytes())
    }
}

/// Visit the entire subtree, including anonymous tokens and missing nodes.
pub fn preorder(root: Node<'_>) -> impl Iterator<Item = Node<'_>> {
    let mut cursor = root.walk();
    let mut done = false;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let node = cursor.node();
        if !cursor.goto_first_child() {
            while !cursor.goto_next_sibling() {
                if !cursor.goto_parent() {
                    done = true;
                    break;
                }
            }
        }
        Some(node)
    })
}

pub fn visit_nodes<'tree>(
    root: Node<'tree>,
    source: &[u8],
    visit: &mut impl FnMut(Node<'tree>, Option<String>),
) -> bool {
    let mut valid = true;
    for node in preorder(root).filter(Node::is_named) {
        if node.start_byte() <= node.end_byte() && node.end_byte() <= source.len() {
            visit(node, extract_node_name(node, source));
        } else {
            valid = false;
        }
    }
    valid
}

fn extract_node_name(node: Node<'_>, source: &[u8]) -> Option<String> {
    node.child_by_field_name("name")
        .and_then(|name_node| node_text(name_node, source))
        .filter(|name| !name.is_empty())
}
