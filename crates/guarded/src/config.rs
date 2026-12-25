use std::collections::BTreeMap;
use std::ops::Range;

use tree_sitter::Tree;

use super::compose::{ResolvedWrite, conflict, conflicting, order_writes};
use super::invalid;
use super::nodes::{Address, Catalog, Lookup};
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

fn setting_conflict(a: EditPosition, b: EditPosition) -> IdenteditError {
    conflicting(
        vec![a, b],
        "Configuration edits conflict; choose one final state for the setting and its descendants",
    )
}

#[derive(Default)]
struct Changes<'a> {
    entries: BTreeMap<usize, (EditSource<'a>, Change<'a>)>,
    // Children are appended on first use, even when the first request names a descendant.
    keys: Vec<NewKey<'a>>,
    children: BTreeMap<Key, Vec<usize>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Key {
    Original(Option<usize>), // None is a blank JSON document.
    New(usize),
}

struct NewKey<'a> {
    name: &'a str,
    source: EditSource<'a>,
    value: Option<&'a str>,
    original_parent: Option<usize>,
}

impl<'a> Changes<'a> {
    fn add_path(
        &mut self,
        by_name: &mut BTreeMap<(Key, &'a str), usize>,
        parent: Option<usize>,
        suffix: &'a [PathToken],
        source: EditSource<'a>,
        text: &'a str,
    ) -> Result<(), IdenteditError> {
        let mut owner = Key::Original(parent);
        for (i, segment) in suffix.iter().enumerate() {
            let PathToken::Key(name) = segment else {
                return Err(source.error(invalid(
                    "Creation can add only missing keys, not array indices",
                )));
            };
            let leaf = i + 1 == suffix.len();
            if let Some(&id) = by_name.get(&(owner, name.as_str())) {
                let key = &self.keys[id];
                if leaf || key.value.is_some() {
                    return Err(setting_conflict(key.source.position, source.position));
                }
                owner = Key::New(id);
            } else {
                let id = self.keys.len();
                by_name.insert((owner, name), id);
                self.children.entry(owner).or_default().push(id);
                self.keys.push(NewKey {
                    name,
                    source,
                    value: leaf.then_some(text),
                    original_parent: parent,
                });
                owner = Key::New(id);
            }
        }
        Ok(())
    }

    fn added(&self, parent: Key) -> &[usize] {
        self.children.get(&parent).map_or(&[], Vec::as_slice)
    }

    fn deleted(&self, id: usize) -> bool {
        matches!(self.entries.get(&id), Some((_, Change::Delete)))
    }
}

struct Creation {
    position: EditPosition,
    at: usize,
    text: String,
    payload: Range<usize>,
}

impl Creation {
    fn new(key: &NewKey<'_>, at: usize, mut prefix: String, value: &str) -> Self {
        let start = prefix.len();
        prefix.push_str(value);
        Self {
            position: key.source.position,
            at,
            payload: start..prefix.len(),
            text: prefix,
        }
    }
}

struct ChangedPart<'a> {
    write: &'a Write,
    output: Range<usize>,
}

#[derive(Default)]
struct Contributions<'a> {
    // Original gap and format order for new declarations at the same gap.
    placements: BTreeMap<EditPosition, (usize, usize)>,
    payloads: BTreeMap<EditPosition, Range<usize>>,
    changed: Vec<ChangedPart<'a>>,
}

#[derive(Clone, Copy)]
struct EditSource<'a> {
    position: EditPosition,
    address: &'a Address,
}

impl EditSource<'_> {
    fn error(&self, error: IdenteditError) -> IdenteditError {
        self.error_at(error, "")
    }

    fn error_at(&self, mut error: IdenteditError, path: &str) -> IdenteditError {
        if let Address::ConfigPath(query) = self.address
            && let IdenteditError::InvalidRequest { message }
            | IdenteditError::Common(identedit_common::Error::InvalidRequest { message }) =
                &mut error
        {
            *message = format!("Config path {query}: {message}");
        }
        error.with_origins([self.position.at(path)])
    }
}

