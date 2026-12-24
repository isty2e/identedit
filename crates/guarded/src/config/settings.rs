use std::ops::Range;

use tree_sitter::{Node, Tree};

use super::layout::{
    indentation_before_offset,
    json::{insert_json_member, render_missing_json_object, validate_json},
    json_effectively_empty_source,
    placement::{line_end_after_offset, line_ending_literal},
    safety::parse_with_errors,
    toml::{insert_toml_member, parse_toml_value_fragment, toml_error},
};
use super::path::PathToken;
use crate::error::IdenteditError;
use crate::invalid;
use crate::structure::{Definition, Occurrences, Shape, Subject};
use identedit_common::provider::ConfigFormat;

pub(crate) struct Document<'a> {
    pub text: &'a str,
    pub entries: &'a Occurrences<'a>,
    pub format: ConfigFormat,
    pub tree: &'a Tree,
}

pub(crate) struct Insertion {
    pub at: usize,
    pub text: String,
    pub value_start: usize,
    // A line comment can separate the preceding member's comma from the new value.
    pub comma: Option<usize>,
}

impl Insertion {
    fn new(at: usize, mut prefix: String, value: &str) -> Self {
        let value_start = prefix.len();
        prefix.push_str(value);
        Self {
            at,
            text: prefix,
            value_start,
            comma: None,
        }
    }
}

