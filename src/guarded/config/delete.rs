use std::collections::BTreeMap;
use std::ops::Range;

use tree_sitter::Node;

use super::{Change, Changes, Document, EditPosition, Write};
use crate::patch::config_path::settings::{
    is_comma_delimited_container, line_end_after_offset, line_end_with_ending_after_offset,
    line_start_before_offset, trailing_comment,
};
use crate::provider::structure::Definition;

pub(super) fn expand(doc: &Document<'_>, changes: &Changes, writes: &mut Vec<Write>) {
    let entries = doc.entries;
    let mut groups = BTreeMap::new();
    let mut removals = Vec::new();
    for (&target, (pos, change)) in changes {
        let (Some(id), Change::Delete) = (target, change) else {
            continue;
        };
        let parent = entries.settings[id].parent.unwrap();
        if let Some((span, empty)) = empty_collection(doc, changes, parent, id) {
            removals.push(Write::literal(*pos, span, empty));
            continue;
        }
        let mut pending = vec![id];
        while let Some(index) = pending.pop() {
            let def = entries.settings[index].definition;
            if matches!(def, Definition::Implicit)
                && entries
                    .ancestors(index)
                    .any(|a| entries.settings[a].definition.value().is_some())
            {
                // Dotted prefixes in inline tables own pairs in a single physical list.
                pending.extend(entries.children(index));
                continue;
            }
            if let Definition::Entry { node, .. } = def
                && let Some(list) = node
                    .parent()
                    .filter(|p| is_comma_delimited_container(p.kind()))
            {
                let (_, deleted) = groups
                    .entry(list.start_byte())
                    .or_insert_with(|| (list, BTreeMap::new()));
                deleted.insert(node.start_byte(), *pos);
                continue;
            }
            for part in &entries.nodes[index].spans {
                let start = line_start_before_offset(doc.text, part.start);
                let end = if doc.format == super::ConfigFormat::Yaml {
                    entries.entry_end(index, doc.text)
                } else {
                    part.end
                };
                let range = if doc.text[start..part.start].trim_ascii().is_empty() {
                    start..line_end_with_ending_after_offset(doc.text, end)
                } else {
                    // Keep the dash of an enclosing compact sequence and the next line's indent.
                    part.start..line_end_after_offset(doc.text, end)
                };
                removals.push(Write::literal(*pos, range, String::new()));
            }
        }
    }
    for (_, (list, deleted)) in groups {
        delimited(doc.text, list, &deleted, &mut removals);
    }
    for removal in removals {
        keep_comments(doc, removal, writes);
    }
}

fn empty_collection(
    doc: &Document<'_>,
    changes: &Changes,
    parent: usize,
    id: usize,
) -> Option<(Range<usize>, String)> {
    let container = doc.entries.settings[parent].definition.value()?;
    let empty = match container.kind() {
        "block_mapping" | "flow_pair" => "{}",
        "block_sequence" => "[]",
        _ => return None,
    };
    let siblings = doc.entries.children(parent);
    (siblings.first() == Some(&id)
        && !matches!(changes.get(&Some(parent)), Some((_, Change::Append(_))))
        && siblings
            .iter()
            .all(|child| matches!(changes.get(&Some(*child)), Some((_, Change::Delete)))))
    .then(|| {
        let start = doc.entries.nodes[id].spans[0].start;
        let mut end = doc.entries.entry_end(id, doc.text);
        if container.kind() != "flow_pair" {
            end = line_end_after_offset(doc.text, end);
        }
        (start..end, doc.indent_value(parent, empty.into()))
    })
}

// A standalone comment in a deleted multiline entry still belongs to the file.
// Consult syntax so that a line starting with '#' in a string remains payload.
fn keep_comments(doc: &Document<'_>, mut removal: Write, writes: &mut Vec<Write>) {
    if !doc.text[removal.span.clone()].contains(['\n', '\r']) {
        writes.push(removal);
        return;
    }
    let mut start = removal.span.start;
    let end = removal.span.end;
    while start < end {
        let line = line_end_after_offset(doc.text, start);
        let next = line_end_with_ending_after_offset(doc.text, line);
        if next >= end {
            break;
        }
        let body = doc.text[next..end].trim_start_matches([' ', '\t']);
        let at = end - body.len();
        if body.starts_with(['#', '/'])
            && let Some(comment) = doc.tree.root_node().descendant_for_byte_range(at, at + 1)
            && comment.kind() == "comment"
            && comment.start_byte() == at
            && doc.text[comment.end_byte()..line_end_after_offset(doc.text, comment.end_byte())]
                .trim()
                .is_empty()
        {
            let stop = if removal.replacement.is_empty()
                && line_start_before_offset(doc.text, removal.span.start) == removal.span.start
            {
                next
            } else {
                line
            };
            if removal.span.start < stop {
                writes.push(Write::literal(
                    removal.position,
                    removal.span.start..stop,
                    std::mem::take(&mut removal.replacement),
                ));
            }
            removal.span.start =
                line_end_with_ending_after_offset(doc.text, comment.end_byte()).min(end);
        }
        start = next;
    }
    if !removal.span.is_empty() {
        writes.push(removal);
    }
}

fn delimited(
    text: &str,
    list: Node<'_>,
    deleted: &BTreeMap<usize, EditPosition>,
    writes: &mut Vec<Write>,
) {
    let mut entries: Vec<(Range<usize>, Option<Range<usize>>)> = Vec::new();
    for token in list.children(&mut list.walk()) {
        if token.kind() == "," {
            if let Some((_, comma)) = entries.last_mut() {
                // YAML requires separation before '#', even after removing a neighbor.
                let end = if trailing_comment(token).is_some() {
                    token.end_byte()
                } else {
                    text.len()
                        - text[token.end_byte()..]
                            .trim_start_matches([' ', '\t'])
                            .len()
                };
                *comma = Some(token.start_byte()..end);
            }
        } else if token.is_named() && !token.is_extra() && token.kind() != "comment" {
            entries.push((token.byte_range(), None));
        }
    }

    // Only a suffix after a survivor, without a trailing comma, takes commas on the left.
    let last_survivor = entries
        .iter()
        .rposition(|(span, _)| !deleted.contains_key(&span.start));
    let trailing = entries.last().is_some_and(|(_, comma)| comma.is_some());
    for (i, (span, right)) in entries.iter().enumerate() {
        let Some(&pos) = deleted.get(&span.start) else {
            continue;
        };
        let comma = if !trailing && last_survivor.is_some_and(|last| i > last) {
            &entries[i - 1].1
        } else {
            right
        };
        let mut range = span.clone();
        if let Some(comma) = comma {
            if comma.start == range.end {
                range.end = comma.end;
            } else if comma.end == range.start {
                range.start = comma.start;
            } else {
                writes.push(Write::literal(pos, comma.clone(), String::new()));
            }
        }
        writes.push(Write::literal(pos, range, String::new()));
    }
}
