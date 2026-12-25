use std::panic::catch_unwind;

use crate::error::IdenteditError;

pub struct LanguageSpec {
    pub(super) name: &'static str,
    pub(super) extensions: &'static [&'static str],
    pub(super) basenames: &'static [&'static str],
    pub(super) load: fn() -> tree_sitter::Language,
    pub(super) syntax_error_message: &'static str,
}

impl LanguageSpec {
    pub(super) fn language(&self) -> Result<tree_sitter::Language, IdenteditError> {
        catch_unwind(self.load).map_err(|payload| IdenteditError::ParserUnavailable {
            provider: self.name,
            message: format!(
                "panic while loading bundled tree-sitter language: {}",
                panic_payload_to_string(payload)
            ),
        })
    }
}

pub(super) const C_CPP_HEADER_PROVIDER_NAME: &str = "tree-sitter-c-cpp-header";
pub(super) const C_CPP_HEADER_SYNTAX_ERROR_MESSAGE: &str =
    "Syntax errors detected in C/C++ header source";

pub(super) const C: LanguageSpec = LanguageSpec {
    name: "tree-sitter-c",
    extensions: &["c"],
    basenames: &[],
    load: || tree_sitter_c::LANGUAGE.into(),
    syntax_error_message: "Syntax errors detected in C source",
};

pub(super) const CPP: LanguageSpec = LanguageSpec {
    name: "tree-sitter-cpp",
    extensions: &["cpp", "cc", "cxx", "hpp", "hh", "hxx"],
    basenames: &[],
    load: || tree_sitter_cpp::LANGUAGE.into(),
    syntax_error_message: "Syntax errors detected in C++ source",
};

