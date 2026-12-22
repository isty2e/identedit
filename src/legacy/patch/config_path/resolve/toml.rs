use std::collections::HashMap;

use tree_sitter::{Node, Tree};

use super::super::ConfigPathOperation;
use super::super::render::{append_requires_array_error, parse_toml_value_fragment};
use super::super::syntax::{PathToken, path_tokens_display};
use super::{
    ResolvedContainerEdit, adjusted_delete_span_for_container, named_children, span_from_node,
};
use crate::legacy::error::IdenteditError;
use crate::legacy::handle::Span;
use identedit_guarded::config::layout::toml::{
    insert_toml_member, path_tokens_start_with, toml_create_missing_leaf_and_parent,
    toml_pair_key_and_value, toml_table_prefix,
};
struct TomlCandidate<'tree> {
    path: Vec<PathToken>,
    container_path: Vec<PathToken>,
    container: Node<'tree>,
    value: Node<'tree>,
    delete_entry_span: Span,
}

pub(in crate::legacy::patch::config_path) fn resolve_toml_path<'tree>(
    tree: &'tree Tree,
    source: &[u8],
    path_tokens: &[PathToken],
    operation: &ConfigPathOperation,
    raw_path: &str,
) -> Result<ResolvedContainerEdit<'tree>, IdenteditError> {
    let root = tree.root_node();
    let mut candidates = Vec::new();
    collect_toml_candidates(root, source, &mut candidates);

    let matched = candidates
        .iter()
        .filter(|candidate| candidate.path == path_tokens)
        .collect::<Vec<_>>();

    let selected = match matched.as_slice() {
        [] => {
            return Err(IdenteditError::InvalidRequest {
                message: format!("Config path '{raw_path}' was not found in TOML document"),
            });
        }
        [single] => *single,
        many => {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Config path '{raw_path}' is ambiguous in TOML document ({})",
                    many.len()
                ),
            });
        }
    };

    let (container, replace_span) = match operation {
        ConfigPathOperation::Set { .. } => (selected.container, span_from_node(selected.value)),
        ConfigPathOperation::Append { .. } => {
            if selected.value.kind() != "array" {
                return Err(append_requires_array_error(raw_path, selected.value.kind()));
            }
            (selected.value, span_from_node(selected.value))
        }
        ConfigPathOperation::Delete => (
            selected.container,
            adjusted_delete_span_for_container(
                source,
                span_from_node(selected.container),
                selected.container.kind(),
                selected.delete_entry_span,
            ),
        ),
    };

    Ok(ResolvedContainerEdit {
        container,
        value: selected.value,
        replace_span,
    })
}

pub(in crate::legacy::patch::config_path) fn rewrite_toml_with_comment_preserving_create_missing(
    tree: &Tree,
    source_text: &str,
    path_tokens: &[PathToken],
    raw_path: &str,
    new_text: &str,
) -> Result<String, IdenteditError> {
    parse_toml_value_fragment(new_text)?;

    let (leaf_key, parent_path) = toml_create_missing_leaf_and_parent(path_tokens, raw_path)?;
    let table = find_toml_table_for_path(tree.root_node(), source_text.as_bytes(), parent_path);
    if !parent_path.is_empty() && table.is_none() {
        reject_toml_missing_table_conflict(
            tree.root_node(),
            source_text.as_bytes(),
            parent_path,
            raw_path,
        )?;
    }
    Ok(insert_toml_member(
        tree,
        source_text,
        table,
        leaf_key,
        parent_path,
        raw_path,
        new_text,
    )?)
}

