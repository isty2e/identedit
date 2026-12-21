use std::ops::Range;

use tree_sitter::{Node, Tree};

use super::render::{indentation_before_offset, parse_toml_value_fragment};
use super::resolve::placement::line_ending_literal;
use super::resolve::{
    json::create_missing::insert_json_member,
    toml::{
        insert_toml_member, toml_create_missing_leaf_and_parent, toml_missing_table_block,
        toml_render_key_segment,
    },
    yaml::{
        YamlValue, following_breaks, insert_yaml_member, normalize_yaml_fragment_line_endings,
        reject_yaml_non_ascii_line_separators, yaml_column, yaml_render_key_segment,
    },
};
use super::syntax::{PathToken, path_tokens_display};
use super::{
    ConfigFormat, IdenteditError, json_effectively_empty_source, parse_tree_for_format,
    render_missing_json_object, render_yaml_comment_only_create_missing_insertion,
    rewrite_container_text, safety, set_replace_span, span_from_node, validate_json_set_value,
    validate_replacement_for_container,
};
use crate::provider::structure::{Definition, Occurrences, Shape, Subject};

pub(crate) use super::confinement::{block_scalar_ending, one_value};
pub(crate) use super::resolve::is_comma_delimited_container;
pub(crate) use super::resolve::placement::{
    line_end_after_offset, line_end_with_ending_after_offset, line_start_before_offset,
};
pub(crate) use super::resolve::yaml::parse_yaml_value_fragment;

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

fn invalid(message: &str) -> IdenteditError {
    IdenteditError::InvalidRequest {
        message: message.into(),
    }
}

