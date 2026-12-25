use std::io::Read;
use std::path::PathBuf;

use clap::Subcommand;
use clap::builder::{MapValueParser, PathBufValueParser, TypedValueParser, ValueParserFactory};
use serde::Serialize;

use crate::error::IdenteditError;
use crate::execute::{Mode, Receipt, execute};
use crate::plan::{FixedPlan, LoadedPlan, PublishedPlan};
use identedit_common::diff::ColorMode;

mod address;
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
    /// Omit the diff for the entire batch. Keep file effects, diagnostics and locations.
    /// Use this for non-Unicode names and other paths that cannot appear in diff headers.
    #[arg(long)]
    no_diff: bool,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Read numbered lines, structural matches, file versions or possible locations for a diff.
    #[command(
        after_help = "Use --list --lines N near a code line or --list --lines 1- for all syntax nodes.
For JSON and TOML, --list shows the top level; add --config-path to list children.
Without --list a structural lookup must be unique across the file.
Ranges use line:byte with one-based lines, zero-based bytes and an exclusive end.
Use --from-diff PATH to inspect a failed patch. Choose the target yourself before editing."
    )]
    Read(Box<read::Args>),
    /// Check a fresh edit or a saved plan without writing. JSON by default.
    #[command(
        after_help = "Use FILE (--base TOKEN | --current) TARGET OPERATION [BODY], repeat --request PATH,
or give --plan PATH [--expect DIGEST]. Example: identedit preview a.py --current --kind function_definition --name f --delete"
    )]
    Preview {
        #[command(flatten)]
        edits: Box<edits::Args>,
        /// Load a saved plan or inverse instead of a fresh edit. Use - for stdin.
        #[arg(long, value_name = "PATH")]
        plan: Option<InputSource>,
        /// Require this digest when checking a saved plan.
        #[arg(long, value_name = "DIGEST")]
        expect: Option<blake3::Hash>,
        /// Send only the unified diff to stdout, with digest and diagnostic notices on stderr.
        #[arg(long)]
        diff: bool,
        /// Colorize --diff output (default: auto).
        #[arg(long, value_enum, value_name = "WHEN")]
        color: Option<ColorMode>,
        /// Omit the diff for the entire batch. Keep file effects, diagnostics and locations.
        /// Use this for non-Unicode names and other paths that cannot appear in diff headers.
        #[arg(long)]
        no_diff: bool,
    },
    /// Commit one flag edit or a batch of --request inputs now. Findings do not prevent writes.
    #[command(
        after_help = "Use the same request as preview. Check status before inspecting file_effects.
A successful no-op reports committed with changed=false. Never retry blindly after losing a receipt."
    )]
    Write {
        #[command(flatten)]
        edits: Box<edits::Args>,
        #[command(flatten)]
        options: CommitOptions,
    },
    /// Save a private plan without editing targets. Keep plan_digest for preview and apply.
    Plan {
        /// New plan file (./- for a file named -). Never replaces an existing entry.
        #[arg(short, long, value_name = "PATH", value_parser = plan_output())]
        output: PathBuf,
        #[command(flatten)]
        edits: Box<edits::Args>,
    },
    /// Recheck and commit a saved plan or inverse. Findings do not prevent writes.
    Apply {
        /// Saved plan or inverse, or - for stdin.
        #[arg(value_name = "PATH")]
        plan: InputSource,
        /// Require the exact plan_digest from preview or the save receipt.
        #[arg(long, value_name = "DIGEST")]
        expect: blake3::Hash,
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

#[derive(Serialize)]
struct ExecutionResponse<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    source: Option<&'static str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plan_digest: Option<String>,
    #[serde(flatten)]
    receipt: Receipt<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<TextDiff>,
}

enum Source {
    Fresh(edits::Requests),
    Saved(InputSource, Option<blake3::Hash>),
}

enum Action {
    Preview {
        color: Option<ColorMode>,
        no_diff: bool,
    },
    Commit(CommitOptions),
}

