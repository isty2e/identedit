use std::ops::Range;

use crate::error::IdenteditError;
use crate::invalid;
use toml_write::{ToTomlKey, TomlKeyBuilder};
use tree_sitter::Node;

use super::confinement::only_line_padding;
use super::placement::{
    bom_len, ends_with_blank_line, line_end_with_ending_after_offset, line_ending_literal,
    line_start_before_offset,
};

pub fn toml_error(context: &str, error: &toml::de::Error) -> IdenteditError {
    match error.message().trim() {
        "" => invalid(context),
        reason => invalid(format!("{context}: {reason}")),
    }
}

pub fn parse_toml_value_fragment(fragment: &str) -> Result<(), IdenteditError> {
    let wrapped = format!("__identedit_tmp__ = {fragment}");
    let table: toml::Table =
        toml::from_str(&wrapped).map_err(|e| toml_error("Expected one complete TOML value", &e))?;
    if table.len() != 1 || !table.contains_key("__identedit_tmp__") {
        return Err(invalid("Expected one TOML value without additional items"));
    }
    Ok(())
}

pub fn comment_hides_text(output: &str, payload: &Range<usize>) -> bool {
    if only_line_padding(&output.as_bytes()[payload.end..]) {
        return false;
    }
    let text = &output[payload.clone()];
    let Some(hash) = text.rfind('#') else {
        return false;
    };
    if text[hash..].contains(['\r', '\n']) {
        return false;
    }

    // An earlier comment can hide this one in the combined tree. Only a `#` after
    // the supplied value can start or belong to a trailing comment.
    #[derive(serde::Deserialize)]
    struct Assignment {
        value: toml::Spanned<serde::de::IgnoredAny>,
    }
    const PREFIX: &str = "value = ";
    let wrapped = format!("{PREFIX}{text}");
    toml::from_str::<Assignment>(&wrapped).is_ok_and(|a| a.value.span().end <= PREFIX.len() + hash)
}

pub fn insert_toml_member(
    source: &str,
    table: Option<Node<'_>>,
    leaf: &str,
    parent_path: &[&str],
    value: &str,
    empty_document: bool,
) -> (usize, String) {
    let newline = line_ending_literal(source);
    let at = table.map_or(source.len(), |node| assignment_gap(source, node));
    let mut text = String::new();
    if at == source.len() && !source.is_empty() && !source.ends_with(['\r', '\n']) {
        text.push_str(newline);
    }
    if table.is_none() {
        if !empty_document && !ends_with_blank_line(source) {
            text.push_str(newline);
        }
        let segments = parent_path
            .iter()
            .map(|key| toml_render_key_segment(key))
            .collect::<Vec<_>>();
        text.push_str(&format!("[{}]{newline}", segments.join(".")));
    }
    text.push_str(&format!(
        "{} = {value}{newline}",
        toml_render_key_segment(leaf)
    ));
    (at, text)
}

fn assignment_gap(source: &str, section: Node<'_>) -> usize {
    let mut cursor = section.walk();
    if let Some(pair) = section
        .named_children(&mut cursor)
        .filter(|n| n.kind() == "pair")
        .last()
    {
        return line_end_with_ending_after_offset(source, pair.end_byte());
    }
    if section.kind() == "table" {
        return line_end_with_ending_after_offset(source, section.start_byte());
    }
    // A root key below the first header would belong to that table.
    section
        .named_children(&mut cursor)
        .find(|n| matches!(n.kind(), "table" | "table_array_element"))
        .map_or(source.len(), |header| {
            line_start_before_offset(source, header.start_byte()).max(bom_len(source))
        })
}

fn toml_render_key_segment(key: &str) -> String {
    let key = TomlKeyBuilder::new(key);
    key.as_unquoted()
        .unwrap_or_else(|| key.as_basic())
        .to_toml_key()
}
