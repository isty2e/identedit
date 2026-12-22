use identedit_common::Error as IdenteditError;
use identedit_common::Span;
use identedit_common::provider::node_text;
use tree_sitter::Node;

use super::placement::{
    SiblingEntry, ends_with_line_ending, group_aware_insertion_offset, leading_comment_block_start,
    line_end_after_offset, line_end_with_ending_after_offset, line_ending_literal,
    line_start_before_offset, previous_line_bounds, starts_with_line_ending,
};
use super::{decode_quoted_string, named_children};
use crate::config::path::PathToken;

pub struct ValueSlot {
    text: String,
    at: usize,
    pub indent: String,
    pub newline: &'static str,
    breaks: usize,
}

impl ValueSlot {
    pub fn insert(mut self, value: &str) -> String {
        self.text.insert_str(self.at, value);
        self.text
    }

    pub(in crate::config) fn render(
        self,
        text: &str,
        path: &str,
    ) -> Result<String, IdenteditError> {
        let value = render_value(text, &self.indent, path, self.newline, self.breaks)?;
        Ok(self.insert(&value))
    }
}

pub fn member_slot(
    source_text: &str,
    root_span: Span,
    parent_mapping: Node<'_>,
    create_tokens: &[PathToken],
    raw_path: &str,
) -> Result<ValueSlot, IdenteditError> {
    let leaf_key = yaml_create_missing_leaf_key(create_tokens, raw_path)?;
    let indent = " ".repeat(yaml_column(source_text, parent_mapping));
    let offset =
        yaml_create_missing_insertion_offset(source_text, parent_mapping, indent.len(), leaf_key);
    let newline = line_ending_literal(source_text);
    let mut root = source_text[root_span.start..root_span.end].to_owned();
    let first = parent_mapping.start_byte();
    let compact = offset < root_span.start
        || (offset < first
            && source_text[line_start_before_offset(source_text, first)..first].contains('-'));
    if compact {
        // Keep the dash and give the displaced key its own indented line.
        let (entry, leaf_indent) = key_prefix(create_tokens, &indent, raw_path, newline)?;
        let at = first - root_span.start;
        let key = &entry[indent.len()..];
        root.insert_str(at, &format!("{key}{newline}{indent}"));
        return Ok(ValueSlot {
            text: root,
            at: at + key.len(),
            indent: leaf_indent,
            newline,
            breaks: 1,
        });
    }
    let before =
        root.get(..offset - root_span.start)
            .ok_or_else(|| IdenteditError::InvalidRequest {
                message: format!(
                    "YAML insertion for '{raw_path}' falls outside the selected document"
                ),
            })?;
    let after = &source_text[offset..];
    let prefix = !before.is_empty() && !ends_with_line_ending(before);
    let suffix = !starts_with_line_ending(after)
        || (offset < root_span.end && ends_with_line_ending(before));
    let breaks = usize::from(suffix) + following_breaks(after);
    let (mut entry, indent) = key_prefix(create_tokens, &indent, raw_path, newline)?;
    if prefix {
        entry.insert_str(0, newline);
    }
    let at = offset - root_span.start + entry.len();
    if suffix {
        entry.push_str(newline);
    }
    root.insert_str(offset - root_span.start, &entry);
    Ok(ValueSlot {
        text: root,
        at,
        indent,
        newline,
        breaks,
    })
}

pub fn comment_only_slot(
    source_text: &str,
    path_tokens: &[PathToken],
    raw_path: &str,
    value: &str,
) -> Result<ValueSlot, IdenteditError> {
    parse_yaml_value_fragment(value)?;
    if path_tokens
        .iter()
        .any(|token| matches!(token, PathToken::Index(_)))
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path create-missing for YAML comments supports only dotted key paths; array indexes are not auto-created for '{raw_path}'. Use a dedicated append operation if needed."
            ),
        });
    }

    let line_ending = line_ending_literal(source_text);
    let (entry, indent) = key_prefix(path_tokens, "", raw_path, line_ending)?;
    let mut insertion = String::new();
    if !source_text.is_empty() && !ends_with_line_ending(source_text) {
        insertion.push_str(line_ending);
    }
    insertion.push_str(&entry);
    let at = insertion.len();
    insertion.push_str(line_ending);
    Ok(ValueSlot {
        text: insertion,
        at,
        indent,
        newline: line_ending,
        breaks: 1,
    })
}

