use std::borrow::Cow;

mod tree_sitter;
mod util;

pub use tree_sitter::{Grammar, HeaderDialect, Provider, preorder, visit_nodes};
pub use util::node_text;
use util::normalize_bare_cr_for_parser;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ConfigFormat {
    Json,
    Toml,
}

impl ConfigFormat {
    pub fn name(self) -> &'static str {
        match self {
            Self::Json => "JSON",
            Self::Toml => "TOML",
        }
    }

    /// Treat bare CR as LF in TOML documents without changing source byte offsets.
    pub fn parser_text(self, text: &str) -> Cow<'_, str> {
        if self == Self::Toml
            && let Cow::Owned(bytes) = normalize_bare_cr_for_parser(text.as_bytes())
        {
            return Cow::Owned(
                String::from_utf8(bytes).expect("Replacing CR with LF preserves UTF-8"),
            );
        }
        Cow::Borrowed(text)
    }

    pub fn language(self) -> ::tree_sitter::Language {
        match self {
            Self::Json => tree_sitter_json::LANGUAGE.into(),
            Self::Toml => tree_sitter_toml::LANGUAGE.into(),
        }
    }

    pub fn of(tree: &::tree_sitter::Tree) -> Option<Self> {
        [Self::Json, Self::Toml]
            .into_iter()
            .find(|format| tree.language().eq(&format.language()))
    }
}
