use crate::error::IdenteditError;
use crate::provider::{Grammar, ParsedSource, StructureProvider};
use std::path::Path;

pub struct JsonProvider;

impl StructureProvider for JsonProvider {
    fn parse_source<'source>(
        &self,
        path: &'source Path,
        source: &'source [u8],
    ) -> Result<ParsedSource<'source>, IdenteditError> {
        let tree = Grammar::json().parse_tree(source)?;

        if tree.root_node().has_error() {
            return Err(IdenteditError::ParseFailure {
                provider: self.name(),
                message: "Syntax errors detected in JSON input".to_string(),
            });
        }

        Ok(ParsedSource::json(path, tree, source))
    }

    fn supports_syntax_validation(&self) -> bool {
        true
    }

    fn can_handle(&self, path: &Path) -> bool {
        path.extension()
            .and_then(|value| value.to_str())
            .is_some_and(|extension| extension.eq_ignore_ascii_case("json"))
    }

    fn name(&self) -> &'static str {
        "json"
    }

    fn supported_extensions(&self) -> &'static [&'static str] {
        &["json"]
    }
}
