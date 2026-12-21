use clap::{Args, Subcommand};

use identedit_common::grammar::{
    InstallError, InstallGrammarRequest, InstalledGrammar, install_grammar,
};
use serde::Serialize;

#[derive(Debug, Args)]
pub struct GrammarArgs {
    #[command(subcommand)]
    pub command: GrammarCommands,
}

#[derive(Debug, Subcommand)]
pub enum GrammarCommands {
    #[command(about = "Build and load a pinned or caller-selected native tree-sitter grammar")]
    Install(GrammarInstallArgs),
}

#[derive(Debug, Args)]
pub struct GrammarInstallArgs {
    #[arg(value_name = "LANG", help = "Language name; use --repo if not pinned")]
    pub language: String,
    #[arg(
        long,
        value_name = "SOURCE",
        help = "Build and load native code from this trusted Git URL or path instead of a catalog pin"
    )]
    pub repo: Option<String>,
    #[arg(long, value_name = "SYMBOL", help = "Override language symbol name")]
    pub symbol: Option<String>,
    #[arg(
        long = "ext",
        value_name = "EXT",
        help = "Extension to route to this grammar (repeatable)"
    )]
    pub extensions: Vec<String>,
}

#[derive(Serialize)]
struct GrammarInstallResponse {
    installed: InstalledGrammar,
}

fn run_grammar(args: GrammarArgs) -> Result<GrammarInstallResponse, InstallError> {
    match args.command {
        GrammarCommands::Install(install_args) => {
            let installed = install_grammar(InstallGrammarRequest {
                lang: install_args.language,
                repo: install_args.repo,
                symbol: install_args.symbol,
                extensions: install_args.extensions,
            })?;
            Ok(GrammarInstallResponse { installed })
        }
    }
}

pub(super) fn run(args: GrammarArgs) -> Result<String, String> {
    let result = run_grammar(args)
        .map_err(|e| {
            let kind = match e {
                InstallError::InvalidRequest { .. } => "invalid_request",
                InstallError::Failed { .. } => "grammar_install_failed",
            };
            (kind, e.to_string())
        })
        .and_then(|response| {
            serde_json::to_string_pretty(&response).map_err(|source| {
                (
                    "serialization_error",
                    format!("Failed to serialize response JSON: {source}"),
                )
            })
        });
    result.map_err(|(kind, message)| {
        #[derive(Serialize)]
        struct Failure<'a> {
            r#type: &'a str,
            message: String,
        }
        #[derive(Serialize)]
        struct Response<'a> {
            error: Failure<'a>,
        }
        serde_json::to_string_pretty(&Response {
            error: Failure {
                r#type: kind,
                message,
            },
        })
        .expect("string fields serialize")
    })
}
