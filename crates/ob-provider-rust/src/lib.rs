//! What the engine needs to know about a Rust project.

use ob_lang::{Feature, Language, LineRules, Syntax};
use ob_provider::{Facts, Kind, LspServer, Marker, Provider};
use ob_shellview::{CheckKind, Grammar, ToolFacts};

pub const EXTENSIONS: &[&str] = &["rs"];

/// Every list of extensions a window colours.
pub const COLOURED: &[&[&str]] = &[EXTENSIONS];

pub const PROVIDER: Provider = Provider {
    id: "rust",
    kind: Kind::Language,
    detect: &[Marker::File("Cargo.toml")],
    requires: &[],
    section: None,
    facts: Facts {
        skills: &["persona-rust-best-practice"],
        heavy_programs: &["cargo"],
        contract_globs: &["**/Cargo.toml"],
        lsp_servers: &[LspServer {
            lang: "rust",
            command: "rust-analyzer",
            args: &[],
            root_markers: &["Cargo.toml"],
            extensions: &["rs"],
            outermost_root: true,
            ready_after_handshake: false,
            language_ids: &[],
            init_options: Some(
                r#"{"checkOnSave":false,"cargo":{"targetDir":"{target-dir}"},"files":{"watcher":"server"}}"#,
            ),
        }],
        tool_names: ToolFacts {
            subcommands: &["cargo"],
            kind_words: &[
                (CheckKind::Deps, &["udeps", "machete"]),
                (CheckKind::Format, &["rustfmt"]),
                (CheckKind::Lint, &["clippy"]),
                (CheckKind::Test, &["nextest"]),
            ],
            kind_programs: &[
                (CheckKind::Format, &["rustfmt"]),
                (CheckKind::Docs, &["rustdoc"]),
            ],
            grammars: &[Grammar::Subcommands {
                program: "cargo",
                kinds: &[
                    ("test", CheckKind::Test),
                    ("t", CheckKind::Test),
                    ("nextest", CheckKind::Test),
                    ("clippy", CheckKind::Lint),
                    ("check", CheckKind::Typecheck),
                    ("c", CheckKind::Typecheck),
                    ("fmt", CheckKind::Format),
                    ("build", CheckKind::Build),
                    ("b", CheckKind::Build),
                    ("doc", CheckKind::Docs),
                    ("deny", CheckKind::Deps),
                    ("udeps", CheckKind::Deps),
                    ("machete", CheckKind::Deps),
                    ("audit", CheckKind::Deps),
                ],
                delegates: &["xtask"],
            }],
            whole_by_default: &["cargo"],
            request_runners: &["cargo"],
            ..ToolFacts::NONE
        },
        ..Facts::NONE
    },
};

const LINES: LineRules = LineRules {
    comment: &["//"],
    imports: Some(r"(?m)^\s*(?:pub(?:\([^)]*\))?\s+)?(?:use\s+[^;]+;|extern\s+crate\s+[^;]+;)\s*$"),
    opener: Some(r"^(?:pub(?:\([^)]*\))?\s+)?use\s+[A-Za-z0-9_:]*\{$"),
    ..LineRules::PLAIN
};

const SYNTAX: Syntax = Syntax {
    keywords: &[
        "Self", "as", "async", "await", "break", "const", "continue", "crate", "dyn", "else",
        "enum", "extern", "false", "fn", "for", "if", "impl", "in", "let", "loop", "match", "mod",
        "move", "mut", "pub", "ref", "return", "self", "static", "struct", "super", "trait",
        "true", "type", "unsafe", "use", "where", "while",
    ],
    features: &[
        Feature::BlockComments,
        Feature::MultilineStrings,
        Feature::RustLiterals,
    ],
    ..Syntax::C_LIKE
};

/// How the diff reads these files.
pub const DIFF: &[Language] = &[Language {
    extensions: EXTENSIONS,
    lines: &LINES,
    syntax: SYNTAX,
}];