impl Command {
    pub fn run(self) -> Result<Output, String> {
        let (source, action) = match self {
            Self::Read(args) => return args.run(),
            Self::Plan { output, edits } => {
                let result = edits
                    .required()?
                    .inputs()
                    .and_then(|inputs| FixedPlan::bind_and_publish(inputs, &output));
                return Ok(match result {
                    Ok(receipt) => Output::json(
                        "planned",
                        true,
                        serde_json::to_string_pretty(&PlanResponse { receipt }),
                    ),
                    Err(error) => Output::failure(error.into_edit_failure(), false, true),
                });
            }
            Self::Preview {
                edits,
                plan,
                expect,
                diff,
                color,
                no_diff,
            } => {
                let source = match (edits.prepare()?, plan, expect) {
                    (Some(requests), None, None) => Source::Fresh(requests),
                    (None, Some(source), expected) => Source::Saved(source, expected),
                    (_, None, Some(_)) => return Err("--expect requires --plan PATH".into()),
                    _ => {
                        return Err(
                            "Choose a flag edit, --request PATH or preview --plan PATH".into()
                        );
                    }
                };
                let color = match (diff, no_diff, color) {
                    (true, false, when) => Some(when.unwrap_or(ColorMode::Auto)),
                    (false, _, None) => None,
                    (false, _, Some(_)) => return Err("--color requires --diff".into()),
                    (true, true, _) => return Err("Choose --diff or --no-diff".into()),
                };
                (source, Action::Preview { color, no_diff })
            }
            Self::Write { edits, options } => {
                (Source::Fresh(edits.required()?), Action::Commit(options))
            }
            Self::Apply {
                plan,
                expect,
                options,
            } => (Source::Saved(plan, Some(expect)), Action::Commit(options)),
        };
        let text = matches!(action, Action::Preview { color: Some(_), .. });
        let effectful = matches!(action, Action::Commit(_));
        Ok(source
            .execute(action)
            .unwrap_or_else(|error| Output::failure(error.into_edit_failure(), text, effectful)))
    }
}

impl Source {
    fn execute(self, action: Action) -> Result<Output, IdenteditError> {
        let (plan, plan_digest) = match self {
            Self::Fresh(requests) => (FixedPlan::bind(requests.inputs()?)?, None),
            Self::Saved(source, expected) => {
                let loaded = LoadedPlan::decode(&source.read()?, expected)?;
                (loaded.plan, Some(loaded.digest))
            }
        };
        let (mode, no_diff, source, status) = match &action {
            Action::Preview { no_diff, .. } => (
                Mode::Preview,
                *no_diff,
                Some(if plan_digest.is_some() {
                    "plan"
                } else {
                    "request"
                }),
                "preview",
            ),
            Action::Commit(options) => (
                options
                    .save_inverse
                    .as_deref()
                    .map_or(Mode::Commit, Mode::CommitWithInverse),
                options.no_diff,
                None,
                "committed",
            ),
        };
        let receipt = execute(&plan, mode, !no_diff)?;
        if let Action::Preview {
            color: Some(color), ..
        } = action
        {
            let text = receipt.render_diff(color);
            let notices = receipt.notices(plan_digest);
            return Ok(Output::text("preview", Ok(text), notices));
        }
        let diff = (!no_diff).then(|| TextDiff {
            text: receipt.render_diff(ColorMode::Never),
        });
        Ok(Output::json(
            status,
            matches!(action, Action::Commit(_)),
            serde_json::to_string_pretty(&ExecutionResponse {
                source,
                plan_digest: plan_digest.map(|digest| digest.to_string()),
                receipt,
                diff,
            }),
        ))
    }
}

/// Keep the operation outcome available even if encoding or delivery fails.
pub struct Output {
    pub code: u8,
    pub status: &'static str,
    pub effectful: bool,
    pub streams: serde_json::Result<(String, String)>,
}

impl Output {
    fn text(
        status: &'static str,
        stdout: serde_json::Result<String>,
        stderr: serde_json::Result<String>,
    ) -> Self {
        Self {
            code: 0,
            status,
            effectful: false,
            streams: stdout.and_then(|out| stderr.map(|err| (out, err))),
        }
    }

    fn json(status: &'static str, effectful: bool, result: serde_json::Result<String>) -> Self {
        Self {
            code: 0,
            status,
            effectful,
            streams: result.map(|json| (json + "\n", String::new())),
        }
    }

    fn failure(error: IdenteditError, text: bool, effectful: bool) -> Self {
        use crate::error::GuardedFailure;
        let status = match &error {
            IdenteditError::GuardedFailure { outcome, .. } => match outcome {
                GuardedFailure::Rejected => "rejected",
                GuardedFailure::RolledBack { .. } => "rolled_back",
                GuardedFailure::RollbackFailed { .. } => "rollback_failed",
            },
            _ => "failed",
        };
        let streams = crate::error_response::render_error_response(&error).map(|json| {
            if text {
                (String::new(), json + "\n")
            } else {
                (json + "\n", String::new())
            }
        });
        Self {
            code: 1,
            status,
            effectful,
            streams,
        }
    }
}
