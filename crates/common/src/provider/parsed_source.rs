use std::path::Path;
use tree_sitter::Tree;

/// The syntax and original input of a single provider call.
pub struct ParsedSource<'source> {
    path: &'source Path,
    syntax: Syntax<'source>,
}

pub enum Syntax<'source> {
    Tree(Tree, &'source [u8]),
    Json(Tree, &'source [u8]),
    Fallback(&'source str),
}

impl<'source> ParsedSource<'source> {
    pub(super) fn tree_sitter(path: &'source Path, tree: Tree, source: &'source [u8]) -> Self {
        Self {
            path,
            syntax: Syntax::Tree(tree, source),
        }
    }

    pub(super) fn json(path: &'source Path, tree: Tree, source: &'source [u8]) -> Self {
        Self {
            path,
            syntax: Syntax::Json(tree, source),
        }
    }

    pub(super) fn fallback(path: &'source Path, source: &'source str) -> Self {
        Self {
            path,
            syntax: Syntax::Fallback(source),
        }
    }

    pub fn path(&self) -> &Path {
        self.path
    }

    pub fn syntax(&self) -> &Syntax<'source> {
        &self.syntax
    }
}
