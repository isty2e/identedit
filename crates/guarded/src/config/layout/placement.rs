use tree_sitter::Node;

pub fn line_start_before_offset(source_text: &str, offset: usize) -> usize {
    let bytes = source_text.as_bytes();
    let mut cursor = offset.min(bytes.len());
    while cursor > 0 && bytes[cursor - 1] != b'\n' && bytes[cursor - 1] != b'\r' {
        cursor -= 1;
    }
    cursor
}

pub(in crate::config) fn line_end_with_ending_after_offset(
    source_text: &str,
    offset: usize,
) -> usize {
    let bytes = source_text.as_bytes();
    let mut cursor = line_end_after_offset(source_text, offset);
    if cursor < bytes.len() {
        if bytes[cursor] == b'\r' && cursor + 1 < bytes.len() && bytes[cursor + 1] == b'\n' {
            cursor += 2;
        } else {
            cursor += 1;
        }
    }
    cursor
}

pub(in crate::config) fn line_end_after_offset(source_text: &str, offset: usize) -> usize {
    let bytes = source_text.as_bytes();
    let mut cursor = offset.min(bytes.len());
    while cursor < bytes.len() && bytes[cursor] != b'\n' && bytes[cursor] != b'\r' {
        cursor += 1;
    }
    cursor
}

pub(super) fn bom_len(source: &str) -> usize {
    if source.starts_with('\u{feff}') {
        '\u{feff}'.len_utf8()
    } else {
        0
    }
}

pub(in crate::config) fn comment_at(root: Node<'_>, at: usize) -> Option<Node<'_>> {
    root.descendant_for_byte_range(at, at + 1)
        .filter(|node| node.kind() == "comment" && node.start_byte() == at)
}

pub(super) fn ends_with_blank_line(value: &str) -> bool {
    value
        .strip_suffix("\r\n")
        .or_else(|| value.strip_suffix(['\r', '\n']))
        .is_some_and(|line| line.ends_with(['\r', '\n']))
}

pub fn line_ending_literal(source_text: &str) -> &'static str {
    let bytes = source_text.as_bytes();
    let mut index = 0usize;
    while index < bytes.len() {
        match bytes[index] {
            b'\r' if index + 1 < bytes.len() && bytes[index + 1] == b'\n' => return "\r\n",
            b'\r' => return "\r",
            b'\n' => return "\n",
            _ => index += 1,
        }
    }
    "\n"
}

#[cfg(test)]
mod tests {
    use super::{line_end_with_ending_after_offset, line_ending_literal};

    #[test]
    fn line_helpers_preserve_crlf_and_cr_boundaries() {
        let source = "alpha\r\nbeta\rgamma";
        let beta = source.find("beta").unwrap();
        assert_eq!(line_end_with_ending_after_offset(source, 0), beta);
        assert_eq!(
            line_end_with_ending_after_offset(source, beta),
            source.find("gamma").unwrap()
        );
        assert_eq!(line_ending_literal(source), "\r\n");
    }
}