pub(super) fn yaml_set_value_replace_span(
    source_text: &str,
    replace_span: Span,
    replacement: &str,
    raw_path: &str,
) -> Result<Span, IdenteditError> {
    if !replacement.contains('\n') && !replacement.contains('\r') {
        return Ok(replace_span);
    }

    let line_end = line_end_after_offset(source_text, replace_span.end);
    let trailing = &source_text[replace_span.end..line_end];
    if !trailing.trim().is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' cannot replace a YAML value with a block scalar while trailing content remains on the same line; use line mode to rewrite the full line"
            ),
        });
    }

    Ok(Span {
        start: replace_span.start,
        end: line_end,
    })
}

pub fn reject_yaml_implicit_null_single_line_value(
    text: &str,
    raw_path: &str,
) -> Result<(), IdenteditError> {
    let trimmed = text.trim();
    if trimmed.is_empty() || trimmed.starts_with('#') {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' YAML set value must be an explicit YAML value; quote empty or comment-like strings"
            ),
        });
    }

    Ok(())
}

pub fn yaml_single_line_value_with_trailing_line_endings(text: &str) -> Option<&str> {
    let trimmed = text
        .strip_suffix("\r\n")
        .or_else(|| text.strip_suffix('\n'))
        .or_else(|| text.strip_suffix('\r'))?;
    if trimmed.contains('\n') || trimmed.contains('\r') {
        return None;
    }
    if matches!(
        trimmed.trim_end_matches(' ').chars().next(),
        Some('|' | '>')
    ) {
        return None;
    }
    Some(trimmed)
}

pub fn parse_yaml_value_fragment(fragment: &str) -> Result<serde_yaml::Value, IdenteditError> {
    serde_yaml::from_str(fragment).map_err(|error| IdenteditError::InvalidRequest {
        message: format!("Config path set value is not valid YAML value text: {error}"),
    })
}

fn key_prefix(
    create_tokens: &[PathToken],
    base_indent: &str,
    raw_path: &str,
    line_ending: &str,
) -> Result<(String, String), IdenteditError> {
    let mut entry = String::new();
    let mut indent = base_indent.to_owned();
    for (index, token) in create_tokens.iter().enumerate() {
        let PathToken::Key(key) = token else {
            unreachable!("index tokens were rejected before YAML entry rendering");
        };
        entry.push_str(&indent);
        entry.push_str(&yaml_render_key_segment(key));
        entry.push(':');
        if index + 1 == create_tokens.len() {
            entry.push(' ');
            return Ok((entry, indent));
        }
        entry.push_str(line_ending);
        indent.push_str("  ");
    }
    Err(IdenteditError::InvalidRequest {
        message: format!("Config path '{raw_path}' was not found in YAML document"),
    })
}

fn yaml_create_missing_leaf_key<'a>(
    create_tokens: &'a [PathToken],
    raw_path: &str,
) -> Result<&'a str, IdenteditError> {
    let Some(PathToken::Key(key)) = create_tokens.last() else {
        return Err(IdenteditError::InvalidRequest {
            message: format!("Config path '{raw_path}' did not resolve to a YAML key"),
        });
    };
    Ok(key)
}

pub(in crate::config) fn yaml_render_key_segment(key: &str) -> String {
    if is_yaml_plain_key_safe(key) {
        key.to_string()
    } else {
        serde_json::to_string(key)
            .unwrap_or_else(|_| format!("\"{}\"", key.replace('\\', "\\\\").replace('"', "\\\"")))
    }
}

fn is_yaml_plain_key_safe(key: &str) -> bool {
    if key.is_empty() || key.trim() != key {
        return false;
    }
    if key == "<<" {
        return false;
    }

    let mut chars = key.chars();
    if let Some(first) = chars.next()
        && (first.is_ascii_digit()
            || matches!(
                first,
                '-' | '?'
                    | ':'
                    | '{'
                    | '}'
                    | '['
                    | ']'
                    | ','
                    | '&'
                    | '*'
                    | '#'
                    | '!'
                    | '|'
                    | '>'
                    | '\''
                    | '"'
                    | '%'
                    | '@'
                    | '`'
            ))
    {
        return false;
    }

    !key.chars()
        .any(|character| character.is_control() || character == '\t')
        && !key.contains(": ")
        && !key.contains(" #")
        && plain_yaml_scalar_round_trips_as_string(key)
}

fn plain_yaml_scalar_round_trips_as_string(key: &str) -> bool {
    matches!(
        serde_yaml::from_str::<serde_yaml::Value>(key),
        Ok(serde_yaml::Value::String(value)) if value == key
    )
}

