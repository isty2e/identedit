use std::io::Read;
use std::path::PathBuf;

use clap::Subcommand;
use clap::builder::{MapValueParser, PathBufValueParser, TypedValueParser, ValueParserFactory};
use serde::Serialize;

use crate::error::IdenteditError;
use crate::execute::{Mode, Receipt, execute, preview_text};
use crate::plan::{FixedPlan, LoadedPlan, PublishedPlan};
use identedit_common::diff::{ColorMode, render_text_diff};

mod edits;
mod read;

/// A file or stdin. For arguments that accept either, only the literal `-` selects stdin.
#[derive(Debug, Clone)]
pub enum InputSource {
    Stdin,
    File(PathBuf),
}

impl ValueParserFactory for InputSource {
    type Parser = MapValueParser<PathBufValueParser, fn(PathBuf) -> Self>;

    fn value_parser() -> Self::Parser {
        PathBufValueParser::new().map(|path| {
            // Path equality would also accept -/ and -/. as the stdin token.
            if path.as_os_str() == "-" {
                Self::Stdin
            } else {
                Self::File(path)
            }
        })
    }
}

impl InputSource {
    fn read(&self) -> Result<Vec<u8>, IdenteditError> {
        match self {
            Self::File(path) => std::fs::read(path).map_err(|e| IdenteditError::io(path, e)),
            Self::Stdin => {
                let mut bytes = Vec::new();
                std::io::stdin()
                    .read_to_end(&mut bytes)
                    .map_err(|source| IdenteditError::StdinRead { source })?;
                Ok(bytes)
            }
        }
    }
}

fn plan_output() -> impl TypedValueParser<Value = PathBuf> {
    InputSource::value_parser().try_map(|source| match source {
        InputSource::File(path) => Ok(path),
        InputSource::Stdin => Err("Use ./- for a file named -; bare - denotes stdin"),
    })
}

#[derive(Debug, clap::Args)]
pub struct CommitOptions {
    /// Save a private undo plan at a new path (./- for a file named -).
    ///
    /// Keep inverse.plan_digest for apply --expect. A failed commit can still
    /// leave the plan in place. Check error.publication before retrying.
    #[arg(long, value_name = "PATH", value_parser = plan_output())]
    save_inverse: Option<PathBuf>,
    /// Omit the diff but keep file effects, diagnostics and locations.
    #[arg(long)]
    no_diff: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Read a file version with lines, structural references or possible locations for a diff.
    #[command(
        after_help = "Inspect a failed patch with --from-diff instead of --mode. No edits are selected or applied.
With --json, pair a chosen candidate's target with its block's op and keep the
returned file and base for plan or patch."
    )]
    Read(Box<read::Args>),
    /// Save a private plan without editing targets. Print a JSON receipt with status planned.
    Plan {
        /// New plan file (./- for a file named -). Never replaces an existing entry.
        #[arg(short, long, value_name = "PATH", value_parser = plan_output())]
        output: PathBuf,
        #[command(flatten)]
        edits: Box<edits::Args>,
    },
    /// Check a saved plan without writing. JSON reports status preview, plan_digest, file_effects and would_change.
    ///
    /// Inspect diagnostics on structural file_effects rows. Syntax findings do not block apply.
    Preview {
        /// Saved plan or inverse, or - for stdin.
        plan: InputSource,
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
    /// Recheck and commit a saved plan without reopening the requests. A no-op reports status committed.
    ///
    /// A committed result may include syntax findings. Check status before acting on diagnostics.
    Apply {
        /// Saved plan or inverse, or - for stdin.
        plan: InputSource,
        /// Require the exact plan_digest from a JSON preview or a saved plan receipt.
        #[arg(long, value_name = "DIGEST")]
        expect: Option<blake3::Hash>,
        #[command(flatten)]
        options: CommitOptions,
    },
    /// Commit line, boundary, code and configuration edits. A no-op reports status committed.
    ///
    /// Check file_effects for syntax diagnostics. Findings do not prevent a commit.
    #[command(
        after_help = r#"Check Cargo.toml without editing it (from the repository root):
  echo '{"version":1,"files":[{"file":"Cargo.toml","base":"current","edits":[]}]}' |
    identedit guarded patch --request - --no-diff | jq -e '.status == "committed"'"#
    )]
    Patch {
        #[command(flatten)]
        edits: Box<edits::Args>,
        #[command(flatten)]
        options: CommitOptions,
    },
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

impl TextDiff {
    fn for_json(receipt: &Receipt<'_>, no_diff: bool) -> Option<Self> {
        (!no_diff).then(|| Self {
            text: render_text_diff(&receipt.text, ColorMode::Never),
        })
    }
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
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<TextDiff>,
}

impl Command {
    pub fn run(self) -> Result<String, String> {
        self.execute()
            .map_err(|error| crate::error_response::render_error_response(&error))
    }

    fn execute(self) -> Result<String, IdenteditError> {
        match self {
            Self::Read(args) => args.run(),
            Self::Plan { output, edits } => {
                let receipt = edits
                    .bind()
                    .and_then(|plan| plan.publish(&output))
                    .map_err(IdenteditError::into_edit_failure)?;
                serialize_response(&PlanResponse { receipt })
            }
            Self::Preview {
                plan,
                diff,
                color,
                no_diff,
            } => {
                let loaded = load_plan(&plan, None)?;
                if diff {
                    let text =
                        preview_text(&loaded.plan).map_err(IdenteditError::into_edit_failure)?;
                    return Ok(render_text_diff(&text, color.unwrap_or(ColorMode::Auto)));
                }
                let receipt = execute(&loaded.plan, Mode::Preview)
                    .map_err(IdenteditError::into_edit_failure)?;
                let diff = TextDiff::for_json(&receipt, no_diff);
                serialize_response(&PreviewResponse {
                    plan_digest: loaded.digest.to_string(),
                    receipt,
                    diff,
                })
            }
            Self::Patch { edits, options } => commit(
                &edits.bind().map_err(IdenteditError::into_edit_failure)?,
                options,
            ),
            Self::Apply {
                plan,
                expect,
                options,
            } => commit(&load_plan(&plan, expect)?.plan, options),
        }
    }
}

fn load_plan(
    source: &InputSource,
    expected: Option<blake3::Hash>,
) -> Result<LoadedPlan, IdenteditError> {
    source
        .read()
        .and_then(|bytes| LoadedPlan::decode(&bytes, expected))
        .map_err(IdenteditError::into_edit_failure)
}

fn commit(plan: &FixedPlan, options: CommitOptions) -> Result<String, IdenteditError> {
    let mode = options
        .save_inverse
        .as_deref()
        .map_or(Mode::Commit, Mode::CommitWithInverse);
    let receipt = execute(plan, mode).map_err(IdenteditError::into_edit_failure)?;
    let diff = TextDiff::for_json(&receipt, options.no_diff);
    serialize_response(&CommitResponse { receipt, diff })
}

fn serialize_response(response: &impl serde::Serialize) -> Result<String, IdenteditError> {
    serde_json::to_string_pretty(response)
        .map_err(|source| IdenteditError::ResponseSerialization { source })
}
