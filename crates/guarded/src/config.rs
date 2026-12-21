use std::collections::BTreeMap;

use tree_sitter::Tree;

use super::compose::{ResolvedWrite, conflict, order_writes};
use super::invalid;
use super::nodes::{Address, Catalog, Lookup, Resolver};
use super::plan::render_parts;
use super::request::{Content, EditPosition, NodeOp};
use crate::config::path::PathToken;
use crate::config::settings::Document;
use crate::error::IdenteditError;
use identedit_common::provider::ConfigFormat;

mod delete;
pub mod layout;
pub mod path;
mod settings;
mod validate;

type Write = ResolvedWrite<String>;
type Changes = BTreeMap<Option<usize>, (EditPosition, Change)>;

enum Change {
    Replace(String),
    Delete,
    Append(String),
    Create {
        path: Vec<PathToken>,
        first: usize,
        text: String,
    },
}

fn bind(
    resolver: &Resolver<'_>,
    address: Address,
    op: NodeOp,
) -> Result<(Option<usize>, Change), IdenteditError> {
    if let NodeOp::ReplaceOrCreate(text) = op {
        let Address::ConfigPath(query) = address else {
            return Err(invalid("Creation requires a path"));
        };
        return Ok(match resolver.config_lookup(&query, true)? {
            Lookup::Hit(id) => (Some(id), Change::Replace(text)),
            Lookup::Missing { parent, first } => (
                parent,
                Change::Create {
                    path: query.path,
                    first,
                    text,
                },
            ),
        });
    }
    let id = resolver.index(&address)?;
    let change = match op {
        NodeOp::Replace(text) => Change::Replace(text),
        NodeOp::Delete => Change::Delete,
        NodeOp::Append(text) => Change::Append(text),
        _ => return Err(invalid("Unsupported operation on a configuration entry")),
    };
    Ok((Some(id), change))
}

pub(super) fn resolve(
    text: &str,
    catalog: &Catalog<'_>,
    format: ConfigFormat,
    tree: &Tree,
    nodes: Vec<(EditPosition, Address, NodeOp)>,
) -> Result<Vec<ResolvedWrite>, IdenteditError> {
    let resolver = catalog.resolver();
    let entries = &catalog.occurrences;
    let doc = Document {
        text,
        entries,
        format,
        tree,
    };
    let mut changes = Changes::new();
    for (pos, address, op) in nodes {
        let (target, change) =
            bind(&resolver, address, op).map_err(|e| e.with_origins([pos.origin()]))?;
        if let Some((other, _)) = changes.insert(target, (pos, change)) {
            return Err(conflict(other, pos, 0));
        }
    }
    for (&target, (pos, _)) in &changes {
        let Some(id) = target else { continue };
        for ancestor in entries.ancestors(id) {
            if let Some((other, Change::Delete | Change::Replace(_))) = changes.get(&Some(ancestor))
            {
                return Err(conflict(*other, *pos, 0));
            }
        }
    }

    let mut writes = Vec::new();
    let mut appends = BTreeMap::new();
    for (&target, (pos, change)) in &changes {
        let locate = |e: IdenteditError| e.with_origins([pos.origin()]);
        if let Some(id) = target {
            doc.check_target(id).map_err(locate)?;
            if entries.settings[id].parent.is_none()
                && matches!(change, Change::Replace(_) | Change::Delete)
            {
                return Err(locate(invalid("A document root has no parent entry")));
            }
        }
        let (range, replacement) = match change {
            Change::Create { path, first, text } => doc.create(target, path, *first, text),
            Change::Replace(text) => doc.replace(target.unwrap(), text),
            Change::Append(text) => {
                let item = doc.append(target.unwrap(), text).map_err(locate)?;
                if let Some(at) = item.comma {
                    writes.push(Write::literal(*pos, at..at, ",".into()));
                }
                appends.insert(*pos, (item.at, item.value_start));
                Ok((item.at..item.at, item.text))
            }
            Change::Delete => continue,
        }
        .map_err(locate)?;
        writes.push(Write::literal(*pos, range, replacement));
    }
    delete::expand(&doc, &changes, &mut writes);
    order_writes(&mut writes)?;

    // Check only the format contributions. The caller merges raw writes on the same original.
    let mut ranges = BTreeMap::new();
    let output = render_parts(
        text,
        writes
            .iter()
            .map(|w| (w.span.clone(), w.replacement.as_str(), w)),
        |write, span, _| {
            let mut start = span.start;
            if let Some(&(at, offset)) = appends.get(&write.position) {
                if write.span.start != at {
                    return;
                }
                start += offset;
            }
            ranges.insert(write.position, start..span.end);
        },
    )?;
    validate::check(&doc, &changes, &output, &ranges).map_err(|e| {
        if changes.len() == 1 {
            e.with_origins([changes.values().next().unwrap().0.origin()])
        } else {
            e
        }
    })?;
    Ok(writes
        .into_iter()
        .map(|w| ResolvedWrite::literal(w.position, w.span, Content::Edit(w.replacement)))
        .collect())
}
