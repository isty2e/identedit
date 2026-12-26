use std::io::Read;
use std::path::{Path, PathBuf};

use clap::Subcommand;
use clap::builder::{MapValueParser, PathBufValueParser, TypedValueParser, ValueParserFactory};
use serde::Serialize;

use crate::error::IdenteditError;
use crate::error_response::ErrorContext;
use crate::execute::{EffectReport, Mode, Receipt, execute};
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
    fn context(&self, role: &str, error: IdenteditError) -> IdenteditError {
        match self {
            Self::Stdin => error.with_context(format!("{role} (stdin)")),
            Self::File(path) => error.with_path_context(role, path),
        }
    }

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
pub struct ReportOptions {
    /// Return a compact JSON receipt or execution error on stdout. File effects include versions.
    #[arg(long)]
    json: bool,
    /// Omit only the diff. Use for changes reviewed separately or paths unsuitable for diff headers.
    #[arg(long)]
    no_diff: bool,
}

#[derive(Debug, clap::Args)]
pub struct CommitOptions {
    /// Save a private undo plan at a new path (./- for a file named -).
    ///
    /// Keep the inverse digest for apply --expect. A failed commit can still
    /// leave the plan in place. Check the publication outcome before retrying.
    #[arg(long, value_name = "PATH", value_parser = plan_output())]
    save_inverse: Option<PathBuf>,
    #[command(flatten)]
    report: ReportOptions,
}

#[derive(Debug, Subcommand)]
pub enum Command {
    /// Commit one flag edit or a batch of --request inputs now. Findings do not prevent writes.
    #[command(
        after_help = "Use FILE (--base TOKEN | --current) TARGET OPERATION [BODY] or repeat --request PATH.
No plan or undo setup is required. A successful no-op is still committed.
Use --json for file_effects and result_base. Never repeat a write to recover a missing receipt."
    )]
    Write {
        #[command(flatten)]
        edits: Box<edits::Args>,
        #[command(flatten)]
        options: CommitOptions,
    },
    /// Read numbered lines, structural matches, file versions or possible locations for a diff.
    #[command(
        after_help = "Use --list --lines N near a code line or --list --lines 1- for all syntax nodes.
For JSON and TOML, --list shows the top level; add --config-path to list children.
Without --list a structural lookup must be unique across the file.
If syntax prevents selection, inspect the numbered lines without structural options.
Ranges use line:byte with one-based lines, zero-based bytes and an exclusive end.
Use --from-diff PATH to inspect a failed patch. Choose the target yourself before editing."
    )]
    Read(Box<read::Args>),
    /// Check a fresh edit or a saved plan without writing.
    #[command(
        after_help = "Use the same edits as write or give --plan PATH [--expect DIGEST].
A later write reads the request and replacement text again. Use plan --preview to freeze the edit."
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
        #[command(flatten)]
        report: ReportOptions,
        /// Send only the unified diff to stdout, with digest and diagnostic notices on stderr.
        #[arg(long, conflicts_with_all = ["json", "no_diff"])]
        diff: bool,
        /// Colorize --diff output (default: auto).
        #[arg(long, value_enum, value_name = "WHEN")]
        color: Option<ColorMode>,
    },
    /// Save a private plan without editing targets. Add --preview to check and show the proposal.
    #[command(
        after_help = "Use the same edits as write. For example: identedit plan --preview --request edits.json -o edit.plan
On plan, --no-diff requires --preview. Check the edits separately if you omit the diff.
After a successful save, use the full plan_digest with apply PATH --expect DIGEST.
If reviewing separately, pass that digest to preview --plan PATH --expect DIGEST too."
    )]
    Plan {
        /// New plan file (./- for a file named -). Never replaces an existing entry.
        #[arg(short, long, value_name = "PATH", value_parser = plan_output())]
        output: PathBuf,
        /// Check the fixed edits before saving and include their effects, diagnostics and diff.
        #[arg(long)]
        preview: bool,
        #[command(flatten)]
        report: ReportOptions,
        #[command(flatten)]
        edits: Box<edits::Args>,
    },
    /// Recheck and commit a saved plan or inverse. Findings do not prevent writes.
    Apply {
        /// Saved plan or inverse, or - for stdin.
        #[arg(value_name = "PATH")]
        plan: InputSource,
        /// Require the exact plan_digest from preview or the save receipt.
        /// On mismatch, check the plan path and reviewed digest. Review a replacement anew.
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
    #[serde(flatten)]
    preview: Option<PlanPreview<'a>>,
}

#[derive(Serialize)]
struct PlanPreview<'a> {
    would_change: bool,
    #[serde(flatten)]
    report: EffectReport<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    diff: Option<TextDiff>,
}

#[derive(Serialize)]
struct TextDiff {
    text: String,
}

