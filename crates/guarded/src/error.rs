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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum PublicationCause {
    Output,
    Other,
}

const INDEPENDENT_COPY_HINT: &str = "To separate this name intentionally, make a new copy and verify that its bytes match and its link count is 1.";

#[derive(Debug, Error)]
pub(crate) enum IdenteditError {
    #[error(transparent)]
    Common(#[from] identedit_common::Error),
    #[error("Failed to read stdin: {source}. Check the pipe and its producer")]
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
        "No bundled parser for this format. Use identedit read to inspect the numbered lines, then edit with --base and --lines."
    )]
    NoProvider,

    #[error(
        "No target matched {selector}. Check the path or inspect available targets with read --list (for code, add --kind, --name or --lines)"
    )]
    TargetMissingSelector {
        selector: String,
        literal_path: Option<crate::nodes::ConfigPath>,
    },

    #[error(
        "Multiple targets matched {selector} ({candidates} candidates). If unsure, inspect with read FILE --base B --lines L-M. Use --base B --ref R with the reported base and chosen reference"
    )]
    AmbiguousTargetSelector {
        selector: String,
        candidates: usize,
        details: Option<Box<crate::nodes::Candidates>>,
    },
    #[error(
        "File {path} does not match the required base. Read it again and confirm the target before rebuilding; do not just substitute a new base"
    )]
    FilePreconditionFailed { path: PathValue },

    #[error(
        "File {path} differs from the plan's input. matches_proposed compares only this file with its proposed bytes; it cannot confirm a batch commit. Read the file again and confirm the target before rebuilding"
    )]
    StaleText {
        path: PathValue,
        expected: crate::source::SourceVersion,
        actual: crate::source::SourceVersion,
        matches_proposed: bool,
    },

    #[error("{source}")]
    PlanPublication {
        output: std::path::PathBuf,
        installation: PlanInstallation,
        cause: PublicationCause,
        #[source]
        source: Box<IdenteditError>,
    },

    #[error("{label}: {source}")]
    InputContext {
        label: String,
        #[source]
        source: Box<IdenteditError>,
    },

    #[error("{source}")]
    GuardedInput {
        origins: Vec<crate::request::Origin>,
        file: Option<PathValue>,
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
    pub(crate) fn with_context(self, label: impl Into<String>) -> Self {
        Self::InputContext {
            label: label.into(),
            source: Box::new(self),
        }
    }

    pub(crate) fn with_path_context(self, role: &str, path: &Path) -> Self {
        if self.names_path(path) {
            self.with_context(role)
        } else {
            self.with_context(format!("{role} {}", PathValue(path)))
        }
    }

    pub(crate) fn names_path(&self, operand: &Path) -> bool {
        use identedit_common::Error;
        let path = match self {
            Self::Common(
                Error::Io { path, .. } | Error::PathChanged { path } | Error::ResourceBusy { path },
            ) => path.as_path(),
            Self::HardLinked { path, .. }
            | Self::LinkCountUnavailable { path, .. }
            | Self::StaleText { path, .. }
            | Self::FilePreconditionFailed { path } => path.as_ref(),
            Self::GuardedInput { source, .. } | Self::InputContext { source, .. } => {
                return source.names_path(operand);
            }
            _ => return false,
        };
        path.as_os_str() == operand.as_os_str()
    }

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
            file: None,
            source: Box::new(self),
        }
    }

    pub(crate) fn at_file(self, path: &Path) -> Self {
        let mut located = match self {
            Self::GuardedInput { .. } => self,
            _ => self.with_origins([]),
        };
        if let Self::GuardedInput { file, origins, .. } = &mut located
            && origins.iter().all(|origin| origin.target().is_none())
        {
            *file = Some(PathValue(path.as_os_str().to_owned()));
        }
        located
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
