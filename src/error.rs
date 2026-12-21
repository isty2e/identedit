use std::path::Path;

use miette::Diagnostic;
use serde::Serialize;
use thiserror::Error;

use crate::changeset::OperationModelError;
use crate::handle::Span;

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

#[cfg(any(test, feature = "guarded"))]
#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum GuardedFailure {
    Rejected,
    RolledBack {
        #[serde(serialize_with = "recovery_paths")]
        restored: Vec<std::path::PathBuf>,
    },
    RollbackFailed {
        #[serde(serialize_with = "recovery_paths")]
        restored: Vec<std::path::PathBuf>,
        #[serde(serialize_with = "recovery_paths")]
        unresolved: Vec<std::path::PathBuf>,
    },
}

#[cfg(any(test, feature = "guarded"))]
fn recovery_paths<S: serde::Serializer>(
    paths: &[std::path::PathBuf],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Name<'a>(#[serde(serialize_with = "crate::guarded::source::report_path")] &'a Path);
    serializer.collect_seq(paths.iter().map(|path| Name(path)))
}

#[cfg(any(test, feature = "guarded"))]
#[derive(Debug, Clone, Copy)]
pub(crate) enum PlanInstallation {
    NotInstalled,
    Unconfirmed,
    Installed,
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
        check: Box<crate::hashline::HashlineCheckResult>,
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

    #[error("Grammar install failed: {message}")]
    GrammarInstall { message: String },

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

    #[cfg(any(test, feature = "guarded"))]
    #[error(
        "File '{}' does not match the planned version. Expected '{expected}', got '{actual}'", path.display()
    )]
    StaleText {
        path: std::path::PathBuf,
        expected: crate::guarded::source::BaseToken,
        actual: crate::guarded::source::BaseToken,
        matches_proposed: bool,
    },

    #[cfg(any(test, feature = "guarded"))]
    #[error("{source}")]
    PlanPublication {
        output: std::path::PathBuf,
        installation: PlanInstallation,
        #[source]
        source: Box<IdenteditError>,
    },

    #[cfg(any(test, feature = "guarded"))]
    #[error("{source}")]
    GuardedInput {
        origins: Vec<crate::guarded::request::Origin>,
        #[source]
        source: Box<IdenteditError>,
    },

    #[cfg(any(test, feature = "guarded"))]
    #[error("{source}")]
    GuardedFailure {
        outcome: GuardedFailure,
        #[source]
        source: Box<IdenteditError>,
    },

    #[error("{source}")]
    EditRequestContext {
        request_pointers: Vec<String>,
        #[source]
        source: Box<IdenteditError>,
    },
}

impl IdenteditError {
    #[cfg(any(test, feature = "guarded"))]
    pub(crate) fn into_edit_failure(self) -> Self {
        match self {
            Self::GuardedFailure { .. } => self,
            source => Self::GuardedFailure {
                outcome: GuardedFailure::Rejected,
                source: Box::new(source),
            },
        }
    }

    #[cfg(any(test, feature = "guarded"))]
    pub(crate) fn with_origins(
        self,
        origins: impl Into<Vec<crate::guarded::request::Origin>>,
    ) -> Self {
        Self::GuardedInput {
            origins: origins.into(),
            source: Box::new(self),
        }
    }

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