impl TextDiff {
    fn for_report(receipt: &Receipt<'_>, include_diff: bool) -> Option<Self> {
        include_diff.then(|| Self {
            text: receipt.render_diff(ColorMode::Never),
        })
    }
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

enum View {
    Report(ReportOptions),
    Patch(ColorMode),
}

impl Command {
    pub fn run(self) -> Result<Output, String> {
        Ok(match self {
            Self::Read(args) => return args.run(),
            Self::Plan {
                output,
                edits,
                preview,
                report,
            } => {
                if report.no_diff && !preview {
                    return Err("--no-diff requires --preview on plan".into());
                }
                let requests = edits.required()?;
                let context = ErrorContext {
                    edit: requests.flags(),
                    save_option: Some("-o/--output"),
                    saved_plan: false,
                };
                save_plan(requests, &output, preview, &report).unwrap_or_else(|error| {
                    Output::failure(error.into_edit_failure(), report.json, true, context)
                })
            }
            Self::Preview {
                edits,
                plan,
                expect,
                report,
                diff,
                color,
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
                let view = match (diff, color) {
                    (true, when) => View::Patch(when.unwrap_or(ColorMode::Auto)),
                    (false, None) => View::Report(report),
                    (false, Some(_)) => return Err("--color requires --diff".into()),
                };
                source.run(Mode::Preview, view)
            }
            Self::Write { edits, options } => Source::Fresh(edits.required()?).commit(options),
            Self::Apply {
                plan,
                expect,
                options,
            } => Source::Saved(plan, Some(expect)).commit(options),
        })
    }
}

fn save_plan(
    requests: edits::Requests,
    output: &Path,
    preview: bool,
    options: &ReportOptions,
) -> Result<Output, IdenteditError> {
    let inputs = requests.inputs()?;
    let include_diff = !options.no_diff;
    let plan;
    let (receipt, checked) = if preview {
        plan = FixedPlan::bind(inputs)?;
        let checked = execute(&plan, Mode::Preview, include_diff)?;
        (plan.publish(output)?, Some(checked))
    } else {
        (FixedPlan::bind_and_publish(inputs, output)?, None)
    };

    if !options.json {
        let text = receipt.text("planned").and_then(|line| match checked {
            Some(review) => review.text(line, None),
            None => Ok(line),
        });
        return Ok(Output::text("planned", true, text, Ok(String::new())));
    }
    let preview = checked.map(|review| {
        let diff = TextDiff::for_report(&review, include_diff);
        let (would_change, report) = review.into_preview();
        PlanPreview {
            would_change,
            report,
            diff,
        }
    });
    Ok(Output::json(
        "planned",
        true,
        &PlanResponse { receipt, preview },
    ))
}

impl Source {
    fn commit(self, options: CommitOptions) -> Output {
        let mode = options
            .save_inverse
            .as_deref()
            .map_or(Mode::Commit, Mode::CommitWithInverse);
        self.run(mode, View::Report(options.report))
    }

    fn run(self, mode: Mode<'_>, view: View) -> Output {
        let effectful = !matches!(mode, Mode::Preview);
        let (json, include_diff) = match &view {
            View::Report(report) => (report.json, !report.no_diff),
            View::Patch(_) => (false, true),
        };
        let context = ErrorContext {
            edit: match &self {
                Self::Fresh(requests) => requests.flags(),
                Self::Saved(..) => None,
            },
            save_option: matches!(mode, Mode::CommitWithInverse(_)).then_some("--save-inverse"),
            saved_plan: matches!(self, Self::Saved(..)),
        };
        let failure = |error: IdenteditError| {
            Output::failure(error.into_edit_failure(), json, effectful, context)
        };
        let (plan, plan_digest) = match self.bind(if effectful { "apply plan" } else { "--plan" }) {
            Ok(bound) => bound,
            Err(error) => return failure(error),
        };
        let receipt = match execute(&plan, mode, include_diff) {
            Ok(receipt) => receipt,
            Err(error) => return failure(error),
        };
        let status = receipt.status();
        if let View::Patch(color) = view {
            return Output::text(
                status,
                false,
                Ok(receipt.render_diff(color)),
                receipt.notices(plan_digest),
            );
        }
        if !json {
            return Output::text(
                status,
                effectful,
                receipt.text(String::new(), plan_digest),
                Ok(String::new()),
            );
        }
        let diff = TextDiff::for_report(&receipt, include_diff);
        Output::json(
            status,
            effectful,
            &ExecutionResponse {
                source: matches!(mode, Mode::Preview).then_some(if plan_digest.is_some() {
                    "plan"
                } else {
                    "request"
                }),
                plan_digest: plan_digest.map(|digest| digest.to_string()),
                receipt,
                diff,
            },
        )
    }

    fn bind(self, plan_role: &str) -> Result<(FixedPlan, Option<blake3::Hash>), IdenteditError> {
        Ok(match self {
            Self::Fresh(requests) => (FixedPlan::bind(requests.inputs()?)?, None),
            Self::Saved(source, expected) => {
                let loaded = source
                    .read()
                    .and_then(|bytes| LoadedPlan::decode(&bytes, expected))
                    .map_err(|error| source.context(plan_role, error))?;
                (loaded.plan, Some(loaded.digest))
            }
        })
    }
}

fn json_line(value: &impl Serialize) -> serde_json::Result<String> {
    serde_json::to_string(value).map(|json| json + "\n")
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
        effectful: bool,
        stdout: serde_json::Result<String>,
        stderr: serde_json::Result<String>,
    ) -> Self {
        Self {
            code: 0,
            status,
            effectful,
            streams: stdout.and_then(|out| stderr.map(|err| (out, err))),
        }
    }

    fn json(status: &'static str, effectful: bool, value: &impl Serialize) -> Self {
        Self {
            code: 0,
            status,
            effectful,
            streams: json_line(value).map(|line| (line, String::new())),
        }
    }

    fn failure(error: IdenteditError, json: bool, effectful: bool, context: ErrorContext) -> Self {
        let response = crate::error_response::error_response(&error, context);
        let status = response.status();
        let streams = if json {
            json_line(&response).map(|line| (line, String::new()))
        } else {
            response.text().map(|text| (String::new(), text))
        };
        Self {
            code: 1,
            status,
            effectful,
            streams,
        }
    }
}
