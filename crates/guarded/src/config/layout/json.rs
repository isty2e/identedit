use tree_sitter::Node;

use crate::config::{Changes, Creation, Document, IdenteditError, Key, invalid};

pub fn validate_json(text: &str) -> serde_json::Result<()> {
    serde_json::from_str::<&serde_json::value::RawValue>(text).map(|_| ())
}

pub(in crate::config) fn create(
    doc: &Document<'_>,
    changes: &Changes<'_>,
) -> Result<Vec<Creation>, IdenteditError> {
    let mut result = Vec::new();
    for &parent in changes.children.keys() {
        let Key::Original(id) = parent else { continue };
        let (at, first, separator, colon) = if let Some(id) = id {
            let object = doc.entries.settings[id]
                .definition
                .value()
                .ok_or_else(|| invalid("Missing parent mapping"))?;
            let replacing_tail = doc
                .entries
                .children(id)
                .last()
                .is_some_and(|&last| changes.deleted(last));
            member_gap(doc.text, object, replacing_tail)
        } else {
            (doc.text.len(), "{".to_owned(), ",".to_owned(), ":")
        };

        // Opening syntax travels with the next leaf; each last leaf closes its ancestors.
        let mut prefix = String::new();
        let mut stack = vec![(parent, 0, usize::from(id.is_none()))];
        while let Some((owner, index, mut closes)) = stack.pop() {
            let children = changes.added(owner);
            let child = children[index];
            let key = &changes.keys[child];
            if index + 1 < children.len() {
                stack.push((owner, index + 1, closes));
                closes = 0;
            }
            if owner == parent {
                prefix.push_str(if index == 0 { &first } else { &separator });
            } else if index != 0 {
                prefix.push(',');
            }
            prefix.push_str(
                &serde_json::to_string(key.name).expect("JSON key serialization is infallible"),
            );
            prefix.push_str(if owner == parent { colon } else { ":" });
            if let Some(raw) = key.value {
                let value = doc.value(raw).map_err(|e| key.source.error(e))?;
                let mut creation = Creation::new(key, at, std::mem::take(&mut prefix), value);
                creation.text.extend(std::iter::repeat_n('}', closes));
                result.push(creation);
            } else {
                prefix.push('{');
                stack.push((Key::New(child), 0, closes + 1));
            }
        }
    }
    Ok(result)
}

fn member_gap<'a>(
    source: &'a str,
    object: Node<'_>,
    replacing_tail: bool,
) -> (usize, String, String, &'a str) {
    // Creation requires strict JSON, so every named child of the object is a pair.
    let last = object.named_children(&mut object.walk()).last();
    if let Some(last) = last {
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
            if replacing_tail {
                String::new()
            } else {
                format!(",{gap}")
            },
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
        (
            object.start_byte() + 1,
            separator.clone(),
            format!(",{separator}"),
            colon,
        )
    }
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
