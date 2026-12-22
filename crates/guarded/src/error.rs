use std::path::Path;

use serde::Serialize;
use thiserror::Error;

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

fn recovery_paths<S: serde::Serializer>(
    paths: &[std::path::PathBuf],
    serializer: S,
) -> Result<S::Ok, S::Error> {
    #[derive(Serialize)]
    struct Name<'a>(#[serde(serialize_with = "crate::source::report_path")] &'a Path);
    serializer.collect_seq(paths.iter().map(|path| Name(path)))
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum PlanInstallation {
    NotInstalled,
    Unconfirmed,
    Installed,
}

#[derive(Debug, Error)]
pub(crate) enum IdenteditError {
    #[error(transparent)]
    Common(#[from] identedit_common::Error),
    #[error("Failed to read stdin: {source}")]
    StdinRead {
        #[source]
        source: std::io::Error,
    },

    #[error("Failed to serialize response JSON: {source}")]
    ResponseSerialization {
        #[source]
        source: serde_json::Error,
    },

    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },

    #[error("No target matched selector '{selector}' in file '{file}'")]
    TargetMissingSelector { selector: String, file: String },

    #[error(
        "Multiple targets matched selector '{selector}' in file '{file}' ({candidates} candidates)"
    )]
    AmbiguousTargetSelector {
        selector: String,
        file: String,
        candidates: usize,
    },
    #[error(
        "File '{path}' does not match the expected source hash. Expected hash '{expected_hash}', got '{actual_hash}'"
    )]
    FilePreconditionFailed {
        path: String,
        expected_hash: String,
        actual_hash: String,
    },

    #[error(
        "File '{}' does not match the planned version. Expected '{expected}', got '{actual}'", path.display()
    )]
    StaleText {
        path: std::path::PathBuf,
        expected: crate::source::BaseToken,
        actual: crate::source::BaseToken,
        matches_proposed: bool,
    },

    #[error("{source}")]
    PlanPublication {
        output: std::path::PathBuf,
        installation: PlanInstallation,
        #[source]
        source: Box<IdenteditError>,
    },

    #[error("{source}")]
    GuardedInput {
        origins: Vec<crate::request::Origin>,
        #[source]
        source: Box<IdenteditError>,
    },

    #[error("{source}")]
    GuardedFailure {
        outcome: GuardedFailure,
        #[source]
        source: Box<IdenteditError>,
    },
}

impl IdenteditError {
    pub(crate) fn into_edit_failure(self) -> Self {
        match self {
            Self::GuardedFailure { .. } => self,
            source => Self::GuardedFailure {
                outcome: GuardedFailure::Rejected,
                source: Box::new(source),
            },
        }
    }

    pub(crate) fn with_origins(self, origins: impl Into<Vec<crate::request::Origin>>) -> Self {
        Self::GuardedInput {
            origins: origins.into(),
            source: Box::new(self),
        }
    }

    pub(crate) fn io(path: &Path, source: std::io::Error) -> Self {
        identedit_common::Error::io(path, source).into()
    }

    pub(crate) fn changed(path: &Path) -> Self {
        identedit_common::Error::PathChanged {
            path: path.display().to_string(),
        }
        .into()
    }
}