impl Document<'_> {
    pub(crate) fn parse_output(&self, output: &str) -> Result<Tree, IdenteditError> {
        let updated = safety::parse_rendered(&self.format, output)?;
        self.check_references(Some(self.tree.root_node()), updated.root_node(), output)?;
        Ok(updated)
    }

    pub(crate) fn check_references(
        &self,
        original: Option<Node<'_>>,
        updated: Node<'_>,
        output: &str,
    ) -> Result<(), IdenteditError> {
        if self.format == ConfigFormat::Yaml {
            safety::check_yaml_references(original, self.text, updated, output)?;
        }
        Ok(())
    }

    pub(crate) fn check_target(&self, id: usize) -> Result<(), IdenteditError> {
        if self.format == ConfigFormat::Yaml {
            let target = self.entries.settings[id]
                .definition
                .value()
                .map(span_from_node)
                .unwrap_or(self.entries.nodes[id].spans[0]);
            safety::validate_yaml_config_path_reference_safety(
                self.tree,
                self.text,
                None,
                target,
                "selected entry",
            )?;
        }
        Ok(())
    }

    fn value<'s>(&self, text: &'s str) -> Result<&'s str, IdenteditError> {
        match self.format {
            ConfigFormat::Json => {
                validate_json_set_value(text)?;
                Ok(text)
            }
            ConfigFormat::Toml => {
                parse_toml_value_fragment(text)?;
                Ok(text.trim_end_matches(['\r', '\n']))
            }
            ConfigFormat::Yaml => {
                reject_yaml_non_ascii_line_separators(text, "selected entry")?;
                if text.trim().is_empty() {
                    return Err(invalid("Expected an explicit YAML value"));
                }
                Ok(super::yaml_single_line_value_with_trailing_line_endings(text).unwrap_or(text))
            }
        }
    }

    fn block_value(
        &self,
        node: Node<'_>,
        text: &str,
        end: usize,
    ) -> Result<String, IdenteditError> {
        let indent = " ".repeat(yaml_column(self.text, node));
        let newline = line_ending_literal(self.text);
        YamlValue::Guarded(text).render(
            &indent,
            "selected entry",
            newline,
            following_breaks(&self.text[end..]),
        )
    }

    // Only a block sequence may sit flush with its mapping key. A replacement
    // (including the empty flow sequence) needs its own child indentation.
    pub(crate) fn indent_value(&self, id: usize, mut replacement: String) -> String {
        if let Definition::Entry {
            node,
            value: Some(value),
        } = self.entries.settings[id].definition
            && node.kind() == "block_mapping_pair"
            && value.kind() == "block_sequence"
            && yaml_column(self.text, node) == yaml_column(self.text, value)
        {
            let newline = line_ending_literal(self.text);
            replacement = indent_continuations(
                &normalize_yaml_fragment_line_endings(&replacement),
                "  ",
                newline,
            );
            replacement.insert_str(0, "  ");
        }
        replacement
    }

    pub(crate) fn replace(
        &self,
        id: usize,
        text: &str,
    ) -> Result<(Range<usize>, String), IdenteditError> {
        let text = self.value(text)?;
        let Definition::Entry { node, value } = self.entries.settings[id].definition else {
            return Err(invalid(
                "Replacing a TOML declaration requires an assigned value",
            ));
        };
        let mut span = span_from_node(value.unwrap_or(node));
        if self.format == ConfigFormat::Yaml {
            span.end = self.entries.entry_end(id, self.text);
        }
        if value.is_none() {
            // An omitted YAML value has no bytes. Keep the existing key or dash.
            span.start = span.end;
        }
        let mut replacement = if self.format == ConfigFormat::Yaml {
            self.block_value(node, text, line_end_after_offset(self.text, span.end))?
        } else {
            text.to_owned()
        };
        let span = set_replace_span(
            &self.format,
            self.text,
            span,
            &replacement,
            "selected entry",
        )?;
        let container = self.entries.settings[id]
            .parent
            .and_then(|p| self.entries.settings[p].definition.value());
        if let Some(parent) = container {
            let kind = if parent.kind() == "flow_pair" {
                "flow_mapping"
            } else {
                parent.kind()
            };
            validate_replacement_for_container(&self.format, kind, &replacement, "selected entry")?;
        }
        if value.is_none() {
            replacement.insert_str(
                0,
                if node.kind() == "flow_node" {
                    ": "
                } else {
                    " "
                },
            );
        }
        Ok((span.start..span.end, self.indent_value(id, replacement)))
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
        let seq = def.value().ok_or_else(|| invalid("Missing sequence"))?;
        if seq.kind() == "block_sequence" {
            let end = line_end_after_offset(self.text, entries.entry_end(last.unwrap(), self.text));
            let indent = " ".repeat(yaml_column(self.text, seq));
            let value = if text.starts_with(['|', '>']) {
                self.block_value(seq, text, end)?
            } else {
                let breaks = following_breaks(&self.text[end..]);
                yaml_sequence_item(text, &indent, newline, breaks)?
            };
            return Ok(Insertion::new(end, format!("{newline}{indent}- "), &value));
        }
        self.flow_insertion(id, seq, text)
    }

    fn flow_insertion(
        &self,
        id: usize,
        container: Node<'_>,
        text: &str,
    ) -> Result<Insertion, IdenteditError> {
        let tail = container
            .children(&mut container.walk())
            .filter(|n| !n.is_extra() && !matches!(n.kind(), "comment" | "]" | "}"))
            .last()
            .ok_or_else(|| invalid("Missing collection delimiter"))?;
        let last = self.entries.children(id).last();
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
            prefix.push_str(line_ending_literal(self.text));
            let start = last.map_or(container.start_byte(), |&i| {
                self.entries.nodes[i].spans[0].start
            });
            if self.text[container.start_byte()..start].contains(['\r', '\n']) {
                prefix.push_str(&indentation_before_offset(self.text, start));
            } else if self.format == ConfigFormat::Yaml {
                let base = yaml_entry_column(self.text, container);
                prefix.push_str(&" ".repeat(base + 2));
            } else {
                prefix.push_str(&indentation_before_offset(self.text, start));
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

    pub(crate) fn create(
        &self,
        parent: Option<usize>,
        path: &[PathToken],
        first: usize,
        text: &str,
    ) -> Result<(Range<usize>, String), IdenteditError> {
        let text = self.value(text)?;
        let keys = &path[first..];
        if keys.iter().any(|k| !matches!(k, PathToken::Key(_))) {
            return Err(invalid(
                "Creation can add only missing keys, not array indices",
            ));
        }
        let label = path_tokens_display(path);
        let source = self.text;
        let Some(id) = parent else {
            let insertion = match self.format {
                ConfigFormat::Json if json_effectively_empty_source(source) => {
                    render_missing_json_object(keys, &label, text)?
                }
                ConfigFormat::Yaml => render_yaml_comment_only_create_missing_insertion(
                    source,
                    keys,
                    &label,
                    YamlValue::Guarded(text),
                )?,
                _ => return Err(invalid("Cannot create a mapping in this document")),
            };
            return Ok((source.len()..source.len(), insertion));
        };

        let root = self.entries.ancestors(id).last().unwrap_or(id);
        let def = self.entries.settings[id].definition;
        if self.format == ConfigFormat::Toml {
            let (leaf, prefix) = toml_create_missing_leaf_and_parent(path, &label)?;
            if self.entries.children(root).is_empty() {
                let newline = line_ending_literal(source);
                let mut entry = format!("{} = {text}", toml_render_key_segment(leaf));
                if !prefix.is_empty() {
                    entry = toml_missing_table_block(prefix, &label, &entry, newline)?;
                }
                if !source.is_empty() && !source.ends_with(['\n', '\r']) {
                    entry.insert_str(0, newline);
                }
                entry.push_str(newline);
                return Ok((source.len()..source.len(), entry));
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
            let updated = insert_toml_member(self.tree, source, table, leaf, prefix, &label, text)?;
            // A dotted assignment can already define a table that has no header.
            if matches!(def, Definition::Implicit) {
                toml::from_str::<toml::Table>(&updated)
                    .map_err(|_| invalid("Conflicting TOML table definition"))?;
            }
            return Ok((0..source.len(), updated));
        }

        let mapping = def
            .value()
            .ok_or_else(|| invalid("Missing parent mapping"))?;
        let root = self.entries.settings[root]
            .definition
            .value()
            .ok_or_else(|| invalid("Missing mapping root"))?;
        let span = span_from_node(root);
        let updated = if self.format == ConfigFormat::Json {
            validate_json_set_value(source.strip_prefix('\u{feff}').unwrap_or(source))?;
            insert_json_member(source, root, mapping, keys, &label, text)?
        } else {
            parse_yaml_value_fragment(text)?;
            let document = safety::yaml_document_scope_for_span(self.tree.root_node(), None, span)?;
            if safety::has_yaml_tag_syntax(document) {
                return Err(invalid("Cannot create keys in a tagged YAML document"));
            }
            if mapping.kind() == "block_mapping" {
                insert_yaml_member(
                    source,
                    span,
                    mapping,
                    keys,
                    &label,
                    YamlValue::Guarded(text),
                )?
            } else {
                let member = flow_member(keys, text, &label)?;
                if mapping.kind() == "flow_pair" {
                    let replacement = format!("{{{}, {member}}}", &source[mapping.byte_range()]);
                    rewrite_container_text(source, span, span_from_node(mapping), &replacement)?
                } else {
                    let insertion = self.flow_insertion(id, mapping, &member)?;
                    let mut updated = source[root.byte_range()].to_owned();
                    updated.insert_str(insertion.at - root.start_byte(), &insertion.text);
                    if let Some(at) = insertion.comma {
                        updated.insert(at - root.start_byte(), ',');
                    }
                    updated
                }
            }
        };
        Ok((root.byte_range(), updated))
    }
}

pub(crate) fn trailing_comment(token: Node<'_>) -> Option<Node<'_>> {
    token
        .next_sibling()
        .filter(|n| n.kind() == "comment" && n.start_position().row == token.end_position().row)
}

fn yaml_entry_column(text: &str, node: Node<'_>) -> usize {
    std::iter::successors(node.parent(), |n| n.parent())
        .find(|n| matches!(n.kind(), "block_mapping_pair" | "block_sequence_item"))
        .map_or(0, |n| yaml_column(text, n))
}

fn indent_continuations(text: &str, indent: &str, newline: &str) -> String {
    let mut lines = text.split('\n');
    let mut result = lines.next().unwrap().to_owned();
    for line in lines {
        result.push_str(newline);
        if !line.is_empty() {
            result.push_str(indent);
            result.push_str(line);
        }
    }
    result
}

fn yaml_sequence_item(
    text: &str,
    indent: &str,
    newline: &str,
    breaks: usize,
) -> Result<String, IdenteditError> {
    if !text.contains(['\n', '\r', '|', '>']) {
        return Ok(text.to_owned());
    }
    let mut body = normalize_yaml_fragment_line_endings(text);
    let continuation = format!("{indent}  ");
    // Only a scalar at the very end of a nested item can absorb the file's
    // following line breaks. A quoted '|' or a comment is not a scalar header.
    if body.contains(['|', '>']) {
        let tree = parse_tree_for_format(&ConfigFormat::Yaml, body.as_bytes())?;
        let end = body.trim_ascii_end().len();
        if let Some(scalar) = tree
            .root_node()
            .named_descendant_for_byte_range(end - 1, end)
            && scalar.kind() == "block_scalar"
        {
            let start = scalar.start_byte();
            let block = YamlValue::Guarded(&body[start..]).render(
                &" ".repeat(yaml_entry_column(&body, scalar)),
                "appended item",
                "\n",
                breaks,
            )?;
            body.replace_range(start.., &block);
            return Ok(indent_continuations(&body, &continuation, newline));
        }
    }
    Ok(indent_continuations(
        body.strip_suffix('\n').unwrap_or(&body),
        &continuation,
        newline,
    ))
}

fn flow_member(keys: &[PathToken], text: &str, label: &str) -> Result<String, IdenteditError> {
    if text.contains(['\r', '\n']) {
        return Err(invalid("A YAML flow mapping requires an inline value"));
    }
    validate_replacement_for_container(&ConfigFormat::Yaml, "flow_mapping", text, label)?;
    let mut member = String::new();
    for (i, token) in keys.iter().enumerate() {
        let PathToken::Key(key) = token else {
            return Err(invalid("Expected a mapping key"));
        };
        if i > 0 {
            member.push('{');
        }
        let escaped = if key.contains(['[', ']', '{', '}', ',', ':']) {
            serde_json::to_string(key).expect("string key")
        } else {
            yaml_render_key_segment(key)
        };
        member.push_str(&escaped);
        member.push_str(": ");
    }
    member.push_str(text);
    member.extend(std::iter::repeat_n('}', keys.len() - 1));
    Ok(member)
}

fn table_fields(text: &str, newline: &str) -> Result<String, IdenteditError> {
    let wrapper = format!("v = {text}");
    let tree = parse_tree_for_format(&ConfigFormat::Toml, wrapper.as_bytes())?;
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
