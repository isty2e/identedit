use std::borrow::Cow;

use tree_sitter::{Language, Node, Parser, Tree};

use crate::error::IdenteditError;
use crate::provider::{JsonProvider, StructureProvider, node_text, normalize_bare_cr_for_parser};

use super::catalog::{LanguageSpec, bundled_language_specs};
use super::{INSTALLED_PREFIX, TreeSitterProvider};

pub struct Grammar {
    language: Language,
    name: &'static str,
    normalize_bare_cr: bool,
}

impl Grammar {
    pub(super) fn load(spec: &LanguageSpec) -> Result<Self, IdenteditError> {
        Ok(Self {
            language: spec.source.load()?,
            name: spec.name,
            normalize_bare_cr: spec.normalize_bare_cr,
        })
    }

    pub(in crate::provider) fn json() -> Self {
        Self {
            language: tree_sitter_json::LANGUAGE.into(),
            name: JsonProvider.name(),
            normalize_bare_cr: false,
        }
    }

    pub fn bundled(name: &str) -> Option<Self> {
        if name == JsonProvider.name() {
            return Some(Self::json());
        }
        let spec = bundled_language_specs().iter().find(|s| s.name == name)?;
        Self::load(spec).ok()
    }

    /// Resolve one installed provider by name, without extension matching or fallback.
    pub fn installed(name: &str) -> Option<Self> {
        let lang = name.strip_prefix(INSTALLED_PREFIX)?;
        let mut matches = crate::grammar::installed_grammars_for_runtime()
            .into_iter()
            .filter(|g| g.lang == lang);
        let found = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        let provider = TreeSitterProvider::from_installed_grammar(&found).ok()?;
        Self::load(provider.spec).ok()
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
            .map_err(|error| IdenteditError::LanguageSetup {
                message: error.to_string(),
            })?;
        parser
            .parse(source, None)
            .ok_or_else(|| IdenteditError::ParseFailure {
                provider: self.name,
                message: "Tree-sitter returned no syntax tree".to_string(),
            })
    }
}

pub(super) fn parse_with_spec(
    spec: &'static LanguageSpec,
    source: &[u8],
) -> Result<Tree, IdenteditError> {
    let tree = Grammar::load(spec)?.parse_tree(source)?;
    if tree.root_node().has_error() {
        return Err(IdenteditError::ParseFailure {
            provider: spec.name,
            message: spec.syntax_error_message.to_string(),
        });
    }
    Ok(tree)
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