pub(in crate::config) fn following_breaks(mut tail: &str) -> usize {
    let mut count = 0;
    loop {
        tail = tail.trim_start_matches([' ', '\t']);
        let Some(rest) = tail
            .strip_prefix("\r\n")
            .or_else(|| tail.strip_prefix(['\r', '\n']))
        else {
            return count;
        };
        count += 1;
        tail = rest;
    }
}

pub(in crate::config) fn render_value(
    text: &str,
    indent: &str,
    raw_path: &str,
    newline: &str,
    breaks: usize,
) -> Result<String, IdenteditError> {
    if !text.contains(['\n', '\r']) && !text.starts_with(['|', '>']) {
        reject_yaml_implicit_null_single_line_value(text, raw_path)?;
        return Ok(text.to_owned());
    }
    let normalized = normalize_yaml_fragment_line_endings(text);
    let (header, body) = normalized.split_once('\n').unwrap_or((&normalized, ""));
    let header = yaml_block_scalar_header(header).map_err(|reason| match reason {
        BlockHeaderError::NotBlockScalar => yaml_multiline_value_policy_error(raw_path),
        BlockHeaderError::ExplicitIndent(style) => IdenteditError::InvalidRequest {
            message: format!("YAML value for '{raw_path}' has an explicit indentation indicator; use {style}, {style}- or {style}+ without a number"),
        },
    })?;
    let mut lines = yaml_block_scalar_body_lines(body);
    let mut rendered = header.to_owned();
    // The header line is not part of an empty scalar's value. Strip and clip
    // can absorb spare breaks; keep must account for each one at the site.
    let decoded = parse_yaml_value_fragment(text)?;
    let Some(scalar) = decoded.as_str() else {
        return Err(yaml_multiline_value_policy_error(raw_path));
    };
    let content = scalar.trim_end_matches('\n');
    let wanted = scalar.len() - content.len();
    rendered.truncate(1);
    match wanted {
        0 => rendered.push('-'),
        1 if !content.is_empty() => (),
        _ => rendered.push('+'),
    }
    // Spaces beyond the scalar's indentation are content even on an
    // otherwise blank line.
    let cut = lines
        .iter()
        .find(|line| !line.trim_matches(' ').is_empty())
        .map_or(usize::MAX, |line| {
            line.len() - line.trim_start_matches(' ').len()
        });
    while lines
        .last()
        .is_some_and(|s| s.len() <= cut && s.trim_matches(' ').is_empty())
    {
        lines.pop();
    }
    let extra = (wanted + usize::from(lines.is_empty())).saturating_sub(breaks);
    let strip_indent = yaml_block_scalar_body_indent(&lines)
        .ok_or_else(|| yaml_block_scalar_indent_error(raw_path))?;
    for line in lines {
        rendered.push_str(newline);
        if line.is_empty() {
            continue;
        }
        rendered.push_str(indent);
        rendered.push_str("  ");
        rendered.push_str(&line[strip_indent..]);
    }
    rendered.push_str(&newline.repeat(extra));
    Ok(rendered)
}

pub fn normalize_yaml_fragment_line_endings(text: &str) -> String {
    text.replace("\r\n", "\n").replace('\r', "\n")
}

#[derive(Debug)]
pub enum BlockHeaderError {
    NotBlockScalar,
    ExplicitIndent(char),
}

pub fn yaml_block_scalar_header(header_line: &str) -> Result<&str, BlockHeaderError> {
    let header = header_line.trim_end_matches(' ');
    let mut chars = header.chars();
    let Some(style @ ('|' | '>')) = chars.next() else {
        return Err(BlockHeaderError::NotBlockScalar);
    };
    let suffix = chars.as_str();
    if matches!(suffix, "" | "-" | "+") {
        return Ok(header);
    }
    if suffix.chars().any(|c| c.is_ascii_digit()) {
        return Err(BlockHeaderError::ExplicitIndent(style));
    }
    Err(BlockHeaderError::NotBlockScalar)
}

pub fn yaml_block_scalar_body_lines(body_text: &str) -> Vec<&str> {
    let mut lines = body_text.split('\n').collect::<Vec<_>>();
    if body_text.ends_with('\n') {
        lines.pop();
    }
    lines
}

pub fn yaml_block_scalar_body_indent(lines: &[&str]) -> Option<usize> {
    let indent = lines
        .iter()
        .filter(|line| !line.is_empty())
        .map(|line| line.bytes().take_while(|byte| *byte == b' ').count())
        .min();
    match indent {
        Some(0) => None,
        value => Some(value.unwrap_or(0)),
    }
}

