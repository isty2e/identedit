use std::ops::Range;
use tree_sitter::Node;

pub fn one_value(root: Node<'_>, bytes: &[u8], payload: Range<usize>, value: Range<usize>) -> bool {
    let extent = trim_range(bytes, value);
    !extent.is_empty()
        && payload.start <= extent.start
        && extent.end <= payload.end
        && only_trivia(root, bytes, payload.start..extent.start)
        && only_trivia(root, bytes, extent.end..payload.end)
}

fn trim_range(bytes: &[u8], range: Range<usize>) -> Range<usize> {
    let raw = &bytes[range.clone()];
    let trimmed_start = raw.trim_ascii_start();
    let start = range.end - trimmed_start.len();
    start..start + trimmed_start.trim_ascii_end().len()
}

pub(super) fn only_line_padding(rest: &[u8]) -> bool {
    matches!(
        rest.iter().find(|&&b| !matches!(b, b' ' | b'\t')),
        None | Some(b'\r' | b'\n')
    )
}

fn only_trivia(root: Node<'_>, bytes: &[u8], mut span: Range<usize>) -> bool {
    while let Some(offset) = bytes[span.clone()]
        .iter()
        .position(|b| !b.is_ascii_whitespace())
    {
        let Some(comment) = super::placement::comment_at(root, span.start + offset) else {
            return false;
        };
        if comment.end_byte() > span.end {
            // The comment may cover trailing padding, but not a comma or another comment.
            return only_line_padding(&bytes[span.end..]);
        }
        span.start = comment.end_byte();
    }
    true
}
