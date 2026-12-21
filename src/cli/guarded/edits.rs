use std::num::NonZeroUsize;
use std::path::{Path, PathBuf};

use super::read_input;
use crate::error::IdenteditError;
use crate::guarded::invalid;
use crate::guarded::nodes::{ConfigPath, NodeRef};
use crate::guarded::plan::FixedPlan;
use crate::guarded::request::{Base, Edit, FileRequest, Gap, Input, Operation, Selector, Target};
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
    /// Target file. Put it before the target options.
    file: Option<PathBuf>,
    /// Use the whole-file token from guarded read.
    #[arg(long, conflicts_with = "current")]
    base: Option<BaseToken>,
    /// Bind a query, anchors or a file boundary on the current contents.
    #[arg(long)]
    current: bool,
    /// First and optional last original line (inclusive). Requires --base.
    #[arg(long, group = "target", action = clap::ArgAction::Set, num_args = 1..=2, requires = "base", value_name = "N")]
    lines: Vec<NonZeroUsize>,
    /// One or two LINE:HASH anchors.
    #[arg(long, group = "target", action = clap::ArgAction::Set, num_args = 1..=2, value_parser = LineAnchor::parse, value_name = "LINE:HASH")]
    anchors: Vec<LineAnchor>,
    /// Insert literal text at the file start or end, without adding a separator.
    #[arg(long, group = "target", value_parser = ["start","end"], requires = "insert")]
    boundary: Option<String>,
    /// Select a code node or configuration entry by its JSON reference from a file or '-' (stdin).
    #[arg(
        long,
        group = "target",
        requires = "base",
        conflicts_with = "current",
        value_name = "PATH"
    )]
    reference: Option<PathBuf>,
    /// Select one code symbol by local or qualified name.
    #[arg(long, group = "target")]
    symbol: Option<String>,
    /// Select one setting by path (e.g. services[0].name) or [] for the root.
    #[arg(long, group = "target", value_name = "PATH")]
    config_path: Option<String>,
    /// Select a YAML document by zero-based index.
    #[arg(long, requires = "config_path", value_name = "N")]
    document_index: Option<usize>,
    /// Select one syntax kind or configuration role (member) with --name.
    #[arg(long, group = "target")]
    kind: Option<String>,
    /// Match a name glob in the entire file with --kind.
    #[arg(long, value_name = "GLOB")]
    name: Option<String>,
    /// Replace with lines, literal code or one configuration value. Use --replace=-value for a leading hyphen.
    #[arg(long, group = "operation", value_name = "TEXT")]
    replace: Option<String>,
    /// Read replacement text from a UTF-8 file or '-' (stdin), including any trailing break.
    #[arg(long, group = "operation", value_name = "PATH")]
    replace_file: Option<PathBuf>,
    /// Append one value to a configuration sequence.
    #[arg(long, group = "operation", value_name = "TEXT")]
    append: Option<String>,
    /// Read the value to append from a UTF-8 file or '-' (stdin).
    #[arg(long, group = "operation", value_name = "PATH")]
    append_file: Option<PathBuf>,
    /// Replace a value or create missing keys under --config-path.
    #[arg(
        long,
        group = "operation",
        requires = "config_path",
        value_name = "TEXT"
    )]
    replace_or_create: Option<String>,
    /// Read the value to replace or create from a UTF-8 file or '-' (stdin).
    #[arg(
        long,
        group = "operation",
        requires = "config_path",
        value_name = "PATH"
    )]
    replace_or_create_file: Option<PathBuf>,
    /// Delete the selected lines, code node or configuration entry.
    #[arg(long, group = "operation")]
    delete: bool,
    /// Insert logical lines before one line, or literal text before a node.
    #[arg(long, group = "operation", value_name = "TEXT")]
    insert_before: Option<String>,
    /// Insert logical lines after one line, or literal text after a node.
    #[arg(long, group = "operation", value_name = "TEXT")]
    insert_after: Option<String>,
    /// Insert literal text at --boundary.
    #[arg(long, group = "operation", requires = "boundary", value_name = "TEXT")]
    insert: Option<String>,
    /// Move whole lines or an exact code node before one original line. Numbers require --base.
    #[arg(long, group = "operation", value_name = "LINE|LINE:HASH")]
    move_before: Option<String>,
    /// Move whole lines or an exact code node after one original line. Numbers require --base.
    #[arg(long, group = "operation", value_name = "LINE|LINE:HASH")]
    move_after: Option<String>,
    /// Match a regular expression within one code node. Requires --scoped-replacement.
    #[arg(long, group = "operation", value_name = "PATTERN")]
    scoped_regex: Option<String>,
    /// Expand captures ($1 or $name) for each --scoped-regex match. Use '' to remove matches.
    #[arg(long, value_name = "TEXT")]
    scoped_replacement: Option<String>,
}

fn move_to_line(value: &str, side: fn(Target) -> Gap) -> Result<Operation, IdenteditError> {
    let line = if value.contains(':') {
        let anchor = LineAnchor::parse(value).map_err(|e| invalid(e.to_string()))?;
        Target::Anchors([anchor.clone(), anchor])
    } else {
        let number = value
            .parse()
            .map_err(|_| invalid("Expected a positive line number or LINE:HASH"))?;
        Target::Lines([number; 2])
    };
    Ok(Operation::Move {
        destination: 0,
        gap: side(line),
        prefix: None,
        suffix: None,
    })
}

