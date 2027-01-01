//! How TypeScript, TSX and JavaScript files are coloured. A TypeScript query adds to the JavaScript one.

use ob_provider_typescript::{EXTENSIONS, JAVASCRIPT_EXTENSIONS, TSX_EXTENSIONS};
use ob_syntax::Highlight;

pub const HIGHLIGHTS: &[Highlight] = &[
    Highlight {
        name: "typescript",
        extensions: EXTENSIONS,
        grammar: || tree_sitter_typescript::LANGUAGE_TYPESCRIPT.into(),
        queries: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "tsx",
        extensions: TSX_EXTENSIONS,
        grammar: || tree_sitter_typescript::LANGUAGE_TSX.into(),
        queries: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
            tree_sitter_typescript::HIGHLIGHTS_QUERY,
        ],
        injections: "",
        injected: None,
    },
    Highlight {
        name: "javascript",
        extensions: JAVASCRIPT_EXTENSIONS,
        grammar: || tree_sitter_javascript::LANGUAGE.into(),
        queries: &[
            tree_sitter_javascript::HIGHLIGHT_QUERY,
            tree_sitter_javascript::JSX_HIGHLIGHT_QUERY,
        ],
        injections: "",
        injected: None,
    },
];
