use std::num::NonZeroUsize;
use std::path::PathBuf;

use identedit_common::path::PathValue;

use super::InputSource;
use super::address::{Addresses, Query, range};
use crate::anchor::{LineAnchor, line_number};
use crate::error::IdenteditError;
use crate::invalid;
use crate::plan::Origin;
use crate::request::{Base, Edit, FileRequest, Gap, Input, Operation, Target};
use crate::source::BaseToken;

#[derive(Debug, clap::Parser)]
pub struct Args {
    /// Combine version 1 JSON requests in order. Repeat for more inputs; use - for stdin once.
    /// Copy file and base from read --json without converting file to a string.
    #[arg(long, value_name = "PATH")]
    request: Vec<InputSource>,
    /// One file for an edit specified with flags instead of --request.
    file: Option<PathBuf>,
    /// Require the whole-file token returned by read.
    #[arg(long, value_name = "TOKEN")]
    base: Option<BaseToken>,
    /// Bind a query, anchors or file boundary to the current contents.
    #[arg(long)]
    current: bool,
    /// One line or an inclusive range (8 or 8-15). Requires --base.
    #[arg(long, value_name = "RANGE", value_parser = line_range)]
    lines: Option<[NonZeroUsize; 2]>,
    /// One LINE:HASH or two joined by a hyphen.
    #[arg(long, value_name = "RANGE", value_parser = anchor_range)]
    anchors: Option<[LineAnchor; 2]>,
    /// Insert literal text at the start or end, without adding a separator.
    #[arg(long, value_parser = ["start", "end"])]
    boundary: Option<String>,
    #[command(flatten)]
    address: Addresses,
    #[command(flatten)]
    operation: Operations,
    #[command(flatten)]
    body: Bodies,
}

#[derive(Debug, clap::Args)]
#[group(multiple = false)]
struct Operations {
    /// Replace lines, code or one configuration value.
    #[arg(long)]
    replace: bool,
    /// Append one value to a configuration sequence.
    #[arg(long)]
    append: bool,
    /// Replace or create a setting under --config-path.
    #[arg(long)]
    replace_or_create: bool,
    /// Delete lines, a code node or a configuration entry. No body.
    #[arg(long)]
    delete: bool,
    /// Insert before one line or code node.
    #[arg(long)]
    insert_before: bool,
    /// Insert after one line or code node.
    #[arg(long)]
    insert_after: bool,
    /// Insert nonempty literal text at --boundary.
    #[arg(long)]
    insert: bool,
    /// Move lines or a code node before one original LINE or LINE:HASH. No body.
    #[arg(long, value_name = "LINE", value_parser = destination)]
    move_before: Option<Destination>,
    /// Move lines or a code node after one original LINE or LINE:HASH. No body.
    #[arg(long, value_name = "LINE", value_parser = destination)]
    move_after: Option<Destination>,
    /// Replace regex matches in one code node. Use $1 or $name for captures, $$ for a dollar.
    #[arg(long, value_name = "PATTERN")]
    scoped_regex: Option<regex::Regex>,
}

#[derive(Debug, clap::Args)]
#[group(multiple = false)]
struct Bodies {
    /// Nonempty text; use --text=-value for a leading hyphen.
    #[arg(long, value_parser = clap::builder::NonEmptyStringValueParser::new())]
    text: Option<String>,
    /// Nonempty UTF-8 from a file or - (stdin), preserving all line breaks.
    #[arg(long, value_name = "PATH")]
    text_file: Option<InputSource>,
    /// Supply an intentional empty string.
    #[arg(long)]
    empty_text: bool,
}

fn line_range(value: &str) -> Result<[NonZeroUsize; 2], String> {
    range(value, line_number, |n| n.get())
}

fn anchor_range(value: &str) -> Result<[LineAnchor; 2], String> {
    range(value, LineAnchor::parse, LineAnchor::line)
}

#[derive(Debug, Clone)]
enum Destination {
    Number(NonZeroUsize),
    Anchor(LineAnchor),
}

fn destination(value: &str) -> Result<Destination, String> {
    if value.contains(':') {
        LineAnchor::parse(value).map(Destination::Anchor)
    } else {
        line_number(value).map(Destination::Number)
    }
}

enum Site {
    Lines([NonZeroUsize; 2]),
    Anchors([LineAnchor; 2]),
    Boundary(String),
    Node(Query),
}

enum Body {
    Text(String),
    File(InputSource),
}

