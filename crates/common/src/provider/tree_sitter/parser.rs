use std::borrow::Cow;
use std::num::NonZeroU16;

use tree_sitter::{Language, Node, Parser, Tree, TreeCursor};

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

/// Visit each named node once with its searchable names in source order.
/// Returns false if a node or name falls outside the supplied source.
pub fn visit_nodes<'tree>(
    root: Node<'tree>,
    source: &[u8],
    visit: &mut impl FnMut(Node<'tree>, Vec<String>),
) -> bool {
    let name = root.language().field_id_for_name("name");
    let swift = root.language().eq(&tree_sitter_swift::LANGUAGE.into());
    let mut cursor = root.walk();
    let mut fields = Vec::new();
    let mut valid = true;
    for node in preorder(root).filter(Node::is_named) {
        if node.start_byte() > node.end_byte() || node.end_byte() > source.len() {
            valid = false;
            continue;
        }

        fields.clear();
        if let Some(id) = name
            && node.child_count() > 0
        {
            collect_name_fields(node, id, &mut cursor, &mut fields);
        }
        if let Some(names) = searchable_names(&fields, source, swift) {
            visit(node, names);
        } else {
            valid = false;
        }
    }
    valid
}

fn collect_name_fields<'tree>(
    node: Node<'tree>,
    id: NonZeroU16,
    cursor: &mut TreeCursor<'tree>,
    fields: &mut Vec<Node<'tree>>,
) {
    fields.extend(node.children_by_field_id(id, cursor));

    if let Some(item) = inherited_name_item_kind(node) {
        // Each direct item owns at most one name. The first can be unnamed.
        fields.extend(
            node.named_children(cursor)
                .filter(|child| child.kind() == item)
                .filter_map(|child| child.child_by_field_id(id.get())),
        );
    } else if let Some(first) = node.child_by_field_id(id.get())
        && !fields.contains(&first)
    {
        // The singular lookup can reach a group behind one visible node,
        // e.g. a Lua assignment’s variable_list. The cursor stops at that node.
        let mut owner = node;
        while let Some(child) = owner.child_with_descendant(first)
            && child != first
        {
            owner = child;
        }
        if owner != node {
            fields.extend(owner.children_by_field_id(id, cursor));
        }
        fields.push(first);
    } else {
        return;
    }
    fields.sort_by_key(Node::start_byte);
    fields.dedup();
}

// These lists inherit names through repeated aliases. Matching just the child
// kind would also collect unrelated names, e.g. ordinary call arguments.
fn inherited_name_item_kind(node: Node<'_>) -> Option<&'static str> {
    let (language, item) = match node.kind() {
        "tuple_expression" => (tree_sitter_c_sharp::LANGUAGE.into(), "argument"),
        "arguments" => (tree_sitter_scss::language(), "argument"),
        "equations" => (tree_sitter_haskell::LANGUAGE.into(), "equation"),
        // Only unsafe finalizers alias their conditional parameters in C#.
        "parameter_list" if node.grammar_id() != node.kind_id() => {
            (tree_sitter_c_sharp::LANGUAGE.into(), "parameter")
        }
        _ => return None,
    };
    node.language().eq(&language).then_some(item)
}

fn searchable_names(fields: &[Node<'_>], source: &[u8], swift: bool) -> Option<Vec<String>> {
    let mut names = Vec::with_capacity(fields.len());
    let skip_types = swift && fields.first().is_some_and(|n| !swift_type(n.kind()));
    for &field in fields {
        // Go constants, Dart constructors and zsh subscripts label delimiters as well.
        if !field.is_named() && matches!(field.kind(), "," | "." | "[" | "]") {
            continue;
        }
        if skip_types && swift_type(field.kind()) {
            continue;
        }
        let text = node_text(field, source)?;
        if !text.is_empty() {
            names.push(text);
        }
    }
    Some(names)
}

// Swift’s _type rule also labels _unannotated_type as `name`. Keep type-only
// groups, but do not treat a return type as a second name for a function.
fn swift_type(kind: &str) -> bool {
    matches!(
        kind,
        "user_type"
            | "tuple_type"
            | "function_type"
            | "array_type"
            | "dictionary_type"
            | "optional_type"
            | "metatype"
            | "bracket_qualified_type"
            | "opaque_type"
            | "existential_type"
            | "protocol_composition_type"
            | "type_parameter_pack"
            | "type_pack_expansion"
            | "suppressed_constraint"
    )
}