impl Args {
    pub(super) fn bind(self) -> Result<FixedPlan, IdenteditError> {
        FixedPlan::bind(self.inputs()?)
    }

    fn inputs(self) -> Result<Vec<Input>, IdenteditError> {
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
        // Clap can waive a requirement when a different group member is present.
        // Reject orphaned options before selecting a branch or reading stdin.
        if args.kind.is_some() != args.name.is_some() {
            return Err(invalid("Use --kind and --name together"));
        }
        if args.scoped_regex.is_some() != args.scoped_replacement.is_some() {
            return Err(invalid(
                "Use --scoped-regex and --scoped-replacement together",
            ));
        }
        if args.config_path.is_none()
            && (args.document_index.is_some()
                || args.replace_or_create.is_some()
                || args.replace_or_create_file.is_some())
        {
            return Err(invalid(
                "Use --config-path with document selection or creation",
            ));
        }
        let value_file = args
            .replace_file
            .as_deref()
            .or(args.append_file.as_deref())
            .or(args.replace_or_create_file.as_deref());
        if args.reference.as_deref() == Some(Path::new("-")) && value_file == Some(Path::new("-")) {
            return Err(invalid("Only one input can read stdin"));
        }
        let target = if let [first, rest @ ..] = args.lines.as_slice() {
            Target::Lines([*first, *rest.first().unwrap_or(first)])
        } else if let [first, rest @ ..] = args.anchors.as_slice() {
            Target::Anchors([first.clone(), rest.first().unwrap_or(first).clone()])
        } else if let Some(name) = args.boundary {
            Target::Boundary(name)
        } else if let Some(path) = args.reference {
            Target::Reference(NodeRef::decode(&read_input(&path)?)?)
        } else if let Some(symbol) = args.symbol {
            Target::Symbol(symbol)
        } else if let Some(path) = args.config_path {
            Target::ConfigPath(ConfigPath::parse(&path, args.document_index)?)
        } else if let (Some(kind), Some(name)) = (args.kind, args.name) {
            Target::Selector(Selector { kind, name })
        } else {
            return Err(invalid(
                "Choose a line, file boundary, code node or setting",
            ));
        };
        let value = |text: Option<String>| match text {
            Some(text) => Ok(text),
            None => String::from_utf8(read_input(
                value_file.ok_or_else(|| invalid("Missing value"))?,
            )?)
            .map_err(|_| invalid("Value must be UTF-8")),
        };
        let op = if let Some(text) = args.insert {
            Operation::Insert { text }
        } else if let Some(text) = args.insert_before {
            Operation::InsertBefore { text }
        } else if let Some(text) = args.insert_after {
            Operation::InsertAfter { text }
        } else if let Some(line) = args.move_before {
            move_to_line(&line, Gap::Before)?
        } else if let Some(line) = args.move_after {
            move_to_line(&line, Gap::After)?
        } else if args.delete {
            Operation::Delete {}
        } else if args.replace.is_some() || args.replace_file.is_some() {
            Operation::Replace {
                text: value(args.replace)?,
            }
        } else if args.append.is_some() || args.append_file.is_some() {
            Operation::Append {
                text: value(args.append)?,
            }
        } else if args.replace_or_create.is_some() || args.replace_or_create_file.is_some() {
            Operation::ReplaceOrCreate {
                text: value(args.replace_or_create)?,
            }
        } else if let (Some(pattern), Some(replacement)) =
            (args.scoped_regex, args.scoped_replacement)
        {
            Operation::ScopedRegex {
                pattern,
                replacement,
            }
        } else {
            return Err(invalid("Choose one edit operation"));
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
        assert_eq!(flags.summary, input.summary);
        assert_eq!(input.summary.digest, blake3::hash(json));
        assert_ne!(input.summary, Input::decode(1, json).unwrap().summary);
        let padded = [&b" "[..], json].concat();
        assert_ne!(input.summary, Input::decode(0, &padded).unwrap().summary);
    }

    #[test]
    fn reject_ambiguous_payloads_before_reading_stdin() {
        let repeated = Args::try_parse_from(["patch", "--request", "-", "--request", "-"]).unwrap();
        assert!(matches!(
            repeated.inputs(),
            Err(IdenteditError::InvalidRequest { .. })
        ));
        let base = format!("v1:{}", "0".repeat(64));
        let double = Args::try_parse_from([
            "patch",
            "a",
            "--base",
            &base,
            "--reference",
            "-",
            "--replace-file",
            "-",
        ])
        .unwrap();
        assert!(double.inputs().is_err());
        for args in [
            &["--request", "-", "--replace-file", "-"][..],
            &["--request", "-", "a"],
            &["--request", "-", "--symbol", "f"],
            &["a", "--symbol", "f", "--anchors", "1:12345678", "--delete"],
            &["a", "--current", "--reference", "-", "--delete"],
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
