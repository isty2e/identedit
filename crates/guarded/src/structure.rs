use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Tree};

use crate::error::IdenteditError;
use identedit_common::Span;
use identedit_common::provider::{ConfigFormat, ParsedSource, Syntax, fallback_nodes, visit_nodes};

mod json_yaml;
mod toml;

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Subject {
    Syntax {
        kind: String,
    },
    Config {
        #[serde(deserialize_with = "label")]
        role: Role,
        #[serde(deserialize_with = "label")]
        shape: Shape,
    },
}

// Serde also accepts a map for a unit variant. Wire labels must be strings.
fn label<'de, D: serde::Deserializer<'de>, T: Deserialize<'de>>(d: D) -> Result<T, D::Error> {
    use serde::de::IntoDeserializer;
    T::deserialize(String::deserialize(d)?.into_deserializer())
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Role {
    Root,
    Member,
    Element,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum Shape {
    Mapping,
    Sequence,
    Scalar,
}

impl Subject {
    pub(crate) fn kind(&self) -> &str {
        match self {
            Self::Syntax { kind } => kind,
            Self::Config { role, .. } => match role {
                Role::Root => "root",
                Role::Member => "member",
                Role::Element => "element",
            },
        }
    }
}

pub(crate) struct Occurrence {
    pub(crate) subject: Subject,
    pub(crate) name: Option<String>,
    pub(crate) spans: Vec<Span>,
}

impl Occurrence {
    pub(super) fn syntax(kind: String, name: Option<String>, span: Span) -> Self {
        Self {
            subject: Subject::Syntax { kind },
            name,
            spans: vec![span],
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum Definition<'tree> {
    Entry {
        node: Node<'tree>,
        value: Option<Node<'tree>>,
    },
    Table(Node<'tree>),
    Implicit,
    Tables,
}

impl<'tree> Definition<'tree> {
    pub(crate) fn value(self) -> Option<Node<'tree>> {
        match self {
            Self::Entry { value, .. } => value,
            _ => None,
        }
    }
}

pub(crate) struct Setting<'tree> {
    pub(crate) parent: Option<usize>,
    pub(crate) definition: Definition<'tree>,
}

pub(crate) struct Occurrences<'tree> {
    pub(crate) nodes: Vec<Occurrence>,
    pub(crate) config: Option<(ConfigFormat, &'tree Tree)>,
    // Indexed by occurrence, only for configuration trees. Code inventories need no syntax links.
    pub(crate) settings: Vec<Setting<'tree>>,
    // A document root has no parent. Keep siblings in source order, including repeated keys.
    children: HashMap<Option<usize>, Vec<usize>>,
}

impl<'tree> Occurrences<'tree> {
    fn new(format: ConfigFormat, tree: &'tree Tree) -> Self {
        Self {
            config: Some((format, tree)),
            ..Self::code(Vec::new())
        }
    }

    pub(super) fn code(nodes: Vec<Occurrence>) -> Self {
        Self {
            nodes,
            settings: Vec::new(),
            config: None,
            children: HashMap::new(),
        }
    }

    fn add(
        &mut self,
        parent: Option<usize>,
        role: Role,
        shape: Shape,
        name: Option<String>,
        spans: Vec<Span>,
        definition: Definition<'tree>,
    ) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Occurrence {
            subject: Subject::Config { role, shape },
            name,
            spans,
        });
        self.settings.push(Setting { parent, definition });
        self.children.entry(parent).or_default().push(id);
        id
    }

    pub(crate) fn roots(&self, document_index: Option<usize>) -> Result<&[usize], IdenteditError> {
        let roots = self.children.get(&None).map_or(&[][..], Vec::as_slice);
        match (self.config, document_index) {
            (None, _) => Err(unsupported(
                "A configuration path requires a configuration file",
            )),
            (Some((ConfigFormat::Yaml, _)), Some(index)) => {
                roots.get(index).map(std::slice::from_ref).ok_or_else(|| {
                    unsupported(&format!("YAML document index {index} is out of range"))
                })
            }
            (_, Some(_)) => Err(unsupported("Only YAML supports a document index")),
            (Some((ConfigFormat::Json, _)), None) if roots.len() > 1 => {
                Err(unsupported("Expected a single configuration document"))
            }
            (_, None) => Ok(roots),
        }
    }

    pub(crate) fn children(&self, parent: usize) -> &[usize] {
        self.children.get(&Some(parent)).map_or(&[], Vec::as_slice)
    }

    pub(crate) fn ancestors(&self, id: usize) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.settings[id].parent, |&id| self.settings[id].parent)
    }

    // A YAML block at EOF can include trailing comments and line breaks. The
    // last entry determines the value extent both before and after an edit.
    pub(crate) fn entry_end(&self, mut id: usize, source: &str) -> usize {
        while self.settings[id]
            .definition
            .value()
            .is_some_and(|n| matches!(n.kind(), "block_sequence" | "block_mapping"))
            && let Some(&last) = self.children(id).last()
        {
            id = last;
        }
        let end = self.nodes[id].spans[0].end;
        // A final block scalar includes the file terminator in its syntax
        // span, unlike the same scalar followed by a sibling.
        if end == source.len()
            && self.settings[id]
                .definition
                .value()
                .is_some_and(|n| n.kind() == "block_scalar")
        {
            let line = source.strip_suffix('\n').unwrap_or(source);
            return line.strip_suffix('\r').unwrap_or(line).len();
        }
        end
    }
}

pub(crate) fn occurrences<'a>(
    parsed: &'a ParsedSource<'_>,
) -> Result<Occurrences<'a>, IdenteditError> {
    match parsed.syntax() {
        Syntax::Tree(tree, source) | Syntax::Json(tree, source) => from_tree(tree, source),
        Syntax::Fallback(source) => Ok(Occurrences::code(fallback_nodes(
            source,
            |span, kind, name, _| Occurrence::syntax(kind.into(), Some(name), span),
        ))),
    }
}

pub(crate) fn from_tree<'t>(
    tree: &'t Tree,
    source: &[u8],
) -> Result<Occurrences<'t>, IdenteditError> {
    let root = tree.root_node();
    match ConfigFormat::of(tree) {
        Some(ConfigFormat::Json) => return json_yaml::json(tree, source),
        Some(ConfigFormat::Toml) => return toml::collect(tree, source),
        Some(ConfigFormat::Yaml) => return json_yaml::yaml(tree, source),
        None => {}
    }
    let mut nodes = Vec::new();
    let valid = visit_nodes(root, source, &mut |node, name| {
        nodes.push(Occurrence::syntax(node.kind().into(), name, span(node)));
    });
    if !valid {
        return Err(unsupported("Invalid byte range in the syntax tree"));
    }
    Ok(Occurrences::code(nodes))
}

fn span(node: Node<'_>) -> Span {
    Span {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}

fn children(node: Node<'_>) -> Vec<Node<'_>> {
    node.named_children(&mut node.walk())
        .filter(|child| !child.is_extra() && child.kind() != "comment")
        .collect()
}

fn unsupported(message: &str) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: message.into(),
    }
}
