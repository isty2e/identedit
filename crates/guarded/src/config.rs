use std::collections::BTreeMap;
use std::ops::Range;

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

#[derive(Default)]
struct Changes<'a> {
    entries: BTreeMap<usize, (EditSource<'a>, Change<'a>)>,
    // The same missing key is independent under different original parents.
    additions: BTreeMap<Option<usize>, BTreeMap<&'a str, Addition<'a>>>,
}

struct Addition<'a> {
    source: EditSource<'a>,
    suffix: &'a [PathToken],
    at: usize,
}

impl Changes<'_> {
    fn new_entries(&self) -> impl Iterator<Item = (Option<usize>, &Addition<'_>)> {
        self.additions
            .iter()
            .flat_map(|(&parent, group)| group.values().map(move |addition| (parent, addition)))
    }

    fn additions_at(&self, parent: Option<usize>) -> impl Iterator<Item = &Addition<'_>> {
        self.additions
            .get(&parent)
            .into_iter()
            .flat_map(BTreeMap::values)
    }
}

struct ChangedPart<'a> {
    write: &'a Write,
    output: Range<usize>,
}

#[derive(Default)]
struct Contributions<'a> {
    payloads: BTreeMap<EditPosition, Range<usize>>,
    changed: Vec<ChangedPart<'a>>,
}

struct EditSource<'a> {
    position: EditPosition,
    address: &'a Address,
}

impl EditSource<'_> {
    fn error(&self, mut error: IdenteditError) -> IdenteditError {
        if let Address::ConfigPath(query) = self.address
            && let IdenteditError::InvalidRequest { message }
            | IdenteditError::Common(identedit_common::Error::InvalidRequest { message }) =
                &mut error
        {
            *message = format!("Config path {query}: {message}");
        }
        error.with_origins([self.position.origin()])
    }
}

enum Change<'a> {
    Replace(&'a str),
    Delete,
    Append(&'a str),
}

fn bind<'a>(
    doc: &Document<'_>,
    resolver: &Resolver<'_>,
    nodes: &'a [(EditPosition, Address, NodeOp)],
    writes: &mut Vec<Write>,
) -> Result<Changes<'a>, IdenteditError> {
    let mut changes = Changes::default();
    for (position, address, op) in nodes {
        let source = EditSource {
            position: *position,
            address,
        };
        let locate = |e| source.error(e);
        let (id, change) = if let NodeOp::ReplaceOrCreate(text) = op {
            let Address::ConfigPath(query) = address else {
                return Err(locate(invalid("Creation requires a path")));
            };
            match resolver.config_lookup(query).map_err(locate)? {
                Lookup::Hit(id) => (id, Change::Replace(text)),
                Lookup::Missing { parent, first } => {
                    let suffix = &query.path[first..];
                    let [PathToken::Key(key), ..] = suffix else {
                        return Err(locate(invalid("Creation requires a missing key")));
                    };
                    if changes.additions.is_empty() {
                        doc.check_creation_source().map_err(locate)?;
                    }
                    let (at, fragment) = doc
                        .create(parent, &query.path, first, text)
                        .map_err(locate)?;
                    let addition = Addition { source, suffix, at };
                    if let Some(other) = changes
                        .additions
                        .entry(parent)
                        .or_default()
                        .insert(key, addition)
                    {
                        return Err(conflict(other.source.position, *position, at));
                    }
                    writes.push(Write::literal(*position, at..at, fragment));
                    continue;
                }
            }
        } else {
            let id = resolver.index(address).map_err(locate)?;
            let change = match op {
                NodeOp::Replace(text) => Change::Replace(text),
                NodeOp::Delete => Change::Delete,
                NodeOp::Append(text) => Change::Append(text),
                _ => {
                    return Err(locate(invalid(
                        "Unsupported operation on a configuration entry",
                    )));
                }
            };
            (id, change)
        };
        if let Some((other, _)) = changes.entries.insert(id, (source, change)) {
            return Err(conflict(other.position, *position, 0));
        }
    }

    let entries = doc.entries;
    let parents = changes
        .entries
        .iter()
        .map(|(&id, (src, _))| (entries.settings[id].parent, src));
    let new_parents = changes
        .new_entries()
        .map(|(parent, addition)| (parent, &addition.source));
    for (parent, source) in parents.chain(new_parents) {
        for ancestor in std::iter::successors(parent, |&id| entries.settings[id].parent) {
            if let Some((other, Change::Delete | Change::Replace(_))) =
                changes.entries.get(&ancestor)
            {
                return Err(conflict(other.position, source.position, 0));
            }
        }
    }
    Ok(changes)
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
    let mut writes = Vec::new();
    let changes = bind(&doc, &resolver, &nodes, &mut writes)?;
    let mut payload_offsets = BTreeMap::new();
    for (&id, (source, change)) in &changes.entries {
        let pos = source.position;
        let locate = |e| source.error(e);
        if entries.settings[id].parent.is_none()
            && matches!(change, Change::Replace(_) | Change::Delete)
        {
            return Err(locate(invalid("A document root has no parent entry")));
        }
        let (range, replacement) = match change {
            Change::Replace(text) => {
                let (range, replacement) = doc.replace(id, text).map_err(locate)?;
                payload_offsets.insert((pos, range.start), 0);
                (range, replacement)
            }
            Change::Append(text) => {
                let item = doc.append(id, text).map_err(locate)?;
                if let Some(at) = item.comma {
                    writes.push(Write::literal(pos, at..at, ",".into()));
                }
                payload_offsets.insert((pos, item.at), item.value_start);
                (item.at..item.at, item.text)
            }
            Change::Delete => continue,
        };
        writes.push(Write::literal(pos, range, replacement));
    }
    delete::expand(&doc, &changes, &mut writes);
    order_writes(&mut writes)?;

    // Check only the format contributions. The caller merges raw writes on the same original.
    let mut parts = Contributions::default();
    let output = render_parts(
        text,
        writes
            .iter()
            .map(|w| (w.span.clone(), w.replacement.as_str(), w)),
        |write, span, removed| {
            if removed != write.replacement {
                parts.changed.push(ChangedPart {
                    write,
                    output: span.start..span.end,
                });
            }
            if let Some(&offset) = payload_offsets.get(&(write.position, write.span.start)) {
                parts
                    .payloads
                    .insert(write.position, span.start + offset..span.end);
            }
        },
    )?;
    validate::check(&doc, &changes, &output, &parts)?;
    Ok(writes
        .into_iter()
        .map(|w| ResolvedWrite::literal(w.position, w.span, Content::Edit(w.replacement)))
        .collect())
}