fn collect_toml_candidates<'tree>(
    root: Node<'tree>,
    source: &[u8],
    out: &mut Vec<TomlCandidate<'tree>>,
) {
    let mut array_table_counts: HashMap<String, usize> = HashMap::new();
    for child in named_children(root) {
        match child.kind() {
            "pair" => collect_toml_pair_candidates(child, source, Vec::new(), root, out),
            "table" => {
                let prefix = toml_table_prefix(child, source);
                for pair in named_children(child) {
                    if pair.kind() == "pair" {
                        collect_toml_pair_candidates(pair, source, prefix.clone(), child, out);
                    }
                }
            }
            "table_array_element" => {
                let prefix = toml_table_prefix(child, source);
                let counter_key = path_tokens_display(&prefix);
                let index = array_table_counts
                    .entry(counter_key)
                    .and_modify(|value| *value += 1)
                    .or_insert(0);
                let mut indexed_prefix = prefix;
                indexed_prefix.push(PathToken::Index(*index));
                for pair in named_children(child) {
                    if pair.kind() == "pair" {
                        collect_toml_pair_candidates(
                            pair,
                            source,
                            indexed_prefix.clone(),
                            child,
                            out,
                        );
                    }
                }
            }
            _ => {}
        }
    }
}

fn find_toml_table_for_path<'a>(
    root: Node<'a>,
    source: &[u8],
    parent_path: &[PathToken],
) -> Option<Node<'a>> {
    named_children(root)
        .into_iter()
        .find(|child| child.kind() == "table" && toml_table_prefix(*child, source) == parent_path)
}

fn reject_toml_missing_table_conflict(
    root: Node<'_>,
    source: &[u8],
    table_path: &[PathToken],
    raw_path: &str,
) -> Result<(), IdenteditError> {
    let mut candidates = Vec::new();
    collect_toml_candidates(root, source, &mut candidates);

    for candidate in candidates {
        if candidate.path == table_path
            || path_tokens_start_with(table_path, &candidate.path)
            || (path_tokens_start_with(&candidate.path, table_path)
                && !path_tokens_start_with(&candidate.container_path, table_path))
        {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Config path create-missing for TOML comments cannot create table '{}' for '{raw_path}' because '{}' already resolves to a TOML value; use line mode for this rewrite",
                    path_tokens_display(table_path),
                    path_tokens_display(&candidate.path)
                ),
            });
        }
    }

    for child in named_children(root) {
        if child.kind() != "table_array_element" {
            continue;
        }
        let prefix = toml_table_prefix(child, source);
        if prefix == table_path || path_tokens_start_with(table_path, &prefix) {
            return Err(IdenteditError::InvalidRequest {
                message: format!(
                    "Config path create-missing for TOML comments cannot create standard table '{}' for '{raw_path}' because an array of tables '{}' already exists; use append or line mode instead",
                    path_tokens_display(table_path),
                    path_tokens_display(&prefix)
                ),
            });
        }
    }

    Ok(())
}

fn collect_toml_pair_candidates<'tree>(
    pair: Node<'tree>,
    source: &[u8],
    prefix: Vec<PathToken>,
    container: Node<'tree>,
    out: &mut Vec<TomlCandidate<'tree>>,
) {
    let Some((key_segments, value_node)) = toml_pair_key_and_value(pair, source) else {
        return;
    };

    let container_path = prefix.clone();
    let mut full_path = prefix;
    full_path.extend(key_segments.into_iter().map(PathToken::Key));

    out.push(TomlCandidate {
        path: full_path.clone(),
        container_path: container_path.clone(),
        container,
        value: value_node,
        delete_entry_span: span_from_node(pair),
    });

    collect_toml_nested_value_candidates(value_node, source, full_path, out);
}

fn collect_toml_nested_value_candidates<'tree>(
    value: Node<'tree>,
    source: &[u8],
    prefix: Vec<PathToken>,
    out: &mut Vec<TomlCandidate<'tree>>,
) {
    match value.kind() {
        "inline_table" => {
            for child in named_children(value) {
                if child.kind() == "pair" {
                    collect_toml_pair_candidates(child, source, prefix.clone(), value, out);
                }
            }
        }
        "array" => {
            let elements = named_children(value);
            for (index, element) in elements.into_iter().enumerate() {
                let mut indexed_path = prefix.clone();
                indexed_path.push(PathToken::Index(index));

                out.push(TomlCandidate {
                    path: indexed_path.clone(),
                    container_path: prefix.clone(),
                    container: value,
                    value: element,
                    delete_entry_span: span_from_node(element),
                });

                collect_toml_nested_value_candidates(element, source, indexed_path, out);
            }
        }
        _ => {}
    }
}
