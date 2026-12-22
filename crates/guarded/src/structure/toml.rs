use std::collections::HashMap;

use tree_sitter::{Node, Tree};

use super::{ConfigFormat, Definition, Occurrences, Role, Shape, children, span, unsupported};
use crate::error::IdenteditError;
use identedit_common::Span;

pub(super) fn collect<'t>(
    tree: &'t Tree,
    source: &[u8],
) -> Result<Occurrences<'t>, IdenteditError> {
    let root = tree.root_node();
    let mut doc = Document {
        source,
        entries: Occurrences::new(ConfigFormat::Toml, tree),
        tables: HashMap::new(),
    };
    let root_id = doc.entries.add(
        None,
        Role::Root,
        Shape::Mapping,
        None,
        Vec::new(),
        Definition::Table(root),
    );
    for item in children(root) {
        match item.kind() {
            "pair" => doc.assignment(&[root_id], item)?,
            "table" | "table_array_element" => {
                let parts = children(item);
                let (key, pairs) = parts.split_first().ok_or_else(invalid)?;
                // The parser's table node also contains its entire body.
                let closing = item
                    .children(&mut item.walk())
                    .find(|n| matches!(n.kind(), "]" | "]]"))
                    .ok_or_else(invalid)?;
                let mut owners = vec![root_id];
                let mut keys = doc.keys(*key)?;
                let last = keys.pop().ok_or_else(invalid)?;
                for key in keys {
                    doc.descend(&mut owners, key, Use::Prefix);
                }
                let header = if item.kind() == "table" {
                    Use::Header
                } else {
                    Use::Append
                };
                doc.descend(&mut owners, last, header);
                let owner = *owners.last().unwrap();
                doc.entries.settings[owner].definition = Definition::Table(item);
                doc.record(
                    &owners,
                    Span {
                        start: item.start_byte(),
                        end: closing.end_byte(),
                    },
                );
                for pair in pairs {
                    doc.assignment(&owners, *pair)?;
                }
            }
            _ => return Err(invalid()),
        }
    }
    let root_spans = &mut doc.entries.nodes[root_id].spans;
    if root_spans.is_empty() {
        // An empty mapping has no declaration; its extent is the gap at EOF.
        root_spans.push(Span {
            start: source.len(),
            end: source.len(),
        });
    }
    Ok(doc.entries)
}

struct Document<'a, 't> {
    source: &'a [u8],
    entries: Occurrences<'t>,
    // Resolve a child relative to its actual parent, including the current
    // element of an array of tables. Never group by dotted spelling alone.
    tables: HashMap<(usize, String), Table>,
}

#[derive(Clone, Copy)]
enum Table {
    Mapping { node: usize, explicit: bool },
    Array { node: usize, latest: usize },
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Use {
    Prefix,
    Header,
    Append,
}

impl<'t> Document<'_, 't> {
    fn descend(&mut self, owners: &mut Vec<usize>, key: String, usage: Use) {
        let parent = *owners.last().unwrap();
        let address = (parent, key);
        let previous = self.tables.get(&address).copied();
        let table = match (previous, usage) {
            (Some(table), Use::Prefix) => table,
            (
                Some(Table::Mapping {
                    node,
                    explicit: false,
                }),
                Use::Header,
            ) => Table::Mapping {
                node,
                explicit: true,
            },
            (_, Use::Append) => {
                let node = match previous {
                    Some(Table::Array { node, .. }) => node,
                    _ => self.entries.add(
                        Some(parent),
                        Role::Member,
                        Shape::Sequence,
                        Some(address.1.clone()),
                        Vec::new(),
                        Definition::Tables,
                    ),
                };
                let latest = self.entries.add(
                    Some(node),
                    Role::Element,
                    Shape::Mapping,
                    None,
                    Vec::new(),
                    Definition::Implicit,
                );
                Table::Array { node, latest }
            }
            _ => {
                let node = self.entries.add(
                    Some(parent),
                    Role::Member,
                    Shape::Mapping,
                    Some(address.1.clone()),
                    Vec::new(),
                    Definition::Implicit,
                );
                Table::Mapping {
                    node,
                    explicit: usage == Use::Header,
                }
            }
        };
        self.tables.insert(address, table);
        match table {
            Table::Mapping { node, .. } => owners.push(node),
            Table::Array { node, latest } => owners.extend([node, latest]),
        }
    }

    fn record(&mut self, owners: &[usize], declaration: Span) {
        for &owner in owners {
            self.entries.nodes[owner].spans.push(declaration);
        }
    }

    fn assignment(&mut self, owners: &[usize], pair: Node<'t>) -> Result<(), IdenteditError> {
        let mut pending = vec![(*owners.last().unwrap(), pair)];
        while let Some((parent, entry)) = pending.pop() {
            let (parent, role, name, value, range) = if entry.kind() == "pair" {
                let [key, value] = children(entry)[..] else {
                    return Err(invalid());
                };
                let mut keys = self.keys(key)?;
                let name = keys.pop().ok_or_else(invalid)?;
                let range = Span {
                    start: entry.start_byte(),
                    end: value.end_byte(),
                };
                // Inline fields belong to their own table. Their enclosing
                // assignment already contributes one span to its ancestors.
                if entry == pair {
                    self.record(owners, range);
                }
                let mut path = vec![parent];
                for key in keys {
                    self.descend(&mut path, key, Use::Prefix);
                }
                self.record(&path[1..], range);
                (
                    *path.last().unwrap(),
                    Role::Member,
                    Some(name),
                    value,
                    range,
                )
            } else {
                (parent, Role::Element, None, entry, span(entry))
            };
            let shape = match value.kind() {
                "array" => Shape::Sequence,
                "inline_table" => Shape::Mapping,
                _ => Shape::Scalar,
            };
            let id = self.entries.add(
                Some(parent),
                role,
                shape,
                name,
                vec![range],
                Definition::Entry {
                    node: entry,
                    value: Some(value),
                },
            );
            if shape != Shape::Scalar {
                pending.extend(children(value).into_iter().rev().map(|n| (id, n)));
            }
        }
        Ok(())
    }

    fn keys(&self, key: Node<'_>) -> Result<Vec<String>, IdenteditError> {
        let mut pending = vec![key];
        let mut keys = Vec::new();
        while let Some(node) = pending.pop() {
            match node.kind() {
                "dotted_key" => pending.extend(children(node).into_iter().rev()),
                "bare_key" => keys.push(
                    node.utf8_text(self.source)
                        .map_err(|_| invalid())?
                        .to_owned(),
                ),
                "quoted_key" => {
                    let raw = node.utf8_text(self.source).map_err(|_| invalid())?;
                    let decoded: toml::Table =
                        toml::from_str(&format!("key = {raw}")).map_err(|_| invalid())?;
                    keys.push(
                        decoded
                            .get("key")
                            .and_then(|v| v.as_str())
                            .ok_or_else(invalid)?
                            .to_owned(),
                    );
                }
                _ => return Err(invalid()),
            }
        }
        Ok(keys)
    }
}

fn invalid() -> IdenteditError {
    unsupported("Cannot determine TOML declaration boundaries or keys")
}