fn yaml_multiline_value_policy_error(raw_path: &str) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: format!(
            "Multiline YAML values for '{raw_path}' require a block scalar (|, |-, |+, >, >-, or >+)"
        ),
    }
}

pub fn reject_yaml_non_ascii_line_separators(
    text: &str,
    raw_path: &str,
) -> Result<(), IdenteditError> {
    if text.contains('\0') {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' YAML set value must not contain raw NUL characters"
            ),
        });
    }
    if text.contains('\u{2028}') || text.contains('\u{2029}') {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' YAML set value must not contain raw Unicode line separator characters; use an escaped quoted scalar if the character is intentional"
            ),
        });
    }
    Ok(())
}

fn yaml_block_scalar_indent_error(raw_path: &str) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: format!("Indent every nonempty line of the YAML block scalar for '{raw_path}'"),
    }
}

pub(in crate::config) fn yaml_column(source: &str, node: Node<'_>) -> usize {
    let start = node.start_byte();
    let prefix = &source[line_start_before_offset(source, start)..start];
    prefix.strip_prefix('\u{feff}').unwrap_or(prefix).len()
}

fn yaml_create_missing_insertion_offset(
    source_text: &str,
    parent_mapping: Node<'_>,
    child_indent_len: usize,
    leaf_key: &str,
) -> usize {
    let fallback = yaml_create_missing_fallback_insertion_offset(
        source_text,
        parent_mapping.end_byte(),
        child_indent_len,
    );
    let Some(entries) = yaml_sibling_entries(source_text, parent_mapping, child_indent_len) else {
        return fallback;
    };
    group_aware_insertion_offset(source_text, entries, fallback, leaf_key)
}

fn yaml_create_missing_fallback_insertion_offset(
    source_text: &str,
    initial_offset: usize,
    child_indent_len: usize,
) -> usize {
    let mut cursor = initial_offset.min(source_text.len());
    let mut insertion_offset = cursor;
    while let Some((line_start, line_end)) = previous_line_bounds(source_text, cursor) {
        let line = &source_text[line_start..line_end];
        let trimmed = line.trim_start_matches(' ');
        if line.trim().is_empty()
            || (line.len() - trimmed.len() < child_indent_len && trimmed.starts_with('#'))
        {
            insertion_offset = line_start;
            cursor = line_start;
            continue;
        }
        break;
    }
    insertion_offset
}

fn yaml_sibling_entries(
    source_text: &str,
    mapping: Node<'_>,
    child_indent_len: usize,
) -> Option<Vec<SiblingEntry>> {
    let source = source_text.as_bytes();
    let mut entries = Vec::new();
    for pair in named_children(mapping) {
        if pair.kind() != "block_mapping_pair" {
            continue;
        }
        let key_node = pair.child_by_field_name("key")?;
        let key = yaml_key_text(key_node, source)?;
        let key_line_start = line_start_before_offset(source_text, pair.start_byte());
        entries.push(SiblingEntry {
            key,
            insertion_start: leading_comment_block_start(
                source_text,
                key_line_start,
                child_indent_len,
            ),
            end: line_end_with_ending_after_offset(source_text, pair.end_byte())
                .min(mapping.end_byte()),
        });
    }
    Some(entries)
}

pub fn yaml_unwrap_node(mut node: Node<'_>) -> Option<Node<'_>> {
    loop {
        match node.kind() {
            "block_node" | "flow_node" | "block_sequence_item" => {
                node = first_yaml_content_child(node)?;
            }
            _ => return Some(node),
        }
    }
}

fn first_yaml_content_child(node: Node<'_>) -> Option<Node<'_>> {
    for index in 0..node.named_child_count() {
        let child = node.named_child(index as u32)?;
        if matches!(child.kind(), "anchor" | "tag") {
            continue;
        }
        return Some(child);
    }
    None
}

pub fn yaml_key_text(key_node: Node<'_>, source: &[u8]) -> Option<String> {
    let node = yaml_unwrap_node(key_node)?;
    let raw = node_text(node, source)?;
    Some(match node.kind() {
        "double_quote_scalar" => decode_quoted_string(&raw),
        "single_quote_scalar" => raw
            .strip_prefix('\'')
            .and_then(|value| value.strip_suffix('\''))
            .map(|value| value.replace("''", "'"))
            .unwrap_or(raw),
        _ => raw.trim().to_string(),
    })
}
