use crate::path::PathValue;
use std::path::{Path, PathBuf};
use thiserror::Error;

#[derive(Debug, Error)]
pub enum IdenteditError {
    #[error("I/O error at {}: {source}. Check the path, permissions and filesystem", PathValue(.path))]
    Io {
        path: PathBuf,
        #[source]
        source: std::io::Error,
    },

    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },

    #[error("File {} is busy; check for other writers and confirm the file version after they finish", PathValue(.path))]
    ResourceBusy { path: PathBuf },

    #[error("Path or file changed: {}. Verify what the path names and read the file again", PathValue(.path))]
    PathChanged { path: PathBuf },

    #[error(
        "Required parser '{provider}' unavailable: {message}. Check the identedit build and bundled grammar"
    )]
    ParserUnavailable {
        provider: &'static str,
        message: String,
    },

    #[error("Provider '{provider}' failed to parse input: {message}")]
    ParseFailure {
        provider: &'static str,
        message: String,
        line: Option<usize>,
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
