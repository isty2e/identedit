use clap::{Parser, Subcommand};

use crate::cli::apply::ApplyCommandOutput;
use crate::cli::edit::EditCommandOutput;
use crate::cli::patch::PatchCommandOutput;
use crate::cli::read::ReadCommandOutput;
use crate::error::IdenteditError;

mod apply;
mod diff;
mod edit;
mod edit_build;
mod edit_intent;
mod error_response;
mod grammar;
#[cfg(any(test, feature = "guarded"))]
mod guarded;
mod line_patch;
mod merge;
mod merge_plan;
mod node_selection;
mod patch;
mod read;
mod read_select;

pub use error_response::render_error_response;

#[derive(Debug, Parser)]
#[command(name = "identedit", version)]
#[command(about = "Agent-oriented editing engine")]
#[command(
    long_about = "Agent-oriented structural and line-based editing engine. Canonical flow: read -> edit -> apply, with patch for one-shot edits."
)]
pub struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[cfg(any(test, feature = "guarded"))]
    #[command(
        subcommand,
        about = "Try the guarded editing protocol (development builds only)"
    )]
    Guarded(guarded::Command),
    #[command(about = "Read file structure/content with node or line identities")]
    Read(read::ReadArgs),
    #[command(about = "Build an edit plan from canonical targets")]
    Edit(Box<edit::EditArgs>),
    #[command(about = "Commit a prepared edit plan to one or more files")]
    Apply(apply::ApplyArgs),
    #[command(about = "Merge multiple edit plans with strict conflict checks")]
    Merge(merge::MergeArgs),
    #[command(about = "Install dynamic tree-sitter grammars")]
    Grammar(grammar::GrammarArgs),
    #[command(about = "One-shot single-target patch (build + apply)")]
    Patch(Box<patch::PatchArgs>),
}

pub fn run_cli(cli: Cli) -> Result<String, IdenteditError> {
    match cli.command {
        #[cfg(any(test, feature = "guarded"))]
        Commands::Guarded(command) => command.run(),
        Commands::Read(args) => match read::run_read(args)? {
            ReadCommandOutput::Text(output) => Ok(output),
            ReadCommandOutput::Json(response) => serde_json::to_string_pretty(&response)
                .map_err(|source| IdenteditError::ResponseSerialization { source }),
        },
        Commands::Edit(args) => match edit::run_edit(*args)? {
            EditCommandOutput::Changeset(response) => serialize_response(&response),
            EditCommandOutput::FailedDiff(response) => serialize_response(&response),
        },
        Commands::Apply(args) => match apply::run_apply(args)? {
            ApplyCommandOutput::Text(output) => Ok(output),
            ApplyCommandOutput::Json(response) => serialize_response(&response),
        },
        Commands::Merge(args) => {
            let response = merge::run_merge(args)?;
            serde_json::to_string_pretty(&response)
                .map_err(|source| IdenteditError::ResponseSerialization { source })
        }
        Commands::Grammar(args) => {
            let response = grammar::run_grammar(args)?;
            serde_json::to_string_pretty(&response)
                .map_err(|source| IdenteditError::ResponseSerialization { source })
        }
        Commands::Patch(args) => match patch::run_patch(*args)? {
            PatchCommandOutput::Text(output) => Ok(output),
            PatchCommandOutput::Json(response) => serialize_response(&response),
        },
    }
}

fn serialize_response(response: &impl serde::Serialize) -> Result<String, IdenteditError> {
    serde_json::to_string_pretty(response)
        .map_err(|source| IdenteditError::ResponseSerialization { source })
}
