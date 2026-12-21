use std::path::Path;

use tree_sitter::Tree;

use crate::handle::SelectionHandle;
use crate::named_structure::NamedNode;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum NameProjectionError {
    Unsupported,
    InvalidSpan,
}

/// A provider observation, not necessarily a syntax-validation proof.
pub struct ParsedSource<'source> {
    representation: Representation<'source>,
}

enum Representation<'source> {
    TreeSitter {
        path: &'source Path,
        tree: Tree,
        source: &'source [u8],
    },
    Json {
        path: &'source Path,
        tree: Tree,
        source: &'source [u8],
    },
    Fallback {
        path: &'source Path,
        source: &'source str,
    },
}

impl<'source> ParsedSource<'source> {
    pub(super) fn tree_sitter(path: &'source Path, tree: Tree, source: &'source [u8]) -> Self {
        Self {
            representation: Representation::TreeSitter { path, tree, source },
        }
    }

    pub(super) fn json(path: &'source Path, tree: Tree, source: &'source [u8]) -> Self {
        Self {
            representation: Representation::Json { path, tree, source },
        }
    }

    pub(super) fn fallback(path: &'source Path, source: &'source str) -> Self {
        Self {
            representation: Representation::Fallback { path, source },
        }
    }

    pub fn into_handles(self) -> Vec<SelectionHandle> {
        match self.representation {
            Representation::TreeSitter { path, tree, source } => {
                super::tree_sitter::collect_handles(tree, path, source)
            }
            Representation::Json { path, tree, source } => {
                super::json::collect_handles(tree, path, source)
            }
            Representation::Fallback { path, source } => {
                super::fallback::collect_nodes(source, |span, kind, name, text| {
                    SelectionHandle::from_parts(
                        path.to_path_buf(),
                        span,
                        kind.into(),
                        Some(name),
                        text.into(),
                    )
                })
            }
        }
    }

    #[cfg(any(test, feature = "guarded"))]
    pub(crate) fn occurrences(
        &self,
    ) -> Result<super::structure::Occurrences<'_>, crate::error::IdenteditError> {
        use super::structure::{self, Occurrence};

        match &self.representation {
            Representation::TreeSitter { tree, source, .. }
            | Representation::Json { tree, source, .. } => structure::from_tree(tree, source),
            Representation::Fallback { source, .. } => {
                let nodes = super::fallback::collect_nodes(source, |span, kind, name, _| {
                    Occurrence::syntax(kind.into(), Some(name), span)
                });
                Ok(structure::Occurrences::code(nodes))
            }
        }
    }

    pub(crate) fn named_nodes(&self) -> Result<Vec<NamedNode>, NameProjectionError> {
        match &self.representation {
            Representation::TreeSitter { tree, source, .. } => {
                super::tree_sitter::collect_named_nodes(tree, source)
            }
            Representation::Json { tree, source, .. } => {
                super::json::collect_named_nodes(tree, source)
            }
            Representation::Fallback { .. } => Err(NameProjectionError::Unsupported),
        }
    }
}

#[cfg(test)]
mod tests;
