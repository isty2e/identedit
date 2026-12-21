use super::{array_index_out_of_bounds_error, named_children};
use crate::config::path::PathToken;
use identedit_common::Error as IdenteditError;
use tree_sitter::Node;

pub fn validate_json_set_value(new_text: &str) -> Result<(), IdenteditError> {
    serde_json::from_str::<&serde_json::value::RawValue>(new_text)
        .map(|_| ())
        .map_err(|error| IdenteditError::InvalidRequest {
            message: format!("Config path set value must be a single valid JSON value: {error}"),
        })
}

pub fn render_missing_json_object(
    tokens: &[PathToken],
    raw_path: &str,
    new_text: &str,
) -> Result<String, IdenteditError> {
    Ok(format!(
        "{{{}}}",
        render_missing_json_member(tokens, raw_path, new_text, ":")?
    ))
}

fn render_missing_json_member(
    tokens: &[PathToken],
    raw_path: &str,
    new_text: &str,
    outer_colon: &str,
) -> Result<String, IdenteditError> {
    let mut member = String::new();
    for (index, token) in tokens.iter().enumerate() {
        let key = match token {
            PathToken::Key(key) => key,
            PathToken::Index(index) => {
                return Err(array_index_out_of_bounds_error(raw_path, *index, 0));
            }
        };
        if index > 0 {
            member.push('{');
        }
        member.push_str(&serde_json::to_string(key).expect("JSON key serialization is infallible"));
        member.push_str(if index == 0 { outer_colon } else { ":" });
    }
    member.push_str(new_text);
    member.extend(std::iter::repeat_n('}', tokens.len().saturating_sub(1)));
    Ok(member)
}

pub fn insert_json_member(
    source: &str,
    root: Node<'_>,
    object: Node<'_>,
    tokens: &[PathToken],
    raw_path: &str,
    new_text: &str,
) -> Result<String, IdenteditError> {
    let pairs = named_children(object)
        .into_iter()
        .filter(|node| node.kind() == "pair")
        .collect::<Vec<_>>();
    let (offset, separator, colon) = if let Some(last) = pairs.last() {
        let key = last
            .child_by_field_name("key")
            .expect("validated JSON pair has key");
        let value = last
            .child_by_field_name("value")
            .expect("validated JSON pair has value");
        let gap = if pairs.len() > 1 {
            let previous = pairs[pairs.len() - 2];
            source[previous.end_byte()..last.start_byte()]
                .split_once(',')
                .expect("validated adjacent JSON pairs have comma")
                .1
        } else {
            &source[object.start_byte() + 1..last.start_byte()]
        };
        (
            last.end_byte(),
            format!(",{gap}"),
            &source[key.end_byte()..value.start_byte()],
        )
    } else {
        let trivia = &source[object.start_byte() + 1..object.end_byte() - 1];
        let separator = if let Some(newline) = last_line_ending(trivia) {
            let closing_indent = trivia.rsplit(['\r', '\n']).next().unwrap_or("");
            format!("{newline}{closing_indent}  ")
        } else {
            String::new()
        };
        let colon = if separator.is_empty() { ":" } else { ": " };
        (object.start_byte() + 1, separator, colon)
    };

    let member = render_missing_json_member(tokens, raw_path, new_text, colon)?;
    let insertion = format!("{separator}{member}");
    let mut updated = source[root.start_byte()..root.end_byte()].to_string();
    updated.insert_str(offset - root.start_byte(), &insertion);
    Ok(updated)
}

fn last_line_ending(text: &str) -> Option<&'static str> {
    let index = text.rfind(['\r', '\n'])?;
    Some(if text.as_bytes()[index] == b'\r' {
        "\r"
    } else if index > 0 && text.as_bytes()[index - 1] == b'\r' {
        "\r\n"
    } else {
        "\n"
    })
}
