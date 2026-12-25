use crate::error::IdenteditError;
use identedit_common::provider::Provider;
use serde::{Deserialize, Serialize};

// Guarded v1 pairs this name with no_parser, including in saved inverses.
const NO_PARSER_PROVIDER: &str = "fallback";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GrammarPolicy {
    Bundled,
    Installed,
    COrCpp,
    NoParser,
}

impl From<Provider> for GrammarPolicy {
    fn from(provider: Provider) -> Self {
        match provider {
            Provider::Language(_) | Provider::Json => Self::Bundled,
            Provider::COrCpp => Self::COrCpp,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub(super) enum ReportScope {
    Plain,
    Structural {
        provider: String,
        grammar: GrammarPolicy,
    },
}

impl ReportScope {
    pub(super) fn structural(provider: Option<Provider>) -> Self {
        let (name, grammar) = match provider {
            Some(p) => (p.name(), GrammarPolicy::from(p)),
            None => (NO_PARSER_PROVIDER, GrammarPolicy::NoParser),
        };
        Self::Structural {
            provider: name.to_owned(),
            grammar,
        }
    }

    pub(super) fn validate(&self) -> Result<(), IdenteditError> {
        let Self::Structural { provider, grammar } = self else {
            return Ok(());
        };
        let valid = match grammar {
            // Installed names in v1 plans are metadata, never a request to load a library.
            GrammarPolicy::Installed => provider.strip_prefix("tree-sitter-").is_some_and(|lang| {
                !lang.is_empty()
                    && lang.trim() == lang
                    && !lang.bytes().any(|b| b.is_ascii_whitespace())
            }),
            GrammarPolicy::NoParser => provider == NO_PARSER_PROVIDER,
            GrammarPolicy::Bundled | GrammarPolicy::COrCpp => {
                Provider::named(provider).is_some_and(|p| GrammarPolicy::from(p) == *grammar)
            }
        };
        if !valid {
            return Err(crate::invalid(format!(
                "Inconsistent grammar policy for provider '{provider}'"
            )));
        }
        Ok(())
    }
}