impl Document<'_> {
    fn value<'s>(&self, text: &'s str) -> Result<&'s str, IdenteditError> {
        match self.format {
            ConfigFormat::Json => {
                validate_json(text)
                    .map_err(|error| invalid(format!("Expected one valid JSON value: {error}")))?;
                Ok(text)
            }
            ConfigFormat::Toml => {
                parse_toml_value_fragment(text)?;
                Ok(text.trim_end_matches(['\r', '\n']))
            }
        }
    }

    pub(crate) fn replace(
        &self,
        id: usize,
        text: &str,
    ) -> Result<(Range<usize>, String), IdenteditError> {
        let text = self.value(text)?;
        let Definition::Entry { value, .. } = self.entries.settings[id].definition else {
            return Err(invalid(
                "Replacing a TOML declaration requires an assigned value",
            ));
        };
        Ok((value.byte_range(), text.to_owned()))
    }

    pub(crate) fn append(&self, id: usize, text: &str) -> Result<Insertion, IdenteditError> {
        let entries = self.entries;
        if !matches!(
            entries.nodes[id].subject,
            Subject::Config {
                shape: Shape::Sequence,
                ..
            }
        ) {
            return Err(invalid("Append requires a configuration sequence"));
        }
        let text = self.value(text)?;
        let def = entries.settings[id].definition;
        let last = entries.children(id).last().copied();
        let newline = line_ending_literal(self.text);
        if matches!(def, Definition::Tables) {
            // A later subtable, even across other sections, still belongs to this element.
            let parts = &entries.nodes[last.unwrap()].spans;
            let header = &self.text[parts[0].start..parts[0].end];
            let end = line_end_after_offset(self.text, parts.last().unwrap().end);
            let fields = table_fields(text, newline)?;
            return Ok(Insertion::new(
                end,
                String::new(),
                &format!("{newline}{header}{fields}"),
            ));
        }
        let container = def.value().ok_or_else(|| invalid("Missing sequence"))?;
        let tail = container
            .children(&mut container.walk())
            .filter(|n| !n.is_extra() && !matches!(n.kind(), "comment" | "]"))
            .last()
            .ok_or_else(|| invalid("Missing collection delimiter"))?;
        let at = trailing_comment(tail).map_or(tail.end_byte(), |n| n.end_byte());
        if last.is_none() && at == tail.end_byte() {
            return Ok(Insertion::new(at, String::new(), text));
        }
        let mut prefix = String::new();
        let needs_comma = last.is_some() && tail.kind() != ",";
        if needs_comma && at == tail.end_byte() {
            prefix.push(',');
        }
        if self.text[container.byte_range()].contains(['\r', '\n']) {
            prefix.push_str(newline);
            let start = last.map_or(container.start_byte(), |i| {
                self.entries.nodes[i].spans[0].start
            });
            prefix.push_str(&indentation_before_offset(self.text, start));
            if !self.text[container.start_byte()..start].contains(['\r', '\n']) {
                prefix.push_str("  ");
            }
        } else {
            prefix.push(' ');
        }
        let mut insertion = Insertion::new(at, prefix, text);
        if needs_comma && at != tail.end_byte() {
            insertion.comma = Some(tail.end_byte());
        }
        Ok(insertion)
    }

    pub(crate) fn check_creation_source(&self) -> Result<(), IdenteditError> {
        if self.format == ConfigFormat::Json && !json_effectively_empty_source(self.text) {
            let source = self.text.strip_prefix('\u{feff}').unwrap_or(self.text);
            validate_json(source).map_err(|error| {
                invalid(format!(
                    "Cannot create a key in the original JSON: expected one document without comments ({error})"
                ))
            })?;
        }
        Ok(())
    }

    pub(crate) fn create(
        &self,
        parent: Option<usize>,
        path: &[PathToken],
        first: usize,
        text: &str,
    ) -> Result<(usize, String), IdenteditError> {
        let text = self.value(text)?;
        // TOML renders the full table path. JSON renders only the missing keys.
        let segments = match self.format {
            ConfigFormat::Toml => path,
            ConfigFormat::Json => &path[first..],
        };
        let keys = segments
            .iter()
            .map(|segment| match segment {
                PathToken::Key(key) => Ok(key.as_str()),
                PathToken::Index(_) if self.format == ConfigFormat::Toml => {
                    Err(invalid("Cannot create a TOML key through an array index"))
                }
                PathToken::Index(_) => Err(invalid(
                    "Creation can add only missing keys, not array indices",
                )),
            })
            .collect::<Result<Vec<_>, _>>()?;
        let (leaf, prefix) = keys
            .split_last()
            .ok_or_else(|| invalid("Creation requires a missing key"))?;
        let source = self.text;
        let Some(id) = parent else {
            let insertion = match self.format {
                ConfigFormat::Json if json_effectively_empty_source(source) => {
                    render_missing_json_object(&keys, text)
                }
                _ => return Err(invalid("Cannot create a mapping in this document")),
            };
            return Ok((source.len(), insertion));
        };

        let def = self.entries.settings[id].definition;
        if self.format == ConfigFormat::Json {
            let mapping = def
                .value()
                .ok_or_else(|| invalid("Missing parent mapping"))?;
            return Ok(insert_json_member(source, mapping, &keys, text));
        }

        if std::iter::once(id)
            .chain(self.entries.ancestors(id))
            .any(|i| {
                matches!(
                    self.entries.settings[i].definition,
                    Definition::Entry { .. }
                )
            })
        {
            return Err(invalid("Cannot add keys to an inline TOML table"));
        }
        let table = match def {
            Definition::Table(t) if first == prefix.len() => Some(t),
            _ => None,
        };
        let empty =
            self.entries.settings[id].parent.is_none() && self.entries.children(id).is_empty();
        let (at, insertion) = insert_toml_member(source, table, leaf, prefix, text, empty);
        // A dotted assignment can already define a table that has no header.
        if matches!(def, Definition::Implicit) {
            let mut proposed = source.to_owned();
            proposed.insert_str(at, &insertion);
            let parse = |text: &str| toml::from_str::<toml::Table>(&self.format.parser_text(text));
            if let Err(error) = parse(&proposed) {
                return Err(match parse(source) {
                    Err(original) => toml_error("Cannot parse the original TOML", &original),
                    Ok(_) => toml_error("Cannot add the new TOML table", &error),
                });
            }
        }
        Ok((at, insertion))
    }
}

pub(crate) fn trailing_comment(token: Node<'_>) -> Option<Node<'_>> {
    token
        .next_sibling()
        .filter(|n| n.kind() == "comment" && n.start_position().row == token.end_position().row)
}

fn table_fields(text: &str, newline: &str) -> Result<String, IdenteditError> {
    let wrapper = format!("v = {text}");
    let tree = parse_with_errors(ConfigFormat::Toml, &wrapper)?;
    if tree.root_node().has_error() {
        return Err(invalid("Cannot parse the supplied TOML inline table"));
    }
    let table = tree
        .root_node()
        .named_child(0)
        .and_then(|n| n.named_child(1))
        .filter(|n| n.kind() == "inline_table")
        .ok_or_else(|| invalid("Append one inline table to a TOML array of tables"))?;
    if !wrapper[table.end_byte()..].trim_ascii().is_empty() {
        return Err(invalid(
            "Cannot attach a trailing comment when expanding a TOML inline table",
        ));
    }
    let mut fields = String::new();
    for pair in table.named_children(&mut table.walk()) {
        fields.push_str(newline);
        fields.push_str(&wrapper[pair.byte_range()]);
    }
    Ok(fields)
}
