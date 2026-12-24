use crate::path::PathValue;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IdenteditError {
    #[error("I/O error at {}: {source}", PathValue(.path))]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },

    #[error("File {} is busy", PathValue(.path))]
    ResourceBusy { path: PathBuf },

    #[error("Path or file changed: {}", PathValue(.path))]
    PathChanged { path: PathBuf },

    #[error("No structure provider available for extension '{extension}'")]
    NoProvider {
        extension: String,
        supported_extensions: Vec<String>,
    },

    #[error("Tree-sitter language initialization failed: {message}")]
    LanguageSetup { message: String },

    #[error("Provider '{provider}' failed to parse input: {message}")]
    ParseFailure {
        provider: &'static str,
        message: String,
    },
}

impl IdenteditError {
    pub fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.to_owned(),
            source,
        }
    }
}