enum Change<'a> {
    Replace(&'a str),
    Delete,
    Append(&'a str),
}

fn bind<'a>(
    doc: &Document<'_>,
    catalog: &Catalog<'_>,
    nodes: &'a [(EditPosition, Address, NodeOp)],
) -> Result<Changes<'a>, IdenteditError> {
    let mut changes = Changes::default();
    let mut by_name = BTreeMap::new();
    for (position, address, op) in nodes {
        let source = EditSource {
            position: *position,
            address,
        };
        let locate = |e| source.error(e);
        let lookup = |e| source.error_at(e, op.address_path());
        let (id, change) = if let NodeOp::ReplaceOrCreate(text) = op {
            let Address::ConfigPath(query) = address else {
                return Err(locate(invalid("Creation requires a path")));
            };
            match catalog.config_lookup(query).map_err(lookup)? {
                Lookup::Hit(id) => (id, Change::Replace(text)),
                Lookup::Missing { parent, first } => {
                    match doc.format {
                        ConfigFormat::Json if changes.keys.is_empty() => {
                            doc.check_json_source(parent).map_err(locate)?
                        }
                        ConfigFormat::Toml => {
                            doc.check_toml_parent(parent, &query.path).map_err(locate)?
                        }
                        ConfigFormat::Json => {}
                    }
                    changes.add_path(&mut by_name, parent, &query.path[first..], source, text)?;
                    continue;
                }
            }
        } else {
            let id = catalog.index(address).map_err(lookup)?;
            let change = match op {
                NodeOp::Replace(text) => Change::Replace(text),
                NodeOp::Delete => Change::Delete,
                NodeOp::Append(text) => Change::Append(text),
                _ => {
                    return Err(locate(invalid(
                        "Unsupported operation on a configuration entry; use replace, delete or append to a sequence",
                    )));
                }
            };
            (id, change)
        };
        if let Some((other, _)) = changes.entries.insert(id, (source, change)) {
            return Err(setting_conflict(other.position, *position));
        }
    }

    let entries = doc.entries;
    let parents = changes
        .entries
        .iter()
        .map(|(&id, (src, _))| (entries.settings[id].parent, src));
    let new_parents = changes
        .children
        .iter()
        .filter_map(|(parent, children)| match parent {
            Key::Original(id) => Some((*id, &changes.keys[children[0]].source)),
            Key::New(_) => None,
        });
    for (parent, source) in parents.chain(new_parents) {
        for ancestor in std::iter::successors(parent, |&id| entries.settings[id].parent) {
            if let Some((other, Change::Delete | Change::Replace(_))) =
                changes.entries.get(&ancestor)
            {
                return Err(setting_conflict(other.position, source.position));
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
    let entries = &catalog.occurrences;
    let doc = Document {
        text,
        entries,
        format,
        tree,
    };
    let mut writes = Vec::new();
    let changes = bind(&doc, catalog, &nodes)?;
    let mut payload_offsets = BTreeMap::new();
    for (&id, (source, change)) in &changes.entries {
        let pos = source.position;
        let locate = |e| source.error(e);
        if entries.settings[id].parent.is_none()
            && matches!(change, Change::Replace(_) | Change::Delete)
        {
            return Err(locate(invalid(
                "A document root has no parent entry; choose a child to replace or delete, or edit explicit lines",
            )));
        }
        let (range, replacement) = match change {
            Change::Replace(text) => {
                let (range, replacement) = doc.replace(id, text).map_err(locate)?;
                payload_offsets.insert((pos, range.start), 0..replacement.len());
                (range, replacement)
            }
            Change::Append(text) => {
                let item = doc.append(id, text).map_err(locate)?;
                if let Some(at) = item.comma {
                    writes.push(Write::literal(pos, at..at, ",".into()));
                }
                payload_offsets.insert((pos, item.at), item.value_start..item.text.len());
                (item.at..item.at, item.text)
            }
            Change::Delete => continue,
        };
        writes.push(Write::literal(pos, range, replacement));
    }
    delete::expand(&doc, &changes, &mut writes);
    order_writes(&mut writes)?;

    let mut parts = Contributions::default();
    if !changes.keys.is_empty() {
        let creations = match format {
            ConfigFormat::Json => layout::json::create(&doc, &changes)?,
            ConfigFormat::Toml => layout::toml::create(&doc, &changes, &writes)?,
        };
        // The format owns ties between creations. Compare each gap only with
        // the original replacements, deletions and exclusive append gaps.
        let existing = writes.len();
        for (index, item) in creations.into_iter().enumerate() {
            let at = item.at;
            let next = writes[..existing]
                .partition_point(|w| w.span.end < at || (w.span.end == at && !w.span.is_empty()));
            if let Some(w) = writes[..existing].get(next)
                && (w.span.start < at || w.span == (at..at))
            {
                return Err(conflict(w.position, item.position, at, w.is_gap()));
            }
            if format == ConfigFormat::Toml {
                parts.placements.insert(item.position, (at, index));
            }
            payload_offsets.insert((item.position, at), item.payload);
            writes.push(Write::literal(item.position, at..at, item.text));
        }
        writes.sort_by_key(|w| (w.span.start, w.span.end));
    }

    // Check only the format contributions. The caller merges raw writes on the same original.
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
            if let Some(offset) = payload_offsets.get(&(write.position, write.span.start)) {
                parts.payloads.insert(
                    write.position,
                    span.start + offset.start..span.start + offset.end,
                );
            }
        },
    )?;
    validate::check(&doc, &changes, &output, &parts)?;
    Ok(writes
        .into_iter()
        .map(|w| ResolvedWrite::literal(w.position, w.span, Content::Edit(w.replacement)))
        .collect())
}