impl Body {
    fn read(self) -> Result<String, IdenteditError> {
        match self {
            Self::Text(s) => Ok(s),
            Self::File(source) => {
                let bytes = source.read()?;
                if bytes.is_empty() {
                    return Err(invalid(
                        "Empty text input; use --empty-text for an intentional empty string",
                    ));
                }
                String::from_utf8(bytes).map_err(|_| invalid("Edit text must be UTF-8"))
            }
        }
    }
}

enum Action {
    Replace(Body),
    Append(Body),
    ReplaceOrCreate(Body),
    Delete,
    InsertBefore(Body),
    InsertAfter(Body),
    Insert(Body),
    Move(Destination, fn(Target) -> Gap),
    Regex(regex::Regex, Body),
}

impl Bodies {
    fn source(self) -> Result<Option<Body>, String> {
        let Self {
            text,
            text_file,
            empty_text,
        } = self;
        match (text, text_file, empty_text) {
            (None, None, false) => Ok(None),
            (Some(text), None, false) => Ok(Some(Body::Text(text))),
            (None, Some(input), false) => Ok(Some(Body::File(input))),
            (None, None, true) => Ok(Some(Body::Text(String::new()))),
            _ => Err("Choose one text source".into()),
        }
    }
}

impl Operations {
    fn prepare(self, body: Option<Body>) -> Result<Option<Action>, String> {
        // The operation group enforces exclusivity. No body may be left unconsumed.
        let Self {
            replace,
            append,
            replace_or_create,
            delete,
            insert_before,
            insert_after,
            insert,
            move_before,
            move_after,
            scoped_regex,
        } = self;
        let has_body = body.is_some();
        let required = || body.ok_or("Supply --text, --text-file or --empty-text");
        let action = if replace {
            Action::Replace(required()?)
        } else if append {
            Action::Append(required()?)
        } else if replace_or_create {
            Action::ReplaceOrCreate(required()?)
        } else if insert_before {
            Action::InsertBefore(required()?)
        } else if insert_after {
            Action::InsertAfter(required()?)
        } else if insert {
            Action::Insert(required()?)
        } else if let Some(pattern) = scoped_regex {
            Action::Regex(pattern, required()?)
        } else if has_body {
            return Err("Unexpected text without an operation that takes a body".into());
        } else if delete {
            Action::Delete
        } else if let Some(line) = move_before {
            Action::Move(line, Gap::Before)
        } else if let Some(line) = move_after {
            Action::Move(line, Gap::After)
        } else {
            return Ok(None);
        };
        Ok(Some(action))
    }
}

impl Action {
    fn validate(&self, site: &Site, base: Base) -> Result<(), String> {
        use Action::*;
        match (self, site) {
            (Insert(_), Site::Boundary(_)) => {}
            (Insert(_), _) | (_, Site::Boundary(_)) => {
                return Err("--insert and --boundary require each other".into());
            }
            (Replace(_) | Delete, _) => {}
            (Append(_) | ReplaceOrCreate(_), Site::Node(Query::Config(_))) => {}
            (ReplaceOrCreate(_), _) => {
                return Err("--replace-or-create requires --config-path".into());
            }
            (Append(_), Site::Node(Query::Reference(_) | Query::Named(..))) => {}
            (Append(_), _) => return Err("--append requires a configuration sequence".into()),
            (_, Site::Node(Query::Config(_))) => {
                return Err("This operation cannot target a configuration path".into());
            }
            (Regex(..), Site::Lines(_) | Site::Anchors(_)) => {
                return Err("--scoped-regex requires a code node".into());
            }
            (InsertBefore(_) | InsertAfter(_), Site::Lines([a, b])) if a != b => {
                return Err("Choose a single line for insertion".into());
            }
            (InsertBefore(_) | InsertAfter(_), Site::Anchors([a, b])) if a.line() != b.line() => {
                return Err("Choose a single line for insertion".into());
            }
            (Move(Destination::Number(_), _), _) if matches!(base, Base::Current) => {
                return Err("A numeric move destination requires --base".into());
            }
            _ => {}
        }
        Ok(())
    }

