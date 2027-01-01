//! What the engine needs to know about a TypeScript or JavaScript project.

use ob_lang::{Comments, Feature, Language, LineRules, Syntax};
use ob_provider::{CheckedProgram, EnvValue, EnvVar, Facts, Kind, LspServer, Marker, Provider};
use ob_shellview::{CheckKind, Grammar, ToolFacts};

pub const EXTENSIONS: &[&str] = &["ts", "mts", "cts"];
pub const TSX_EXTENSIONS: &[&str] = &["tsx"];
pub const JAVASCRIPT_EXTENSIONS: &[&str] = &["js", "mjs", "cjs", "jsx"];

/// Every list of extensions a window colours.
pub const COLOURED: &[&[&str]] = &[EXTENSIONS, TSX_EXTENSIONS, JAVASCRIPT_EXTENSIONS];

pub const PROVIDER: Provider = Provider {
    id: "typescript",
    kind: Kind::Language,
    detect: &[
        Marker::File("tsconfig.json"),
        Marker::Dependency("typescript"),
    ],
    requires: &[],
    section: None,
    facts: Facts {
        heavy_programs: &[
            "ng",
            "ngc",
            "ng-packagr",
            "tsc",
            "vue-tsc",
            "karma",
            "cypress",
            "playwright",
            "webpack",
            "vite",
            "esbuild",
            "rollup",
            "rspack",
            "turbo",
            "storybook",
            "vitest",
            "jest",
            "bun test",
        ],
        heavy_processes: &["ngcc"],
        check_env: &[
            EnvVar {
                name: "NG_BUILD_MAX_WORKERS",
                value: EnvValue::Threads,
            },
            EnvVar {
                name: "VITEST_MAX_WORKERS",
                value: EnvValue::Threads,
            },
        ],
        lsp_servers: &[LspServer {
            lang: "typescript",
            command: "typescript-language-server",
            args: &["--stdio"],
            root_markers: &["tsconfig.json", "jsconfig.json", "package.json"],
            extensions: &["ts", "tsx", "mts", "cts", "js", "jsx", "mjs", "cjs"],
            outermost_root: false,
            ready_after_handshake: true,
            language_ids: &[
                ("tsx", "typescriptreact"),
                ("js", "javascript"),
                ("mjs", "javascript"),
                ("cjs", "javascript"),
                ("jsx", "javascriptreact"),
            ],
            // the syntax-only first phase answers references with the definition alone; the full server waits for the project
            init_options: Some(r#"{"tsserver":{"useSyntaxServer":"never"}}"#),
        }],
        test_globs: &[
            "**/*.test.*",
            "**/*.spec.*",
            "**/__tests__/**",
            "**/__mocks__/**",
            "**/*.stories.*",
        ],
        require_check: &[
            CheckedProgram {
                at: 0,
                program: "tsc",
            },
            CheckedProgram {
                at: 1,
                program: "vue-tsc",
            },
            CheckedProgram {
                at: 2,
                program: "eslint",
            },
            CheckedProgram {
                at: 3,
                program: "oxlint",
            },
            CheckedProgram {
                at: 4,
                program: "vitest",
            },
            CheckedProgram {
                at: 5,
                program: "jest",
            },
            CheckedProgram {
                at: 7,
                program: "playwright",
            },
            CheckedProgram {
                at: 8,
                program: "ng",
            },
            CheckedProgram {
                at: 9,
                program: "ngc",
            },
            CheckedProgram {
                at: 10,
                program: "ng-packagr",
            },
            CheckedProgram {
                at: 11,
                program: "karma",
            },
            CheckedProgram {
                at: 12,
                program: "cypress",
            },
            CheckedProgram {
                at: 13,
                program: "webpack",
            },
            CheckedProgram {
                at: 14,
                program: "vite",
            },
            CheckedProgram {
                at: 15,
                program: "esbuild",
            },
            CheckedProgram {
                at: 16,
                program: "rollup",
            },
            CheckedProgram {
                at: 17,
                program: "rspack",
            },
            CheckedProgram {
                at: 18,
                program: "turbo",
            },
            CheckedProgram {
                at: 19,
                program: "storybook",
            },
            CheckedProgram {
                at: 20,
                program: "bun test",
            },
        ],
        tool_names: ToolFacts {
            package_binaries: &["vitest", "jest"],
            subcommands: &["turbo"],
            kind_words: &[
                (CheckKind::Deps, &["knip", "depcheck"]),
                (CheckKind::Format, &["prettier", "oxfmt"]),
                (CheckKind::Typecheck, &["tsc", "tsgo"]),
                (CheckKind::Lint, &["eslint", "oxlint", "biome", "stylelint"]),
                (CheckKind::Test, &["vitest", "jest"]),
            ],
            kind_programs: &[
                (
                    CheckKind::Test,
                    &["vitest", "jest", "mocha", "playwright", "bun test"],
                ),
                (
                    CheckKind::Typecheck,
                    &["tsc", "tsgo", "vue-tsc", "svelte-check"],
                ),
                (CheckKind::Lint, &["eslint", "oxlint", "stylelint"]),
                (CheckKind::Format, &["prettier", "oxfmt"]),
                (CheckKind::Build, &["webpack", "vite", "rollup", "esbuild"]),
                (CheckKind::Budget, &["depcruise", "dependency-cruiser"]),
                (CheckKind::Deps, &["knip", "depcheck", "ts-prune"]),
                (CheckKind::Docs, &["typedoc"]),
                (CheckKind::Codegen, &["graphql-codegen"]),
                (CheckKind::Visual, &["backstop"]),
            ],
            grammars: &[Grammar::Subcommands {
                program: "ng",
                kinds: &[],
                delegates: &[],
            }],
            task_runners: &["turbo"],
            request_interpreters: &["tsx", "ts-node"],
            request_runners: &["turbo", "vitest", "jest", "tsc"],
            request_runners_next: &[
                "vue-tsc",
                "eslint",
                "oxlint",
                "playwright",
                "ng",
                "ngc",
                "ng-packagr",
                "karma",
                "cypress",
                "webpack",
                "vite",
                "esbuild",
                "rollup",
                "rspack",
                "storybook",
            ],
            spec_runners: &["vitest", "jest", "bun test"],
            whole_by_default: &["tsc", "vitest", "jest", "oxlint", "knip"],
            ..ToolFacts::NONE
        },
        ..Facts::NONE
    },
};

const LINES: LineRules = LineRules {
    comment: LineRules::SLASH,
    imports: Some(
        r#"(?m)^\s*(?:import\s+(?:type\s+)?(?:[^;'"]*?\sfrom\s*)?['"][^'"]+['"]|export\s+(?:type\s+)?(?:\*|\{[^}]*\})(?:\s+as\s+[A-Za-z0-9_]+)?\s+from\s*['"][^'"]+['"]|(?:const|let|var)\s+[^=;]+=\s*require\(\s*['"][^'"]+['"]\s*\))\s*;?\s*$"#,
    ),
    opener: Some(r"^(?:import|export)\s+(?:type\s+)?(?:[A-Za-z0-9_$]+\s*,\s*)?\{$"),
    quotes: true,
    semicolons: true,
    comments: Comments::Block,
    ..LineRules::PLAIN
};

const SYNTAX: Syntax = Syntax {
    keywords: &[
        "abstract",
        "any",
        "as",
        "async",
        "await",
        "boolean",
        "break",
        "case",
        "catch",
        "class",
        "const",
        "continue",
        "declare",
        "default",
        "delete",
        "do",
        "else",
        "enum",
        "export",
        "extends",
        "false",
        "finally",
        "for",
        "from",
        "function",
        "if",
        "implements",
        "import",
        "in",
        "instanceof",
        "interface",
        "let",
        "namespace",
        "new",
        "null",
        "number",
        "of",
        "override",
        "private",
        "protected",
        "public",
        "readonly",
        "return",
        "static",
        "string",
        "super",
        "switch",
        "this",
        "throw",
        "true",
        "try",
        "type",
        "typeof",
        "undefined",
        "var",
        "void",
        "while",
        "yield",
    ],
    long: &["`"],
    features: &[Feature::BlockComments, Feature::RegexLiterals],
    ..Syntax::C_LIKE
};

/// How the diff reads these files.
pub const DIFF: &[Language] = &[Language {
    extensions: &["ts", "tsx", "js", "jsx", "mjs", "cjs", "mts", "cts"],
    lines: &LINES,
    syntax: SYNTAX,
}];
