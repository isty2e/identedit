use tree_sitter::{Node, Tree};

use crate::legacy::error::IdenteditError;
use crate::legacy::handle::Span;

use super::super::ConfigPathOperation;
use super::super::render::{append_requires_array_error, array_index_out_of_bounds_error};
use super::super::safety::validate_yaml_create_missing_reference_safety;
use super::super::syntax::{PathToken, expected_path_container_error, token_display};
use super::{
    ResolvedContainerEdit, adjusted_delete_span_for_container, first_non_comment_named_child,
    named_children, span_from_node, unique_match,
};
use identedit_guarded::config::layout::placement::{line_ending_literal, line_start_before_offset};
use identedit_guarded::config::layout::yaml::{
    BlockHeaderError, ValueSlot, comment_only_slot, member_slot,
    normalize_yaml_fragment_line_endings, parse_yaml_value_fragment,
    reject_yaml_non_ascii_line_separators, yaml_block_scalar_body_indent,
    yaml_block_scalar_body_lines, yaml_block_scalar_header, yaml_key_text, yaml_unwrap_node,
};
pub(in crate::legacy::patch::config_path) use identedit_guarded::config::layout::yaml::{
    reject_yaml_implicit_null_single_line_value, yaml_single_line_value_with_trailing_line_endings,
};

pub(in crate::legacy::patch::config_path) fn resolve_yaml_path<'tree>(
    tree: &'tree Tree,
    source: &[u8],
    path_tokens: &[PathToken],
    operation: &ConfigPathOperation,
    raw_path: &str,
    document_index: Option<usize>,
) -> Result<ResolvedContainerEdit<'tree>, IdenteditError> {
    if let Some(index) = document_index {
        let root = yaml_document_root_value_at(tree.root_node(), index)?;
        return resolve_yaml_path_from_root(root, source, path_tokens, operation, raw_path);
    }

    let mut matches = Vec::new();
    let mut first_error = None;
    for root in yaml_document_root_values(tree.root_node()) {
        match resolve_yaml_path_from_root(root, source, path_tokens, operation, raw_path) {
            Ok(resolved) => matches.push(resolved),
            Err(error) => {
                first_error.get_or_insert(error);
            }
        };
    }

    match matches.as_slice() {
        [single] => Ok(single.clone()),
        [] => Err(
            first_error.unwrap_or_else(|| IdenteditError::InvalidRequest {
                message: "YAML document has no root value".to_string(),
            }),
        ),
        _ => Err(IdenteditError::InvalidRequest {
            message: format!("Config path '{raw_path}' is ambiguous across YAML documents"),
        }),
    }
}

