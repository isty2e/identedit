use std::io::Read;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use serde::Serialize;

use crate::apply::guarded::{Mode, Receipt, execute};
use crate::cli::diff::DiffResponse;
use crate::error::IdenteditError;
use crate::guarded::plan::PublishedPlan;

mod edits;
mod read;

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Read one version per file, with optional line windows or structural references.
    Read(Box<read::Args>),
    /// Save a private plan without editing targets. Print a JSON receipt, not the plan.
    Plan {
        /// New plan file. Never replaces an existing entry.
        #[arg(short, long, value_name = "PATH")]
        output: PathBuf,
        #[command(flatten)]
        edits: Box<edits::Args>,
    },
    /// Commit line, boundary, code and configuration edits against the original files.
    Patch(Box<edits::Args>),
}

#[derive(Serialize)]
#[serde(tag = "status", rename = "planned")]
struct PlanResponse<'a> {
    #[serde(flatten)]
    receipt: PublishedPlan<'a>,
}

#[derive(Serialize)]
struct PatchResponse<'a> {
    #[serde(flatten)]
    receipt: Receipt<'a>,
    diff: DiffResponse,
}

impl Command {
    pub(super) fn run(self) -> Result<String, IdenteditError> {
        match self {
            // Reads use guarded diagnostics but have no edit request positions.
            Self::Read(args) => args.run().map_err(|error| error.with_origins([])),
            Self::Plan { output, edits } => {
                let receipt = edits
                    .bind()
                    .and_then(|plan| plan.publish(&output))
                    .map_err(edit_failure)?;
                super::serialize_response(&PlanResponse { receipt })
            }
            Self::Patch(args) => {
                let plan = args.bind().map_err(edit_failure)?;
                let mut receipt = execute(&plan, Mode::Commit).map_err(edit_failure)?;
                let diff = DiffResponse::from_changes(crate::apply::CommittedChanges {
                    files: std::mem::take(&mut receipt.text),
                    ..Default::default()
                });
                super::serialize_response(&PatchResponse { receipt, diff })
            }
        }
    }
}

fn read_input(path: &Path) -> Result<Vec<u8>, IdenteditError> {
    if path == Path::new("-") {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|source| IdenteditError::StdinRead { source })?;
        Ok(bytes)
    } else {
        std::fs::read(path).map_err(|e| IdenteditError::io(path, e))
    }
}

fn edit_failure(error: IdenteditError) -> IdenteditError {
    match error {
        failure @ IdenteditError::GuardedFailure { .. } => failure,
        source => IdenteditError::GuardedFailure {
            outcome: crate::error::GuardedFailure::Rejected,
            source: Box::new(source),
        },
    }
}
