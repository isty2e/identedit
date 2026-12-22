use crate::error::IdenteditError;
use identedit_common::provider::{
    FallbackProvider, HeaderTreeSitterProvider, INSTALLED_PREFIX, JsonProvider, ParserKind,
    ProviderRegistry, StructureProvider, is_bundled,
};
use std::path::Path;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, serde::Serialize, serde::Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum GrammarPolicy {
    Bundled,
    Installed,
    COrCpp,
    NoParser,
}

impl GrammarPolicy {
    pub(crate) fn validate(self, provider: &str) -> Result<(), IdenteditError> {
        let mismatch = || IdenteditError::InvalidRequest {
            message: format!("Inconsistent grammar policy for provider '{provider}'"),
        };
        match self {
            Self::Installed => identedit_common::grammar::validate_language_name(
                provider
                    .strip_prefix(INSTALLED_PREFIX)
                    .ok_or_else(mismatch)?,
            )
            .map_err(crate::invalid),
            Self::Bundled if provider == JsonProvider.name() || is_bundled(provider) => Ok(()),
            Self::COrCpp if provider == HeaderTreeSitterProvider.name() => Ok(()),
            Self::NoParser if provider == FallbackProvider.name() => Ok(()),
            _ => Err(mismatch()),
        }
    }
}

impl From<ParserKind> for GrammarPolicy {
    fn from(kind: ParserKind) -> Self {
        match kind {
            ParserKind::Bundled => Self::Bundled,
            ParserKind::Installed => Self::Installed,
            ParserKind::COrCpp => Self::COrCpp,
            ParserKind::NoParser => Self::NoParser,
        }
    }
}

pub(crate) fn occurrence_provider<'a>(
    registry: &'a ProviderRegistry,
    path: &Path,
) -> Result<&'a dyn StructureProvider, IdenteditError> {
    // TOML and YAML already precede installed grammars. JSON must also
    // return configuration entries rather than raw syntax tokens.
    if JsonProvider.can_handle(path) {
        Ok(&JsonProvider)
    } else {
        Ok(registry.provider_for(path)?)
    }
}
