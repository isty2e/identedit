use std::path::Path;

use crate::error::IdenteditError;
use crate::handle::Span;
use crate::provider::{ParsedSource, StructureProvider};

mod boundary;
mod brace_lex;
mod detection;
mod javascript_mask;
mod patterns;
mod python_mask;
mod source_lines;

use boundary::infer_candidate_end;
use detection::detect_candidates;
use source_lines::collect_lines;

pub struct FallbackProvider;

impl StructureProvider for FallbackProvider {
    fn parse_source<'source>(
        &self,
        path: &'source Path,
        source: &'source [u8],
    ) -> Result<ParsedSource<'source>, IdenteditError> {
        let text = std::str::from_utf8(source).map_err(|_| IdenteditError::ParseFailure {
            provider: self.name(),
            message: "Fallback provider requires UTF-8 text input".to_string(),
        })?;
        Ok(ParsedSource::fallback(path, text))
    }

    fn supports_syntax_validation(&self) -> bool {
        false
    }

    fn can_handle(&self, _path: &Path) -> bool {
        true
    }

    fn name(&self) -> &'static str {
        "fallback"
    }

    #[cfg(any(test, feature = "guarded"))]
    fn grammar_policy(&self) -> super::GrammarPolicy {
        super::GrammarPolicy::NoParser
    }

    fn supported_extensions(&self) -> &'static [&'static str] {
        &[]
    }
}

pub(super) fn collect_nodes<T>(
    source: &str,
    project: impl Fn(Span, &'static str, String, &str) -> T,
) -> Vec<T> {
    let lines = collect_lines(source);
    let bytes = source.as_bytes();
    detect_candidates(bytes, &lines)
        .into_iter()
        .filter_map(|candidate| {
            let start = lines[candidate.start_line_index].start;
            let end = infer_candidate_end(
                bytes,
                &lines,
                candidate.boundary_line_index,
                candidate.boundary,
            );
            let text = source.get(start..end)?;
            (!text.trim().is_empty())
                .then(|| project(Span { start, end }, candidate.kind, candidate.name, text))
        })
        .collect()
}

#[cfg(test)]
mod tests;
