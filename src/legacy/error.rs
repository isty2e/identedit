use std::path::Path;

use miette::Diagnostic;
use serde::Serialize;
use thiserror::Error;

use crate::legacy::changeset::OperationModelError;
use crate::legacy::handle::Span;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct TargetCandidateContext {
    pub identity: String,
    pub expected_old_hash: String,
    pub kind: String,
    pub name: Option<String>,
    pub qualified_name: Option<String>,
    pub span: Span,
    pub line: usize,
    pub preview: String,
}

#[derive(Debug, Error, Diagnostic)]
pub enum IdenteditError {
    #[error("Failed to read file '{path}': {source}")]
    Io {
        path: String,
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to read stdin: {source}")]
    StdinRead {
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to parse stdin JSON request: {source}")]
    InvalidJsonRequest {
        #[source]
        source: serde_json::Error,
    },

    #[error("Failed to serialize response JSON: {source}")]
    ResponseSerialization {
        #[source]
        source: serde_json::Error,
    },

    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },

    #[error(
        "Apply expects a compiled changeset, but the input appears to be an edit request: {source}"
    )]
    EditRequestPassedToApply { source: serde_json::Error },

    #[error("Hashline preconditions failed")]
    LinePreconditionFailed {
        check: Box<crate::legacy::hashline::HashlineCheckResult>,
    },

    #[error("File '{path}' is busy: another apply operation is in progress")]
    ResourceBusy { path: String },

    #[error("File '{path}' changed during apply; retry with a fresh selection")]
    PathChanged { path: String },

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

    #[error(
        "Provider '{provider}' rejected the proposed result for '{path}' before writing: {message}"
    )]
    ResultParseFailure {
        path: String,
        provider: &'static str,
        message: String,
    },

    #[error("Invalid selector glob pattern '{pattern}': {message}")]
    InvalidNamePattern { pattern: String, message: String },

    #[error("No target matched identity '{identity}' in file '{file}'")]
    TargetMissing { identity: String, file: String },

    #[error("No target matched selector '{selector}' in file '{file}'")]
    TargetMissingSelector { selector: String, file: String },

    #[error(
        "Multiple targets matched identity '{identity}' in file '{file}' ({candidates} candidates)"
    )]
    AmbiguousTarget {
        identity: String,
        file: String,
        candidates: usize,
        candidate_contexts: Vec<TargetCandidateContext>,
    },

    #[error(
        "Multiple targets matched selector '{selector}' in file '{file}' ({candidates} candidates)"
    )]
    AmbiguousTargetSelector {
        selector: String,
        file: String,
        candidates: usize,
        candidate_contexts: Vec<TargetCandidateContext>,
    },

    #[error(
        "Target node has changed since selection. Expected hash '{expected_hash}', got '{actual_hash}'"
    )]
    PreconditionFailed {
        expected_hash: String,
        actual_hash: String,
    },

    #[error(
        "File '{path}' does not match the expected source hash. Expected hash '{expected_hash}', got '{actual_hash}'"
    )]
    FilePreconditionFailed {
        path: String,
        expected_hash: String,
        actual_hash: String,
    },

    #[error("Commit failed and rollback did not fully succeed: {message}")]
    RollbackFailed { message: String },

    #[error("{source}")]
    EditRequestContext {
        request_pointers: Vec<String>,
        #[source]
        source: Box<IdenteditError>,
    },
}

impl IdenteditError {
    pub(crate) fn with_request_pointers(self, request_pointers: Vec<String>) -> Self {
        Self::EditRequestContext {
            request_pointers,
            source: Box::new(self),
        }
    }

    pub fn io(path: &Path, source: std::io::Error) -> Self {
        Self::Io {
            path: path.display().to_string(),
            source,
        }
    }
}

impl From<OperationModelError> for IdenteditError {
    fn from(error: OperationModelError) -> Self {
        Self::InvalidRequest {
            message: error.to_string(),
        }
    }
}

impl From<identedit_common::Error> for IdenteditError {
    fn from(error: identedit_common::Error) -> Self {
        use identedit_common::Error;
        match error {
            Error::Io { path, source } => Self::Io { path, source },
            Error::ResourceBusy { path } => Self::ResourceBusy { path },
            Error::PathChanged { path } => Self::PathChanged { path },
            Error::LanguageSetup { message } => Self::LanguageSetup { message },
            Error::InvalidRequest { message } => Self::InvalidRequest { message },
            Error::NoProvider {
                extension,
                supported_extensions,
            } => Self::NoProvider {
                extension,
                supported_extensions,
            },
            Error::ParseFailure { provider, message } => Self::ParseFailure { provider, message },
        }
    }
}
