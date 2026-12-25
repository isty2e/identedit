use tree_sitter::Tree;

use crate::error::IdenteditError;
use crate::provider::normalize_bare_cr_for_parser;

use super::catalog::{C, C_CPP_HEADER_PROVIDER_NAME, C_CPP_HEADER_SYNTAX_ERROR_MESSAGE, CPP};
use super::parser::Grammar;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HeaderDialect {
    C,
    Cpp,
}

impl HeaderDialect {
    pub fn grammar(self) -> Result<Grammar, IdenteditError> {
        Grammar::load(match self {
            Self::C => &C,
            Self::Cpp => &CPP,
        })
    }
}

pub(super) fn parse_c_cpp_header_with_dialect(
    source: &[u8],
) -> Result<(Tree, HeaderDialect), IdenteditError> {
    let parse_source = normalize_bare_cr_for_parser(source);
    debug_assert_eq!(parse_source.len(), source.len());

    let cpp_tree = HeaderDialect::Cpp
        .grammar()?
        .parse_normalized(&parse_source)?;
    let c_tree = HeaderDialect::C
        .grammar()?
        .parse_normalized(&parse_source)?;

    let cpp_has_error = cpp_tree.root_node().has_error();
    let c_has_error = c_tree.root_node().has_error();

    let (selected_tree, dialect) = match (cpp_has_error, c_has_error) {
        (false, _) => (cpp_tree, HeaderDialect::Cpp),
        (true, false) => (c_tree, HeaderDialect::C),
        (true, true) => {
            return Err(IdenteditError::ParseFailure {
                provider: C_CPP_HEADER_PROVIDER_NAME,
                message: C_CPP_HEADER_SYNTAX_ERROR_MESSAGE.to_string(),
                line: None,
            });
        }
    };

    Ok((selected_tree, dialect))
}
