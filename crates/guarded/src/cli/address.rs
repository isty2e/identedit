use glob::Pattern;

use super::InputSource;
use crate::error::IdenteditError;
use crate::nodes::{Address, ConfigPath, NodeRef, Selection};
use crate::request::{Selector, Target};

#[derive(Debug, clap::Args)]
pub(super) struct Addresses {
    /// Select a code symbol by exact local or qualified name.
    #[arg(long)]
    symbol: Option<String>,
    /// Select a JSON or TOML entry (e.g. services[0].name or [] for the root).
    #[arg(long, value_name = "PATH")]
    config_path: Option<String>,
    /// Read one complete JSON reference from a file or - (stdin). Requires --base.
    #[arg(long, value_name = "PATH")]
    reference: Option<InputSource>,
    /// Match this exact syntax kind or configuration role.
    #[arg(long, value_parser = kind)]
    kind: Option<String>,
    /// Match a name glob. Pair with --kind for a single lookup.
    #[arg(long, value_name = "GLOB")]
    name: Option<Pattern>,
}

pub(super) fn kind(value: &str) -> Result<String, String> {
    if value.trim().is_empty() {
        Err("Expected a nonempty kind".into())
    } else {
        Ok(value.into())
    }
}

pub(super) enum Query {
    Symbol(String),
    Config(ConfigPath),
    Reference(InputSource),
    Named(String, Pattern),
}

impl Addresses {
    pub(super) fn single(self, pinned: bool) -> Result<Option<Query>, String> {
        let Self {
            symbol,
            config_path,
            reference,
            kind,
            name,
        } = self;
        Ok(Some(match (symbol, config_path, reference, kind, name) {
            (None, None, None, None, None) => return Ok(None),
            (None, Some(path), None, None, None) => {
                Query::Config(ConfigPath::parse(&path).map_err(|e| e.to_string())?)
            }
            (Some(s), None, None, None, None) => {
                Query::Symbol(crate::nodes::symbol_name(&s).map_err(|e| e.to_string())?)
            }
            (None, None, Some(input), None, None) if pinned => Query::Reference(input),
            (None, None, Some(_), None, None) => {
                return Err("--reference requires --base".into());
            }
            (None, None, None, Some(k), Some(n)) => Query::Named(k, n),
            (None, None, None, ..) => {
                return Err("Pair --kind and --name, or use read --list for filtering".into());
            }
            _ => return Err("Choose only one structural address".into()),
        }))
    }

    pub(super) fn inventory(self, exclude: Vec<String>) -> Result<Selection, String> {
        match self {
            Self {
                kind,
                name,
                symbol: None,
                reference: None,
                config_path: None,
            } => Ok(Selection::Inventory {
                kind,
                name,
                exclude,
            }),
            _ => Err("--list accepts only --kind, --name and --exclude-kind as filters".into()),
        }
    }
}

impl Query {
    pub(super) fn resolve(self) -> Result<Address, IdenteditError> {
        Ok(match self {
            Self::Symbol(s) => Address::Symbol(s),
            Self::Config(p) => Address::ConfigPath(p),
            Self::Named(kind, name) => Address::Selector { kind, name },
            Self::Reference(input) => Address::Reference(NodeRef::decode(&input.read()?)?),
        })
    }

    pub(super) fn target(self) -> Result<Target, IdenteditError> {
        Ok(match self.resolve()? {
            Address::Symbol(s) => Target::Symbol(s),
            Address::ConfigPath(p) => Target::ConfigPath(p),
            Address::Selector { kind, name } => Target::Selector(Selector { kind, name }),
            Address::Reference(r) => Target::Reference(r),
        })
    }
}

pub(super) fn range<T: Clone>(
    value: &str,
    parse: impl Fn(&str) -> Result<T, String>,
    line: impl Fn(&T) -> usize,
) -> Result<[T; 2], String> {
    let Some((start, end)) = value.split_once('-') else {
        let one = parse(value)?;
        return Ok([one.clone(), one]);
    };
    let first = parse(start)?;
    let last = parse(end)?;
    if line(&first) > line(&last) {
        return Err("The start line must not follow the end line".into());
    }
    Ok([first, last])
}
