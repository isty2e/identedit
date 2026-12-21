use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use tree_sitter::{Node, Tree};

use crate::error::IdenteditError;
use crate::handle::Span;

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

enum Layout {
    Code,
    SingleDocument,
    YamlStream,
}

pub(crate) struct Occurrences {
    pub(crate) nodes: Vec<Occurrence>,
    layout: Layout,
    // A document root has no parent. Keep siblings in source order, including repeated keys.
    children: HashMap<Option<usize>, Vec<usize>>,
}

impl Occurrences {
    fn new(layout: Layout) -> Self {
        Self {
            nodes: Vec::new(),
            layout,
            children: HashMap::new(),
        }
    }

    pub(super) fn code(nodes: Vec<Occurrence>) -> Self {
        Self {
            nodes,
            ..Self::new(Layout::Code)
        }
    }

    fn add(
        &mut self,
        parent: Option<usize>,
        role: Role,
        shape: Shape,
        name: Option<String>,
        spans: Vec<Span>,
    ) -> usize {
        let id = self.nodes.len();
        self.nodes.push(Occurrence {
            subject: Subject::Config { role, shape },
            name,
            spans,
        });
        self.children.entry(parent).or_default().push(id);
        id
    }

    pub(crate) fn roots(&self, document_index: Option<usize>) -> Result<&[usize], IdenteditError> {
        let roots = self.children.get(&None).map_or(&[][..], Vec::as_slice);
        match (&self.layout, document_index) {
            (Layout::Code, _) => Err(unsupported(
                "A configuration path requires a configuration file",
            )),
            (Layout::YamlStream, Some(index)) => {
                roots.get(index).map(std::slice::from_ref).ok_or_else(|| {
                    unsupported(&format!("YAML document index {index} is out of range"))
                })
            }
            (_, Some(_)) => Err(unsupported("Only YAML supports a document index")),
            (Layout::SingleDocument, None) if roots.len() > 1 => {
                Err(unsupported("Expected a single configuration document"))
            }
            (_, None) => Ok(roots),
        }
    }

    pub(crate) fn children(&self, parent: usize) -> &[usize] {
        self.children.get(&Some(parent)).map_or(&[], Vec::as_slice)
    }
}

pub(super) fn from_tree(tree: &Tree, source: &[u8]) -> Result<Occurrences, IdenteditError> {
    let root = tree.root_node();
    if tree.language().eq(&tree_sitter_json::LANGUAGE.into()) {
        return json_yaml::json(root, source);
    }
    if tree.language().eq(&tree_sitter_toml::LANGUAGE.into()) {
        return toml::collect(root, source);
    }
    if tree.language().eq(&tree_sitter_yaml::LANGUAGE.into()) {
        return json_yaml::yaml(root, source);
    }

    let mut nodes = Vec::new();
    let valid = super::tree_sitter::visit_nodes(root, source, &mut |node, name| {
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