    fn read(self) -> Result<Operation, IdenteditError> {
        Ok(match self {
            Self::Delete => Operation::Delete {},
            Self::Move(line, side) => {
                let target = match line {
                    Destination::Number(n) => Target::Lines([n; 2]),
                    Destination::Anchor(a) => Target::Anchors([a.clone(), a]),
                };
                Operation::Move {
                    destination: 0,
                    gap: side(target),
                    prefix: None,
                    suffix: None,
                }
            }
            Self::Regex(pattern, body) => Operation::ScopedRegex {
                pattern,
                replacement: body.read()?,
            },
            Self::Replace(body) => Operation::Replace { text: body.read()? },
            Self::Append(body) => Operation::Append { text: body.read()? },
            Self::ReplaceOrCreate(body) => Operation::ReplaceOrCreate { text: body.read()? },
            Self::InsertBefore(body) => Operation::InsertBefore { text: body.read()? },
            Self::InsertAfter(body) => Operation::InsertAfter { text: body.read()? },
            Self::Insert(body) => Operation::Insert { text: body.read()? },
        })
    }
}

pub(super) enum Requests {
    Files(Vec<InputSource>),
    Flags(Box<Inline>),
}

pub(super) struct Inline {
    file: PathBuf,
    base: Base,
    site: Site,
    action: Action,
}

impl Args {
    pub(super) fn prepare(self) -> Result<Option<Requests>, String> {
        let Self {
            request,
            file,
            base,
            current,
            lines,
            anchors,
            boundary,
            address,
            operation,
            body,
        } = self;
        let query = address.single(base.is_some())?;
        let site = match (lines, anchors, boundary, query) {
            (None, None, None, None) => None,
            (Some(lines), None, None, None) if base.is_some() => Some(Site::Lines(lines)),
            (Some(_), None, None, None) => return Err("--lines requires --base".into()),
            (None, Some(a), None, None) => Some(Site::Anchors(a)),
            (None, None, Some(b), None) => Some(Site::Boundary(b)),
            (None, None, None, Some(q)) => Some(Site::Node(q)),
            _ => return Err("Choose exactly one edit target".into()),
        };
        let body = body.source()?;
        if matches!(site, Some(Site::Node(Query::Reference(InputSource::Stdin))))
            && matches!(body, Some(Body::File(InputSource::Stdin)))
        {
            return Err("Only one input can read stdin".into());
        }
        let action = operation.prepare(body)?;
        if file.is_none() && base.is_none() && !current && site.is_none() && action.is_none() {
            if request
                .iter()
                .filter(|s| matches!(s, InputSource::Stdin))
                .count()
                > 1
            {
                return Err("Only one input can read stdin".into());
            }
            return Ok((!request.is_empty()).then_some(Requests::Files(request)));
        }
        if !request.is_empty() {
            return Err("--request cannot be combined with a flag edit".into());
        }
        let file = file.ok_or("Missing target file")?;
        let base = match (base, current) {
            (Some(token), false) => Base::Observed(token),
            (None, true) => Base::Current,
            _ => {
                return Err(
                    "Choose --base or --current; for saved plans use preview --plan PATH".into(),
                );
            }
        };
        let site = site.ok_or("Choose an edit target")?;
        let action = action.ok_or("Choose an edit operation")?;
        action.validate(&site, base)?;
        Ok(Some(Requests::Flags(Box::new(Inline {
            file,
            base,
            site,
            action,
        }))))
    }

    pub(super) fn required(self) -> Result<Requests, String> {
        self.prepare()?
            .ok_or_else(|| "Provide one flag edit or --request PATH".into())
    }
}

impl Requests {
    pub(super) fn inputs(self) -> Result<Vec<Input>, IdenteditError> {
        match self {
            Self::Files(files) => files
                .into_iter()
                .enumerate()
                .map(|(ordinal, source)| {
                    let bytes = source
                        .read()
                        .map_err(|e| e.with_origins([Origin::new(ordinal, "")]))?;
                    Input::decode(ordinal, &bytes)
                })
                .collect(),
            Self::Flags(edit) => {
                let Inline {
                    file,
                    base,
                    site,
                    action,
                } = *edit;
                let target = match site {
                    Site::Lines(x) => Target::Lines(x),
                    Site::Anchors(x) => Target::Anchors(x),
                    Site::Boundary(x) => Target::Boundary(x),
                    Site::Node(q) => q.target()?,
                };
                let op = action.read()?;
                Ok(vec![Input::flags(FileRequest {
                    file: PathValue(file.into_os_string()),
                    base,
                    edits: vec![Edit { target, op }],
                })?])
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use clap::Parser;

    #[test]
    fn flags_hash_the_equivalent_request_and_json_hashes_the_exact_input() {
        let flags = Args::try_parse_from([
            "write",
            "a",
            "--current",
            "--anchors",
            "1:12345678",
            "--replace",
            "--text=-value",
        ])
        .unwrap()
        .required()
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
}
