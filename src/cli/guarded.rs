use std::io::Read;
use std::path::Path;

use clap::Subcommand;
use serde::Serialize;

use crate::apply::guarded::{Mode, Receipt, execute};
use crate::cli::diff::DiffResponse;
use crate::error::IdenteditError;
use crate::guarded::plan::FixedPlan;

mod patch;
mod read;

#[derive(Debug, Subcommand)]
pub(super) enum Command {
    /// Read one version per file, with optional line windows or structural references.
    Read(Box<read::Args>),
    /// Commit line, boundary, code and configuration edits against the original files.
    Patch(Box<patch::Args>),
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
            Self::Patch(args) => {
                let plan = args
                    .inputs()
                    .and_then(FixedPlan::bind)
                    .map_err(patch_failure)?;
                let mut receipt = execute(&plan, Mode::Commit).map_err(patch_failure)?;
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

fn patch_failure(error: IdenteditError) -> IdenteditError {
    match error {
        failure @ IdenteditError::GuardedFailure { .. } => failure,
        source => IdenteditError::GuardedFailure {
            outcome: crate::error::GuardedFailure::Rejected,
            source: Box::new(source),
        },
    }
}
