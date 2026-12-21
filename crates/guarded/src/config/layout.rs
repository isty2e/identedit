use identedit_common::{Error as IdenteditError, Span, provider::ConfigFormat};
use tree_sitter::Node;
use yaml::yaml_set_value_replace_span;
pub mod confinement;
pub mod json;
pub mod placement;
pub mod safety;
pub mod toml;
pub mod yaml;
pub fn array_index_out_of_bounds_error(
    raw_path: &str,
    expected_index: usize,
    len: usize,
) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: format!(
            "Config path '{raw_path}' index [{expected_index}] is out of range (len={len}). Array index out-of-bounds is always an error; use a dedicated append operation if needed."
        ),
    }
}

pub fn span_from_node(node: Node<'_>) -> Span {
    Span {
        start: node.start_byte(),
        end: node.end_byte(),
    }
}

pub fn rewrite_container_text(
    source_text: &str,
    container_span: Span,
    replace_span: Span,
    replacement: &str,
) -> Result<String, IdenteditError> {
    if container_span.start > container_span.end || container_span.end > source_text.len() {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Invalid container span [{}, {}) during config path rewrite",
                container_span.start, container_span.end
            ),
        });
    }
    if replace_span.start > replace_span.end
        || replace_span.start < container_span.start
        || replace_span.end > container_span.end
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Invalid replace span [{}, {}) inside container [{}, {}) during config path rewrite",
                replace_span.start, replace_span.end, container_span.start, container_span.end
            ),
        });
    }

    let mut container_text = source_text[container_span.start..container_span.end].to_string();
    let relative_start = replace_span.start - container_span.start;
    let relative_end = replace_span.end - container_span.start;
    container_text.replace_range(relative_start..relative_end, replacement);
    Ok(container_text)
}

fn decode_quoted_string(raw: &str) -> String {
    if raw.starts_with('"') && raw.ends_with('"') && raw.len() >= 2 {
        serde_json::from_str::<String>(raw).unwrap_or_else(|_| raw.trim_matches('"').to_string())
    } else {
        raw.to_string()
    }
}

pub fn is_comma_delimited_container(kind: &str) -> bool {
    matches!(
        kind,
        "object" | "array" | "flow_mapping" | "flow_sequence" | "inline_table"
    )
}

pub fn named_children(node: Node<'_>) -> Vec<Node<'_>> {
    let mut cursor = node.walk();
    node.named_children(&mut cursor).collect()
}

pub fn set_replace_span(
    format: &ConfigFormat,
    source_text: &str,
    replace_span: Span,
    replacement: &str,
    raw_path: &str,
) -> Result<Span, IdenteditError> {
    match format {
        ConfigFormat::Yaml => {
            yaml_set_value_replace_span(source_text, replace_span, replacement, raw_path)
        }
        ConfigFormat::Json | ConfigFormat::Toml => Ok(replace_span),
    }
}

pub fn validate_replacement_for_container(
    format: &ConfigFormat,
    container_kind: &str,
    replacement: &str,
    raw_path: &str,
) -> Result<(), IdenteditError> {
    if !matches!(format, ConfigFormat::Yaml)
        || !matches!(container_kind, "flow_sequence" | "flow_mapping")
    {
        return Ok(());
    }

    let trimmed = replacement.trim_start();
    let starts_with_explicit_yaml_collection_or_string =
        matches!(trimmed.chars().next(), Some('"' | '\'' | '[' | '{'));
    if !starts_with_explicit_yaml_collection_or_string && replacement.contains(',') {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' YAML flow-container replacements containing ',' must be quoted or expressed as an explicit flow collection"
            ),
        });
    }
    if !starts_with_explicit_yaml_collection_or_string
        && contains_yaml_plain_mapping_indicator(replacement)
    {
        return Err(IdenteditError::InvalidRequest {
            message: format!(
                "Config path '{raw_path}' YAML flow-container replacements containing mapping-like ':' syntax must be quoted or expressed as an explicit flow mapping"
            ),
        });
    }

    Ok(())
}

fn contains_yaml_plain_mapping_indicator(text: &str) -> bool {
    let trimmed = text.trim_end_matches([' ', '\t']);
    trimmed.ends_with(':') || text.contains(": ") || text.contains(":\t")
}

pub fn json_effectively_empty_source(source_text: &str) -> bool {
    source_text
        .strip_prefix('\u{feff}')
        .unwrap_or(source_text)
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

pub fn indentation_before_offset(source_text: &str, offset: usize) -> String {
    let prefix = &source_text[..offset];
    let line_start = prefix
        .rfind('\n')
        .map(|index| index + 1)
        .or_else(|| prefix.rfind('\r').map(|index| index + 1))
        .unwrap_or(0);
    source_text[line_start..offset]
        .chars()
        .take_while(|character| *character == ' ' || *character == '\t')
        .collect()
}
