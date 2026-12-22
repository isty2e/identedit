use crate::legacy::error::IdenteditError;
use identedit_guarded::config::path::is_bare_key;
pub(super) use identedit_guarded::config::path::{
    PathToken, parse_config_path, path_tokens_display,
};

pub(super) fn token_display(token: &PathToken) -> String {
    match token {
        PathToken::Key(key) if is_bare_key(key) => format!("'{key}'"),
        _ => path_tokens_display(std::slice::from_ref(token)),
    }
}

pub(super) fn expected_path_container_error(
    raw_path: &str,
    token: &PathToken,
    actual_kind: &str,
) -> IdenteditError {
    let expected = match token {
        PathToken::Key(_) => "mapping/object",
        PathToken::Index(_) => "sequence/array",
    };

    IdenteditError::InvalidRequest {
        message: format!(
            "Config path '{raw_path}' expected {expected} at segment {}, found node kind '{actual_kind}'",
            token_display(token)
        ),
    }
}
