use identedit_common::path::PathValue;
use std::path::Path;

use serde::Serialize;
use thiserror::Error;

#[derive(Debug, Serialize)]
#[serde(tag = "status", rename_all = "snake_case")]
pub(crate) enum GuardedFailure {
    Rejected,
    RolledBack {
        restored: Vec<PathValue>,
    },
    RollbackFailed {
        restored: Vec<PathValue>,
        unresolved: Vec<PathValue>,
    },
}

#[derive(Debug, Clone, Copy)]
pub(crate) enum PlanInstallation {
    NotInstalled,
    Unconfirmed,
    Installed,
}

const INDEPENDENT_COPY_HINT: &str = "To separate this name intentionally, make a new copy and verify that its bytes match and its link count is 1.";

#[derive(Debug, Error)]
pub(crate) enum IdenteditError {
    #[error(transparent)]
    Common(#[from] identedit_common::Error),
    #[error("Failed to read stdin: {source}")]
    StdinRead {
        #[source]
        source: std::io::Error,
    },

    #[error(
        "File {path} has {count} hard links. Replacing it would split them. Look for other names with the same file ID on this volume. {INDEPENDENT_COPY_HINT}"
    )]
    HardLinked { path: PathValue, count: u64 },

    #[error(
        "Cannot verify a single hard link for {path}: {source}. Check which file the path now names. If this filesystem cannot report link counts, copies here will also fail this check. {INDEPENDENT_COPY_HINT}"
    )]
    LinkCountUnavailable {
        path: PathValue,
        #[source]
        source: std::io::Error,
    },

    #[error("Invalid request: {message}")]
    InvalidRequest { message: String },

    #[error(
        "No bundled parser for {file}. Use identedit read to inspect the numbered lines, then edit with --base and --lines."
    )]
    NoProvider { file: PathValue },

    #[error("No target matched selector '{selector}' in file {file}")]
    TargetMissingSelector { selector: String, file: PathValue },

    #[error(
        "Multiple targets matched selector '{selector}' in file {file} ({candidates} candidates)"
    )]
    AmbiguousTargetSelector {
        selector: String,
        file: PathValue,
        candidates: usize,
        details: Option<Box<crate::nodes::Candidates>>,
    },
    #[error(
        "File {path} does not match the expected source hash. Expected hash '{expected_hash}', got '{actual_hash}'"
    )]
    FilePreconditionFailed {
        path: PathValue,
        expected_hash: String,
        actual_hash: String,
    },

    #[error(
        "File {path} does not match the planned version. Expected '{expected}', got '{actual}'"
    )]
    StaleText {
        path: PathValue,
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
            path: path.to_owned(),
        }
        .into()
    }
}
