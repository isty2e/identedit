use tree_sitter::{Parser, Tree};

use identedit_common::Error as IdenteditError;
use identedit_common::provider::ConfigFormat;

pub fn parse_with_errors(format: ConfigFormat, text: &str) -> Result<Tree, IdenteditError> {
    let mut parser = Parser::new();
    let language = format.language();

    parser
        .set_language(&language)
        .map_err(|error| IdenteditError::LanguageSetup {
            message: error.to_string(),
        })?;

    parser
        .parse(format.parser_text(text).as_bytes(), None)
        .ok_or_else(|| IdenteditError::InvalidRequest {
            message: format!(
                "Could not obtain a syntax tree for {}",
                config_format_name(format)
            ),
        })
}

pub fn config_format_name(format: ConfigFormat) -> &'static str {
    match format {
        ConfigFormat::Json => "JSON",
        ConfigFormat::Toml => "TOML",
    }
}
