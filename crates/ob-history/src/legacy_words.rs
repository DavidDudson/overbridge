//! The tool names that classify a check run recorded before records carried their class. Frozen: history is read
//! with no provider registry, so a new tool never goes here.

use ob_shellview::{CheckKind, Grammar, PackageManager, ToolFacts, Vocabulary};

pub(crate) const RECORDED: Vocabulary = Vocabulary::new(&[
    ToolFacts {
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
        ..ToolFacts::NONE
    },
    ToolFacts {
        package_binaries: &["vitest", "jest"],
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
        ..ToolFacts::NONE
    },
    ToolFacts {
        package_binaries: &["nx"],
        grammars: &[Grammar::Targets {
            program: "nx",
            many: &["affected", "run-many"],
            one: "run",
        }],
        ..ToolFacts::NONE
    },
    ToolFacts {
        runners: &["npx", "pnpx", "bunx"],
        package_managers: &[
            PackageManager {
                name: "pnpm",
                runner_subcommands: &["dlx"],
                has_workspace_subcommand: false,
                has_own_test_runner: false,
            },
            PackageManager {
                name: "npm",
                runner_subcommands: &["exec", "dlx"],
                has_workspace_subcommand: false,
                has_own_test_runner: false,
            },
            PackageManager {
                name: "yarn",
                runner_subcommands: &["dlx"],
                has_workspace_subcommand: true,
                has_own_test_runner: false,
            },
            PackageManager {
                name: "bun",
                runner_subcommands: &["x"],
                has_workspace_subcommand: false,
                has_own_test_runner: true,
            },
        ],
        ..ToolFacts::NONE
    },
    ToolFacts {
        kind_programs: &[(CheckKind::Git, &["gh"])],
        ..ToolFacts::NONE
    },
]);
