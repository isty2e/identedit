use tree_sitter::{Node, Tree};

use identedit_common::Error as IdenteditError;
use identedit_common::provider::node_text;

use super::placement::{
    SiblingEntry, ends_with_blank_line, ends_with_line_ending, group_aware_insertion_offset,
    leading_comment_block_start, line_end_with_ending_after_offset, line_ending_literal,
    line_start_before_offset, previous_line_bounds, starts_with_line_ending,
};
use super::{decode_quoted_string, named_children};
use crate::config::path::PathToken;

pub fn parse_toml_value_fragment(fragment: &str) -> Result<toml::Value, IdenteditError> {
    let wrapped = format!("__identedit_tmp__ = {fragment}");
    let mut table: toml::Table =
        toml::from_str(&wrapped).map_err(|error| IdenteditError::InvalidRequest {
            message: format!("Config path set value is not valid TOML value text: {error}"),
        })?;
    let value =
        table
            .remove("__identedit_tmp__")
            .ok_or_else(|| IdenteditError::InvalidRequest {
                message: "Config path set value parsing produced no value".to_string(),
            })?;
    if !table.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: "Config path set value must be a single TOML value, not additional TOML items"
                .to_string(),
        });
    }
    Ok(value)
}

pub fn insert_toml_member(
    tree: &Tree,
    source_text: &str,
    table: Option<Node<'_>>,
    leaf_key: &str,
    parent_path: &[PathToken],
    raw_path: &str,
    new_text: &str,
) -> Result<String, IdenteditError> {
    let entry = format!("{} = {new_text}", toml_render_key_segment(leaf_key));

    let offset = if parent_path.is_empty() {
        toml_root_leaf_insertion_offset(tree.root_node(), source_text, leaf_key)
    } else if let Some(table) = table {
        toml_table_leaf_insertion_offset(table, source_text, leaf_key)
    } else {
        let block = toml_missing_table_block(
            parent_path,
            raw_path,
            &entry,
            line_ending_literal(source_text),
        )?;
        let insertion = find_toml_missing_table_insertion(
            tree.root_node(),
            source_text.as_bytes(),
            source_text,
            parent_path,
        );
        return insert_toml_table_block(source_text, insertion, &block);
    };

    insert_toml_entry_line(
        source_text,
        TomlInsertion {
            offset,
            preserve_following_separator: true,
        },
        &entry,
    )
}

pub fn toml_create_missing_leaf_and_parent<'a>(
    path_tokens: &'a [PathToken],
    raw_path: &str,
) -> Result<(&'a str, &'a [PathToken]), IdenteditError> {
    let Some((last, parent_path)) = path_tokens.split_last() else {
        return Err(IdenteditError::InvalidRequest {
            message: format!("Config path '{raw_path}' did not resolve to a TOML key"),
        });
    };

    if path_tokens
        .iter()
        .any(|token| matches!(token, PathToken::Index(_)))
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path create-missing for TOML comments supports only dotted key paths; array indexes are not auto-created for '{raw_path}'. Use a dedicated append operation if needed."
            ),
        });
    }

    let PathToken::Key(leaf_key) = last else {
        unreachable!("index tokens were rejected above");
    };
    Ok((leaf_key, parent_path))
}

pub(in crate::config) fn toml_missing_table_block(
    table_path: &[PathToken],
    raw_path: &str,
    entry: &str,
    line_ending: &str,
) -> Result<String, IdenteditError> {
    let table_header = toml_table_header_for_path(table_path, raw_path)?;
    Ok(format!("{table_header}{line_ending}{entry}"))
}

fn toml_table_header_for_path(
    table_path: &[PathToken],
    raw_path: &str,
) -> Result<String, IdenteditError> {
    if table_path.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: format!("Config path '{raw_path}' did not resolve to a TOML table path"),
        });
    }

    let mut segments = Vec::with_capacity(table_path.len());
    for token in table_path {
        let PathToken::Key(key) = token else {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Config path create-missing for TOML comments supports only dotted key paths; array indexes are not auto-created for '{raw_path}'. Use a dedicated append operation if needed."
                ),
            });
        };
        segments.push(toml_render_key_segment(key));
    }

    Ok(format!("[{}]", segments.join(".")))
}

pub(in crate::config) fn toml_render_key_segment(key: &str) -> String {
    if is_toml_bare_key(key) {
        key.to_string()
    } else {
        serde_json::to_string(key)
            .unwrap_or_else(|_| format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\"")))
    }
}

fn is_toml_bare_key(key: &str) -> bool {
    !key.is_empty()
        && key
            .bytes()
            .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_' || byte == b'-')
}

