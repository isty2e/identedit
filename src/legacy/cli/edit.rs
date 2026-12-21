use clap::Args;

use crate::legacy::changeset::MultiFileChangeset;
use crate::legacy::cli::edit_intent::{
    EditIntentArgs, FailedDiffResponse, PreparedEditIntent, parse_flag_edit_intent,
    prepare_failed_diff_handoff,
};
use crate::legacy::error::IdenteditError;

#[derive(Debug, Args)]
pub struct EditArgs {
    #[arg(
        long,
        help = "Compile guarded targets or unique symbol/selector intents from stdin JSON"
    )]
    pub json: bool,
    #[command(flatten)]
    pub(crate) intent: EditIntentArgs,
    #[arg(
        long,
        help = "Emit verbose preview fields (old_text) instead of compact fields"
    )]
    pub verbose: bool,
}

pub(super) enum EditCommandOutput {
    Changeset(MultiFileChangeset),
    FailedDiff(FailedDiffResponse),
}

pub fn run_edit(args: EditArgs) -> Result<EditCommandOutput, IdenteditError> {
    if args.intent.from_diff.is_some() {
        if args.json || args.verbose {
            return Err(IdenteditError::InvalidRequest {
                message:
                    "--from-diff is a preview-only flag workflow and cannot be combined with --json or --verbose."
                        .to_string(),
            });
        }
        let response = prepare_failed_diff_handoff(&args.intent)?;
        return Ok(EditCommandOutput::FailedDiff(response));
    }

    if args.json {
        if !args.intent.is_empty() {
            return Err(IdenteditError::InvalidRequest {
                message:
                    "edit --json cannot be combined with flag-mode target, operation, text-source, or FILE arguments."
                        .to_string(),
            });
        }
        return crate::legacy::cli::edit_build::run_edit_json_mode(args.verbose)
            .map(EditCommandOutput::Changeset);
    }

    let intent = parse_flag_edit_intent(&args.intent)?;
    let changeset = match intent {
        PreparedEditIntent::Node(intent) => {
            let resolved = intent.resolve()?;
            crate::legacy::cli::edit_build::build_single_file_edit_plan(
                resolved.file,
                resolved.operation,
                None,
                args.verbose,
            )
        }
        PreparedEditIntent::Canonical(intent) => {
            crate::legacy::cli::edit_build::build_single_file_edit_plan(
                intent.file,
                intent.operation,
                intent.expected_file_hash,
                args.verbose,
            )
        }
        PreparedEditIntent::Line(intent) => {
            let intent = intent.into_canonical()?;
            crate::legacy::cli::edit_build::build_single_file_edit_plan(
                intent.file,
                intent.operation,
                intent.expected_file_hash,
                args.verbose,
            )
        }
    }?;
    Ok(EditCommandOutput::Changeset(changeset))
}
