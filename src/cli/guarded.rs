use std::io::Read;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use serde::Serialize;

use crate::apply::guarded::{Mode, Receipt, execute};
use crate::cli::diff::{ColorMode, render_text_diff};
use crate::error::IdenteditError;
use crate::guarded::plan::{FixedPlan, LoadedPlan, PublishedPlan};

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
    /// Check a saved plan without writing. Print JSON with the plan digest and proposed changes.
    Preview {
        /// Plan file from guarded plan, or - for stdin.
        plan: PathBuf,
        /// Print only the unified diff on success.
        #[arg(long, conflicts_with = "no_diff")]
        diff: bool,
        /// Colorize --diff output (default: auto).
        #[arg(long, requires = "diff", value_enum, value_name = "WHEN")]
        color: Option<ColorMode>,
        /// Omit the diff from the JSON preview.
        #[arg(long)]
        no_diff: bool,
    },
    /// Recheck all targets and commit a saved plan without reopening the requests.
    Apply {
        /// Plan file from guarded plan, or - for stdin.
        plan: PathBuf,
        /// Require the exact plan_digest from the reviewed JSON preview.
        #[arg(long, value_name = "DIGEST")]
        expect: Option<blake3::Hash>,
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
struct TextDiff {
    text: String,
}

#[derive(Serialize)]
struct PreviewResponse<'a> {
    plan_digest: String,
    #[serde(flatten)]
    receipt: Receipt<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<TextDiff>,
}

#[derive(Serialize)]
struct CommitResponse<'a> {
    #[serde(flatten)]
    receipt: Receipt<'a>,
    diff: TextDiff,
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
            Self::Preview {
                plan,
                diff,
                color,
                no_diff,
            } => {
                let loaded = load_plan(&plan, None)?;
                let receipt = execute(&loaded.plan, Mode::Preview).map_err(edit_failure)?;
                if diff {
                    return Ok(render_text_diff(
                        &receipt.text,
                        color.unwrap_or(ColorMode::Auto),
                    ));
                }
                let diff = (!no_diff).then(|| TextDiff {
                    text: render_text_diff(&receipt.text, ColorMode::Never),
                });
                super::serialize_response(&PreviewResponse {
                    plan_digest: loaded.digest.to_string(),
                    receipt,
                    diff,
                })
            }
            Self::Patch(args) => commit(&args.bind().map_err(edit_failure)?),
            Self::Apply { plan, expect } => commit(&load_plan(&plan, expect)?.plan),
        }
    }
}

fn load_plan(path: &Path, expected: Option<blake3::Hash>) -> Result<LoadedPlan, IdenteditError> {
    read_input(path)
        .and_then(|bytes| LoadedPlan::decode(&bytes, expected))
        .map_err(edit_failure)
}

fn commit(plan: &FixedPlan) -> Result<String, IdenteditError> {
    let receipt = execute(plan, Mode::Commit).map_err(edit_failure)?;
    let diff = TextDiff {
        text: render_text_diff(&receipt.text, ColorMode::Never),
    };
    super::serialize_response(&CommitResponse { receipt, diff })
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