fn find_toml_missing_table_insertion(
    root: Node<'_>,
    source: &[u8],
    source_text: &str,
    table_path: &[PathToken],
) -> TomlInsertion {
    let mut nearest_prefix: Option<(usize, Node<'_>)> = None;
    let mut first_descendant: Option<Node<'_>> = None;

    for child in named_children(root) {
        if child.kind() != "table" && child.kind() != "table_array_element" {
            continue;
        }

        let prefix = toml_table_prefix(child, source);
        if child.kind() == "table"
            && prefix.len() < table_path.len()
            && path_tokens_start_with(table_path, &prefix)
        {
            if nearest_prefix
                .as_ref()
                .is_none_or(|(length, _)| prefix.len() > *length)
            {
                nearest_prefix = Some((prefix.len(), child));
            }
        } else if table_path.len() < prefix.len()
            && path_tokens_start_with(&prefix, table_path)
            && first_descendant
                .as_ref()
                .is_none_or(|current| child.start_byte() < current.start_byte())
        {
            first_descendant = Some(child);
        }
    }

    if let Some((_, table)) = nearest_prefix {
        return TomlInsertion {
            offset: move_offset_before_preceding_blank_lines(source_text, table.end_byte()),
            preserve_following_separator: true,
        };
    }

    if let Some(table) = first_descendant {
        return TomlInsertion {
            offset: move_offset_before_table_leading_comment_block(source_text, table.start_byte()),
            preserve_following_separator: true,
        };
    }

    TomlInsertion {
        offset: source_text.len(),
        preserve_following_separator: false,
    }
}

pub fn path_tokens_start_with(path: &[PathToken], prefix: &[PathToken]) -> bool {
    prefix.len() <= path.len() && path[..prefix.len()] == *prefix
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TomlInsertion {
    offset: usize,
    preserve_following_separator: bool,
}

fn toml_root_leaf_insertion_offset(root: Node<'_>, source_text: &str, leaf_key: &str) -> usize {
    let fallback = root_toml_insertion_offset(root, source_text);
    let Some(entries) = toml_root_sibling_entries(root, source_text) else {
        return fallback;
    };
    group_aware_insertion_offset(source_text, entries, fallback, leaf_key)
}

fn toml_table_leaf_insertion_offset(table: Node<'_>, source_text: &str, leaf_key: &str) -> usize {
    let fallback = move_offset_before_preceding_blank_lines(source_text, table.end_byte());
    let Some(entries) = toml_table_sibling_entries(table, source_text) else {
        return fallback;
    };
    group_aware_insertion_offset(source_text, entries, fallback, leaf_key)
}

fn toml_root_sibling_entries(root: Node<'_>, source_text: &str) -> Option<Vec<SiblingEntry>> {
    let source = source_text.as_bytes();
    let mut entries = Vec::new();
    for child in named_children(root) {
        match child.kind() {
            "pair" => entries.push(toml_sibling_entry(child, source_text, source)?),
            "table" | "table_array_element" => break,
            _ => {}
        }
    }
    Some(entries)
}

fn toml_table_sibling_entries(table: Node<'_>, source_text: &str) -> Option<Vec<SiblingEntry>> {
    let source = source_text.as_bytes();
    let mut entries = Vec::new();
    for child in named_children(table) {
        if child.kind() == "pair" {
            entries.push(toml_sibling_entry(child, source_text, source)?);
        }
    }
    Some(entries)
}

fn toml_sibling_entry(pair: Node<'_>, source_text: &str, source: &[u8]) -> Option<SiblingEntry> {
    let (key_segments, _) = toml_pair_key_and_value(pair, source)?;
    let [key] = key_segments.as_slice() else {
        return None;
    };
    let key_line_start = line_start_before_offset(source_text, pair.start_byte());
    Some(SiblingEntry {
        key: key.clone(),
        insertion_start: leading_comment_block_start(source_text, key_line_start, 0),
        end: line_end_with_ending_after_offset(source_text, pair.end_byte()),
    })
}

fn root_toml_insertion_offset(root: Node<'_>, source_text: &str) -> usize {
    let first_table_start = named_children(root)
        .into_iter()
        .filter(|child| child.kind() == "table" || child.kind() == "table_array_element")
        .map(|child| child.start_byte())
        .min()
        .unwrap_or(source_text.len());
    move_offset_before_preceding_blank_lines(source_text, first_table_start)
}

fn move_offset_before_preceding_blank_lines(source_text: &str, offset: usize) -> usize {
    let mut cursor = offset;
    loop {
        let Some((line_start, line_end)) = previous_line_bounds(source_text, cursor) else {
            return cursor;
        };
        if source_text[line_start..line_end].trim().is_empty() {
            cursor = line_start;
        } else {
            return cursor;
        }
    }
}

fn move_offset_before_table_leading_comment_block(source_text: &str, offset: usize) -> usize {
    let mut cursor = offset;
    let mut comment_start = offset;
    let mut saw_comment = false;

    while let Some((line_start, line_end)) = previous_line_bounds(source_text, cursor) {
        let line = &source_text[line_start..line_end];
        if line.trim_start().starts_with('#') {
            saw_comment = true;
            comment_start = line_start;
            cursor = line_start;
            continue;
        }
        break;
    }

    if saw_comment {
        let before_comment_block =
            move_offset_before_preceding_blank_lines(source_text, comment_start);
        if before_comment_block < comment_start
            && !source_text[..before_comment_block].trim().is_empty()
        {
            return before_comment_block;
        }
    }

    move_offset_before_preceding_blank_lines(source_text, offset)
}

fn insert_toml_entry_line(
    source_text: &str,
    insertion: TomlInsertion,
    entry: &str,
) -> Result<String, IdenteditError> {
    if insertion.offset > source_text.len() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Invalid TOML insertion offset {} for source length {}",
                insertion.offset,
                source_text.len()
            ),
        });
    }

    let line_ending = line_ending_literal(source_text);
    let before = &source_text[..insertion.offset];
    let after = &source_text[insertion.offset..];
    let needs_prefix = !before.is_empty() && !ends_with_line_ending(before);
    let needs_suffix = after.is_empty()
        || !starts_with_line_ending(after)
        || insertion.preserve_following_separator;

    let mut updated = source_text.to_string();
    let mut text = String::new();
    if needs_prefix {
        text.push_str(line_ending);
    }
    text.push_str(entry);
    if needs_suffix {
        text.push_str(line_ending);
    }
    updated.insert_str(insertion.offset, &text);
    Ok(updated)
}

