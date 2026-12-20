use std::io::Read;
use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use crate::error::IdenteditError;
use crate::guarded::invalid;
use crate::guarded::request::{Base, Edit, FileRequest, Input, Operation, Target};
use crate::guarded::source::BaseToken;
use crate::hashline::LineAnchor;

#[derive(Debug, clap::Parser)]
pub(in crate::cli) struct Args {
    /// Combine version 1 requests in order. Repeat for more files; use '-' for stdin once.
    #[arg(
        long,
        value_name = "PATH",
        conflicts_with = "inline",
        required_unless_present = "file"
    )]
    request: Vec<PathBuf>,
    #[command(flatten)]
    inline: Inline,
}

#[derive(Debug, clap::Args)]
#[group(id = "inline", multiple = true)]
struct Inline {
    /// Target file. Put it before the line range.
    file: Option<PathBuf>,
    /// Use the whole-file token from guarded read.
    #[arg(long, conflicts_with = "current")]
    base: Option<BaseToken>,
    /// Bind the current contents for anchored lines or file boundaries.
    #[arg(long)]
    current: bool,
    /// First and optional last original line (inclusive). Requires --base.
    #[arg(long, action = clap::ArgAction::Set, num_args = 1..=2, requires = "base", conflicts_with = "anchors", value_name = "N")]
    lines: Vec<NonZeroUsize>,
    /// One or two LINE:HASH anchors.
    #[arg(long, action = clap::ArgAction::Set, num_args = 1..=2, value_parser = LineAnchor::parse, value_name = "LINE:HASH")]
    anchors: Vec<LineAnchor>,
    /// Insert literal text at the file start or end, without adding a separator.
    #[arg(long, value_parser = ["start","end"], conflicts_with_all = ["lines","anchors"], requires = "insert")]
    boundary: Option<String>,
    /// Replace with logical lines. A trailing break adds a blank line. Use --replace=-value for a leading hyphen.
    #[arg(long, group = "operation", value_name = "TEXT")]
    replace: Option<String>,
    /// Read replacement text from a UTF-8 file or '-' (stdin), including any trailing break.
    #[arg(long, group = "operation", value_name = "PATH")]
    replace_file: Option<PathBuf>,
    /// Delete the selected lines.
    #[arg(long, group = "operation")]
    delete: bool,
    /// Insert logical lines before a single line.
    #[arg(long, group = "operation", value_name = "TEXT")]
    insert_before: Option<String>,
    /// Insert logical lines after a single line.
    #[arg(long, group = "operation", value_name = "TEXT")]
    insert_after: Option<String>,
    /// Insert literal text at --boundary.
    #[arg(long, group = "operation", requires = "boundary", value_name = "TEXT")]
    insert: Option<String>,
}

fn read_input(path: &Path) -> Result<Vec<u8>, IdenteditError> {
    if path == Path::new("-") {
        let mut bytes = Vec::new();
        std::io::stdin()
            .read_to_end(&mut bytes)
            .map_err(|source| IdenteditError::StdinRead { source })?;
        Ok(bytes)
    } else {
        std::fs::read(path).map_err(|e| IdenteditError::io(path, e))
    }
}

impl Args {
    pub(super) fn inputs(self) -> Result<Vec<Input>, IdenteditError> {
        if !self.request.is_empty() {
            if self
                .request
                .iter()
                .filter(|p| p.as_path() == Path::new("-"))
                .count()
                > 1
            {
                return Err(invalid("Only one request can read stdin"));
            }
            return self
                .request
                .iter()
                .enumerate()
                .map(|(ordinal, path)| {
                    let bytes = read_input(path).map_err(|e| {
                        e.with_origins([crate::guarded::plan::Origin::new(ordinal, "")])
                    })?;
                    Input::decode(ordinal, &bytes)
                })
                .collect();
        }
        let args = self.inline;
        let file = args.file.ok_or_else(|| invalid("Missing target file"))?;
        let base = match (args.base, args.current) {
            (Some(token), false) => Base::Observed(token),
            (None, true) => Base::Current,
            _ => return Err(invalid("Choose --base or --current")),
        };
        let target = match (
            args.lines.as_slice(),
            args.anchors.as_slice(),
            args.boundary,
        ) {
            ([first, rest @ ..], [], None) => {
                Target::Lines([*first, *rest.first().unwrap_or(first)])
            }
            ([], [first, rest @ ..], None) => {
                Target::Anchors([first.clone(), rest.first().unwrap_or(first).clone()])
            }
            ([], [], Some(name)) => Target::Boundary(name),
            _ => return Err(invalid("Choose --lines, --anchors or --boundary")),
        };
        let op = if let Some(text) = args.insert {
            Operation::Insert { text }
        } else if let Some(text) = args.insert_before {
            Operation::InsertBefore { text }
        } else if let Some(text) = args.insert_after {
            Operation::InsertAfter { text }
        } else if args.delete {
            Operation::Delete {}
        } else if let Some(text) = args.replace {
            Operation::Replace { text }
        } else if let Some(path) = args.replace_file {
            let text = String::from_utf8(read_input(&path)?)
                .map_err(|_| invalid("Replacement must be UTF-8"))?;
            Operation::Replace { text }
        } else {
            return Err(invalid("Choose a replacement, deletion or insertion"));
        };
        Ok(vec![Input::flags(FileRequest {
            file,
            base,
            edits: vec![Edit { target, op }],
        })?])
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn flags_hash_the_equivalent_request_and_json_hashes_the_exact_input() {
        let flags = Args::try_parse_from([
            "patch",
            "a",
            "--current",
            "--anchors",
            "1:12345678",
            "--replace=-value",
        ])
        .unwrap()
        .inputs()
        .unwrap()
        .remove(0);
        let json = br#"{"version":1,"files":[{"file":"a","base":"current","edits":[{"target":{"anchors":["1:12345678","1:12345678"]},"op":{"type":"replace","text":"-value"}}]}]}"#;
        let input = Input::decode(0, json).unwrap();
        assert_eq!(flags.id, input.id);
        assert_eq!(input.id.digest, blake3::hash(json));
        assert_ne!(input.id, Input::decode(1, json).unwrap().id);
        let padded = [&b" "[..], json].concat();
        assert_ne!(input.id, Input::decode(0, &padded).unwrap().id);
    }

    #[test]
    fn reject_ambiguous_payloads_before_reading_stdin() {
        let repeated = Args::try_parse_from(["patch", "--request", "-", "--request", "-"]).unwrap();
        assert!(matches!(
            repeated.inputs(),
            Err(IdenteditError::InvalidRequest { .. })
        ));
        for args in [
            &["--request", "-", "--replace-file", "-"][..],
            &["--request", "-", "a"],
            &["a", "--replace", "--delete"],
            &["a", "--replace", "value", "--replace-file", "-"],
            &["a", "--replace", "-value"],
            &[
                "a",
                "--current",
                "--anchors",
                "1:12345678",
                "--anchors",
                "2:12345678",
                "--delete",
            ],
        ] {
            assert!(
                Args::try_parse_from(["patch"].iter().chain(args)).is_err(),
                "{args:?}"
            );
        }
    }
}
