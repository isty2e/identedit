use std::ops::Range;

use crate::config::{Address, Changes, Creation, Document, Key, PathToken, Write};
use crate::error::IdenteditError;
use crate::invalid;
use crate::plan::render_parts;
use crate::structure::Definition;
use toml_write::{ToTomlKey, TomlKeyBuilder};
use tree_sitter::Node;

use super::confinement::only_line_padding;
use super::placement::{
    bom_len, ends_with_blank_line, line_end_with_ending_after_offset, line_ending_literal,
    line_start_before_offset,
};

fn toml_message(context: &str, error: &toml::de::Error) -> String {
    match error.message().trim() {
        "" => context.to_owned(),
        reason => format!("{context}: {reason}"),
    }
}

pub(in crate::config) fn parse_toml_value_fragment<'a>(
    fragment: &'a str,
    hint: &str,
) -> Result<&'a str, IdenteditError> {
    let wrapped = format!("__identedit_tmp__ = {fragment}");
    let table: toml::Table = toml::from_str(&wrapped).map_err(|error| {
        let reason = toml_message("Expected one complete TOML value", &error);
        invalid(format!("{reason}. {hint}"))
    })?;
    if table.len() != 1 || !table.contains_key("__identedit_tmp__") {
        return Err(invalid("Expected one TOML value without additional items"));
    }
    Ok(fragment.trim_end_matches(['\r', '\n']))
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

pub(in crate::config) fn create(
    doc: &Document<'_>,
    changes: &Changes<'_>,
    writes: &[Write],
) -> Result<Vec<Creation>, IdenteditError> {
    let mut sections = Vec::new();
    for (&parent, children) in &changes.children {
        let direct: Vec<_> = children
            .iter()
            .copied()
            .filter(|&i| changes.keys[i].value.is_some())
            .collect();
        let Some(&first) = direct.first() else {
            continue;
        };
        let gap = match parent {
            Key::Original(Some(id)) => match doc.entries.settings[id].definition {
                Definition::Table(table) => Some(assignment_gap(doc.text, table)),
                _ => None,
            },
            _ => None,
        };
        // Finish the existing section before any new header at EOF.
        sections.push((gap.unwrap_or(doc.text.len()), gap.is_none(), first, direct));
    }
    sections.sort_unstable_by_key(|&(at, header, first, _)| (at, header, first));

    let newline = line_ending_literal(doc.text);
    let mut result = Vec::new();
    for (at, header, first, direct) in sections {
        let mut prefix = String::new();
        if at == doc.text.len() {
            if result.last().is_some_and(|c: &Creation| c.at == at) {
                if header {
                    prefix.push_str(newline);
                }
            } else {
                prefix = eof_prefix(doc.text, writes, &result, header, newline)?;
            }
        }
        if header {
            let key = &changes.keys[first];
            let Address::ConfigPath(query) = key.source.address else {
                unreachable!()
            };
            let path = query.path[..query.path.len() - 1]
                .iter()
                .map(|token| {
                    let PathToken::Key(k) = token else {
                        unreachable!()
                    };
                    toml_render_key_segment(k)
                })
                .collect::<Vec<_>>()
                .join(".");
            let declaration = format!("[{path}]{newline}");
            if let Some(id) = key.original_parent
                && matches!(doc.entries.settings[id].definition, Definition::Implicit)
            {
                check_header(doc, &declaration, newline).map_err(|e| key.source.error(e))?;
            }
            prefix.push_str(&declaration);
        }
        for id in direct {
            let key = &changes.keys[id];
            let value = doc
                .value(key.value.unwrap())
                .map_err(|e| key.source.error(e))?;
            prefix.push_str(&toml_render_key_segment(key.name));
            prefix.push_str(" = ");
            let mut creation = Creation::new(key, at, std::mem::take(&mut prefix), value);
            creation.text.push_str(newline);
            result.push(creation);
        }
    }
    Ok(result)
}

// A dotted assignment may already define a table with no header. Deleting the
// assignment in this batch must not turn a redeclaration into a legal creation.
fn check_header(doc: &Document<'_>, header: &str, newline: &str) -> Result<(), IdenteditError> {
    let proposed = format!("{}{newline}{header}", doc.text);
    let parse = |text: &str| toml::from_str::<toml::Table>(&doc.format.parser_text(text));
    if let Err(error) = parse(&proposed) {
        return Err(invalid(match parse(doc.text) {
            Err(original) => toml_message("Cannot parse the original TOML", &original),
            Ok(_) => toml_message("Cannot add the new TOML table", &error),
        }));
    }
    Ok(())
}

// Only the first EOF contribution needs to examine the surviving text. All
// subsequent contributions follow a generated, line-terminated assignment.
fn eof_prefix(
    source: &str,
    writes: &[Write],
    earlier: &[Creation],
    header: bool,
    newline: &str,
) -> Result<String, IdenteditError> {
    let rendered;
    let preceding = if writes.is_empty() && earlier.is_empty() {
        source
    } else {
        let mut parts: Vec<_> = writes
            .iter()
            .map(|w| (w.span.clone(), w.replacement.as_str(), ()))
            .chain(earlier.iter().map(|c| (c.at..c.at, c.text.as_str(), ())))
            .collect();
        parts.sort_by_key(|(range, ..)| (range.start, range.end));
        rendered = render_parts(source, parts.into_iter(), |_, _, _| {})?;
        &rendered
    };
    let mut prefix = String::new();
    if !preceding.is_empty() && !preceding.ends_with(['\r', '\n']) {
        prefix.push_str(newline);
    }
    if header
        && !ends_with_blank_line(preceding)
        && preceding[bom_len(preceding)..]
            .split(['\r', '\n'])
            .any(|line| {
                let line = line.trim_ascii_start();
                !line.is_empty() && !line.starts_with('#')
            })
    {
        prefix.push_str(newline);
    }
    Ok(prefix)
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