fn insert_toml_table_block(
    source_text: &str,
    insertion: TomlInsertion,
    block: &str,
) -> Result<String, IdenteditError> {
    if insertion.offset > source_text.len() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Invalid TOML insertion offset {} for source length {}",
                insertion.offset,
                source_text.len()
            ),
        });
    }

    let line_ending = line_ending_literal(source_text);
    let before = &source_text[..insertion.offset];
    let after = &source_text[insertion.offset..];
    let needs_prefix = !before.is_empty() && !ends_with_line_ending(before);
    let needs_leading_separator = !before.trim().is_empty() && !ends_with_blank_line(before);
    let needs_suffix = after.is_empty()
        || !starts_with_line_ending(after)
        || insertion.preserve_following_separator;

    let mut updated = source_text.to_string();
    let mut text = String::new();
    if needs_prefix {
        text.push_str(line_ending);
    }
    if needs_leading_separator {
        text.push_str(line_ending);
    }
    text.push_str(block);
    if needs_suffix {
        text.push_str(line_ending);
    }
    if insertion.preserve_following_separator
        && !after.is_empty()
        && !starts_with_line_ending(after)
    {
        text.push_str(line_ending);
    }
    updated.insert_str(insertion.offset, &text);
    Ok(updated)
}

pub fn toml_table_prefix(table: Node<'_>, source: &[u8]) -> Vec<PathToken> {
    let mut prefix = Vec::new();
    for child in named_children(table) {
        if child.kind() == "pair" {
            break;
        }
        for segment in toml_key_segments(child, source) {
            prefix.push(PathToken::Key(segment));
        }
    }
    prefix
}

pub fn toml_pair_key_and_value<'a>(
    pair: Node<'a>,
    source: &[u8],
) -> Option<(Vec<String>, Node<'a>)> {
    let children = named_children(pair);
    if children.len() < 2 {
        return None;
    }

    let key_node = pair
        .child_by_field_name("key")
        .or_else(|| children.first().copied())?;
    let value_node = pair.child_by_field_name("value").or_else(|| {
        children
            .iter()
            .rev()
            .find(|node| node.kind() != "comment")
            .copied()
    })?;
    let key_segments = toml_key_segments(key_node, source);
    if key_segments.is_empty() {
        return None;
    }

    Some((key_segments, value_node))
}

fn toml_key_segments(key_node: Node<'_>, source: &[u8]) -> Vec<String> {
    match key_node.kind() {
        "bare_key" => node_text(key_node, source)
            .map(|value| value.trim().to_string())
            .filter(|value| !value.is_empty())
            .into_iter()
            .collect(),
        "quoted_key" => node_text(key_node, source)
            .map(|value| decode_toml_quoted_key(&value))
            .into_iter()
            .collect(),
        "dotted_key" => {
            let mut segments = Vec::new();
            for child in named_children(key_node) {
                segments.extend(toml_key_segments(child, source));
            }
            segments
        }
        _ => Vec::new(),
    }
}

fn decode_toml_quoted_key(raw: &str) -> String {
    if raw.starts_with('\'') && raw.ends_with('\'') && raw.len() >= 2 {
        raw[1..raw.len() - 1].to_string()
    } else {
        decode_toml_basic_string(raw).unwrap_or_else(|| decode_quoted_string(raw))
    }
}

fn decode_toml_basic_string(raw: &str) -> Option<String> {
    if !raw.starts_with('"') || !raw.ends_with('"') {
        return None;
    }

    let document = format!("key = {raw}");
    let value = toml::from_str::<toml::Value>(&document).ok()?;
    value.get("key")?.as_str().map(ToString::to_string)
}
