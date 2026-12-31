use glob::Pattern;

use crate::nodes::{Address, ConfigPath, Scope, Selection};
use crate::request::{Selector, Target};

#[derive(Debug, clap::Args)]
pub(super) struct Addresses {
    /// Select a JSON or TOML entry: editor.tabSize for nested keys,
    /// '["editor.tabSize"]' for one literal key, 'services[0].name' for an indexed entry, or '[]' for the root.
    #[arg(long, value_name = "PATH")]
    config_path: Option<String>,
    /// Copy N.XXXXXXXX from read --json or an ambiguity error with its --base.
    /// A legacy 64-digit suffix must match in full.
    #[arg(long = "ref", value_name = "R")]
    reference: Option<String>,
    /// Match this exact syntax kind or configuration role.
    #[arg(long, value_parser = kind)]
    kind: Option<String>,
    /// Match any name by glob. Pair with --kind for one whole node. Reuse a hit with --base and --ref.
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

fn config_path(path: &str) -> Result<ConfigPath, String> {
    ConfigPath::parse(path).map_err(|e| format!("--config-path: {e}"))
}

impl Addresses {
    pub(super) fn single(self, pinned: bool) -> Result<Option<Address>, String> {
        Ok(Some(
            match (self.config_path, self.reference, self.kind, self.name) {
                (None, None, None, None) => return Ok(None),
                (Some(path), None, None, None) => Address::ConfigPath(config_path(&path)?),
                (None, Some(token), None, None) if pinned => Address::Reference(token.into()),
                (None, Some(_), None, None) => {
                    return Err(
                        "--ref requires --base. Copy both from the same read --json result or ambiguity error".into(),
                    );
                }
                (None, None, Some(kind), Some(name)) => Address::Selector { kind, name },
                (None, None, ..) => {
                    return Err("Pair --kind and --name, or use read --list for filtering".into());
                }
                _ => {
                    return Err(
                        "Choose one of --config-path, --ref or the pair --kind and --name".into(),
                    );
                }
            },
        ))
    }

    pub(super) fn inventory(self, exclude: Vec<String>, paged: bool) -> Result<Selection, String> {
        let scope = match (self.config_path, self.reference, self.kind, self.name) {
            (_, Some(_), ..) => return Err("--ref selects one occurrence; omit --list".into()),
            (Some(path), None, None, None) => Scope::Children(config_path(&path)?),
            (Some(_), ..) => {
                return Err("Choose --config-path or a file-wide --kind/--name search".into());
            }
            (None, None, None, None) => Scope::Default { paged },
            (None, None, kind, name) => Scope::Search { kind, name },
        };
        Ok(Selection::List { scope, exclude })
    }
}

impl Address {
    pub(super) fn flags(&self) -> &'static str {
        match self {
            Self::Reference(_) => "--ref",
            Self::ConfigPath(_) => "--config-path",
            Self::Selector { .. } => "--kind --name",
        }
    }
}

impl From<Address> for Target {
    fn from(address: Address) -> Self {
        match address {
            Address::ConfigPath(p) => Self::ConfigPath(p),
            Address::Selector { kind, name } => Self::Selector(Selector { kind, name }),
            Address::Reference(r) => Self::Reference(r),
        }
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
