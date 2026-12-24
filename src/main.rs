use std::ffi::OsString;
use std::io::{self, Write};
use std::process::ExitCode;

use clap::error::{ContextKind, ContextValue};
use clap::{CommandFactory, Parser, Subcommand};
use identedit_guarded::Output;

mod grammar;

#[derive(Debug, Parser)]
#[command(
    name = "identedit",
    version,
    about = "Read and edit files with explicit version checks"
)]
#[command(
    after_help = "Preview and write accept the same edits. For review across commands, save a plan,
preview --plan PATH, then apply PATH --expect DIGEST. Exit 3 means output failed;
inspect targets and saved artifacts before retrying an edit."
)]
struct Cli {
    #[command(subcommand)]
    command: Commands,
}

#[derive(Debug, Subcommand)]
enum Commands {
    #[command(flatten)]
    Edit(identedit_guarded::Command),
    /// Install dynamic tree-sitter grammars.
    Grammar(grammar::GrammarArgs),
}

fn main() -> ExitCode {
    let output = match parse_command() {
        Ok(Commands::Edit(command)) => command.run().unwrap_or_else(|message| {
            usage(format!(
                "error: {message}\n\nRun identedit <COMMAND> --help for usage.\n"
            ))
        }),
        Ok(Commands::Grammar(args)) => match grammar::run(args) {
            Ok(json) => Output {
                code: 0,
                status: "installed",
                effectful: true,
                streams: Ok((json + "\n", String::new())),
            },
            Err(json) => Output {
                code: 1,
                status: "failed",
                effectful: true,
                streams: Ok((json + "\n", String::new())),
            },
        },
        Err(error) if error.use_stderr() => usage(error.to_string()),
        Err(help) => Output {
            code: 0,
            status: "help",
            effectful: false,
            streams: Ok((help.to_string(), String::new())),
        },
    };
    ExitCode::from(deliver(output, io::stdout().lock(), io::stderr().lock()))
}

fn parse_command() -> Result<Commands, clap::Error> {
    let args = std::env::args_os().collect::<Vec<_>>();
    let suggest_equals = needs_text_hint(&args);
    let mut error = match Cli::try_parse_from(args) {
        Ok(cli) => return Ok(cli.command),
        Err(error) => error,
    };

    // Known and unknown flags produce different errors. In either case,
    // clap's positional separator cannot supply an option value.
    if suggest_equals && error.use_stderr() {
        error.insert(
            ContextKind::Suggested,
            ContextValue::StyledStrs(vec![
                "for text starting with a hyphen, use --text=VALUE, e.g. --text='- [x] item'"
                    .into(),
            ]),
        );
    }
    Err(error)
}

fn needs_text_hint(args: &[OsString]) -> bool {
    let [_, command, options @ ..] = args else {
        return false;
    };
    let mut pairs = options.windows(2).take_while(|pair| pair[0] != "--");
    pairs.any(|pair| {
        pair[0] == "--text" && pair[1] != "-" && pair[1].as_encoded_bytes().starts_with(b"-")
    }) && Cli::command().find_subcommand(command).is_some_and(|cmd| {
        cmd.get_arguments()
            .any(|arg| arg.get_long() == Some("text"))
    })
}

fn usage(message: String) -> Output {
    Output {
        code: 2,
        status: "usage",
        effectful: false,
        streams: Ok((String::new(), message)),
    }
}

fn send(stream: &mut impl Write, text: &str) -> io::Result<()> {
    if !text.is_empty() {
        stream.write_all(text.as_bytes())?;
        stream.flush()?;
    }
    Ok(())
}

fn deliver(output: Output, mut stdout: impl Write, mut stderr: impl Write) -> u8 {
    if let Ok((out, err)) = output.streams
        && send(&mut stdout, &out).is_ok()
    {
        return if send(&mut stderr, &err).is_ok() {
            output.code
        } else {
            3
        };
    }
    let advice = if output.effectful {
        "; inspect targets and artifact paths before retrying"
    } else {
        ""
    };
    let _ = send(
        &mut stderr,
        &format!(
            "identedit: output delivery failed (status={}){advice}\n",
            output.status
        ),
    );
    3
}

#[cfg(test)]
mod tests {
    use super::*;

    struct FailingStream {
        available: usize,
        received: Vec<u8>,
    }

    impl Write for FailingStream {
        fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
            if self.available == 0 {
                return Err(io::ErrorKind::BrokenPipe.into());
            }
            let n = bytes.len().min(self.available);
            self.received.extend_from_slice(&bytes[..n]);
            self.available -= n;
            Ok(n)
        }

        fn flush(&mut self) -> io::Result<()> {
            Err(io::ErrorKind::BrokenPipe.into())
        }
    }

    #[test]
    fn delivery_failure_takes_precedence_even_for_error_responses() {
        let body = "{\"status\":\"rollback_failed\"}\n";
        for available in [5, body.len()] {
            let mut out = FailingStream {
                available,
                received: Vec::new(),
            };
            let mut err = Vec::new();
            let failure = Output {
                code: 1,
                status: "rollback_failed",
                effectful: true,
                streams: Ok((body.into(), String::new())),
            };
            assert_eq!(deliver(failure, &mut out, &mut err), 3);
            assert_eq!(out.received, &body.as_bytes()[..available]);
            assert!(String::from_utf8(err).unwrap().contains("rollback_failed"));
        }
        let mut err = FailingStream {
            available: usize::MAX,
            received: Vec::new(),
        };
        assert_eq!(
            deliver(usage("wrong flags".into()), io::sink(), &mut err),
            3
        );
        assert_eq!(err.received, b"wrong flags");
    }

    #[test]
    fn encoding_failure_keeps_the_known_outcome_and_no_payload() {
        let mut err = Vec::new();
        let mut out = Vec::new();
        let error = serde_json::Error::io(io::Error::other("private payload"));
        let reply = Output {
            code: 0,
            status: "planned",
            effectful: true,
            streams: Err(error),
        };
        assert_eq!(deliver(reply, &mut out, &mut err), 3);
        assert!(out.is_empty());
        let notice = String::from_utf8(err).unwrap();
        assert!(notice.contains("planned") && !notice.contains("private payload"));
    }
}
