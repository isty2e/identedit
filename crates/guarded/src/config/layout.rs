pub mod confinement;
pub mod json;
pub mod placement;
pub mod safety;
pub mod toml;

pub fn is_comma_delimited_container(kind: &str) -> bool {
    matches!(kind, "object" | "array" | "inline_table")
}

pub fn json_effectively_empty_source(source_text: &str) -> bool {
    source_text
        .strip_prefix('\u{feff}')
        .unwrap_or(source_text)
        .bytes()
        .all(|byte| matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
}

pub fn indentation_before_offset(source_text: &str, offset: usize) -> String {
    let line_start = placement::line_start_before_offset(source_text, offset);
    source_text[line_start..offset]
        .chars()
        .take_while(|character| *character == ' ' || *character == '\t')
        .collect()
}
