use crate::legacy::error::IdenteditError;
pub(super) use identedit_common::provider::ConfigFormat;
use std::path::Path;
use tree_sitter::{Node, Tree};

pub(super) use identedit_guarded::config::layout::safety::parse_tree_for_format;
use identedit_guarded::config::layout::{
    safety::{
        self, check_yaml_references, has_yaml_tag_syntax, parse_rendered, yaml_document_nodes,
        yaml_document_scope_for_span,
    },
    span_from_node,
};
pub(super) fn is_missing_config_path_error(error: &IdenteditError) -> bool {
    matches!(
        error,
        IdenteditError::InvalidRequest { message }
            if message.contains("was not found") || message.contains("has no root value")
    )
}

fn selected_yaml_document_scope(
    root: Node<'_>,
    document_index: Option<usize>,
) -> Result<Node<'_>, IdenteditError> {
    let documents = yaml_document_nodes(root);
    if let Some(index) = document_index {
        if let Some(document) = documents.get(index) {
            return Ok(*document);
        }
        let document_count = documents.len().max(1);
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "YAML document_index {index} is out of range; file has {document_count} documents"
            ),
        });
    }
    Ok(documents.first().copied().unwrap_or(root))
}

pub(super) fn validate_yaml_config_path_reference_safety(
    tree: &Tree,
    source_text: &str,
    document_index: Option<usize>,
    target_span: identedit_common::Span,
    raw_path: &str,
) -> Result<(), IdenteditError> {
    let root = tree.root_node();
    let scope = match document_index {
        Some(index) => selected_yaml_document_scope(root, Some(index))?,
        None => yaml_document_scope_for_span(root, target_span),
    };
    Ok(safety::validate_yaml_config_path_reference_safety(
        scope,
        source_text,
        target_span,
        raw_path,
    )?)
}

pub(super) fn validate_yaml_create_missing_safety(
    tree: &Tree,
    _source_text: &str,
    document_index: Option<usize>,
) -> Result<(), IdenteditError> {
    let parsed_document_count = count_nodes_by_kind(tree.root_node(), "document");
    let document_count = parsed_document_count.max(1);
    if parsed_document_count > 1 && document_index.is_none() {
        return Err(IdenteditError::InvalidRequest {
            message:
                "Config path create-missing on multiple YAML documents requires document_index"
                    .to_string(),
        });
    }
    if let Some(index) = document_index
        && index >= document_count
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "YAML document_index {index} is out of range; file has {document_count} documents"
            ),
        });
    }

    let scope = selected_yaml_document_scope(tree.root_node(), document_index)?;
    if has_yaml_tag_syntax(scope) {
        return Err(IdenteditError::InvalidRequest {
            message: "Config path create-missing does not support YAML tag documents".to_string(),
        });
    }

    Ok(())
}

pub(super) fn validate_yaml_create_missing_reference_safety(
    tree: &Tree,
    source_text: &str,
    document_index: Option<usize>,
    insertion_parent: Node<'_>,
    raw_path: &str,
) -> Result<(), IdenteditError> {
    validate_yaml_config_path_reference_safety(
        tree,
        source_text,
        document_index,
        span_from_node(insertion_parent),
        raw_path,
    )
}

pub(super) fn validate_rendered_config_document(
    format: &ConfigFormat,
    original_source: &str,
    updated_source: &str,
    original_tree: Option<&Tree>,
) -> Result<Tree, IdenteditError> {
    let tree = parse_rendered(format, updated_source)?;
    if matches!(format, ConfigFormat::Yaml) {
        let parsed_original;
        let original_tree =
            if let Some(original_tree) = original_tree {
                original_tree
            } else {
                parsed_original = parse_tree_for_format(format, original_source.as_bytes())
                    .map_err(|error| match IdenteditError::from(error) {
                        IdenteditError::ParseFailure { .. } => IdenteditError::InvalidRequest {
                            message:
                                "Config path edit could not validate the original YAML document"
                                    .to_string(),
                        },
                        other => other,
                    })?;
                &parsed_original
            };
        let original_document_count = count_nodes_by_kind(original_tree.root_node(), "document");
        let updated_document_count = count_nodes_by_kind(tree.root_node(), "document");
        if updated_document_count > original_document_count {
            return Err(IdenteditError::InvalidRequest {
                message:
                    "Config path edit introduced additional YAML documents, which is not supported"
                        .to_string(),
            });
        }
        check_yaml_references(
            Some(original_tree.root_node()),
            original_source,
            tree.root_node(),
            updated_source,
        )?;
    }
    Ok(tree)
}

pub(super) fn detect_config_format(file: &Path) -> Result<ConfigFormat, IdenteditError> {
    let extension = file
        .extension()
        .and_then(|value| value.to_str())
        .map(|value| value.to_ascii_lowercase())
        .ok_or_else(|| IdenteditError::InvalidRequest {
            message: format!(
                "Config path operations require a file extension; '{}' has none",
                file.display()
            ),
        })?;

    match extension.as_str() {
        "json" => Ok(ConfigFormat::Json),
        "yaml" | "yml" => Ok(ConfigFormat::Yaml),
        "toml" => Ok(ConfigFormat::Toml),
        _ => Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path operations support only .json, .yaml/.yml, and .toml files (got .{extension})"
            ),
        }),
    }
}

fn count_nodes_by_kind(root: Node<'_>, expected_kind: &str) -> usize {
    let mut count = 0usize;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind() == expected_kind {
            count += 1;
        }
        for index in 0..node.child_count() {
            if let Some(child) = node.child(index as u32) {
                stack.push(child);
            }
        }
    }
    count
}

pub(super) fn has_yaml_comments(root: Node<'_>) -> bool {
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        if node.kind().contains("comment") {
            return true;
        }
        for index in 0..node.child_count() {
            if let Some(child) = node.child(index as u32) {
                stack.push(child);
            }
        }
    }
    false
}
