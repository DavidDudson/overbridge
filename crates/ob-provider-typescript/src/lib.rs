//! What the engine needs to know about a TypeScript or JavaScript project.

use ob_lang::{Comments, Feature, Language, LineRules, Syntax};
use ob_provider::{EnvValue, EnvVar, Facts, Kind, LspServer, Marker, Provider};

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
