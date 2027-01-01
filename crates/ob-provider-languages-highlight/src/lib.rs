//! How the languages with no tooling are coloured.

use ob_provider_languages::{JSON, MARKDOWN, NIX, SHELL, TOML, YAML};
use ob_syntax::Highlight;

/// The grammar's own query leaves out an inline node's punctuation children, which breaks every span they delimit.
const MARKDOWN_INJECTIONS: &str = r#"((inline) @injection.content
  (#set! injection.language "markdown_inline")
  (#set! injection.include-children))"#;

/// The inline half of Markdown, which no file is on its own.
const MARKDOWN_INLINE: Highlight = Highlight {
    name: "markdown_inline",
    extensions: &[],
    grammar: || tree_sitter_md::INLINE_LANGUAGE.into(),
    queries: &[tree_sitter_md::HIGHLIGHT_QUERY_INLINE],
    injections: "",
    injected: None,
};

pub const HIGHLIGHTS: &[Highlight] = &[
    Highlight {
        name: "json",
        extensions: JSON,
        grammar: || tree_sitter_json::LANGUAGE.into(),
        queries: &[tree_sitter_json::HIGHLIGHTS_QUERY],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "toml",
        extensions: TOML,
        grammar: || tree_sitter_toml_ng::LANGUAGE.into(),
        queries: &[tree_sitter_toml_ng::HIGHLIGHTS_QUERY],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "yaml",
        extensions: YAML,
        grammar: || tree_sitter_yaml::LANGUAGE.into(),
        queries: &[tree_sitter_yaml::HIGHLIGHTS_QUERY],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "markdown",
        extensions: MARKDOWN,
        grammar: || tree_sitter_md::LANGUAGE.into(),
        queries: &[tree_sitter_md::HIGHLIGHT_QUERY_BLOCK],
        injections: MARKDOWN_INJECTIONS,
        injected: Some(&MARKDOWN_INLINE),
    },
    Highlight {
        name: "shell",
        extensions: SHELL,
        grammar: || tree_sitter_bash::LANGUAGE.into(),
        queries: &[tree_sitter_bash::HIGHLIGHT_QUERY],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "nix",
        extensions: NIX,
        grammar: || tree_sitter_nix::LANGUAGE.into(),
        queries: &[tree_sitter_nix::HIGHLIGHTS_QUERY],
        injections: "",
        injected: None,
    },
];