pub(super) const LANGUAGES: &[LanguageSpec] = &[
    LanguageSpec {
        name: "tree-sitter-python",
        extensions: &["py", "pyi", "pyw"],
        basenames: &[],
        load: || tree_sitter_python::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Python source",
    },
    C,
    CPP,
    LanguageSpec {
        name: "tree-sitter-javascript",
        extensions: &["js", "jsx", "mjs", "cjs"],
        basenames: &[],
        load: || tree_sitter_javascript::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in JavaScript source",
    },
    LanguageSpec {
        name: "tree-sitter-typescript",
        extensions: &["ts", "mts", "cts"],
        basenames: &[],
        load: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        syntax_error_message: "Syntax errors detected in TypeScript source",
    },
    LanguageSpec {
        name: "tree-sitter-tsx",
        extensions: &["tsx"],
        basenames: &[],
        load: || tree_sitter_typescript::LANGUAGE_TSX.into(),
        syntax_error_message: "Syntax errors detected in TSX source",
    },
    LanguageSpec {
        name: "tree-sitter-rust",
        extensions: &["rs"],
        basenames: &[],
        load: || tree_sitter_rust::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Rust source",
    },
    LanguageSpec {
        name: "tree-sitter-go",
        extensions: &["go"],
        basenames: &[],
        load: || tree_sitter_go::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Go source",
    },
    LanguageSpec {
        name: "tree-sitter-dart",
        extensions: &["dart"],
        basenames: &[],
        load: || tree_sitter_dart::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Dart source",
    },
    LanguageSpec {
        name: "tree-sitter-elixir",
        extensions: &["ex", "exs"],
        basenames: &[],
        load: || tree_sitter_elixir::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Elixir source",
    },
    LanguageSpec {
        name: "tree-sitter-haskell",
        extensions: &["hs"],
        basenames: &[],
        load: || tree_sitter_haskell::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Haskell source",
    },
    LanguageSpec {
        name: "tree-sitter-zig",
        extensions: &["zig"],
        basenames: &[],
        load: || tree_sitter_zig::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Zig source",
    },
    LanguageSpec {
        name: "tree-sitter-dockerfile",
        extensions: &["dockerfile", "containerfile"],
        basenames: &["dockerfile", "containerfile"],
        load: tree_sitter_dockerfile::language,
        syntax_error_message: "Syntax errors detected in Dockerfile source",
    },
    LanguageSpec {
        name: "tree-sitter-bash",
        extensions: &["sh", "bash"],
        basenames: &[
            ".bashrc",
            ".bash_profile",
            ".bash_login",
            ".bash_logout",
            ".bash_aliases",
        ],
        load: || tree_sitter_bash::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Bash source",
    },
    LanguageSpec {
        name: "tree-sitter-zsh",
        extensions: &["zsh"],
        basenames: &[".zshrc", ".zprofile", ".zshenv", ".zlogin", ".zlogout"],
        load: || tree_sitter_zsh::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Zsh source",
    },
    LanguageSpec {
        name: "tree-sitter-fish",
        extensions: &["fish"],
        basenames: &[],
        load: tree_sitter_fish::language,
        syntax_error_message: "Syntax errors detected in Fish source",
    },
    LanguageSpec {
        name: "tree-sitter-php",
        extensions: &["php"],
        basenames: &[],
        load: || tree_sitter_php::LANGUAGE_PHP.into(),
        syntax_error_message: "Syntax errors detected in PHP source",
    },
    LanguageSpec {
        name: "tree-sitter-perl",
        extensions: &["pl", "pm"],
        basenames: &[],
        load: || tree_sitter_perl::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Perl source",
    },
    LanguageSpec {
        name: "tree-sitter-ruby",
        extensions: &["rb"],
        basenames: &[],
        load: || tree_sitter_ruby::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Ruby source",
    },
    LanguageSpec {
        name: "tree-sitter-html",
        extensions: &["html", "htm"],
        basenames: &[],
        load: || tree_sitter_html::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in HTML source",
    },
    LanguageSpec {
        name: "tree-sitter-css",
        extensions: &["css"],
        basenames: &[],
        load: || tree_sitter_css::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in CSS source",
    },
    LanguageSpec {
        name: "tree-sitter-scss",
        extensions: &["scss"],
        basenames: &[],
        load: tree_sitter_scss::language,
        syntax_error_message: "Syntax errors detected in SCSS source",
    },
    LanguageSpec {
        name: "tree-sitter-markdown",
        extensions: &["md", "markdown"],
        basenames: &[],
        load: || tree_sitter_markdown::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Markdown source",
    },
    LanguageSpec {
        name: "tree-sitter-java",
        extensions: &["java"],
        basenames: &[],
        load: || tree_sitter_java::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Java source",
    },
    LanguageSpec {
        name: "tree-sitter-kotlin",
        extensions: &["kt", "kts"],
        basenames: &[],
        load: || tree_sitter_kotlin::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Kotlin source",
    },
    LanguageSpec {
        name: "tree-sitter-hcl",
        extensions: &["hcl", "tf"],
        basenames: &[],
        load: || tree_sitter_hcl::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in HCL source",
    },
    LanguageSpec {
        name: "tree-sitter-lua",
        extensions: &["lua"],
        basenames: &[],
        load: || tree_sitter_lua::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Lua source",
    },
    LanguageSpec {
        name: "tree-sitter-c-sharp",
        extensions: &["cs"],
        basenames: &[],
        load: || tree_sitter_c_sharp::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in C# source",
    },
    LanguageSpec {
        name: "tree-sitter-swift",
        extensions: &["swift"],
        basenames: &[],
        load: || tree_sitter_swift::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Swift source",
    },
    LanguageSpec {
        name: "tree-sitter-sql",
        extensions: &["sql"],
        basenames: &[],
        load: || tree_sitter_sequel::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in SQL source",
    },
    LanguageSpec {
        name: "tree-sitter-proto",
        extensions: &["proto"],
        basenames: &[],
        load: || tree_sitter_proto::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in Protobuf source",
    },
    LanguageSpec {
        name: "tree-sitter-xml",
        extensions: &["xml"],
        basenames: &[],
        load: || tree_sitter_xml::LANGUAGE_XML.into(),
        syntax_error_message: "Syntax errors detected in XML source",
    },
    LanguageSpec {
        name: "tree-sitter-toml",
        extensions: &["toml"],
        basenames: &[],
        load: || tree_sitter_toml::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in TOML source",
    },
    LanguageSpec {
        name: "tree-sitter-yaml",
        extensions: &["yaml", "yml"],
        basenames: &[],
        load: || tree_sitter_yaml::LANGUAGE.into(),
        syntax_error_message: "Syntax errors detected in YAML source",
    },
];

fn panic_payload_to_string(payload: Box<dyn std::any::Any + Send>) -> String {
    if let Some(message) = payload.downcast_ref::<&str>() {
        return (*message).to_string();
    }

    if let Some(message) = payload.downcast_ref::<String>() {
        return message.clone();
    }

    "unknown panic payload".to_string()
}
