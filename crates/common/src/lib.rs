pub mod diff;
mod error;
pub mod file;
pub mod grammar;
pub mod path;
pub mod provider;
#[cfg(windows)]
pub mod windows_file;

pub use error::IdenteditError as Error;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Span {
    pub start: usize,
    pub end: usize,
}

pub fn source_line_spans(source: &str) -> impl Iterator<Item = Span> + '_ {
    let mut start = 0;
    std::iter::from_fn(move || {
        if start == source.len() {
            return None;
        }

        let end = match source[start..].find(['\r', '\n']) {
            Some(relative) => {
                let offset = start + relative;
                offset
                    + if source[offset..].starts_with("\r\n") {
                        2
                    } else {
                        1
                    }
            }
            None => source.len(),
        };
        let span = Span { start, end };
        start = end;
        Some(span)
    })
}