fn resolve_yaml_path_from_root<'tree>(
    mut current: Node<'tree>,
    source: &[u8],
    path_tokens: &[PathToken],
    operation: &ConfigPathOperation,
    raw_path: &str,
) -> Result<ResolvedContainerEdit<'tree>, IdenteditError> {
    for (index, token) in path_tokens.iter().enumerate() {
        let last = index + 1 == path_tokens.len();
        match token {
            PathToken::Key(expected_key) => {
                let pair_kind = match current.kind() {
                    "block_mapping" => "block_mapping_pair",
                    "flow_mapping" => "flow_pair",
                    _ => {
                        return Err(expected_path_container_error(
                            raw_path,
                            token,
                            current.kind(),
                        ));
                    }
                };

                let mut matches = Vec::new();
                for pair in named_children(current) {
                    if pair.kind() != pair_kind {
                        continue;
                    }
                    let Some(key_node) = pair.child_by_field_name("key") else {
                        continue;
                    };
                    let Some(key_text) = yaml_key_text(key_node, source) else {
                        continue;
                    };
                    if key_text == *expected_key {
                        matches.push(pair);
                    }
                }

                let matched_pair = unique_match(raw_path, token, matches)?;
                let value_node = matched_pair
                    .child_by_field_name("value")
                    .and_then(yaml_unwrap_node)
                    .ok_or_else(|| IdenteditError::InvalidRequest {
                        message: format!(
                            "Config path '{raw_path}' matched key '{expected_key}' without a value node"
                        ),
                    })?;

                if last {
                    return Ok(match operation {
                        ConfigPathOperation::Set { .. } => ResolvedContainerEdit {
                            container: current,
                            value: value_node,
                            replace_span: span_from_node(value_node),
                        },
                        ConfigPathOperation::Append { .. } => {
                            if value_node.kind() != "block_sequence"
                                && value_node.kind() != "flow_sequence"
                            {
                                return Err(append_requires_array_error(
                                    raw_path,
                                    value_node.kind(),
                                ));
                            }
                            ResolvedContainerEdit {
                                container: value_node,
                                value: value_node,
                                replace_span: span_from_node(value_node),
                            }
                        }
                        ConfigPathOperation::Delete => ResolvedContainerEdit {
                            container: current,
                            value: value_node,
                            replace_span: adjusted_delete_span_for_container(
                                source,
                                span_from_node(current),
                                current.kind(),
                                span_from_node(matched_pair),
                            ),
                        },
                    });
                }

                current = value_node;
            }
            PathToken::Index(expected_index) => match current.kind() {
                "block_sequence" => {
                    let items = named_children(current);
                    let item = items.get(*expected_index).ok_or_else(|| {
                        array_index_out_of_bounds_error(raw_path, *expected_index, items.len())
                    })?;
                    let value_node = yaml_unwrap_node(*item).ok_or_else(|| IdenteditError::InvalidRequest {
                        message: format!(
                            "Config path '{raw_path}' index [{expected_index}] has no YAML value node"
                        ),
                    })?;
                    if last {
                        return Ok(match operation {
                            ConfigPathOperation::Set { .. } => ResolvedContainerEdit {
                                container: current,
                                value: value_node,
                                replace_span: span_from_node(value_node),
                            },
                            ConfigPathOperation::Append { .. } => {
                                if value_node.kind() != "block_sequence"
                                    && value_node.kind() != "flow_sequence"
                                {
                                    return Err(append_requires_array_error(
                                        raw_path,
                                        value_node.kind(),
                                    ));
                                }
                                ResolvedContainerEdit {
                                    container: value_node,
                                    value: value_node,
                                    replace_span: span_from_node(value_node),
                                }
                            }
                            ConfigPathOperation::Delete => ResolvedContainerEdit {
                                container: current,
                                value: value_node,
                                replace_span: adjusted_delete_span_for_container(
                                    source,
                                    span_from_node(current),
                                    current.kind(),
                                    span_from_node(*item),
                                ),
                            },
                        });
                    }
                    current = value_node;
                }
                "flow_sequence" => {
                    let items = named_children(current);
                    let item = items.get(*expected_index).ok_or_else(|| {
                        array_index_out_of_bounds_error(raw_path, *expected_index, items.len())
                    })?;
                    let next = yaml_unwrap_node(*item).unwrap_or(*item);
                    if last {
                        return Ok(match operation {
                            ConfigPathOperation::Set { .. } => ResolvedContainerEdit {
                                container: current,
                                value: next,
                                replace_span: span_from_node(next),
                            },
                            ConfigPathOperation::Append { .. } => {
                                if next.kind() != "block_sequence" && next.kind() != "flow_sequence"
                                {
                                    return Err(append_requires_array_error(raw_path, next.kind()));
                                }
                                ResolvedContainerEdit {
                                    container: next,
                                    value: next,
                                    replace_span: span_from_node(next),
                                }
                            }
                            ConfigPathOperation::Delete => ResolvedContainerEdit {
                                container: current,
                                value: next,
                                replace_span: adjusted_delete_span_for_container(
                                    source,
                                    span_from_node(current),
                                    current.kind(),
                                    span_from_node(*item),
                                ),
                            },
                        });
                    }
                    current = next;
                }
                _ => {
                    return Err(expected_path_container_error(
                        raw_path,
                        token,
                        current.kind(),
                    ));
                }
            },
        }
    }

    Err(IdenteditError::InvalidRequest {
        message: format!("Config path '{raw_path}' did not resolve to an editable value"),
    })
}

pub(in crate::legacy::patch::config_path) fn rewrite_yaml_with_comment_preserving_create_missing(
    tree: &Tree,
    source_text: &str,
    path_tokens: &[PathToken],
    raw_path: &str,
    new_text: &str,
    document_index: Option<usize>,
) -> Result<String, IdenteditError> {
    parse_yaml_value_fragment(new_text)?;

    let root = if let Some(index) = document_index {
        yaml_document_root_value_at(tree.root_node(), index)?
    } else {
        yaml_root_value(tree.root_node()).ok_or_else(|| IdenteditError::InvalidRequest {
            message: "YAML document has no root value".to_string(),
        })?
    };
    let root_span = span_from_node(root);
    let (parent_mapping, create_tokens) = find_yaml_create_missing_insertion_parent(
        root,
        source_text.as_bytes(),
        path_tokens,
        raw_path,
    )?;
    validate_yaml_create_missing_reference_safety(
        tree,
        source_text,
        document_index,
        parent_mapping,
        raw_path,
    )?;

    let slot = member_slot(
        source_text,
        root_span,
        parent_mapping,
        create_tokens,
        raw_path,
    )?;
    insert_value(slot, new_text, raw_path)
}

fn insert_value(slot: ValueSlot, text: &str, path: &str) -> Result<String, IdenteditError> {
    let rendered = render_value(text, &slot.indent, path, slot.newline)?;
    Ok(slot.insert(&rendered))
}

