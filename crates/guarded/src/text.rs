use std::fmt::Write;

use regex::Regex;
use serde::Serialize;

pub(crate) fn inline_json(value: &impl Serialize) -> serde_json::Result<String> {
    let json = serde_json::to_string(value)?;
    if !json.contains(needs_escape) {
        return Ok(json);
    }
    let mut escaped = String::with_capacity(json.len());
    push_single_line(&mut escaped, &json);
    Ok(escaped)
}

fn needs_escape(ch: char) -> bool {
    ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}')
}

pub(crate) fn push_single_line(output: &mut String, value: &str) {
    // JSON quoting leaves some line separators literal. Keep existing escapes intact.
    for ch in value.chars() {
        match ch {
            '\n' | '\r' | '\t' => output.extend(ch.escape_default()),
            ch if needs_escape(ch) => {
                write!(output, "\\u{:04x}", ch as u32).unwrap();
            }
            _ => output.push(ch),
        }
    }
}

pub(crate) fn validate_replacement(pattern: &Regex, replacement: &str) -> Result<(), String> {
    // Use the same interpolation grammar as Captures::expand, including greedy
    // names and escaped dollars. Membership is independent of any one match.
    let mut missing_index = None;
    let mut missing_name = None;
    regex_automata::util::interpolate::string(
        replacement,
        |index, _| {
            if index >= pattern.captures_len() {
                missing_index = Some(index);
            }
        },
        |name| {
            let index = pattern.capture_names().position(|n| n == Some(name));
            if index.is_none() {
                missing_name = Some(name.to_owned());
            }
            index
        },
        &mut String::new(),
    );
    if let Some(group) = missing_name.or_else(|| missing_index.map(|i| i.to_string())) {
        return Err(format!(
            "Undefined capture '{group}'; use braces around a capture before a suffix, or $$ for a literal dollar"
        ));
    }
    Ok(())
}
