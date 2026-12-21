use std::path::Path;

use super::{IdenteditError, parse_proposed_source};
use identedit_common::provider::{ParsedSource, ParserKind, StructureProvider};

#[test]
fn original_empty_blocks_remain_readable_but_proposed_blocks_name_the_owner_line() {
    let provider = crate::legacy::provider::python();
    let path = Path::new("example.py");
    for (source, owner_line) in [
        ("def target():\n", 1),
        ("class Outer:\n    def target():\n", 2),
        ("class Outer:\r    def target():\r", 2),
        ("if flag:\n    pass\nelse:\n", 3),
        ("match value:\n", 1),
        ("\u{feff}def target():\r\n", 1),
    ] {
        assert!(provider.parse_source(path, source.as_bytes()).is_ok());
        let error = parse_proposed_source(&provider, path, source.as_bytes())
            .err()
            .expect("an empty required result block must be rejected");
        let IdenteditError::ParseFailure { provider, message } = error else {
            panic!("expected provider parse failure, got {error:?}");
        };
        assert_eq!(provider, "tree-sitter-python");
        assert!(
            message.ends_with(&format!("line {owner_line}")),
            "{message}"
        );
    }
}

#[test]
fn empty_modules_and_valid_python_suites_are_admitted() {
    let provider = crate::legacy::provider::python();
    let path = Path::new("example.py");
    for source in [
        "",
        "# comment only\n",
        "def target(): pass\n",
        "def target():\n    pass\n",
        "class Outer:\n    pass\n",
        "match value:\n    case _: pass\n",
        "def target(): \\\n a(); \\\n        b()\n",
        "def target():\n    \\\n        a()\n    b()\n",
        "def target():\n    a()\n\x0c    b()\n",
        "\u{feff}def target():\r\n    pass\r\n",
    ] {
        assert!(
            parse_proposed_source(&provider, path, source.as_bytes()).is_ok(),
            "valid suite rejected: {source:?}"
        );
    }
}

struct Alias(ParserKind, &'static str);
impl StructureProvider for Alias {
    fn parser_kind(&self) -> ParserKind {
        self.0
    }

    fn name(&self) -> &'static str {
        self.1
    }

    fn can_handle(&self, _: &Path) -> bool {
        true
    }

    fn supports_syntax_validation(&self) -> bool {
        true
    }

    fn supported_extensions(&self) -> &'static [&'static str] {
        &["py", "other"]
    }

    fn parse_source<'s>(
        &self,
        path: &'s Path,
        source: &'s [u8],
    ) -> Result<ParsedSource<'s>, identedit_common::Error> {
        crate::legacy::provider::python().parse_source(path, source)
    }
}

#[test]
fn grammar_identity_not_display_name_or_extension_controls_the_result_check() {
    let source = b"def target():\n";
    let alias = Alias(ParserKind::Bundled, "unrelated-display-name");
    let dynamic = Alias(ParserKind::Installed, "tree-sitter-python");
    assert!(parse_proposed_source(&alias, Path::new("example.other"), source).is_err());
    assert!(parse_proposed_source(&dynamic, Path::new("example.py"), source).is_ok());
}