pub(in crate::legacy::patch::config_path) fn render_yaml_comment_only_create_missing_insertion(
    source: &str,
    tokens: &[PathToken],
    raw_path: &str,
    text: &str,
) -> Result<String, IdenteditError> {
    let slot = comment_only_slot(source, tokens, raw_path, text)?;
    insert_value(slot, text, raw_path)
}

pub(in crate::legacy::patch::config_path) fn yaml_root_value(root: Node<'_>) -> Option<Node<'_>> {
    let mut node = root;
    if node.kind() == "stream" {
        node = first_non_comment_named_child(node)?;
    }
    if node.kind() == "document" {
        node = first_non_comment_named_child(node)?;
    }
    yaml_unwrap_node(node)
}

fn yaml_document_root_values(root: Node<'_>) -> Vec<Node<'_>> {
    if root.kind() != "stream" {
        return yaml_root_value(root).into_iter().collect();
    }

    let mut roots = Vec::new();
    for child in named_children(root) {
        if child.kind() != "document" {
            continue;
        }
        if let Some(value) = yaml_root_value(child) {
            roots.push(value);
        }
    }

    if roots.is_empty() {
        yaml_root_value(root).into_iter().collect()
    } else {
        roots
    }
}

pub(in crate::legacy::patch::config_path) fn yaml_document_root_value_at(
    root: Node<'_>,
    document_index: usize,
) -> Result<Node<'_>, IdenteditError> {
    if root.kind() != "stream" {
        if document_index == 0 {
            return yaml_root_value(root).ok_or_else(|| IdenteditError::InvalidRequest {
                message: "YAML document_index 0 has no root value".to_string(),
            });
        }
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "YAML document_index {document_index} is out of range; file has 1 document"
            ),
        });
    }

    let documents = named_children(root)
        .into_iter()
        .filter(|child| child.kind() == "document")
        .collect::<Vec<_>>();
    if documents.is_empty() {
        if document_index == 0 {
            return yaml_root_value(root).ok_or_else(|| IdenteditError::InvalidRequest {
                message: "YAML document_index 0 has no root value".to_string(),
            });
        }
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "YAML document_index {document_index} is out of range; file has 1 document"
            ),
        });
    }

    let Some(document) = documents.get(document_index) else {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "YAML document_index {document_index} is out of range; file has {} documents",
                documents.len()
            ),
        });
    };

    yaml_root_value(*document).ok_or_else(|| IdenteditError::InvalidRequest {
        message: format!("YAML document_index {document_index} has no root value"),
    })
}

pub(in crate::legacy::patch::config_path) fn yaml_set_value_replacement_text(
    source_text: &str,
    replace_span: Span,
    new_text: &str,
    raw_path: &str,
) -> Result<String, IdenteditError> {
    let line_start = line_start_before_offset(source_text, replace_span.start);
    let line_prefix = &source_text[line_start..replace_span.start];
    let value_indent = line_prefix
        .chars()
        .take_while(|character| *character == ' ')
        .collect::<String>();
    let line_ending = line_ending_literal(source_text);
    let mut replacement = render_value(new_text, &value_indent, raw_path, line_ending)?;
    if new_text.ends_with(['\r', '\n'])
        && matches!(replacement.split(['\r', '\n']).next(), Some("|" | ">"))
    {
        replacement.push_str(line_ending);
    }
    Ok(replacement)
}

fn find_yaml_create_missing_insertion_parent<'a>(
    root: Node<'a>,
    source: &[u8],
    path_tokens: &'a [PathToken],
    raw_path: &str,
) -> Result<(Node<'a>, &'a [PathToken]), IdenteditError> {
    if path_tokens.is_empty() {
        return Err(IdenteditError::InvalidRequest {
            message: format!("Config path '{raw_path}' did not resolve to a YAML key"),
        });
    }

    let mut current = root;
    let mut consumed = 0usize;

    while consumed + 1 < path_tokens.len() {
        let token = &path_tokens[consumed];
        match token {
            PathToken::Key(expected_key) => {
                let mapping = require_yaml_block_mapping(current, raw_path)?;
                let mut matches = Vec::new();
                for pair in named_children(mapping) {
                    if pair.kind() != "block_mapping_pair" {
                        continue;
                    }
                    let Some(key_node) = pair.child_by_field_name("key") else {
                        continue;
                    };
                    let Some(key_text) = yaml_key_text(key_node, source) else {
                        continue;
                    };
                    if key_text == *expected_key {
                        matches.push(pair);
                    }
                }

                let matched_pair = match matches.as_slice() {
                    [] => {
                        reject_yaml_create_missing_sequence_auto_create(
                            &path_tokens[consumed..],
                            raw_path,
                        )?;
                        return Ok((mapping, &path_tokens[consumed..]));
                    }
                    [single] => *single,
                    many => {
                        return Err(IdenteditError::InvalidRequest {
                            message: format!(
                                "Config path '{raw_path}' segment {} is ambiguous ({})",
                                token_display(token),
                                many.len()
                            ),
                        });
                    }
                };
                current = matched_pair
                    .child_by_field_name("value")
                    .and_then(yaml_unwrap_node)
                    .ok_or_else(|| IdenteditError::InvalidRequest {
                        message: format!(
                            "Config path '{raw_path}' matched key '{expected_key}' without a value node"
                        ),
                    })?;
            }
            PathToken::Index(expected_index) => {
                let sequence = require_yaml_block_sequence(current, raw_path)?;
                let items = named_children(sequence);
                let item = items.get(*expected_index).ok_or_else(|| {
                    array_index_out_of_bounds_error(raw_path, *expected_index, items.len())
                })?;
                current = yaml_unwrap_node(*item).ok_or_else(|| IdenteditError::InvalidRequest {
                    message: format!(
                        "Config path '{raw_path}' index [{expected_index}] has no YAML value node"
                    ),
                })?;
            }
        }
        consumed += 1;
    }

    let parent_mapping = require_yaml_block_mapping(current, raw_path)?;
    reject_yaml_create_missing_sequence_auto_create(&path_tokens[consumed..], raw_path)?;
    Ok((parent_mapping, &path_tokens[consumed..]))
}

