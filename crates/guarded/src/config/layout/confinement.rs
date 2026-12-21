use std::ops::Range;
use tree_sitter::Node;

pub fn one_value(root: Node<'_>, bytes: &[u8], payload: Range<usize>, value: Range<usize>) -> bool {
    let extent = trim_range(bytes, value);
    !extent.is_empty()
        && contains(&payload, &extent)
        && only_trivia(root, bytes, payload.start..extent.start)
        && only_trivia(root, bytes, extent.end..payload.end)
}

pub fn contains(outer: &Range<usize>, inner: &Range<usize>) -> bool {
    outer.start <= inner.start && inner.end <= outer.end
}

pub fn trim_range(bytes: &[u8], range: Range<usize>) -> Range<usize> {
    let raw = &bytes[range.clone()];
    let trimmed_start = raw.trim_ascii_start();
    let start = range.end - trimmed_start.len();
    start..start + trimmed_start.trim_ascii_end().len()
}

#[derive(PartialEq, Eq)]
pub struct BlockScalarEnding<'source> {
    last_line_spaces: &'source [u8],
    final_break: bool,
    kept_blank_lines: &'source [u8],
}

pub fn block_scalar_ending<'source>(
    node: Node<'_>,
    source: &'source [u8],
) -> BlockScalarEnding<'source> {
    // The grammar can end the node before trailing spaces and line breaks
    // whose interpretation is still controlled by the scalar header.
    let text = &source[node.byte_range()];
    let header_end = text.iter().position(|&byte| is_break(byte));
    let header = text
        .split(|byte| byte.is_ascii_whitespace() || *byte == b'#')
        .next()
        .unwrap_or_default();
    let has_content =
        header_end.is_some_and(|end| text[end..].iter().any(|byte| !byte.is_ascii_whitespace()));

    let following = if has_content {
        &source[node.start_byte() + text.trim_ascii_end().len()..]
    } else {
        // An empty scalar's header (possibly with a comment) can end outside
        // the node. Its own line break is not a line of the value.
        after_line_break(&source[node.start_byte()..])
    };
    let whitespace_end = following
        .iter()
        .position(|byte| !matches!(byte, b' ' | b'\t' | b'\r' | b'\n'))
        .unwrap_or(following.len());
    let whitespace = &following[..whitespace_end];
    let first_break = whitespace.iter().position(|&byte| is_break(byte));
    let blank_lines = if has_content {
        after_line_break(whitespace)
    } else {
        whitespace
    };
    let kept_blank_lines = if header.contains(&b'+') {
        if whitespace_end == following.len() {
            blank_lines
        } else {
            let end = blank_lines
                .iter()
                .rposition(|&byte| is_break(byte))
                .map_or(0, |index| index + 1);
            &blank_lines[..end]
        }
    } else {
        &[]
    };
    BlockScalarEnding {
        last_line_spaces: if has_content {
            &whitespace[..first_break.unwrap_or(whitespace.len())]
        } else {
            &[]
        },
        final_break: has_content && first_break.is_some() && !header.contains(&b'-'),
        kept_blank_lines,
    }
}

fn is_break(byte: u8) -> bool {
    matches!(byte, b'\n' | b'\r')
}

fn after_line_break(bytes: &[u8]) -> &[u8] {
    let Some(index) = bytes.iter().position(|&byte| is_break(byte)) else {
        return &[];
    };
    let length = if bytes[index..].starts_with(b"\r\n") {
        2
    } else {
        1
    };
    &bytes[index + length..]
}

fn only_trivia(root: Node<'_>, bytes: &[u8], mut span: Range<usize>) -> bool {
    loop {
        span = trim_range(bytes, span);
        if span.is_empty() {
            return true;
        }
        let Some(comment) = root.descendant_for_byte_range(span.start, span.start + 1) else {
            return false;
        };
        if comment.kind() != "comment"
            || comment.start_byte() != span.start
            || comment.end_byte() > span.end
        {
            return false;
        }
        span.start = comment.end_byte();
    }
}
