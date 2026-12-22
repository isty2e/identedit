use std::process::ExitCode;

use clap::{Parser, Subcommand};

mod grammar;
mod legacy;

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
    #[cfg(feature = "guarded")]
    #[command(
        subcommand,
        about = "Try the guarded editing protocol (development builds only)"
    )]
    Guarded(identedit_guarded::Command),
    #[command(flatten)]
    Legacy(legacy::Command),
    #[command(about = "Install dynamic tree-sitter grammars")]
    Grammar(grammar::GrammarArgs),
}

fn main() -> ExitCode {
    let result = match Cli::parse().command {
        #[cfg(feature = "guarded")]
        Commands::Guarded(command) => command.run(),
        Commands::Legacy(command) => command.run(),
        Commands::Grammar(args) => grammar::run(args),
    };
    match result {
        Ok(output) => {
            if !output.is_empty() {
                print!("{output}");
                if !output.ends_with('\n') {
                    println!();
                }
            }
            ExitCode::SUCCESS
        }
        Err(error) => {
            println!("{error}");
            ExitCode::FAILURE
        }
    }
}
