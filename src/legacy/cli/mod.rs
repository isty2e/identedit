use crate::legacy::cli::apply::ApplyCommandOutput;
use crate::legacy::cli::edit::EditCommandOutput;
use crate::legacy::cli::patch::PatchCommandOutput;
use crate::legacy::cli::read::ReadCommandOutput;
use crate::legacy::error::IdenteditError;
use clap::Subcommand;

mod apply;
mod diff;
mod edit;
mod edit_build;
mod edit_intent;
mod error_response;
mod line_patch;
mod merge;
mod merge_plan;
mod node_selection;
mod patch;
mod read;
mod read_select;

#[derive(Debug, Subcommand)]
pub(crate) enum Command {
    #[command(about = "Read file structure/content with node or line identities")]
    Read(read::ReadArgs),
    #[command(about = "Build an edit plan from canonical targets")]
    Edit(Box<edit::EditArgs>),
    #[command(about = "Commit a prepared edit plan to one or more files")]
    Apply(apply::ApplyArgs),
    #[command(about = "Merge multiple edit plans with strict conflict checks")]
    Merge(merge::MergeArgs),
    #[command(display_order = 100)]
    #[command(about = "One-shot single-target patch (build + apply)")]
    Patch(Box<patch::PatchArgs>),
}

impl Command {
    pub(crate) fn run(self) -> Result<String, String> {
        self.execute()
            .map_err(|error| error_response::render_error_response(&error))
    }

    fn execute(self) -> Result<String, IdenteditError> {
        match self {
            Self::Read(args) => match read::run_read(args)? {
                ReadCommandOutput::Text(output) => Ok(output),
                ReadCommandOutput::Json(response) => serde_json::to_string_pretty(&response)
                    .map_err(|source| IdenteditError::ResponseSerialization { source }),
            },
            Self::Edit(args) => match edit::run_edit(*args)? {
                EditCommandOutput::Changeset(response) => serialize_response(&response),
                EditCommandOutput::FailedDiff(response) => serialize_response(&response),
            },
            Self::Apply(args) => match apply::run_apply(args)? {
                ApplyCommandOutput::Text(output) => Ok(output),
                ApplyCommandOutput::Json(response) => serialize_response(&response),
            },
            Self::Merge(args) => {
                let response = merge::run_merge(args)?;
                serde_json::to_string_pretty(&response)
                    .map_err(|source| IdenteditError::ResponseSerialization { source })
            }
            Self::Patch(args) => match patch::run_patch(*args)? {
                PatchCommandOutput::Text(output) => Ok(output),
                PatchCommandOutput::Json(response) => serialize_response(&response),
            },
        }
    }
}

fn serialize_response(response: &impl serde::Serialize) -> Result<String, IdenteditError> {
    serde_json::to_string_pretty(response)
        .map_err(|source| IdenteditError::ResponseSerialization { source })
}
