use std::process::ExitCode;

use clap::Parser;

mod apply;
mod changeset;
mod cli;
mod error;
mod execution_context;
mod failed_diff;
mod grammar;
#[cfg(any(test, feature = "guarded"))]
mod guarded;
mod handle;
mod hash;
mod hashline;
mod named_structure;
mod patch;
mod provider;
mod selector;
mod transform;
#[cfg(windows)]
mod windows_file;

use crate::cli::render_error_response;

fn main() -> ExitCode {
    let cli = cli::Cli::parse();

    match cli::run_cli(cli) {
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
            println!("{}", render_error_response(&error));
            ExitCode::FAILURE
        }
    }
}