fn render_value(
    text: &str,
    indent: &str,
    raw_path: &str,
    newline: &str,
) -> Result<String, IdenteditError> {
    reject_yaml_non_ascii_line_separators(text, raw_path)?;
    let text = yaml_single_line_value_with_trailing_line_endings(text).unwrap_or(text);
    if !text.contains(['\n', '\r']) {
        reject_yaml_implicit_null_single_line_value(text, raw_path)?;
        return Ok(text.to_owned());
    }
    let normalized = normalize_yaml_fragment_line_endings(text);
    let (header, body) = normalized.split_once('\n').unwrap_or((&normalized, ""));
    let header = yaml_block_scalar_header(header).map_err(|reason| IdenteditError::InvalidRequest {
        message: match reason {
            BlockHeaderError::NotBlockScalar => format!("Config path create-missing for YAML comments supports multiline values only as explicit block scalar leaf values for '{raw_path}' (|, |-, |+, >, >-, or >+); use line mode for multiline mappings or sequences"),
            BlockHeaderError::ExplicitIndent(style) => format!("Config path create-missing for YAML comments does not support explicit block scalar indent indicators for '{raw_path}'; use {style}, {style}- or {style}+ without a numeric indent"),
        },
    })?;
    let lines = yaml_block_scalar_body_lines(body);
    let mut rendered = header.to_owned();
    let strip_indent = yaml_block_scalar_body_indent(&lines)
        .ok_or_else(|| yaml_block_scalar_indent_error(raw_path))?;
    for line in lines {
        rendered.push_str(newline);
        rendered.push_str(indent);
        rendered.push_str("  ");
        if !line.is_empty() {
            rendered.push_str(&line[strip_indent..]);
        }
    }
    Ok(rendered)
}

fn yaml_block_scalar_indent_error(raw_path: &str) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: format!(
            "Config path create-missing for YAML comments cannot safely reindent block scalar content for '{raw_path}'; indent every non-empty scalar content line in the value fragment"
        ),
    }
}

fn require_yaml_block_mapping<'a>(
    node: Node<'a>,
    raw_path: &str,
) -> Result<Node<'a>, IdenteditError> {
    if node.kind() == "block_mapping" {
        return Ok(node);
    }

    Err(IdenteditError::InvalidRequest {
        message: format!(
            "Config path create-missing for YAML comments supports only existing block mappings; path '{raw_path}' resolved through node kind '{}'",
            node.kind()
        ),
    })
}

fn require_yaml_block_sequence<'a>(
    node: Node<'a>,
    raw_path: &str,
) -> Result<Node<'a>, IdenteditError> {
    if node.kind() == "block_sequence" {
        return Ok(node);
    }

    Err(IdenteditError::InvalidRequest {
        message: format!(
            "Config path create-missing for YAML comments supports only existing block sequences when traversing array indexes; path '{raw_path}' resolved through node kind '{}'",
            node.kind()
        ),
    })
}

fn reject_yaml_create_missing_sequence_auto_create(
    create_tokens: &[PathToken],
    raw_path: &str,
) -> Result<(), IdenteditError> {
    if create_tokens
        .iter()
        .any(|token| matches!(token, PathToken::Index(_)))
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path create-missing for YAML comments creates only mapping keys; array indexes are not auto-created for '{raw_path}'. Use a dedicated append operation if needed."
            ),
        });
    }

    Ok(())
}
