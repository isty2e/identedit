use std::collections::BTreeMap;
use std::ops::Range;

use tree_sitter::Node;

use super::layout::is_comma_delimited_container;
use super::layout::placement::{
    comment_at, line_end_after_offset, line_end_with_ending_after_offset, line_start_before_offset,
};
use super::settings::trailing_comment;
use super::{Change, Changes, Document, EditPosition, Write};
use crate::structure::Definition;

pub(super) fn expand(doc: &Document<'_>, changes: &Changes, writes: &mut Vec<Write>) {
    let entries = doc.entries;
    let mut groups = BTreeMap::new();
    let mut removals = Vec::new();
    for (&id, (source, change)) in &changes.entries {
        let Change::Delete = change else { continue };
        let pos = source.position;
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
                let (_, _, deleted) = groups.entry(list.start_byte()).or_insert_with(|| {
                    let parent = entries.settings[index].parent;
                    let grows = list.kind() == "object"
                        && changes.children.contains_key(&super::Key::Original(parent));
                    (list, grows, BTreeMap::new())
                });
                deleted.insert(node.start_byte(), pos);
                continue;
            }
            for part in &entries.nodes[index].spans {
                let start = line_start_before_offset(doc.text, part.start);
                let range = if doc.text[start..part.start].trim_ascii().is_empty() {
                    start..line_end_with_ending_after_offset(doc.text, part.end)
                } else {
                    part.start..line_end_after_offset(doc.text, part.end)
                };
                removals.push(Write::literal(pos, range, String::new()));
            }
        }
    }
    for (_, (list, grows, deleted)) in groups {
        delimited(doc.text, list, grows, &deleted, &mut removals);
    }
    for removal in removals {
        keep_comments(doc, removal, writes);
    }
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
            && let Some(comment) = comment_at(doc.tree.root_node(), at)
            && doc.text[comment.end_byte()..line_end_after_offset(doc.text, comment.end_byte())]
                .trim()
                .is_empty()
        {
            let stop =
                if line_start_before_offset(doc.text, removal.span.start) == removal.span.start {
                    next
                } else {
                    line
                };
            if removal.span.start < stop {
                writes.push(Write::literal(
                    removal.position,
                    removal.span.start..stop,
                    String::new(),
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
    grows: bool,
    deleted: &BTreeMap<usize, EditPosition>,
    writes: &mut Vec<Write>,
) {
    let mut entries: Vec<(Range<usize>, Option<Range<usize>>)> = Vec::new();
    for token in list.children(&mut list.walk()) {
        if token.kind() == "," {
            if let Some((_, comma)) = entries.last_mut() {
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

    // A new member takes the place of a deleted suffix and needs its left comma.
    let last_survivor = entries
        .iter()
        .rposition(|(span, _)| !deleted.contains_key(&span.start));
    let trailing = entries.last().is_some_and(|(_, comma)| comma.is_some());
    for (i, (span, right)) in entries.iter().enumerate() {
        let Some(&pos) = deleted.get(&span.start) else {
            continue;
        };
        let comma = if !grows && !trailing && last_survivor.is_some_and(|last| i > last) {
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
