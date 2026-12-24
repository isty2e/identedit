use tree_sitter::Node;

pub fn validate_json(text: &str) -> serde_json::Result<()> {
    serde_json::from_str::<&serde_json::value::RawValue>(text).map(|_| ())
}

pub fn render_missing_json_object(keys: &[&str], new_text: &str) -> String {
    format!("{{{}}}", render_missing_json_member(keys, new_text, ":"))
}

fn render_missing_json_member(keys: &[&str], new_text: &str, outer_colon: &str) -> String {
    let mut member = String::new();
    for (index, key) in keys.iter().enumerate() {
        if index > 0 {
            member.push('{');
        }
        member.push_str(&serde_json::to_string(key).expect("JSON key serialization is infallible"));
        member.push_str(if index == 0 { outer_colon } else { ":" });
    }
    member.push_str(new_text);
    member.extend(std::iter::repeat_n('}', keys.len().saturating_sub(1)));
    member
}

pub fn insert_json_member(
    source: &str,
    object: Node<'_>,
    keys: &[&str],
    new_text: &str,
) -> (usize, String) {
    // Creation requires strict JSON, so every named child of the object is a pair.
    let last = object.named_children(&mut object.walk()).last();
    let (offset, separator, colon) = if let Some(last) = last {
        let key = last
            .child_by_field_name("key")
            .expect("validated JSON pair has key");
        let value = last
            .child_by_field_name("value")
            .expect("validated JSON pair has value");
        let gap = if let Some(previous) = last.prev_named_sibling() {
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

    let member = render_missing_json_member(keys, new_text, colon);
    (offset, format!("{separator}{member}"))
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
