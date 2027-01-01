//! What the engine needs to know about a Rust project.

use ob_provider::{Facts, Kind, LspServer, Marker, Provider};
use ob_shellview::{CheckKind, Grammar, ToolFacts};

pub const PROVIDER: Provider = Provider {
    id: "rust",
    kind: Kind::Language,
    detect: &[Marker::File("Cargo.toml")],
    requires: &[],
    section: None,
    facts: Facts {
        heavy_programs: &["cargo"],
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
        tools: ToolFacts {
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
