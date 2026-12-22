use std::path::PathBuf;

use serde::{Deserialize, Serialize};

#[derive(Debug, thiserror::Error)]
pub enum InstallError {
    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },
    #[error("Grammar install failed: {message}")]
    Failed { message: String },
}

mod catalog;
mod compile;
mod install;
mod manifest;
mod source;

pub(crate) use manifest::installed_grammars_for_runtime;

pub fn validate_language_name(name: &str) -> Result<(), String> {
    if name.is_empty() {
        return Err("language name must not be empty".to_string());
    }
    if name.trim() != name || name.bytes().any(|byte| byte.is_ascii_whitespace()) {
        return Err(format!(
            "language name '{name}' must not contain whitespace"
        ));
    }
    Ok(())
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct InstalledGrammar {
    pub lang: String,
    pub repo: String,
    pub symbol: String,
    pub extensions: Vec<String>,
    pub library_path: PathBuf,
}

#[derive(Debug, Clone)]
pub struct InstallGrammarRequest {
    pub lang: String,
    pub repo: Option<String>,
    pub symbol: Option<String>,
    pub extensions: Vec<String>,
}

pub fn install_grammar(request: InstallGrammarRequest) -> Result<InstalledGrammar, InstallError> {
    install::install_grammar(request)
}
