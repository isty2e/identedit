use std::borrow::Cow;

use regex::Regex;

use crate::error::IdenteditError;

pub mod config_path;
pub mod scoped_regex;

pub(crate) fn compile_scoped_regex(pattern: &str) -> Result<Regex, IdenteditError> {
    Regex::new(pattern).map_err(|error| IdenteditError::InvalidRequest {
        message: format!("Invalid scoped regex pattern: {error}"),
    })
}

pub(crate) fn compose_move_text<'a>(
    selected: impl Into<Cow<'a, str>>,
    prefix: &str,
    suffix: &str,
) -> String {
    let selected = selected.into();
    if prefix.is_empty() && suffix.is_empty() {
        return selected.into_owned();
    }
    format!("{prefix}{selected}{suffix}")
}
